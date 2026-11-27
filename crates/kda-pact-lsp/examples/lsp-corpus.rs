//! Drives the server over a corpus and a large generated file, and reports
//! request latencies. Fails if any request fails or a handler panics.
//!
//! ```text
//! cargo run --release -p kda-pact-lsp --example lsp-corpus -- DIR [LIMIT]
//! ```
//!
//! `DIR` becomes the workspace folder, so every `.pact` and `.repl` file
//! under it is indexed first; then each file (up to `LIMIT`) is opened,
//! asked for its symbols, semantic tokens, diagnostics, folding ranges,
//! inlay hints and code lenses, and closed. After the corpus, a module of
//! some 10,000 lines is opened and edited, and every kind of request is
//! timed on it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
  DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Exit, Initialized, Notification as _,
};
use lsp_types::request::{
  CodeActionRequest, CodeLensRequest, Completion, DocumentDiagnosticRequest, DocumentSymbolRequest,
  FoldingRangeRequest, Formatting, GotoDefinition, HoverRequest, Initialize, InlayHintRequest, References,
  Request as _, SemanticTokensFullRequest, Shutdown, WorkspaceSymbolRequest,
};
use lsp_types::{
  ClientCapabilities, DiagnosticClientCapabilities, Position, Range, TextDocumentClientCapabilities,
  TextDocumentIdentifier, Uri, WorkspaceFolder,
};
use serde_json::{Value, json};

struct Client {
  conn: Connection,
  next: i32,
  latencies: BTreeMap<&'static str, Vec<Duration>>,
  failures: Vec<String>,
}

impl Client {
  fn notify(&self, method: &str, params: Value) {
    let _ = self
      .conn
      .sender
      .send(Notification::new(method.to_owned(), params).into());
  }

  fn request(&mut self, method: &'static str, params: Value) -> Value {
    self.next += 1;
    let id = RequestId::from(self.next);
    let start = Instant::now();
    let _ = self
      .conn
      .sender
      .send(Request::new(id.clone(), method.to_owned(), params).into());
    loop {
      let Ok(message) = self.conn.receiver.recv() else {
        self.failures.push(format!("{method}: the server stopped"));
        return Value::Null;
      };
      match message {
        Message::Response(Response {
          id: rid,
          response_result,
        }) if rid == id => {
          self.latencies.entry(method).or_default().push(start.elapsed());
          return match response_result {
            Ok(v) => v,
            Err(e) => {
              self.failures.push(format!("{method}: {}", e.message));
              Value::Null
            },
          };
        },
        Message::Request(r) => {
          let _ = self.conn.sender.send(Response::new_ok(r.id, Value::Null).into());
        },
        _ => {},
      }
    }
  }
}

fn uri(path: &Path) -> Uri {
  let mut out = String::from("file://");
  for b in path.to_string_lossy().bytes() {
    if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
      out.push(char::from(b));
    } else {
      let _ = write!(out, "%{b:02X}");
    }
  }
  out.parse().unwrap_or_else(|_| unreachable!("an escaped path is a URI"))
}

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
  let Ok(entries) = std::fs::read_dir(dir) else { return };
  for entry in entries.flatten() {
    let path = entry.path();
    if path.is_dir() {
      files(&path, out);
    } else if path.extension().is_some_and(|e| e == "pact" || e == "repl") {
      out.push(path);
    }
  }
}

fn percentile(sorted: &[Duration], p: usize) -> Duration {
  sorted[(sorted.len() * p / 100).min(sorted.len() - 1)]
}

/// A module of `n` functions, each calling the one before, about ten lines
/// apiece.
fn large_module(n: usize) -> String {
  let mut out = String::from(
    "(module big GOV\n  @doc \"A generated module.\"\n  (defcap GOV () true)\n  (defschema row value:integer)\n  (deftable rows:{row})\n  (defun f0:integer (x:integer) x)\n",
  );
  for i in 1..n {
    let _ = write!(
      out,
      "  (defun f{i}:integer (x:integer)\n    @doc \"Step {i}.\"\n    (let* ((a (f{prev} x))\n           (b (+ a 1))\n           (c (* b 2)))\n      (enforce (>= c 0) \"negative\")\n      (if (> c 100)\n        (- c 100)\n        c)))\n",
      prev = i - 1
    );
  }
  out.push_str(")\n");
  out
}

const WHOLE: &str = r#"{"start": {"line": 0, "character": 0}, "end": {"line": 1000000, "character": 0}}"#;

/// Opens, queries and closes each file, as an editor walking the corpus
/// would.
fn corpus(c: &mut Client, paths: &[PathBuf]) -> Duration {
  let whole: Value = serde_json::from_str(WHOLE).unwrap_or_default();
  let start = Instant::now();
  for path in paths {
    let Ok(text) = std::fs::read_to_string(path) else {
      continue;
    };
    let u = uri(path);
    let doc = json!({ "uri": u });
    c.notify(
      DidOpenTextDocument::METHOD,
      json!({"textDocument": {"uri": u, "languageId": "pact", "version": 1, "text": text}}),
    );
    c.request(DocumentSymbolRequest::METHOD, json!({ "textDocument": doc }));
    c.request(SemanticTokensFullRequest::METHOD, json!({ "textDocument": doc }));
    c.request(DocumentDiagnosticRequest::METHOD, json!({ "textDocument": doc }));
    c.request(FoldingRangeRequest::METHOD, json!({ "textDocument": doc }));
    c.request(InlayHintRequest::METHOD, json!({ "textDocument": doc, "range": whole }));
    c.request(CodeLensRequest::METHOD, json!({ "textDocument": doc }));
    c.notify(DidCloseTextDocument::METHOD, json!({ "textDocument": doc }));
  }
  start.elapsed()
}

/// Ten rounds of an edit in a large module followed by what an editor
/// asks next, at a call in its middle. Returns the module's line count
/// and the latencies.
fn large(c: &mut Client) -> (usize, BTreeMap<&'static str, Vec<Duration>>) {
  let whole: Value = serde_json::from_str(WHOLE).unwrap_or_default();
  let big = large_module(1112);
  let lines = big.lines().count();
  let call = big.find("(f555 x)").unwrap_or_default() + 1;
  let line = big[..call].matches('\n').count();
  let column = call - big[..call].rfind('\n').map_or(0, |n| n + 1);
  let at_call = Position::new(u32::try_from(line).unwrap_or(0), u32::try_from(column).unwrap_or(0) + 1);
  let doc = TextDocumentIdentifier {
    uri: uri(&std::env::temp_dir().join("pact-lsp-large.pact")),
  };
  let saved = std::mem::take(&mut c.latencies);
  c.notify(
    DidOpenTextDocument::METHOD,
    json!({"textDocument": {"uri": doc.uri, "languageId": "pact", "version": 1, "text": big}}),
  );
  let edit_at = Position::new(at_call.line - 1, 0);
  let at = json!({"textDocument": doc, "position": at_call});
  for round in 0..10 {
    c.notify(
      DidChangeTextDocument::METHOD,
      json!({
        "textDocument": {"uri": doc.uri, "version": round + 2},
        "contentChanges": [{"range": Range::new(edit_at, edit_at), "text": " "}],
      }),
    );
    c.request(DocumentDiagnosticRequest::METHOD, json!({ "textDocument": doc }));
    c.request(SemanticTokensFullRequest::METHOD, json!({ "textDocument": doc }));
    c.request(DocumentSymbolRequest::METHOD, json!({ "textDocument": doc }));
    c.request(HoverRequest::METHOD, at.clone());
    c.request(GotoDefinition::METHOD, at.clone());
    c.request(Completion::METHOD, at.clone());
    c.request(
      References::METHOD,
      json!({"textDocument": doc, "position": at_call, "context": {"includeDeclaration": true}}),
    );
    c.request(InlayHintRequest::METHOD, json!({ "textDocument": doc, "range": whole }));
    c.request(CodeLensRequest::METHOD, json!({ "textDocument": doc }));
    c.request(FoldingRangeRequest::METHOD, json!({ "textDocument": doc }));
    c.request(
      CodeActionRequest::METHOD,
      json!({"textDocument": doc, "range": Range::new(at_call, at_call), "context": {"diagnostics": []}}),
    );
    c.request(
      Formatting::METHOD,
      json!({"textDocument": doc, "options": {"tabSize": 2, "insertSpaces": true}}),
    );
  }
  (lines, std::mem::replace(&mut c.latencies, saved))
}

fn report(title: &str, latencies: &BTreeMap<&'static str, Vec<Duration>>) {
  println!("\n{title}");
  println!(
    "{:<36} {:>7} {:>10} {:>10} {:>10}",
    "request", "count", "p50", "p99", "max"
  );
  for (method, times) in latencies {
    let mut sorted = times.clone();
    sorted.sort_unstable();
    println!(
      "{method:<36} {:>7} {:>10.2?} {:>10.2?} {:>10.2?}",
      sorted.len(),
      percentile(&sorted, 50),
      percentile(&sorted, 99),
      sorted[sorted.len() - 1]
    );
  }
}

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let Some(dir) = args.first().map(PathBuf::from) else {
    eprintln!("usage: lsp-corpus DIR [LIMIT]");
    std::process::exit(2);
  };
  let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
  let limit: usize = args.get(1).and_then(|l| l.parse().ok()).unwrap_or(usize::MAX);

  let (server, conn) = Connection::memory();
  let handle = std::thread::spawn(move || kda_pact_lsp::run(&server, None));
  let mut c = Client {
    conn,
    next: 0,
    latencies: BTreeMap::new(),
    failures: Vec::new(),
  };
  let caps = ClientCapabilities {
    text_document: Some(TextDocumentClientCapabilities {
      diagnostic: Some(DiagnosticClientCapabilities::default()),
      ..TextDocumentClientCapabilities::default()
    }),
    ..ClientCapabilities::default()
  };
  let init = json!({
    "capabilities": caps,
    "workspaceFolders": [WorkspaceFolder { uri: uri(&dir), name: "corpus".to_owned() }],
  });
  c.request(Initialize::METHOD, init);
  c.notify(Initialized::METHOD, json!({}));
  let start = Instant::now();
  // Requests wait for indexing, so the first answer marks its end.
  c.request(WorkspaceSymbolRequest::METHOD, json!({"query": "transfer"}));
  let indexed = start.elapsed();

  let mut paths = Vec::new();
  files(&dir, &mut paths);
  paths.sort();
  paths.truncate(limit);
  let elapsed = corpus(&mut c, &paths);
  let (lines, big) = large(&mut c);

  c.request(Shutdown::METHOD, Value::Null);
  c.notify(Exit::METHOD, Value::Null);
  let stopped = handle.join().is_ok_and(|r| r.is_ok());

  println!("indexed {} in {indexed:.2?}", dir.display());
  println!("{} files in {elapsed:.2?}", paths.len());
  report("corpus", &c.latencies);
  report(&format!("a {lines}-line module, 10 edits"), &big);
  if !c.failures.is_empty() || !stopped {
    eprintln!("\n{} failed requests", c.failures.len());
    for f in c.failures.iter().take(20) {
      eprintln!("  {f}");
    }
    std::process::exit(1);
  }
}

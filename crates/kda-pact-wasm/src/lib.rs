//! The toolchain behind a browser playground, through `wasm-bindgen`: a
//! REPL session over files the page supplies, the static check, the
//! formatter, the builtin documentation, and the language server driven
//! one JSON-RPC message at a time.
//!
//! Structured results cross to JavaScript as JSON text, which keeps the
//! boundary to strings and lets native tests call the same functions.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_fmt::FormatOptions;
use kda_pact_ir::{ModuleData, Span};
use kda_pact_lsp::{Message, Session};
use kda_pact_network::{ChainwebVersion, Mining, Network, NetworkConfig, prelude};
use kda_pact_project::{
  Journal, KeyRing, NetworkKind, Plan, PlanOptions, ProjectFiles, deploy_in_process, dev_accounts,
};
use kda_pact_repl::check::{self, DiagnosticKind, Severity};
use kda_pact_repl::files::{Files, Memory};
use kda_pact_repl::select::{TestSelector, select};
use kda_pact_repl::{Capture, Channel, Repl, ReplConfig, ReplError, TestOutcome};
use kda_pact_syntax::Entry;
use kda_pact_value::ModuleName;
use serde_json::{Value, json};
use wasm_bindgen::prelude::wasm_bindgen;

fn span_json(span: &Span) -> Value {
  json!({
    "source": span.source.as_str(),
    "start": { "line": span.start.line, "col": span.start.col },
    "end": { "line": span.end.line, "col": span.end.col },
  })
}

/// A REPL session over a set of files held in memory. A script run
/// replaces the session's database as `pact FILE` does; evaluated forms
/// then run against what the script left, as at the prompt.
#[wasm_bindgen]
pub struct Playground {
  files: Memory,
  repl: Repl,
  capture: Capture,
  /// Lines of `capture` already returned.
  seen: usize,
  /// The in-browser network deploys go to, with its journal.
  devnet: Option<Devnet>,
}

impl Default for Playground {
  fn default() -> Self {
    Self::new()
  }
}

#[wasm_bindgen]
impl Playground {
  #[wasm_bindgen(constructor)]
  #[must_use]
  pub fn new() -> Self {
    let files = Memory::default();
    let capture = Capture::default();
    let repl = Repl::new(config(&files), capture.clone());
    Self {
      files,
      repl,
      capture,
      seen: 0,
      devnet: None,
    }
  }

  /// Adds or replaces the file at `path`, which `load` and the check read.
  #[wasm_bindgen(js_name = setFile)]
  pub fn set_file(&self, path: &str, text: &str) {
    self.files.insert(path, text);
  }

  #[wasm_bindgen(js_name = removeFile)]
  pub fn remove_file(&self, path: &str) {
    self.files.remove(path);
  }

  /// The paths of the files, as JSON.
  #[must_use]
  pub fn files(&self) -> String {
    Value::from(self.files.paths()).to_string()
  }

  /// Deploys the files' project (their `pact.toml`) to an in-browser
  /// network of its local network's chains, kept between calls as `pact
  /// dev` keeps its network, with the engine `pact deploy` runs: the report
  /// as JSON (`namespace`, `ok`, `outcomes`), or `{"error": ...}`.
  pub fn deploy(&mut self) -> String {
    let files: BTreeMap<String, String> = self
      .files
      .paths()
      .into_iter()
      .filter_map(|p| self.files.read(&p).ok().map(|t| (p, t)))
      .collect();
    match deploy(&mut self.devnet, &files) {
      Ok(report) => report,
      Err(e) => json!({ "error": e }).to_string(),
    }
  }

  /// Starts a fresh session; the files stay.
  pub fn reset(&mut self) {
    self.capture = Capture::default();
    self.seen = 0;
    self.repl = Repl::new(config(&self.files), self.capture.clone());
  }

  /// Runs the script at `path` from an empty database, as `pact FILE`.
  /// Returns a [run result](Self::eval) whose `tests` are the script's.
  #[wasm_bindgen(js_name = runScript)]
  pub fn run_script(&mut self, path: &str) -> String {
    let before = self.repl.results().len();
    let result = self.repl.run_file(path);
    self.finish(&result, before)
  }

  /// Runs the script at `path` as [`runScript`](Self::run_script) does,
  /// but only through the transaction or expectation around the
  /// zero-based `line`, the forms before it as setup: what a Run lens on
  /// that unit asks for. `tests` are that unit's alone.
  #[wasm_bindgen(js_name = runUnit)]
  pub fn run_unit(&mut self, path: &str, line: u32) -> String {
    let unit = self
      .files
      .read(path)
      .map_err(|e| format!("{path}: {e}"))
      .and_then(|text| {
        select(
          &kda_pact_repl::select::list_tests(path, &text),
          &[TestSelector::Line(line + 1)],
        )
        .map_err(|e| e.to_string())
      });
    let unit = match unit {
      Ok(mut units) => units.remove(0),
      Err(error) => {
        return json!({ "ok": false, "output": [], "error": error, "errorSpan": null, "tests": [] }).to_string();
      },
    };
    let before = self.repl.results().len();
    let result = self.repl.run_file_until(path, unit.bytes.end);
    self.finish_within(&result, before, Some(&unit.span))
  }

  /// Evaluates `code` in the session, as typed at the prompt. Returns
  /// JSON: `ok`, the `output` lines (`channel` `print` or `trace`, `text`,
  /// `span`), the rendered `error` and its `errorSpan`, and the `tests`
  /// this call recorded (`name`, `passed`, `message`, `span`).
  pub fn eval(&mut self, code: &str) -> String {
    let before = self.repl.results().len();
    let result = self.repl.eval(code);
    self.finish(&result, before)
  }

  /// The static check of the file at `path` (or of `text` under that
  /// name): every syntax, lowering and type error, as JSON diagnostics
  /// with `severity`, `kind`, `message` and `span`.
  #[must_use]
  pub fn check(&self, path: &str, text: &str) -> String {
    let analysis = check::analyze(path, text, &FileHost(&self.files));
    let diagnostics: Vec<Value> = analysis
      .diagnostics
      .iter()
      .map(|d| {
        json!({
          "severity": match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
          },
          "kind": match &d.kind {
            DiagnosticKind::Syntax => "syntax",
            DiagnosticKind::Shadowing => "shadowing",
            DiagnosticKind::Lowering(_) => "lowering",
            DiagnosticKind::NotChecked(_) => "not-checked",
            DiagnosticKind::Type => "type",
          },
          "message": d.message,
          "span": span_json(&d.span),
        })
      })
      .collect();
    Value::from(diagnostics).to_string()
  }

  fn finish(&mut self, result: &Result<(), ReplError>, before: usize) -> String {
    self.finish_within(result, before, None)
  }

  /// As [`finish`](Self::finish), keeping only the tests inside `within`.
  fn finish_within(&mut self, result: &Result<(), ReplError>, before: usize, within: Option<&Span>) -> String {
    let lines = self.capture.lines();
    let output: Vec<Value> = lines[self.seen.min(lines.len())..]
      .iter()
      .map(|(channel, span, text)| {
        json!({
          "channel": match channel {
            Channel::Print => "print",
            Channel::Trace => "trace",
          },
          "text": text,
          "span": span_json(span),
        })
      })
      .collect();
    self.seen = lines.len();
    let results = self.repl.results();
    let inside = |t: &&kda_pact_repl::TestResult| {
      within.is_none_or(|unit| {
        let at = |p: kda_pact_ir::LineCol| (p.line, p.col);
        t.location.source == unit.source && at(unit.start) <= at(t.location.start) && at(t.location.end) <= at(unit.end)
      })
    };
    let tests: Vec<Value> = results[before.min(results.len())..]
      .iter()
      .filter(inside)
      .map(|t| {
        json!({
          "name": t.name.to_string(),
          "passed": t.passed(),
          "message": match &t.outcome {
            TestOutcome::Passed => None,
            TestOutcome::Failed(message) => Some(message.as_str()),
          },
          "span": span_json(&t.location),
        })
      })
      .collect();
    let (error, error_span) = match result {
      Ok(()) => (None, None),
      Err(e @ ReplError::Pact { error, .. }) => (Some(e.to_string()), Some(span_json(error.repl_span()))),
      Err(e) => (Some(e.to_string()), None),
    };
    json!({
      "ok": result.is_ok(),
      "output": output,
      "error": error,
      "errorSpan": error_span,
      "tests": tests,
    })
    .to_string()
  }
}

fn config(files: &Memory) -> ReplConfig {
  ReplConfig {
    files: Arc::new(files.clone()),
    ..ReplConfig::default()
  }
}

/// The check's view of the playground: its files, and no deployed modules.
struct FileHost<'a>(&'a Memory);

impl check::Host for FileHost<'_> {
  fn module(&self, _: &ModuleName) -> Option<ModuleData> {
    None
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    self.0.read(path).ok().map(Arc::from)
  }
}

/// The tests of the script `text`: each `expect` and transaction a
/// runner can select, as JSON with `path` (its name, if any), `kind`
/// and `span`.
#[wasm_bindgen(js_name = listTests)]
#[must_use]
pub fn list_tests(path: &str, text: &str) -> String {
  let units: Vec<Value> = kda_pact_repl::select::list_tests(path, text)
    .iter()
    .map(|u| {
      json!({
        "path": u.path,
        "kind": format!("{:?}", u.kind),
        "span": span_json(&u.span),
      })
    })
    .collect();
  Value::from(units).to_string()
}

/// Formats `text`, a `.repl` script when `repl` and transaction code
/// otherwise, to `width` columns. Returns JSON: `text`, or `error` with
/// its zero-based `line` and `col`.
#[wasm_bindgen]
#[must_use]
pub fn format(text: &str, repl: bool, width: usize) -> String {
  let options = FormatOptions {
    width,
    entry: if repl { Entry::Repl } else { Entry::Program },
  };
  match kda_pact_fmt::format(text, &options) {
    Ok(text) => json!({ "text": text }).to_string(),
    Err(e) => json!({ "error": e.message, "line": e.line, "col": e.col }).to_string(),
  }
}

/// Whether `code` is unfinished input the prompt would wait on.
#[wasm_bindgen(js_name = isIncomplete)]
#[must_use]
pub fn is_incomplete(code: &str) -> bool {
  kda_pact_repl::is_incomplete(code)
}

/// The reference's documentation page for the native `name`, in markdown.
#[wasm_bindgen(js_name = builtinDoc)]
#[must_use]
pub fn builtin_doc(name: &str) -> Option<String> {
  kda_pact_lsp::builtin_doc(name).map(str::to_owned)
}

/// Every documentation page as JSON `[name, category]` pairs.
#[wasm_bindgen(js_name = builtinPages)]
#[must_use]
pub fn builtin_pages() -> String {
  let pages: Vec<Value> = kda_pact_lsp::builtin_pages()
    .map(|(name, category)| json!([name, category]))
    .collect();
  Value::from(pages).to_string()
}

/// A fresh ed25519 key pair from the browser's random source, as JSON
/// `public` and `secret` in base16, or `error`.
#[wasm_bindgen]
#[must_use]
pub fn keygen() -> String {
  match kda_pact_crypto::generate_ed25519_keypair() {
    Ok(k) => json!({
      "public": kda_pact_crypto::encode_base16(&k.public),
      "secret": kda_pact_crypto::encode_base16(&k.secret),
    })
    .to_string(),
    Err(e) => json!({ "error": e.to_string() }).to_string(),
  }
}

static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);

/// A panic aborts the instance; its message waits here for
/// [`take_panic`], which the page calls when a call traps.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(start)]
fn start() {
  std::panic::set_hook(Box::new(|info| {
    let message = info.payload_as_str().unwrap_or("panic").to_owned();
    *LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
  }));
}

/// The message of the panic that aborted the last call, once.
#[wasm_bindgen(js_name = takePanic)]
#[must_use]
pub fn take_panic() -> Option<String> {
  LAST_PANIC.lock().unwrap_or_else(PoisonError::into_inner).take()
}

#[wasm_bindgen]
#[must_use]
pub fn version() -> String {
  env!("CARGO_PKG_VERSION").to_owned()
}

/// The language server, driven one JSON-RPC message at a time, for a
/// client in the page talking to it in a worker.
#[wasm_bindgen]
pub struct LanguageServer {
  session: Session,
}

impl Default for LanguageServer {
  fn default() -> Self {
    Self::new()
  }
}

#[wasm_bindgen]
impl LanguageServer {
  #[wasm_bindgen(constructor)]
  #[must_use]
  pub fn new() -> Self {
    Self {
      session: Session::new(),
    }
  }

  /// Handles one message (its JSON text) and returns the messages for the
  /// client as a JSON array. A malformed message is dropped.
  pub fn handle(&mut self, message: &str) -> String {
    if let Ok(message) = serde_json::from_str::<Message>(message) {
      self.session.handle(message);
    }
    self.drain()
  }

  /// Checks the open documents after edits pause and returns the
  /// diagnostics to publish, as [`handle`](Self::handle) returns messages.
  pub fn idle(&mut self) -> String {
    self.session.idle();
    self.drain()
  }

  fn drain(&mut self) -> String {
    let messages: Vec<Value> = self
      .session
      .drain()
      .into_iter()
      .filter_map(|m| serde_json::to_value(m).ok())
      .collect();
    Value::from(messages).to_string()
  }
}

/// An in-browser network and the journal of what was deployed to it.
struct Devnet {
  graph: String,
  network: Network,
  journal: Journal,
}

fn deploy(devnet: &mut Option<Devnet>, files: &BTreeMap<String, String>) -> Result<String, String> {
  let project = ProjectFiles::from_memory(files).map_err(|e| e.to_string())?;
  let manifest = &project.manifest;
  let (name, net) = manifest
    .networks
    .iter()
    .find(|(_, n)| matches!(n.kind, NetworkKind::Local(_)))
    .ok_or("pact.toml has no local network")?;
  let NetworkKind::Local(local) = &net.kind else {
    return Err("pact.toml has no local network".to_owned());
  };
  if devnet.as_ref().is_none_or(|d| d.graph != local.chains.name()) {
    let network = Network::new(NetworkConfig {
      version: ChainwebVersion {
        name: "development".to_owned(),
        ..ChainwebVersion::development_with(local.chains.clone())
      },
      mining: Mining::Manual,
      packages: prelude(),
      ..NetworkConfig::development()
    })
    .map_err(|e| e.to_string())?;
    *devnet = Some(Devnet {
      graph: local.chains.name().to_owned(),
      network,
      journal: Journal::default(),
    });
  }
  let Some(devnet) = devnet.as_mut() else {
    return Err("no network".to_owned());
  };
  let project_name = manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut keys = KeyRing::load(project_name, net, false, false, &|_| None, &|key, _| {
    Err(format!("keystore key `{key}`: the browser has no keystore"))
  })
  .map_err(|e| e.to_string())?;
  for account in dev_accounts(project_name, net) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  let plan = Plan::build(&project, name, &keys, PlanOptions::default()).map_err(|e| e.to_string())?;
  let (report, records) = deploy_in_process(&mut devnet.network, plan, devnet.journal.clone(), &keys);
  devnet.journal.records.extend(records);
  Ok(report.to_json())
}

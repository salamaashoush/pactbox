//! A client driving the server over an in-memory connection: it answers
//! the server's own requests, collects what the server publishes, and
//! sends requests one at a time.

use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::Duration;

use kda_pact_lsp::{LspError, run};
use lsp_server::{Connection, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
  DidChangeTextDocument, DidOpenTextDocument, Exit, Initialized, Notification as _, PublishDiagnostics,
};
use lsp_types::request::{
  Completion, GotoDefinition, HoverRequest, Initialize, Request as _, Shutdown, WorkspaceConfiguration,
};
use lsp_types::{
  ClientCapabilities, CompletionItem, CompletionParams, CompletionResponse, Diagnostic, DidChangeTextDocumentParams,
  DidOpenTextDocumentParams, GotoDefinitionParams, GotoDefinitionResponse, HoverContents, HoverParams,
  InitializeParams, InitializeResult, Location, PartialResultParams, Position, PublishDiagnosticsParams, Range,
  TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem, TextDocumentPositionParams, Uri,
  VersionedTextDocumentIdentifier, WorkDoneProgressParams, WorkspaceFolder,
};

pub(crate) struct Client {
  conn: Connection,
  server: Option<JoinHandle<Result<(), LspError>>>,
  next: i32,
  pub(crate) diagnostics: Vec<PublishDiagnosticsParams>,
  /// Every other notification the server sent, in order.
  pub(crate) notifications: Vec<Notification>,
  /// The methods of the requests the server sent.
  pub(crate) server_requests: Vec<String>,
  /// What the client answers `workspace/configuration` with.
  pub(crate) settings: serde_json::Value,
  pub(crate) root: PathBuf,
}

/// A workspace folder with `files` on disk.
pub(crate) fn workspace(name: &str, files: &[(&str, &str)]) -> PathBuf {
  let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("lsp").join(name);
  let _ = std::fs::remove_dir_all(&root);
  std::fs::create_dir_all(&root).unwrap();
  for (path, text) in files {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
  }
  root
}

pub(crate) fn uri(path: &Path) -> Uri {
  format!("file://{}", path.display()).parse().unwrap()
}

impl Client {
  pub(crate) fn start(root: PathBuf) -> Self {
    Self::start_with(root, ClientCapabilities::default(), serde_json::Value::Null)
  }

  pub(crate) fn start_with(root: PathBuf, capabilities: ClientCapabilities, settings: serde_json::Value) -> Self {
    Self::launch(root, capabilities, settings, None)
  }

  /// A client whose server finds `packages` beside the workspace folder.
  pub(crate) fn start_with_packages(root: PathBuf, packages: std::sync::Arc<dyn kda_pact_lsp::Packages>) -> Self {
    Self::launch(
      root,
      ClientCapabilities::default(),
      serde_json::Value::Null,
      Some(packages),
    )
  }

  fn launch(
    root: PathBuf,
    capabilities: ClientCapabilities,
    settings: serde_json::Value,
    packages: Option<std::sync::Arc<dyn kda_pact_lsp::Packages>>,
  ) -> Self {
    let (server, conn) = Connection::memory();
    let handle = std::thread::spawn(move || run(&server, packages));
    let mut client = Self {
      conn,
      server: Some(handle),
      next: 0,
      diagnostics: Vec::new(),
      notifications: Vec::new(),
      server_requests: Vec::new(),
      settings,
      root,
    };
    let params = InitializeParams {
      capabilities,
      workspace_folders: Some(vec![WorkspaceFolder {
        uri: uri(&client.root),
        name: "test".to_owned(),
      }]),
      ..InitializeParams::default()
    };
    let result: InitializeResult = client.request::<Initialize>(params);
    assert!(result.capabilities.hover_provider.is_some());
    client.notify::<Initialized>(lsp_types::InitializedParams {});
    client
  }

  pub(crate) fn uri(&self, name: &str) -> Uri {
    uri(&self.root.join(name))
  }

  pub(crate) fn notify<N: lsp_types::notification::Notification>(&self, params: N::Params) {
    self
      .conn
      .sender
      .send(Notification::new(N::METHOD.to_owned(), params).into())
      .unwrap();
  }

  /// Sends a notification the protocol does not define, such as `pact/openModule`.
  pub(crate) fn notify_raw(&self, method: &str, params: serde_json::Value) {
    self
      .conn
      .sender
      .send(Notification::new(method.to_owned(), params).into())
      .unwrap();
  }

  fn recv(&mut self) -> Message {
    self.conn.receiver.recv_timeout(Duration::from_secs(30)).unwrap()
  }

  /// Takes in one message from the server: answers its requests, files
  /// its notifications, and returns any response.
  fn pump(&mut self) -> Option<Response> {
    match self.recv() {
      Message::Response(r) => Some(r),
      Message::Notification(n) if n.method == PublishDiagnostics::METHOD => {
        self.diagnostics.push(serde_json::from_value(n.params).unwrap());
        None
      },
      Message::Notification(n) => {
        self.notifications.push(n);
        None
      },
      Message::Request(r) => {
        self.server_requests.push(r.method.clone());
        let result = if r.method == WorkspaceConfiguration::METHOD {
          serde_json::json!([self.settings])
        } else {
          serde_json::Value::Null
        };
        self.conn.sender.send(Response::new_ok(r.id, result).into()).unwrap();
        None
      },
    }
  }

  /// Sends a request with any parameters, without waiting for it.
  pub(crate) fn send_raw(&mut self, method: &str, params: serde_json::Value) -> RequestId {
    self.next += 1;
    let id = RequestId::from(self.next);
    self
      .conn
      .sender
      .send(Request::new(id.clone(), method.to_owned(), params).into())
      .unwrap();
    id
  }

  /// The response to the request `id`.
  pub(crate) fn wait(&mut self, id: &RequestId) -> Response {
    loop {
      if let Some(r) = self.pump()
        && r.id == *id
      {
        return r;
      }
    }
  }

  /// Sends a request and returns the raw response.
  pub(crate) fn send<R: lsp_types::request::Request>(&mut self, params: R::Params) -> Response {
    let id = self.send_raw(R::METHOD, serde_json::to_value(params).unwrap());
    self.wait(&id)
  }

  pub(crate) fn request<R: lsp_types::request::Request>(&mut self, params: R::Params) -> R::Result {
    let response = self.send::<R>(params);
    match response.response_result {
      Ok(v) => serde_json::from_value(v).unwrap(),
      Err(e) => panic!("{} failed: {}", R::METHOD, e.message),
    }
  }

  /// The error message a request fails with.
  pub(crate) fn request_error<R: lsp_types::request::Request>(&mut self, params: R::Params) -> String {
    match self.send::<R>(params).response_result {
      Ok(v) => panic!("{} succeeded with {v}", R::METHOD),
      Err(e) => e.message,
    }
  }

  pub(crate) fn open(&mut self, name: &str, text: &str) -> Uri {
    let uri = self.uri(name);
    self.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
      text_document: TextDocumentItem {
        uri: uri.clone(),
        language_id: "pact".to_owned(),
        version: 1,
        text: text.to_owned(),
      },
    });
    uri
  }

  /// Opens a file outside the workspace folder by its path.
  pub(crate) fn open_existing(&mut self, path: &Path, text: &str) -> Uri {
    let uri = uri(path);
    self.notify::<DidOpenTextDocument>(DidOpenTextDocumentParams {
      text_document: TextDocumentItem {
        uri: uri.clone(),
        language_id: "pact".to_owned(),
        version: 1,
        text: text.to_owned(),
      },
    });
    uri
  }

  /// Replaces the whole text of an open document.
  pub(crate) fn replace(&mut self, uri: &Uri, version: i32, text: &str) {
    self.notify::<DidChangeTextDocument>(DidChangeTextDocumentParams {
      text_document: VersionedTextDocumentIdentifier {
        uri: uri.clone(),
        version,
      },
      content_changes: vec![TextDocumentContentChangeEvent {
        range: None,
        range_length: None,
        text: text.to_owned(),
      }],
    });
  }

  /// The next diagnostics published for `uri`.
  pub(crate) fn diagnostics(&mut self, uri: &Uri) -> Vec<Diagnostic> {
    loop {
      if let Some(i) = self.diagnostics.iter().position(|d| &d.uri == uri) {
        return self.diagnostics.remove(i).diagnostics;
      }
      let _ = self.pump();
    }
  }

  /// The next notification of `method`.
  pub(crate) fn notification(&mut self, method: &str) -> Notification {
    loop {
      if let Some(i) = self.notifications.iter().position(|n| n.method == method) {
        return self.notifications.remove(i);
      }
      let _ = self.pump();
    }
  }

  pub(crate) fn hover(&mut self, uri: &Uri, at: Position) -> Option<String> {
    let hover = self.request::<HoverRequest>(HoverParams {
      text_document_position_params: position(uri, at),
      work_done_progress_params: WorkDoneProgressParams::default(),
    })?;
    match hover.contents {
      HoverContents::Markup(m) => Some(m.value),
      other => panic!("{other:?}"),
    }
  }

  pub(crate) fn definition(&mut self, uri: &Uri, at: Position) -> Option<Location> {
    match self.request::<GotoDefinition>(GotoDefinitionParams {
      text_document_position_params: position(uri, at),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
    })? {
      GotoDefinitionResponse::Scalar(l) => Some(l),
      other => panic!("{other:?}"),
    }
  }

  pub(crate) fn completion(&mut self, uri: &Uri, at: Position) -> Vec<CompletionItem> {
    match self.request::<Completion>(CompletionParams {
      text_document_position: position(uri, at),
      work_done_progress_params: WorkDoneProgressParams::default(),
      partial_result_params: PartialResultParams::default(),
      context: None,
    }) {
      Some(CompletionResponse::Array(items)) => items,
      other => panic!("{other:?}"),
    }
  }

  pub(crate) fn shutdown(mut self) {
    self.request::<Shutdown>(());
    self.notify::<Exit>(());
    self.server.take().unwrap().join().unwrap().unwrap();
  }
}

pub(crate) fn position(uri: &Uri, at: Position) -> TextDocumentPositionParams {
  TextDocumentPositionParams {
    text_document: TextDocumentIdentifier { uri: uri.clone() },
    position: at,
  }
}

pub(crate) fn document(uri: &Uri) -> TextDocumentIdentifier {
  TextDocumentIdentifier { uri: uri.clone() }
}

/// The position of the `n`th (from 0) occurrence of `needle` in `text`,
/// plus `delta` columns, in UTF-16.
pub(crate) fn find(text: &str, needle: &str, n: usize, delta: u32) -> Position {
  let offset = text.match_indices(needle).nth(n).unwrap().0;
  let before = &text[..offset];
  let line = before.matches('\n').count();
  let col = before.rsplit('\n').next().unwrap().encode_utf16().count();
  Position::new(u32::try_from(line).unwrap(), u32::try_from(col).unwrap() + delta)
}

/// The range of the `n`th occurrence of `needle`.
pub(crate) fn span_of(text: &str, needle: &str, n: usize) -> Range {
  let start = find(text, needle, n, 0);
  let len = u32::try_from(needle.encode_utf16().count()).unwrap();
  Range::new(start, Position::new(start.line, start.character + len))
}

pub(crate) fn labels(items: &[CompletionItem]) -> Vec<&str> {
  items.iter().map(|i| i.label.as_str()).collect()
}

/// `text` with `edits` applied; they must not overlap.
pub(crate) fn apply(text: &str, edits: &[lsp_types::TextEdit]) -> String {
  let index = |p: Position| {
    let mut offset = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
      if i == p.line as usize {
        let mut units = 0;
        for (b, c) in line.char_indices() {
          if units >= p.character as usize {
            return offset + b;
          }
          units += c.len_utf16();
        }
        return offset + line.len();
      }
      offset += line.len();
    }
    text.len()
  };
  let mut sorted: Vec<&lsp_types::TextEdit> = edits.iter().collect();
  sorted.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
  let mut out = text.to_owned();
  for e in sorted {
    out.replace_range(index(e.range.start)..index(e.range.end), &e.new_text);
  }
  out
}

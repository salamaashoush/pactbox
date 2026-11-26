//! The main loop: text synchronisation, the workspace, and request
//! dispatch. Requests are answered on this thread from the cached models,
//! which take microseconds; only the check pipeline runs elsewhere.

use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::Sender;
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response};
use lsp_types::notification::{
  DidChangeTextDocument, DidChangeWatchedFiles, DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument,
  Notification as _,
};
use lsp_types::request::{
  Completion, DocumentHighlightRequest, DocumentSymbolRequest, Formatting, GotoDefinition, HoverRequest,
  PrepareRenameRequest, References, RegisterCapability, Rename, Request as _, ResolveCompletionItem,
  SemanticTokensFullRequest, SemanticTokensRangeRequest, SignatureHelpRequest, WorkspaceSymbolRequest,
};
use lsp_types::{
  CompletionOptions, DidChangeWatchedFilesRegistrationOptions, FileChangeType, FileSystemWatcher, GlobPattern,
  HoverProviderCapability, InitializeParams, InitializeResult, OneOf, PositionEncodingKind, Registration,
  RegistrationParams, RenameOptions, SaveOptions, SemanticTokensFullOptions, SemanticTokensOptions,
  SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo, SignatureHelpOptions, TextDocumentPositionParams,
  TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions, TextDocumentSyncSaveOptions, Uri,
  WorkDoneProgressOptions,
};

use crate::diagnostics::{self, Job};
use crate::lines::Lines;
use crate::workspace::{FileId, Workspace, is_pact_file, uri_to_path};
use crate::{LspError, completion, hover, navigation, signature, symbols, tokens};

fn capabilities() -> ServerCapabilities {
  ServerCapabilities {
    position_encoding: Some(PositionEncodingKind::UTF16),
    text_document_sync: Some(TextDocumentSyncCapability::Options(TextDocumentSyncOptions {
      open_close: Some(true),
      change: Some(TextDocumentSyncKind::INCREMENTAL),
      save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
        include_text: Some(false),
      })),
      ..TextDocumentSyncOptions::default()
    })),
    hover_provider: Some(HoverProviderCapability::Simple(true)),
    definition_provider: Some(OneOf::Left(true)),
    references_provider: Some(OneOf::Left(true)),
    document_highlight_provider: Some(OneOf::Left(true)),
    document_symbol_provider: Some(OneOf::Left(true)),
    workspace_symbol_provider: Some(OneOf::Left(true)),
    completion_provider: Some(CompletionOptions {
      trigger_characters: Some([".", "(", "'", ":", "{"].map(str::to_owned).to_vec()),
      resolve_provider: Some(true),
      ..CompletionOptions::default()
    }),
    signature_help_provider: Some(SignatureHelpOptions {
      trigger_characters: Some(vec!["(".to_owned(), " ".to_owned()]),
      retrigger_characters: None,
      work_done_progress_options: WorkDoneProgressOptions::default(),
    }),
    document_formatting_provider: Some(OneOf::Left(true)),
    rename_provider: Some(OneOf::Right(RenameOptions {
      prepare_provider: Some(true),
      work_done_progress_options: WorkDoneProgressOptions::default(),
    })),
    semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
      SemanticTokensOptions {
        legend: tokens::legend(),
        full: Some(SemanticTokensFullOptions::Bool(true)),
        range: Some(true),
        work_done_progress_options: WorkDoneProgressOptions::default(),
      },
    )),
    ..ServerCapabilities::default()
  }
}

/// The workspace folders, or the root a client without folder support
/// names.
fn roots(params: &InitializeParams, raw: &serde_json::Value) -> Vec<PathBuf> {
  let folders: Vec<PathBuf> = params
    .workspace_folders
    .iter()
    .flatten()
    .filter_map(|f| uri_to_path(&f.uri))
    .collect();
  if !folders.is_empty() {
    return folders;
  }
  raw
    .get("rootUri")
    .and_then(serde_json::Value::as_str)
    .and_then(|u| u.parse::<Uri>().ok())
    .and_then(|u| uri_to_path(&u))
    .into_iter()
    .collect()
}

pub(crate) fn serve(connection: &Connection) -> Result<(), LspError> {
  let (id, raw) = connection.initialize_start()?;
  let params: InitializeParams = serde_json::from_value(raw.clone())?;
  let result = InitializeResult {
    capabilities: capabilities(),
    server_info: Some(ServerInfo {
      name: "pact".to_owned(),
      version: Some(env!("CARGO_PKG_VERSION").to_owned()),
    }),
  };
  connection.initialize_finish(id, serde_json::to_value(result)?)?;

  let worker = diagnostics::spawn(connection.sender.clone())?;
  let mut server = Server {
    connection,
    workspace: Workspace::default(),
    jobs: worker.jobs,
    next_request: 0,
  };
  server.workspace.roots = roots(&params, &raw);
  server.workspace.scan();
  let watch = params
    .capabilities
    .workspace
    .as_ref()
    .and_then(|w| w.did_change_watched_files)
    .and_then(|w| w.dynamic_registration)
    .unwrap_or(false);
  if watch {
    server.watch_files();
  }
  let result = server.main_loop();
  drop(server);
  worker.thread.join().map_err(|_| LspError::Worker)?;
  result
}

struct Server<'c> {
  connection: &'c Connection,
  workspace: Workspace,
  jobs: Sender<Job>,
  next_request: i32,
}

type Handler<R> =
  fn(&Workspace, &<R as lsp_types::request::Request>::Params) -> <R as lsp_types::request::Request>::Result;

type Fallible<R> = fn(
  &Workspace,
  &<R as lsp_types::request::Request>::Params,
) -> Result<<R as lsp_types::request::Request>::Result, String>;

impl Server<'_> {
  fn send(&self, message: impl Into<Message>) {
    // The client is gone; the main loop ends when the receiver closes.
    let _ = self.connection.sender.send(message.into());
  }

  fn main_loop(&mut self) -> Result<(), LspError> {
    while let Ok(message) = self.connection.receiver.recv() {
      match message {
        Message::Request(req) => {
          if self.connection.handle_shutdown(&req)? {
            return Ok(());
          }
          self.on_request(req);
        },
        Message::Notification(n) => self.on_notification(n),
        Message::Response(_) => {},
      }
    }
    Ok(())
  }

  fn watch_files(&mut self) {
    let options = DidChangeWatchedFilesRegistrationOptions {
      watchers: vec![FileSystemWatcher {
        glob_pattern: GlobPattern::String("**/*.{pact,repl}".to_owned()),
        kind: None,
      }],
    };
    let params = RegistrationParams {
      registrations: vec![Registration {
        id: "pact-files".to_owned(),
        method: DidChangeWatchedFiles::METHOD.to_owned(),
        register_options: serde_json::to_value(options).ok(),
      }],
    };
    self.next_request += 1;
    self.send(Request::new(
      self.next_request.into(),
      RegisterCapability::METHOD.to_owned(),
      params,
    ));
  }

  fn on_request(&mut self, req: Request) {
    let response = match req.method.as_str() {
      HoverRequest::METHOD => self.reply::<HoverRequest>(req, hover::hover),
      GotoDefinition::METHOD => self.reply::<GotoDefinition>(req, navigation::definition),
      References::METHOD => self.reply::<References>(req, navigation::references),
      DocumentHighlightRequest::METHOD => self.reply::<DocumentHighlightRequest>(req, navigation::highlight),
      PrepareRenameRequest::METHOD => self.try_reply::<PrepareRenameRequest>(req, navigation::prepare_rename),
      Rename::METHOD => self.try_reply::<Rename>(req, navigation::rename),
      DocumentSymbolRequest::METHOD => self.reply::<DocumentSymbolRequest>(req, symbols::document),
      WorkspaceSymbolRequest::METHOD => {
        self.reply::<WorkspaceSymbolRequest>(req, |ws, p| Some(symbols::workspace(ws, p)))
      },
      Completion::METHOD => self.reply::<Completion>(req, completion::completion),
      ResolveCompletionItem::METHOD => self.reply::<ResolveCompletionItem>(req, completion::resolve),
      SignatureHelpRequest::METHOD => self.reply::<SignatureHelpRequest>(req, signature::signature_help),
      Formatting::METHOD => self.reply::<Formatting>(req, navigation::format),
      SemanticTokensFullRequest::METHOD => self.reply::<SemanticTokensFullRequest>(req, tokens::full),
      SemanticTokensRangeRequest::METHOD => self.reply::<SemanticTokensRangeRequest>(req, tokens::range),
      _ => Response::new_err(
        req.id,
        ErrorCode::MethodNotFound as i32,
        format!("unsupported request {}", req.method),
      ),
    };
    self.send(response);
  }

  fn reply<R: lsp_types::request::Request>(&self, req: Request, handler: Handler<R>) -> Response {
    match serde_json::from_value::<R::Params>(req.params) {
      Ok(params) => Response::new_ok(req.id, handler(&self.workspace, &params)),
      Err(e) => Response::new_err(req.id, ErrorCode::InvalidParams as i32, e.to_string()),
    }
  }

  fn try_reply<R: lsp_types::request::Request>(&self, req: Request, handler: Fallible<R>) -> Response {
    match serde_json::from_value::<R::Params>(req.params) {
      Ok(params) => match handler(&self.workspace, &params) {
        Ok(result) => Response::new_ok(req.id, result),
        Err(message) => Response::new_err(req.id, ErrorCode::RequestFailed as i32, message),
      },
      Err(e) => Response::new_err(req.id, ErrorCode::InvalidParams as i32, e.to_string()),
    }
  }

  fn on_notification(&mut self, n: Notification) {
    match n.method.as_str() {
      DidOpenTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidOpenTextDocumentParams>(DidOpenTextDocument::METHOD) {
          let doc = p.text_document;
          let id = self.workspace.set(doc.uri, Arc::from(doc.text), Some(doc.version));
          self.check(id);
        }
      },
      DidChangeTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeTextDocumentParams>(DidChangeTextDocument::METHOD) {
          self.change(p);
        }
      },
      DidCloseTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidCloseTextDocumentParams>(DidCloseTextDocument::METHOD) {
          self.close(p.text_document.uri);
        }
      },
      DidSaveTextDocument::METHOD => self.check_open(),
      DidChangeWatchedFiles::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeWatchedFilesParams>(DidChangeWatchedFiles::METHOD) {
          for change in p.changes {
            let Some(path) = uri_to_path(&change.uri) else {
              continue;
            };
            if change.typ == FileChangeType::DELETED {
              if let Some(id) = self.workspace.lookup_path(&path)
                && self.workspace.file(id).version.is_none()
              {
                self.workspace.remove(id);
              }
            } else if is_pact_file(&path) {
              self.workspace.load_from_disk(&path);
            }
          }
          self.check_open();
        }
      },
      _ => {},
    }
  }

  fn change(&mut self, p: lsp_types::DidChangeTextDocumentParams) {
    let Some(id) = self.workspace.lookup(&p.text_document.uri) else {
      return;
    };
    let mut text = self.workspace.model(id).text.to_string();
    for change in p.content_changes {
      match change.range {
        Some(range) => {
          let lines = Lines::new(&text);
          let start = lines.offset(&text, range.start) as usize;
          let end = (lines.offset(&text, range.end) as usize).max(start);
          text.replace_range(start..end, &change.text);
        },
        None => text = change.text,
      }
    }
    let uri = self.workspace.file(id).uri.clone();
    let id = self.workspace.set(uri, Arc::from(text), Some(p.text_document.version));
    self.check(id);
  }

  fn close(&mut self, uri: Uri) {
    let Some(id) = self.workspace.lookup(&uri) else {
      return;
    };
    let path = self.workspace.file(id).path.clone();
    let in_workspace = path
      .as_ref()
      .is_some_and(|p| p.is_file() && self.workspace.roots.iter().any(|r| p.starts_with(r)));
    self.workspace.remove(id);
    if let Some(path) = path.filter(|_| in_workspace) {
      self.workspace.load_from_disk(&path);
    }
    let _ = self.jobs.send(Job::Clear(uri));
  }

  fn check(&self, id: FileId) {
    let file = self.workspace.file(id);
    let _ = self.jobs.send(Job::Check {
      uri: file.uri.clone(),
      name: file.name(),
      version: file.version,
      text: file.model.text.clone(),
    });
  }

  /// Rechecks every open document, whose `load`s read other files from
  /// disk.
  fn check_open(&self) {
    let open: Vec<FileId> = self
      .workspace
      .files()
      .filter(|(_, f)| f.version.is_some())
      .map(|(id, _)| id)
      .collect();
    for id in open {
      self.check(id);
    }
  }
}

/// The file and byte offset a position names.
pub(crate) fn locate(ws: &Workspace, at: &TextDocumentPositionParams) -> Option<(FileId, u32)> {
  let id = ws.lookup(&at.text_document.uri)?;
  Some((id, ws.model(id).offset(at.position)))
}

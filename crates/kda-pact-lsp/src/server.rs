//! The main loop. It owns the workspace and applies every notification to
//! it in order; each request runs on a worker thread against a snapshot of
//! the workspace taken when it arrived, so a slow request never holds up
//! typing. A request is answered unless the client cancelled it or edited
//! its document first, and a panic in one request answers that request
//! with an error and nothing else.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Receiver, Sender, select};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::notification::{
  Cancel, DidChangeConfiguration, DidChangeTextDocument, DidChangeWatchedFiles, DidChangeWorkspaceFolders,
  DidCloseTextDocument, DidOpenTextDocument, DidSaveTextDocument, Notification as _, Progress,
};
use lsp_types::request::{
  CallHierarchyIncomingCalls, CallHierarchyOutgoingCalls, CallHierarchyPrepare, CodeActionRequest, CodeLensRefresh,
  CodeLensRequest, CodeLensResolve, Completion, DocumentDiagnosticRequest, DocumentHighlightRequest,
  DocumentLinkRequest, DocumentSymbolRequest, ExecuteCommand, FoldingRangeRequest, Formatting, GotoDeclaration,
  GotoDefinition, GotoImplementation, GotoTypeDefinition, HoverRequest, InlayHintRefreshRequest, InlayHintRequest,
  LinkedEditingRange, OnTypeFormatting, PrepareRenameRequest, RangeFormatting, References, RegisterCapability, Rename,
  Request as _, ResolveCompletionItem, SelectionRangeRequest, SemanticTokensFullDeltaRequest,
  SemanticTokensFullRequest, SemanticTokensRangeRequest, SemanticTokensRefresh, SignatureHelpRequest,
  TypeHierarchyPrepare, TypeHierarchySubtypes, TypeHierarchySupertypes, WillRenameFiles, WorkDoneProgressCreate,
  WorkspaceConfiguration, WorkspaceDiagnosticRefresh, WorkspaceDiagnosticRequest, WorkspaceSymbolRequest,
};
use lsp_types::{
  ClientCapabilities, CodeActionKind, CodeActionOptions, CodeActionProviderCapability, CodeLensOptions,
  CompletionOptions, CompletionOptionsCompletionItem, ConfigurationItem, ConfigurationParams, DeclarationCapability,
  DiagnosticOptions, DiagnosticServerCapabilities, DidChangeWatchedFilesRegistrationOptions,
  DocumentOnTypeFormattingOptions, ExecuteCommandOptions, FileChangeType, FileOperationFilter, FileOperationPattern,
  FileOperationPatternKind, FileOperationRegistrationOptions, FileSystemWatcher, FoldingRangeProviderCapability,
  GlobPattern, HoverProviderCapability, ImplementationProviderCapability, InitializeParams, InitializeResult,
  LinkedEditingRangeServerCapabilities, OneOf, PositionEncodingKind, ProgressParams, ProgressParamsValue,
  ProgressToken, Registration, RegistrationParams, RenameOptions, SaveOptions, SelectionRangeProviderCapability,
  SemanticTokensFullOptions, SemanticTokensOptions, SemanticTokensServerCapabilities, ServerCapabilities, ServerInfo,
  SignatureHelpOptions, TextDocumentPositionParams, TextDocumentSyncCapability, TextDocumentSyncKind,
  TextDocumentSyncOptions, TextDocumentSyncSaveOptions, TypeDefinitionProviderCapability, Uri, WorkDoneProgress,
  WorkDoneProgressBegin, WorkDoneProgressCreateParams, WorkDoneProgressEnd, WorkDoneProgressOptions,
  WorkDoneProgressReport, WorkspaceFileOperationsServerCapabilities, WorkspaceFoldersServerCapabilities,
  WorkspaceServerCapabilities,
};

use crate::analysis::Analyses;
use crate::config::Config;
use crate::diagnostics::{self, Job, RunResults};
use crate::lines::Lines;
use crate::model::FileModel;
use crate::workspace::{FileId, PackageRoot, Packages, Workspace, discover, is_pact_file, key, read_all, uri_to_path};
use crate::{
  LspError, actions, completion, format, hierarchy, hover, inlay, lens, navigation, ranges, rename, signature, symbols,
  tokens,
};

/// Everything a request reads: the workspace as it was when the request
/// arrived, the settings, and the caches shared by all requests.
#[derive(Clone)]
pub(crate) struct Snapshot {
  pub(crate) ws: Arc<Workspace>,
  pub(crate) config: Config,
  pub(crate) analyses: Arc<Analyses>,
  pub(crate) runs: Arc<RunResults>,
  pub(crate) tokens: Arc<tokens::TokenCache>,
  pub(crate) client: Arc<ClientCapabilities>,
  cancelled: Arc<AtomicBool>,
}

impl Snapshot {
  /// Whether the answer is no longer wanted; long searches stop early.
  pub(crate) fn cancelled(&self) -> bool {
    self.cancelled.load(Ordering::Relaxed)
  }

  pub(crate) fn snippets(&self) -> bool {
    self
      .client
      .text_document
      .as_ref()
      .and_then(|t| t.completion.as_ref())
      .and_then(|c| c.completion_item.as_ref())
      .and_then(|i| i.snippet_support)
      .unwrap_or(false)
  }

  pub(crate) fn definition_links(&self) -> bool {
    self
      .client
      .text_document
      .as_ref()
      .and_then(|t| t.definition.as_ref())
      .and_then(|d| d.link_support)
      .unwrap_or(false)
  }

  pub(crate) fn declaration_links(&self) -> bool {
    self
      .client
      .text_document
      .as_ref()
      .and_then(|t| t.declaration.as_ref())
      .and_then(|d| d.link_support)
      .unwrap_or(false)
  }
}

pub(crate) const RUN_COMMAND: &str = "pact.run";

/// `pact/openModule`: a deployed module's code, opened read-only and read
/// in the namespace it was installed in, as a chain holds it. Its
/// parameters are `textDocument` (a `TextDocumentItem`) and `namespace`,
/// absent for the root namespace. Closed with `textDocument/didClose`.
pub const OPEN_MODULE: &str = "pact/openModule";
pub const SERVER_STATUS: &str = "pact/serverStatus";
pub const SYNTAX_TREE: &str = "pact/syntaxTree";
pub const RELOAD_WORKSPACE: &str = "pact/reloadWorkspace";
pub const RUNNABLES: &str = "pact/runnables";
pub const GAS_REPORT: &str = "pact/gasReport";
pub(crate) const VERIFY_COMMAND: &str = "pact.verify";
pub(crate) const SHOW_REFERENCES_COMMAND: &str = "pact.showReferences";

fn pull_diagnostics(client: &ClientCapabilities) -> bool {
  client
    .text_document
    .as_ref()
    .and_then(|t| t.diagnostic.as_ref())
    .is_some()
}

fn capabilities(client: &ClientCapabilities) -> Result<serde_json::Value, serde_json::Error> {
  let caps = ServerCapabilities {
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
    declaration_provider: Some(DeclarationCapability::Simple(true)),
    type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
    implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
    references_provider: Some(OneOf::Left(true)),
    document_highlight_provider: Some(OneOf::Left(true)),
    document_symbol_provider: Some(OneOf::Left(true)),
    workspace_symbol_provider: Some(OneOf::Left(true)),
    completion_provider: Some(CompletionOptions {
      trigger_characters: Some([".", "(", "'", ":", "{", "\""].map(str::to_owned).to_vec()),
      resolve_provider: Some(true),
      completion_item: Some(CompletionOptionsCompletionItem {
        label_details_support: Some(true),
      }),
      ..CompletionOptions::default()
    }),
    signature_help_provider: Some(SignatureHelpOptions {
      trigger_characters: Some(vec!["(".to_owned(), " ".to_owned()]),
      retrigger_characters: None,
      work_done_progress_options: WorkDoneProgressOptions::default(),
    }),
    document_formatting_provider: Some(OneOf::Left(true)),
    document_range_formatting_provider: Some(OneOf::Left(true)),
    document_on_type_formatting_provider: Some(DocumentOnTypeFormattingOptions {
      first_trigger_character: ")".to_owned(),
      more_trigger_character: None,
    }),
    rename_provider: Some(OneOf::Right(RenameOptions {
      prepare_provider: Some(true),
      work_done_progress_options: WorkDoneProgressOptions::default(),
    })),
    semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
      SemanticTokensOptions {
        legend: tokens::legend(),
        full: Some(SemanticTokensFullOptions::Delta { delta: Some(true) }),
        range: Some(true),
        work_done_progress_options: WorkDoneProgressOptions::default(),
      },
    )),
    code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
      code_action_kinds: Some(vec![
        CodeActionKind::QUICKFIX,
        CodeActionKind::REFACTOR_EXTRACT,
        CodeActionKind::REFACTOR_INLINE,
        CodeActionKind::REFACTOR_REWRITE,
        CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
        CodeActionKind::SOURCE_FIX_ALL,
      ]),
      work_done_progress_options: WorkDoneProgressOptions::default(),
      resolve_provider: Some(false),
    })),
    code_lens_provider: Some(CodeLensOptions {
      resolve_provider: Some(true),
    }),
    execute_command_provider: Some(ExecuteCommandOptions {
      commands: vec![RUN_COMMAND.to_owned(), VERIFY_COMMAND.to_owned()],
      work_done_progress_options: WorkDoneProgressOptions::default(),
    }),
    inlay_hint_provider: Some(OneOf::Left(true)),
    folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
    selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
    linked_editing_range_provider: Some(LinkedEditingRangeServerCapabilities::Simple(true)),
    document_link_provider: Some(lsp_types::DocumentLinkOptions {
      resolve_provider: Some(false),
      work_done_progress_options: WorkDoneProgressOptions::default(),
    }),
    call_hierarchy_provider: Some(lsp_types::CallHierarchyServerCapability::Simple(true)),
    diagnostic_provider: pull_diagnostics(client).then(|| {
      DiagnosticServerCapabilities::Options(DiagnosticOptions {
        identifier: Some("pact".to_owned()),
        inter_file_dependencies: true,
        workspace_diagnostics: true,
        work_done_progress_options: WorkDoneProgressOptions::default(),
      })
    }),
    workspace: Some(WorkspaceServerCapabilities {
      workspace_folders: Some(WorkspaceFoldersServerCapabilities {
        supported: Some(true),
        change_notifications: Some(OneOf::Left(true)),
      }),
      file_operations: Some(WorkspaceFileOperationsServerCapabilities {
        will_rename: Some(FileOperationRegistrationOptions {
          filters: vec![FileOperationFilter {
            scheme: Some("file".to_owned()),
            pattern: FileOperationPattern {
              glob: "**/*.{pact,repl}".to_owned(),
              matches: Some(FileOperationPatternKind::File),
              options: None,
            },
          }],
        }),
        ..WorkspaceFileOperationsServerCapabilities::default()
      }),
    }),
    ..ServerCapabilities::default()
  };
  let mut value = serde_json::to_value(caps)?;
  // `lsp-types` has the type hierarchy requests but not their capability.
  if let Some(map) = value.as_object_mut() {
    map.insert("typeHierarchyProvider".to_owned(), serde_json::Value::Bool(true));
  }
  Ok(value)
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

/// What the workers send back to the main loop.
enum Event {
  Response(Response),
  /// The index run `id` read the models of the files under `roots`.
  Indexed(u32, Vec<PathBuf>, Vec<(Uri, Arc<FileModel>)>),
}

/// A request the server sent the client, awaiting its answer.
enum Outgoing {
  Configuration,
  /// The client accepted the progress token of an index run.
  ProgressCreated(u32),
  Ignored,
}

/// An index run in progress, which reports progress once the client has
/// accepted its token.
struct IndexRun {
  id: u32,
  accepted: Arc<AtomicBool>,
}

fn progress_token(run: u32) -> ProgressToken {
  ProgressToken::String(format!("pact/indexing/{run}"))
}

struct InFlight {
  id: RequestId,
  /// The document the request is about.
  key: Option<String>,
  cancelled: Arc<AtomicBool>,
}

/// The `initialize` result for a client with these parameters.
fn initialize_result(params: &InitializeParams) -> Result<serde_json::Value, serde_json::Error> {
  let result = InitializeResult {
    capabilities: ServerCapabilities::default(),
    server_info: Some(ServerInfo {
      name: "pact".to_owned(),
      version: Some(env!("CARGO_PKG_VERSION").to_owned()),
    }),
  };
  let mut result = serde_json::to_value(result)?;
  result["capabilities"] = capabilities(&params.capabilities)?;
  Ok(result)
}

pub(crate) fn serve(connection: &Connection, packages: Option<Arc<dyn Packages>>) -> Result<(), LspError> {
  let (id, raw) = connection.initialize_start()?;
  let params: InitializeParams = serde_json::from_value(raw.clone())?;
  connection.initialize_finish(id, initialize_result(&params)?)?;
  let push = !pull_diagnostics(&params.capabilities);
  let worker = diagnostics::spawn(connection.sender.clone(), push)?;
  let (events_tx, events) = crossbeam_channel::unbounded();
  let executor = Executor::Threads(Pool::new()?);
  let mut server = Server::start(
    &params,
    &raw,
    connection.sender.clone(),
    worker.jobs.clone(),
    events_tx,
    executor,
    packages,
  );
  let result = server.main_loop(connection, &events);
  drop(server);
  drop(worker.jobs);
  worker.thread.join().map_err(|_| LspError::Worker)?;
  result
}

/// A server driven one message at a time on the caller's thread, for
/// hosts without threads such as a browser worker. Requests and commands
/// run to completion inside [`Session::handle`]; diagnostics wait for
/// [`Session::idle`], which the host calls once edits pause.
pub struct Session {
  server: Option<Server>,
  outbox: Sender<Message>,
  messages: Receiver<Message>,
  jobs_tx: Sender<Job>,
  jobs: Receiver<Job>,
  events_tx: Sender<Event>,
  events: Receiver<Event>,
  publisher: Option<diagnostics::Publisher>,
}

impl Default for Session {
  fn default() -> Self {
    Self::new()
  }
}

impl Session {
  #[must_use]
  pub fn new() -> Self {
    let (outbox, messages) = crossbeam_channel::unbounded();
    let (jobs_tx, jobs) = crossbeam_channel::unbounded();
    let (events_tx, events) = crossbeam_channel::unbounded();
    Self {
      server: None,
      outbox,
      messages,
      jobs_tx,
      jobs,
      events_tx,
      events,
      publisher: None,
    }
  }

  /// Handles one message from the client.
  pub fn handle(&mut self, message: Message) {
    match (&mut self.server, message) {
      (None, Message::Request(req)) if req.method == "initialize" => self.initialize(req),
      (None, Message::Request(req)) => {
        let _ = self.outbox.send(
          Response::new_err(
            req.id,
            ErrorCode::ServerNotInitialized as i32,
            "the server is not initialized".to_owned(),
          )
          .into(),
        );
      },
      (None, _) => {},
      (Some(server), Message::Request(req)) if req.method == "shutdown" => {
        server.send(Response::new_ok(req.id, ()));
      },
      (Some(server), message) => server.on_message(message),
    }
    while let Ok(event) = self.events.try_recv() {
      if let Some(server) = &mut self.server {
        server.on_event(event);
      }
    }
  }

  /// Checks the open documents if anything changed since the last call.
  pub fn idle(&mut self) {
    let Some(publisher) = &mut self.publisher else {
      return;
    };
    let mut pending = false;
    while let Ok(job) = self.jobs.try_recv() {
      publisher.take(job);
      pending = true;
    }
    if pending {
      publisher.publish();
    }
  }

  /// The messages for the client since the last call.
  pub fn drain(&mut self) -> Vec<Message> {
    self.messages.try_iter().collect()
  }

  fn initialize(&mut self, req: Request) {
    let params = match serde_json::from_value::<InitializeParams>(req.params.clone()) {
      Ok(p) => p,
      Err(e) => {
        let _ = self
          .outbox
          .send(Response::new_err(req.id, ErrorCode::InvalidParams as i32, e.to_string()).into());
        return;
      },
    };
    let response = match initialize_result(&params) {
      Ok(result) => Response::new_ok(req.id, result),
      Err(e) => Response::new_err(req.id, ErrorCode::InternalError as i32, e.to_string()),
    };
    let _ = self.outbox.send(response.into());
    let push = !pull_diagnostics(&params.capabilities);
    self.publisher = Some(diagnostics::Publisher::new(self.outbox.clone(), push));
    self.server = Some(Server::start(
      &params,
      &req.params,
      self.outbox.clone(),
      self.jobs_tx.clone(),
      self.events_tx.clone(),
      Executor::Inline,
      None,
    ));
  }
}

/// Where requests, commands and index runs execute.
enum Executor {
  /// Worker threads, so the main loop never waits for a request.
  Threads(Pool),
  /// The caller's thread.
  Inline,
}

impl Executor {
  fn request(&self, task: impl FnOnce() + Send + 'static) {
    match self {
      Self::Threads(pool) => pool.spawn(task),
      Self::Inline => task(),
    }
  }

  /// Runs `task` apart from the request workers, since it can take longer
  /// than any request should hold one.
  fn long(&self, name: &str, task: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    match self {
      Self::Threads(_) => std::thread::Builder::new().name(name.to_owned()).spawn(task).map(drop),
      Self::Inline => {
        task();
        Ok(())
      },
    }
  }
}

/// Request workers: each runs one request at a time to completion.
struct Pool {
  tasks: Sender<Box<dyn FnOnce() + Send>>,
}

impl Pool {
  fn new() -> std::io::Result<Self> {
    let (tasks, rx) = crossbeam_channel::unbounded::<Box<dyn FnOnce() + Send>>();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8));
    for i in 0..threads {
      let rx = rx.clone();
      std::thread::Builder::new()
        .name(format!("pact-request-{i}"))
        .spawn(move || {
          while let Ok(task) = rx.recv() {
            task();
          }
        })?;
    }
    Ok(Self { tasks })
  }

  fn spawn(&self, task: impl FnOnce() + Send + 'static) {
    let _ = self.tasks.send(Box::new(task));
  }
}

struct Server {
  sender: Sender<Message>,
  ws: Arc<Workspace>,
  config: Config,
  analyses: Arc<Analyses>,
  runs: Arc<RunResults>,
  tokens: Arc<tokens::TokenCache>,
  client: Arc<ClientCapabilities>,
  jobs: Sender<Job>,
  executor: Executor,
  events_tx: Sender<Event>,
  in_flight: Vec<InFlight>,
  outgoing: Vec<(RequestId, Outgoing)>,
  next_request: i32,
  /// Index runs in progress; requests wait for them.
  indexing: Vec<IndexRun>,
  next_index: u32,
  deferred: Vec<Request>,
  /// What finds the packages beside a workspace folder; the browser has
  /// none.
  packages: Option<Arc<dyn Packages>>,
}

type Handler<R> = fn(
  &Snapshot,
  &<R as lsp_types::request::Request>::Params,
) -> Result<<R as lsp_types::request::Request>::Result, String>;

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
  panic
    .downcast_ref::<&str>()
    .map(|s| (*s).to_owned())
    .or_else(|| panic.downcast_ref::<String>().cloned())
    .unwrap_or_else(|| "panic".to_owned())
}

/// Runs `handler` on `params`, turning a panic into an error response.
fn answer<R: lsp_types::request::Request>(
  id: RequestId,
  snapshot: &Snapshot,
  params: serde_json::Value,
  handler: Handler<R>,
) -> Response {
  let params = match serde_json::from_value::<R::Params>(params) {
    Ok(p) => p,
    Err(e) => return Response::new_err(id, ErrorCode::InvalidParams as i32, e.to_string()),
  };
  match catch_unwind(AssertUnwindSafe(|| handler(snapshot, &params))) {
    Ok(Ok(result)) => Response::new_ok(id, result),
    Ok(Err(message)) => Response::new_err(id, ErrorCode::RequestFailed as i32, message),
    Err(panic) => Response::new_err(
      id,
      ErrorCode::InternalError as i32,
      format!("{} failed: {}", R::METHOD, panic_message(panic.as_ref())),
    ),
  }
}

fn can_serve_while_indexing(method: &str) -> bool {
  matches!(
    method,
    Formatting::METHOD
      | RangeFormatting::METHOD
      | OnTypeFormatting::METHOD
      | FoldingRangeRequest::METHOD
      | SelectionRangeRequest::METHOD
      | LinkedEditingRange::METHOD
      | DocumentSymbolRequest::METHOD
      | DocumentHighlightRequest::METHOD
  )
}

fn document_key(params: &serde_json::Value) -> Option<String> {
  let uri = params
    .get("textDocument")
    .or_else(|| params.get("item"))
    .and_then(|d| d.get("uri"))
    .and_then(serde_json::Value::as_str)?;
  uri.parse::<Uri>().ok().map(|u| key(&u))
}

impl Server {
  /// A server for a client that has just been initialized with `params`
  /// (`raw` as sent): it starts indexing the workspace folders and asks the
  /// client for what it needs.
  fn start(
    params: &InitializeParams,
    raw: &serde_json::Value,
    sender: Sender<Message>,
    jobs: Sender<Job>,
    events_tx: Sender<Event>,
    executor: Executor,
    packages: Option<Arc<dyn Packages>>,
  ) -> Self {
    let mut config = Config::default();
    if let Some(options) = &params.initialization_options {
      config.update(options.get("pact").unwrap_or(options));
    }
    let mut server = Self {
      sender,
      ws: Arc::new(Workspace::default()),
      config,
      analyses: Arc::new(Analyses::default()),
      runs: Arc::new(RunResults::default()),
      tokens: Arc::new(tokens::TokenCache::default()),
      client: Arc::new(params.capabilities.clone()),
      jobs,
      executor,
      events_tx,
      in_flight: Vec::new(),
      outgoing: Vec::new(),
      next_request: 0,
      indexing: Vec::new(),
      next_index: 0,
      deferred: Vec::new(),
      packages,
    };
    let roots = roots(params, raw);
    Arc::make_mut(&mut server.ws).roots.clone_from(&roots);
    server.sync_language_options(true);
    let roots = server.with_packages(roots);
    server.sync_zk_stdlib();
    server.index(roots);
    server.register();
    server.pull_configuration();
    server
  }

  fn sync_language_options(&mut self, reload_manifest: bool) {
    if reload_manifest {
      let roots = self.ws.roots.clone();
      self.config.load_manifest_from_roots(&roots);
    }
    let opts = self.config.parse_options();
    if self.ws.parse_options != opts {
      Arc::make_mut(&mut self.ws).set_parse_options(opts);
      self.analyses.retain(&self.ws);
    }
  }

  fn sync_zk_stdlib(&mut self) {
    let target = self.config.resolved_target_id();
    if self.ws.zk_stdlib_out_of_sync(&target) {
      Arc::make_mut(&mut self.ws).sync_zk_stdlib(&target);
    }
  }

  fn send(&self, message: impl Into<Message>) {
    // The client is gone; the main loop ends when the receiver closes.
    let _ = self.sender.send(message.into());
  }

  fn snapshot(&self, cancelled: Arc<AtomicBool>) -> Snapshot {
    Snapshot {
      ws: self.ws.clone(),
      config: self.config.clone(),
      analyses: self.analyses.clone(),
      runs: self.runs.clone(),
      tokens: self.tokens.clone(),
      client: self.client.clone(),
      cancelled,
    }
  }

  fn main_loop(&mut self, connection: &Connection, events: &Receiver<Event>) -> Result<(), LspError> {
    loop {
      select! {
        recv(connection.receiver) -> message => {
          let Ok(message) = message else { return Ok(()) };
          if let Message::Request(req) = &message
            && connection.handle_shutdown(req)?
          {
            return Ok(());
          }
          self.on_message(message);
        },
        recv(events) -> event => {
          let Ok(event) = event else { return Ok(()) };
          self.on_event(event);
        },
      }
    }
  }

  fn on_message(&mut self, message: Message) {
    match message {
      Message::Request(req) => {
        if self.indexing.is_empty() || can_serve_while_indexing(&req.method) {
          self.on_request(req);
        } else {
          self.deferred.push(req);
        }
      },
      Message::Notification(n) => self.on_notification(n),
      Message::Response(r) => self.on_response(r),
    }
  }

  fn on_event(&mut self, event: Event) {
    match event {
      Event::Response(response) => {
        if let Some(i) = self.in_flight.iter().position(|f| f.id == response.id) {
          self.in_flight.swap_remove(i);
          self.send(response);
        }
      },
      Event::Indexed(run, roots, models) => {
        let parse_options = self.config.parse_options();
        let ws = Arc::make_mut(&mut self.ws);
        for (uri, model) in models {
          let path = uri_to_path(&uri);
          let inside = path.as_ref().is_some_and(|p| roots.iter().any(|r| p.starts_with(r)));
          if inside && ws.lookup(&uri).is_none_or(|id| ws.file(id).version.is_none()) {
            let origin = ws.origin_of(&uri);
            let model = if model.parse_options == parse_options {
              model
            } else {
              Arc::new(FileModel::new_with(
                model.text.clone(),
                model.script,
                origin.namespace.clone(),
                parse_options,
              ))
            };
            ws.insert(uri, model, None, origin);
          }
        }
        if let Some(i) = self.indexing.iter().position(|r| r.id == run) {
          let done = self.indexing.swap_remove(i);
          if done.accepted.load(Ordering::Relaxed) {
            self.progress(run, WorkDoneProgress::End(WorkDoneProgressEnd { message: None }));
          }
        }
        self.sync_zk_stdlib();
        self.analyses.retain(&self.ws);
        self.changed();
        self.refresh();
        if self.indexing.is_empty() {
          for req in std::mem::take(&mut self.deferred) {
            self.on_request(req);
          }
        }
      },
    }
  }

  fn request_client<R: lsp_types::request::Request>(&mut self, params: R::Params, purpose: Outgoing) {
    self.next_request += 1;
    let id = RequestId::from(format!("pact-{}", self.next_request));
    self.outgoing.push((id.clone(), purpose));
    self.send(Request::new(id, R::METHOD.to_owned(), params));
  }

  fn on_response(&mut self, r: Response) {
    let Some(i) = self.outgoing.iter().position(|(id, _)| *id == r.id) else {
      return;
    };
    let (_, purpose) = self.outgoing.swap_remove(i);
    match purpose {
      Outgoing::Configuration => {
        if let Ok(serde_json::Value::Array(sections)) = r.response_result
          && let Some(pact) = sections.first()
        {
          let before = self.config.clone();
          self.config.update(pact);
          if self.config != before {
            self.sync_language_options(false);
            self.sync_zk_stdlib();
            self.changed();
            self.refresh();
          }
        }
      },
      Outgoing::ProgressCreated(run) => {
        let Some(active) = self.indexing.iter().find(|r| r.id == run) else {
          return;
        };
        if r.response_result.is_ok() {
          active.accepted.store(true, Ordering::Relaxed);
          self.progress(
            run,
            WorkDoneProgress::Begin(WorkDoneProgressBegin {
              title: "Indexing Pact files".to_owned(),
              cancellable: Some(false),
              message: None,
              percentage: Some(0),
            }),
          );
        }
      },
      Outgoing::Ignored => {},
    }
  }

  fn work_done_progress(&self) -> bool {
    self
      .client
      .window
      .as_ref()
      .and_then(|w| w.work_done_progress)
      .unwrap_or(false)
  }

  fn progress(&self, run: u32, value: WorkDoneProgress) {
    let params = ProgressParams {
      token: progress_token(run),
      value: ProgressParamsValue::WorkDone(value),
    };
    self.send(Notification::new(Progress::METHOD.to_owned(), params));
  }

  /// `folders` and the directories of their projects' packages, which join
  /// the workspace's roots and its packages.
  fn with_packages(&mut self, mut folders: Vec<PathBuf>) -> Vec<PathBuf> {
    let Some(packages) = self.packages.clone() else {
      return folders;
    };
    let found: Vec<PackageRoot> = folders.iter().flat_map(|f| packages.of(f)).collect();
    let ws = Arc::make_mut(&mut self.ws);
    for p in found {
      if !ws.packages.contains(&p) {
        ws.roots.push(p.dir.clone());
        folders.push(p.dir.clone());
        ws.packages.push(p);
      }
    }
    ws.sync_package_dirs();
    folders
  }

  /// Reads and models every file under `roots` on a thread of its own.
  /// Progress shows once the client accepts the run's token, which
  /// indexing itself never waits for.
  fn index(&mut self, roots: Vec<PathBuf>) {
    if roots.is_empty() {
      return;
    }
    let id = self.next_index;
    self.next_index += 1;
    let accepted = Arc::new(AtomicBool::new(false));
    self.indexing.push(IndexRun {
      id,
      accepted: accepted.clone(),
    });
    if self.work_done_progress() {
      let params = WorkDoneProgressCreateParams {
        token: progress_token(id),
      };
      self.request_client::<WorkDoneProgressCreate>(params, Outgoing::ProgressCreated(id));
    }
    let events = self.events_tx.clone();
    let client = self.sender.clone();
    let report = move |done: usize, total: usize| {
      if accepted.load(Ordering::Relaxed) {
        let params = ProgressParams {
          token: progress_token(id),
          value: ProgressParamsValue::WorkDone(WorkDoneProgress::Report(WorkDoneProgressReport {
            cancellable: Some(false),
            message: Some(format!("{done}/{total} files")),
            percentage: u32::try_from(done * 100 / total.max(1)).ok(),
          })),
        };
        let _ = client.send(Notification::new(Progress::METHOD.to_owned(), params).into());
      }
    };
    let packages = self.ws.packages.clone();
    let parse_options = self.config.parse_options();
    let spawned = self.executor.long("pact-index", move || {
      let paths = discover(&roots);
      let models = catch_unwind(AssertUnwindSafe(|| {
        read_all(&paths, &packages, parse_options, &|done| report(done, paths.len()))
      }))
      .unwrap_or_default();
      let _ = events.send(Event::Indexed(id, roots, models));
    });
    if spawned.is_err() {
      let _ = self.events_tx.send(Event::Indexed(id, Vec::new(), Vec::new()));
    }
  }

  /// Watches `.pact` and `.repl` files when the client lets the server
  /// register for it.
  fn register(&mut self) {
    let watch = self
      .client
      .workspace
      .as_ref()
      .and_then(|w| w.did_change_watched_files)
      .and_then(|w| w.dynamic_registration)
      .unwrap_or(false);
    if !watch {
      return;
    }
    let options = DidChangeWatchedFilesRegistrationOptions {
      watchers: vec![
        FileSystemWatcher {
          glob_pattern: GlobPattern::String("**/*.{pact,repl}".to_owned()),
          kind: None,
        },
        FileSystemWatcher {
          glob_pattern: GlobPattern::String("**/pact.{toml,lock}".to_owned()),
          kind: None,
        },
      ],
    };
    let params = RegistrationParams {
      registrations: vec![Registration {
        id: "pact-files".to_owned(),
        method: DidChangeWatchedFiles::METHOD.to_owned(),
        register_options: serde_json::to_value(options).ok(),
      }],
    };
    self.request_client::<RegisterCapability>(params, Outgoing::Ignored);
  }

  fn pull_configuration(&mut self) {
    let supported = self
      .client
      .workspace
      .as_ref()
      .and_then(|w| w.configuration)
      .unwrap_or(false);
    if supported {
      let params = ConfigurationParams {
        items: vec![ConfigurationItem {
          scope_uri: None,
          section: Some("pact".to_owned()),
        }],
      };
      self.request_client::<WorkspaceConfiguration>(params, Outgoing::Configuration);
    }
  }

  /// Asks the client to request again what depends on more than the
  /// document it is for.
  fn refresh(&mut self) {
    let Some(ws) = self.client.workspace.clone() else {
      return;
    };
    if ws.semantic_tokens.and_then(|c| c.refresh_support).unwrap_or(false) {
      self.request_client::<SemanticTokensRefresh>((), Outgoing::Ignored);
    }
    if ws.inlay_hint.and_then(|c| c.refresh_support).unwrap_or(false) {
      self.request_client::<InlayHintRefreshRequest>((), Outgoing::Ignored);
    }
    if ws.code_lens.and_then(|c| c.refresh_support).unwrap_or(false) {
      self.request_client::<CodeLensRefresh>((), Outgoing::Ignored);
    }
    if ws.diagnostic.and_then(|c| c.refresh_support).unwrap_or(false) {
      self.request_client::<WorkspaceDiagnosticRefresh>((), Outgoing::Ignored);
    }
  }

  fn on_request(&mut self, req: Request) {
    macro_rules! dispatch {
      ($($request:ty => $handler:expr),* $(,)?) => {
        match req.method.as_str() {
          $(<$request>::METHOD => self.spawn::<$request>(req, $handler),)*
          ExecuteCommand::METHOD => self.execute(req),
          SERVER_STATUS => self.server_status(req),
          SYNTAX_TREE => self.syntax_tree(req),
          RELOAD_WORKSPACE => self.reload_workspace(req),
          RUNNABLES => self.spawn_custom(req, lens::runnables),
          GAS_REPORT => self.spawn_custom(req, lens::gas_report),
          _ => self.send(Response::new_err(
            req.id,
            ErrorCode::MethodNotFound as i32,
            format!("unsupported request {}", req.method),
          )),
        }
      };
    }
    dispatch! {
      HoverRequest => |s, p| Ok(hover::hover(s, p)),
      GotoDefinition => |s, p| Ok(navigation::definition(&s.ws, p, s.definition_links())),
      GotoDeclaration => |s, p| Ok(navigation::definition(&s.ws, p, s.declaration_links())),
      GotoTypeDefinition => |s, p| Ok(navigation::type_definition(&s.ws, p)),
      GotoImplementation => |s, p| Ok(navigation::implementation(&s.ws, p)),
      References => |s, p| Ok(navigation::references(s, p)),
      DocumentHighlightRequest => |s, p| Ok(navigation::highlight(&s.ws, p)),
      DocumentLinkRequest => |s, p| Ok(navigation::links(&s.ws, p)),
      PrepareRenameRequest => |s, p| rename::prepare(&s.ws, p),
      Rename => rename::rename,
      DocumentSymbolRequest => |s, p| Ok(symbols::document(&s.ws, p)),
      WorkspaceSymbolRequest => |s, p| Ok(Some(symbols::workspace(s, p))),
      Completion => |s, p| Ok(completion::completion(s, p)),
      ResolveCompletionItem => |s, p| Ok(completion::resolve(s, p)),
      SignatureHelpRequest => |s, p| Ok(signature::signature_help(&s.ws, p)),
      Formatting => |s, p| Ok(format::document(&s.ws, p)),
      RangeFormatting => |s, p| Ok(format::range(&s.ws, p)),
      OnTypeFormatting => |s, p| Ok(format::on_type(&s.ws, p)),
      SemanticTokensFullRequest => |s, p| Ok(tokens::full(s, p)),
      SemanticTokensFullDeltaRequest => |s, p| Ok(tokens::full_delta(s, p)),
      SemanticTokensRangeRequest => |s, p| Ok(tokens::range(&s.ws, p)),
      CodeActionRequest => |s, p| Ok(actions::code_actions(s, p)),
      InlayHintRequest => |s, p| Ok(inlay::hints(s, p)),
      CodeLensRequest => |s, p| Ok(lens::lenses(s, p)),
      CodeLensResolve => |s, p| Ok(lens::resolve(s, p)),
      FoldingRangeRequest => |s, p| Ok(ranges::folding(&s.ws, p)),
      SelectionRangeRequest => |s, p| Ok(ranges::selection(&s.ws, p)),
      LinkedEditingRange => |s, p| Ok(ranges::linked_editing(&s.ws, p)),
      WillRenameFiles => |s, p| Ok(navigation::will_rename_files(&s.ws, p)),
      CallHierarchyPrepare => |s, p| Ok(hierarchy::prepare_calls(&s.ws, p)),
      CallHierarchyIncomingCalls => |s, p| Ok(hierarchy::incoming(s, p)),
      CallHierarchyOutgoingCalls => |s, p| Ok(hierarchy::outgoing(&s.ws, p)),
      TypeHierarchyPrepare => |s, p| Ok(hierarchy::prepare_types(&s.ws, p)),
      TypeHierarchySupertypes => |s, p| Ok(hierarchy::supertypes(&s.ws, p)),
      TypeHierarchySubtypes => |s, p| Ok(hierarchy::subtypes(&s.ws, p)),
      DocumentDiagnosticRequest => |s, p| Ok(diagnostics::pull(s, p)),
      WorkspaceDiagnosticRequest => |s, p| Ok(diagnostics::workspace_pull(s, p)),
    }
  }

  fn server_status(&self, req: Request) {
    let (cached_analyses, analysis_runs) = self.analyses.stats();
    let payload = serde_json::json!({
      "version": env!("CARGO_PKG_VERSION"),
      "files": self.ws.file_count(),
      "openFiles": self.ws.files().filter(|(_, f)| f.version.is_some()).count(),
      "packages": self.ws.packages.len(),
      "indexing": !self.indexing.is_empty(),
      "cachedAnalyses": cached_analyses,
      "analysisRuns": analysis_runs,
    });
    self.send(Response::new_ok(req.id, payload));
  }

  fn syntax_tree(&self, req: Request) {
    let uri = req
      .params
      .get("textDocument")
      .and_then(|d| d.get("uri"))
      .and_then(serde_json::Value::as_str)
      .and_then(|s| s.parse::<Uri>().ok());
    let Some(uri) = uri else {
      self.send(Response::new_err(
        req.id,
        ErrorCode::InvalidParams as i32,
        "missing textDocument.uri".to_owned(),
      ));
      return;
    };
    let Some(file) = self.ws.lookup(&uri) else {
      self.send(Response::new_ok(req.id, serde_json::Value::Null));
      return;
    };
    let model = self.ws.model(file);
    let mut tree = String::new();
    dump_syntax_tree(model.root(), 0, &mut tree);
    self.send(Response::new_ok(req.id, serde_json::Value::String(tree)));
  }

  fn reload_workspace(&mut self, req: Request) {
    let roots: Vec<PathBuf> = self
      .ws
      .roots
      .iter()
      .filter(|r| !self.ws.packages.iter().any(|p| &p.dir == *r))
      .cloned()
      .collect();
    let ws = Arc::make_mut(&mut self.ws);
    ws.packages.clear();
    ws.roots.clone_from(&roots);
    ws.sync_package_dirs();
    let all_roots = self.with_packages(roots);
    self.sync_language_options(true);
    self.sync_zk_stdlib();
    self.index(all_roots);
    self.changed();
    self.refresh();
    self.send(Response::new_ok(req.id, serde_json::json!({ "ok": true })));
  }

  fn track(&mut self, req: &Request) -> Arc<AtomicBool> {
    let cancelled = Arc::new(AtomicBool::new(false));
    self.in_flight.push(InFlight {
      id: req.id.clone(),
      key: document_key(&req.params),
      cancelled: cancelled.clone(),
    });
    cancelled
  }

  fn spawn<R: lsp_types::request::Request + 'static>(&mut self, req: Request, handler: Handler<R>) {
    let cancelled = self.track(&req);
    let snapshot = self.snapshot(cancelled);
    let events = self.events_tx.clone();
    self.executor.request(move || {
      let response = answer::<R>(req.id, &snapshot, req.params, handler);
      let _ = events.send(Event::Response(response));
    });
  }

  fn spawn_custom(
    &mut self,
    req: Request,
    handler: fn(&Snapshot, &serde_json::Value) -> Result<serde_json::Value, String>,
  ) {
    let cancelled = self.track(&req);
    let snapshot = self.snapshot(cancelled);
    let events = self.events_tx.clone();
    self.executor.request(move || {
      let method = req.method;
      let response = match catch_unwind(AssertUnwindSafe(|| handler(&snapshot, &req.params))) {
        Ok(Ok(result)) => Response::new_ok(req.id, result),
        Ok(Err(message)) => Response::new_err(req.id, ErrorCode::RequestFailed as i32, message),
        Err(panic) => Response::new_err(
          req.id,
          ErrorCode::InternalError as i32,
          format!("{method} failed: {}", panic_message(panic.as_ref())),
        ),
      };
      let _ = events.send(Event::Response(response));
    });
  }

  fn execute(&mut self, req: Request) {
    let cancelled = self.track(&req);
    let snapshot = self.snapshot(cancelled);
    let events = self.events_tx.clone();
    let jobs = self.jobs.clone();
    let client = self.sender.clone();
    let id = req.id.clone();
    let spawned = self.executor.long("pact-command", move || {
      let response = match serde_json::from_value::<lsp_types::ExecuteCommandParams>(req.params) {
        Err(e) => Response::new_err(req.id, ErrorCode::InvalidParams as i32, e.to_string()),
        Ok(params) => match catch_unwind(AssertUnwindSafe(|| lens::execute(&snapshot, &params))) {
          Ok(Ok(done)) => {
            let note = Notification::new(lsp_types::notification::ShowMessage::METHOD.to_owned(), done.message);
            let _ = client.send(note.into());
            Response::new_ok(req.id, done.result)
          },
          Ok(Err(message)) => Response::new_err(req.id, ErrorCode::RequestFailed as i32, message),
          Err(panic) => Response::new_err(
            req.id,
            ErrorCode::InternalError as i32,
            format!("{} failed: {}", params.command, panic_message(panic.as_ref())),
          ),
        },
      };
      let _ = jobs.send(Job::Republish);
      let _ = events.send(Event::Response(response));
    });
    if let Err(e) = spawned {
      let _ = self.events_tx.send(Event::Response(Response::new_err(
        id,
        ErrorCode::InternalError as i32,
        e.to_string(),
      )));
    }
  }

  /// Answers in-flight requests about `key` as outdated, since the
  /// document changed under them.
  fn outdate(&mut self, key: &str) {
    let (stale, keep): (Vec<InFlight>, Vec<InFlight>) = std::mem::take(&mut self.in_flight)
      .into_iter()
      .partition(|f| f.key.as_deref() == Some(key));
    self.in_flight = keep;
    for f in stale {
      f.cancelled.store(true, Ordering::Relaxed);
      self.send(Response::new_err(
        f.id,
        ErrorCode::ContentModified as i32,
        "the document changed".to_owned(),
      ));
    }
  }

  fn on_notification(&mut self, n: Notification) {
    match n.method.as_str() {
      Cancel::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::CancelParams>(Cancel::METHOD) {
          let id: RequestId = match p.id {
            lsp_types::NumberOrString::Number(n) => n.into(),
            lsp_types::NumberOrString::String(s) => s.into(),
          };
          if let Some(i) = self.in_flight.iter().position(|f| f.id == id) {
            let f = self.in_flight.swap_remove(i);
            f.cancelled.store(true, Ordering::Relaxed);
            self.send(Response::new_err(
              f.id,
              ErrorCode::RequestCanceled as i32,
              "cancelled".to_owned(),
            ));
          }
        }
      },
      OPEN_MODULE => {
        let namespace = n.params.get("namespace").and_then(|v| v.as_str()).map(str::to_owned);
        let doc = n
          .params
          .get("textDocument")
          .cloned()
          .and_then(|v| serde_json::from_value::<lsp_types::TextDocumentItem>(v).ok());
        if let Some(doc) = doc {
          Arc::make_mut(&mut self.ws).set_module(doc.uri, Arc::from(doc.text), doc.version, namespace);
          self.sync_zk_stdlib();
          self.changed();
        }
      },
      DidOpenTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidOpenTextDocumentParams>(DidOpenTextDocument::METHOD) {
          let doc = p.text_document;
          Arc::make_mut(&mut self.ws).set(doc.uri, Arc::from(doc.text), Some(doc.version));
          self.sync_zk_stdlib();
          self.changed();
        }
      },
      DidChangeTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeTextDocumentParams>(DidChangeTextDocument::METHOD) {
          self.change(p);
        }
      },
      DidCloseTextDocument::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidCloseTextDocumentParams>(DidCloseTextDocument::METHOD) {
          self.close(&p.text_document.uri);
        }
      },
      DidSaveTextDocument::METHOD => self.changed(),
      DidChangeWatchedFiles::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeWatchedFilesParams>(DidChangeWatchedFiles::METHOD) {
          self.watched_files(p);
        }
      },
      DidChangeConfiguration::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeConfigurationParams>(DidChangeConfiguration::METHOD) {
          match p.settings.get("pact") {
            Some(pact) => {
              self.config.update(pact);
              self.sync_language_options(false);
              self.sync_zk_stdlib();
              self.changed();
              self.refresh();
            },
            None => self.pull_configuration(),
          }
        }
      },
      DidChangeWorkspaceFolders::METHOD => {
        if let Ok(p) = n.extract::<lsp_types::DidChangeWorkspaceFoldersParams>(DidChangeWorkspaceFolders::METHOD) {
          self.folders(&p.event);
        }
      },
      _ => {},
    }
  }

  fn watched_files(&mut self, p: lsp_types::DidChangeWatchedFilesParams) {
    let mut manifest_changed = false;
    {
      let ws = Arc::make_mut(&mut self.ws);
      for change in p.changes {
        let Some(path) = uri_to_path(&change.uri) else {
          continue;
        };
        if path
          .file_name()
          .and_then(std::ffi::OsStr::to_str)
          .is_some_and(|n| matches!(n, "pact.toml" | "pact.lock"))
        {
          manifest_changed = true;
          continue;
        }
        if change.typ == FileChangeType::DELETED {
          if let Some(id) = ws.lookup_path(&path)
            && ws.file(id).version.is_none()
          {
            ws.remove(id);
          }
        } else if is_pact_file(&path) {
          ws.load_from_disk(&path);
        }
      }
    }
    if manifest_changed {
      self.sync_language_options(true);
      self.refresh_packages();
    }
    self.sync_zk_stdlib();
    self.analyses.retain(&self.ws);
    self.changed();
    self.refresh();
  }

  fn refresh_packages(&mut self) {
    let base_roots: Vec<PathBuf> = self
      .ws
      .roots
      .iter()
      .filter(|r| !self.ws.packages.iter().any(|p| &p.dir == *r))
      .cloned()
      .collect();
    let old_pkg_dirs: Vec<PathBuf> = self.ws.packages.iter().map(|p| p.dir.clone()).collect();
    let ws = Arc::make_mut(&mut self.ws);
    ws.packages.clear();
    ws.roots.clone_from(&base_roots);
    ws.sync_package_dirs();
    let all_roots = self.with_packages(base_roots);
    let new_pkg_dirs: Vec<PathBuf> = self
      .ws
      .packages
      .iter()
      .map(|p| p.dir.clone())
      .filter(|d| !old_pkg_dirs.contains(d))
      .collect();
    let ws = Arc::make_mut(&mut self.ws);
    let gone: Vec<FileId> = ws
      .files()
      .filter(|(_, f)| {
        f.version.is_none()
          && f.path.as_ref().is_some_and(|p| {
            old_pkg_dirs.iter().any(|d| p.starts_with(d)) && !all_roots.iter().any(|r| p.starts_with(r))
          })
      })
      .map(|(id, _)| id)
      .collect();
    for id in gone {
      ws.remove(id);
    }
    if !new_pkg_dirs.is_empty() {
      self.index(new_pkg_dirs);
    }
  }

  fn folders(&mut self, event: &lsp_types::WorkspaceFoldersChangeEvent) {
    let removed: Vec<PathBuf> = event.removed.iter().filter_map(|f| uri_to_path(&f.uri)).collect();
    let added: Vec<PathBuf> = event.added.iter().filter_map(|f| uri_to_path(&f.uri)).collect();
    let old_pkg_dirs: Vec<PathBuf> = self.ws.packages.iter().map(|p| p.dir.clone()).collect();
    let ws = Arc::make_mut(&mut self.ws);
    ws.roots.retain(|r| !removed.contains(r) && !old_pkg_dirs.contains(r));
    ws.packages.clear();
    ws.roots.extend(added.iter().cloned());
    ws.sync_package_dirs();
    let current_roots = self.ws.roots.clone();
    let _ = self.with_packages(current_roots);
    let ws = Arc::make_mut(&mut self.ws);
    let active_roots = ws.roots.clone();
    let gone: Vec<FileId> = ws
      .files()
      .filter(|(_, f)| {
        f.version.is_none()
          && f.path.as_ref().is_some_and(|p| {
            (removed.iter().any(|r| p.starts_with(r)) || old_pkg_dirs.iter().any(|r| p.starts_with(r)))
              && !active_roots.iter().any(|r| p.starts_with(r))
          })
      })
      .map(|(id, _)| id)
      .collect();
    for id in gone {
      ws.remove(id);
    }
    self.sync_language_options(true);
    self.sync_zk_stdlib();
    self.analyses.retain(&self.ws);
    let new_pkg_dirs: Vec<PathBuf> = self
      .ws
      .packages
      .iter()
      .map(|p| p.dir.clone())
      .filter(|d| !old_pkg_dirs.contains(d))
      .collect();
    let mut to_index = added;
    to_index.extend(new_pkg_dirs);
    self.index(to_index);
    self.changed();
  }

  fn change(&mut self, p: lsp_types::DidChangeTextDocumentParams) {
    let Some(id) = self.ws.lookup(&p.text_document.uri) else {
      return;
    };
    if self.ws.read_only(id) && self.ws.file(id).path.is_none() {
      return;
    }
    let old_model = self.ws.model(id);
    let mut text = old_model.text.to_string();
    for (idx, change) in p.content_changes.into_iter().enumerate() {
      match change.range {
        Some(range) => {
          let (start, end) = if idx == 0 {
            let s = old_model.lines.offset(&text, range.start) as usize;
            let e = (old_model.lines.offset(&text, range.end) as usize).max(s);
            (s, e)
          } else {
            let lines = Lines::new(&text);
            let s = lines.offset(&text, range.start) as usize;
            let e = (lines.offset(&text, range.end) as usize).max(s);
            (s, e)
          };
          text.replace_range(start..end, &change.text);
        },
        None => text = change.text,
      }
    }
    let uri = self.ws.file(id).uri.clone();
    self.outdate(&key(&uri));
    self.runs.clear(&uri);
    Arc::make_mut(&mut self.ws).set(uri, Arc::from(text), Some(p.text_document.version));
    self.sync_zk_stdlib();
    self.changed();
  }

  fn close(&mut self, uri: &Uri) {
    let ws = Arc::make_mut(&mut self.ws);
    let Some(id) = ws.lookup(uri) else {
      return;
    };
    let path = ws.file(id).path.clone();
    let in_workspace = path
      .as_ref()
      .is_some_and(|p| p.is_file() && ws.roots.iter().any(|r| p.starts_with(r)));
    if let Some(path) = path.filter(|_| in_workspace) {
      ws.set_closed(id);
      ws.load_from_disk(&path);
    } else {
      ws.remove(id);
    }
    self.sync_zk_stdlib();
    self.analyses.retain(&self.ws);
    self.tokens.remove(uri);
    let _ = self.jobs.send(Job::Clear(uri.clone()));
    self.changed();
  }

  /// Rechecks the open documents, which may depend on whatever changed.
  fn changed(&self) {
    let _ = self
      .jobs
      .send(Job::Check(self.snapshot(Arc::new(AtomicBool::new(false)))));
  }
}

/// The file and byte offset a position names.
pub(crate) fn locate(ws: &Workspace, at: &TextDocumentPositionParams) -> Option<(FileId, u32)> {
  let id = ws.lookup(&at.text_document.uri)?;
  Some((id, ws.model(id).offset(at.position)))
}

fn dump_syntax_tree(node: kda_pact_syntax::ast::SyntaxNode<'_>, depth: usize, out: &mut String) {
  use std::fmt::Write as _;
  let range = node.byte_range();
  let _ = writeln!(
    out,
    "{:indent$}{:?}@{}..{}",
    "",
    node.kind(),
    range.start,
    range.end,
    indent = depth * 2
  );
  for child in node.child_nodes() {
    dump_syntax_tree(child, depth + 1, out);
  }
}

//! Diagnostics: the check pipeline's (every syntax error, shadowed native,
//! lowering and type error), the lints, and the failures of the last run
//! of a script. A client that pulls diagnostics (LSP 3.17) asks per
//! document; any other has them pushed by a thread of their own,
//! debounced so a burst of edits is checked once, and only when they
//! changed.

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use kda_pact_ir::LowerErrorKind;
use kda_pact_repl::check::{DiagnosticKind, Related, Severity};
use lsp_server::{Message, Notification};
use lsp_types::notification::{Notification as _, PublishDiagnostics};
use lsp_types::{
  Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, DocumentDiagnosticParams, DocumentDiagnosticReport,
  DocumentDiagnosticReportResult, FullDocumentDiagnosticReport, Location, NumberOrString, PublishDiagnosticsParams,
  RelatedFullDocumentDiagnosticReport, RelatedUnchangedDocumentDiagnosticReport, UnchangedDocumentDiagnosticReport,
  Uri,
};

use crate::lints;
use crate::server::Snapshot;
use crate::workspace::{FileId, Workspace, key};

/// How long the documents must stay unchanged before they are checked.
const DEBOUNCE: Duration = Duration::from_millis(120);

pub(crate) const SOURCE: &str = "pact";

/// The diagnostic codes quick fixes key on.
pub(crate) mod code {
  pub(crate) const UNBOUND: &str = "unbound-name";
  pub(crate) const NO_SUCH_MEMBER: &str = "no-such-member";
  pub(crate) const NOT_IMPLEMENTED: &str = "not-implemented";
  pub(crate) const UNUSED_LOCAL: &str = "unused-local";
  pub(crate) const UNUSED_IMPORT: &str = "unused-import";
  pub(crate) const UNUSED_DEFINITION: &str = "unused-definition";
  pub(crate) const SHADOWING: &str = "shadowing";
  pub(crate) const UNREACHABLE: &str = "unreachable";
  pub(crate) const MISSING_DOCS: &str = "missing-docs";
  pub(crate) const TEST_FAILED: &str = "test-failed";
  pub(crate) const VERIFICATION: &str = "verification";
}

pub(crate) enum Job {
  /// The workspace changed: check the open documents of this snapshot.
  Check(Snapshot),
  /// Something besides the workspace changed (a script ran): publish the
  /// last snapshot's diagnostics again.
  Republish,
  /// The document closed: clear its diagnostics.
  Clear(Uri),
}

/// The failures of the last run of each script, by document key, until
/// the document changes.
#[derive(Default)]
pub(crate) struct RunResults {
  by_key: Mutex<BTreeMap<String, Vec<Diagnostic>>>,
}

impl RunResults {
  pub(crate) fn set(&self, uri: &Uri, diagnostics: Vec<Diagnostic>) {
    let mut map = self.by_key.lock().unwrap_or_else(PoisonError::into_inner);
    map.insert(key(uri), diagnostics);
  }

  pub(crate) fn clear(&self, uri: &Uri) {
    let mut map = self.by_key.lock().unwrap_or_else(PoisonError::into_inner);
    map.remove(&key(uri));
  }

  fn get(&self, uri: &Uri) -> Vec<Diagnostic> {
    let map = self.by_key.lock().unwrap_or_else(PoisonError::into_inner);
    map.get(&key(uri)).cloned().unwrap_or_default()
  }
}

pub(crate) struct Worker {
  pub(crate) jobs: Sender<Job>,
  pub(crate) thread: JoinHandle<()>,
}

/// Starts the thread that checks open documents in the background,
/// publishing what it finds when `push` and only warming the cache for
/// pulls otherwise.
pub(crate) fn spawn(client: Sender<Message>, push: bool) -> std::io::Result<Worker> {
  let (jobs, rx) = crossbeam_channel::unbounded();
  let thread = std::thread::Builder::new()
    .name("pact-diagnostics".to_owned())
    .spawn(move || run(&rx, Publisher::new(client, push)))?;
  Ok(Worker { jobs, thread })
}

fn run(rx: &Receiver<Job>, mut publisher: Publisher) {
  while let Ok(job) = rx.recv() {
    publisher.take(job);
    loop {
      match rx.recv_timeout(DEBOUNCE) {
        Ok(job) => publisher.take(job),
        Err(RecvTimeoutError::Timeout) => break,
        Err(RecvTimeoutError::Disconnected) => return,
      }
    }
    if !publisher.publish() {
      return;
    }
  }
}

/// The jobs taken since the last check, and what the client was last
/// sent.
pub(crate) struct Publisher {
  client: Sender<Message>,
  push: bool,
  latest: Option<Snapshot>,
  published: BTreeMap<String, Vec<Diagnostic>>,
  cleared: Vec<Uri>,
}

impl Publisher {
  pub(crate) fn new(client: Sender<Message>, push: bool) -> Self {
    Self {
      client,
      push,
      latest: None,
      published: BTreeMap::new(),
      cleared: Vec::new(),
    }
  }

  pub(crate) fn take(&mut self, job: Job) {
    match job {
      Job::Check(s) => self.latest = Some(s),
      Job::Republish => {},
      Job::Clear(uri) => self.cleared.push(uri),
    }
  }

  /// Checks the open documents of the latest snapshot and sends what
  /// changed; `false` once the client is gone.
  pub(crate) fn publish(&mut self) -> bool {
    for uri in std::mem::take(&mut self.cleared) {
      if self.published.remove(uri.as_str()).is_some() && self.push {
        let params = PublishDiagnosticsParams {
          uri,
          diagnostics: Vec::new(),
          version: None,
        };
        if !send(&self.client, params) {
          return false;
        }
      }
    }
    let Some(snapshot) = &self.latest else {
      return true;
    };
    let open: Vec<FileId> = snapshot
      .ws
      .files()
      .filter(|(_, f)| f.version.is_some())
      .map(|(id, _)| id)
      .collect();
    for id in open {
      let file = snapshot.ws.file(id);
      let Ok(diagnostics) = catch_unwind(AssertUnwindSafe(|| collect(snapshot, id))) else {
        continue;
      };
      if !self.push || self.published.get(file.uri.as_str()) == Some(&diagnostics) {
        continue;
      }
      self.published.insert(file.uri.as_str().to_owned(), diagnostics.clone());
      let params = PublishDiagnosticsParams {
        uri: file.uri.clone(),
        diagnostics,
        version: file.version,
      };
      if !send(&self.client, params) {
        return false;
      }
    }
    true
  }
}

fn send(client: &Sender<Message>, params: PublishDiagnosticsParams) -> bool {
  let note = Notification::new(PublishDiagnostics::METHOD.to_owned(), params);
  client.send(note.into()).is_ok()
}

fn lowering_code(kind: &LowerErrorKind) -> &'static str {
  match kind {
    LowerErrorKind::UnboundTermVariable(_) | LowerErrorKind::UnboundTypeVariable(_) => code::UNBOUND,
    LowerErrorKind::NoSuchModuleMember(..) => code::NO_SUCH_MEMBER,
    LowerErrorKind::NotImplemented { .. } => code::NOT_IMPLEMENTED,
    _ => "lowering",
  }
}

/// Every diagnostic of the file: the check's, the lints', and the last
/// run's failures.
pub(crate) fn collect(s: &Snapshot, file: FileId) -> Vec<Diagnostic> {
  let ws = &s.ws;
  if ws.read_only(file) {
    return Vec::new();
  }
  let f = ws.file(file);
  let model = &f.model;
  let entry = s.analyses.get(ws, file);
  let name = f.name();
  let mut out: Vec<Diagnostic> = entry
    .analysis
    .diagnostics
    .iter()
    .filter(|d| d.span.source.as_str().is_empty() || d.span.source.as_str() == name)
    .map(|d| {
      let code = match &d.kind {
        DiagnosticKind::Syntax => "syntax",
        DiagnosticKind::Shadowing => "native-shadowing",
        DiagnosticKind::Lowering(k) => lowering_code(k),
        DiagnosticKind::NotChecked(_) => "not-checked",
        DiagnosticKind::Type => "type",
      };
      Diagnostic {
        range: lsp_types::Range {
          start: model.lines.line_col_position(&model.text, d.span.start),
          end: model.lines.line_col_position(&model.text, d.span.end),
        },
        severity: Some(match d.severity {
          Severity::Error => DiagnosticSeverity::ERROR,
          Severity::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(code.to_owned())),
        source: Some(SOURCE.to_owned()),
        message: d.message.clone(),
        related_information: related(ws, file, &d.related),
        ..Diagnostic::default()
      }
    })
    .collect();
  out.extend(lints::lints(ws, file, s.config.lints));
  out.extend(s.runs.get(&f.uri));
  out.sort_by_key(|d| (d.range.start.line, d.range.start.character));
  out
}

/// The related places that lie in files of the workspace.
fn related(ws: &Workspace, file: FileId, related: &[Related]) -> Option<Vec<DiagnosticRelatedInformation>> {
  let name = ws.file(file).name();
  let out: Vec<DiagnosticRelatedInformation> = related
    .iter()
    .filter_map(|r| {
      let source = r.span.source.as_str();
      let at = if source.is_empty() || source == name {
        file
      } else {
        ws.lookup_path(Path::new(source))?
      };
      let model = ws.model(at);
      Some(DiagnosticRelatedInformation {
        location: Location {
          uri: ws.file(at).uri.clone(),
          range: lsp_types::Range {
            start: model.lines.line_col_position(&model.text, r.span.start),
            end: model.lines.line_col_position(&model.text, r.span.end),
          },
        },
        message: r.message.clone(),
      })
    })
    .collect();
  (!out.is_empty()).then_some(out)
}

fn result_id(diagnostics: &[Diagnostic]) -> String {
  let mut h = std::hash::DefaultHasher::new();
  diagnostics.len().hash(&mut h);
  for d in diagnostics {
    d.range.start.line.hash(&mut h);
    d.range.start.character.hash(&mut h);
    d.range.end.line.hash(&mut h);
    d.range.end.character.hash(&mut h);
    let sev: u8 = match d.severity {
      Some(DiagnosticSeverity::ERROR) => 1,
      Some(DiagnosticSeverity::WARNING) => 2,
      Some(DiagnosticSeverity::INFORMATION) => 3,
      Some(DiagnosticSeverity::HINT) => 4,
      _ => 0,
    };
    sev.hash(&mut h);
    d.message.hash(&mut h);
    d.source.hash(&mut h);
    if let Some(code) = &d.code {
      match code {
        lsp_types::NumberOrString::Number(n) => n.hash(&mut h),
        lsp_types::NumberOrString::String(s) => s.hash(&mut h),
      }
    }
    if let Some(tags) = &d.tags {
      for t in tags {
        let tag_num: u8 = match *t {
          lsp_types::DiagnosticTag::UNNECESSARY => 1,
          lsp_types::DiagnosticTag::DEPRECATED => 2,
          _ => 0,
        };
        tag_num.hash(&mut h);
      }
    }
    if let Some(rel) = &d.related_information {
      rel.len().hash(&mut h);
      for r in rel {
        r.location.uri.as_str().hash(&mut h);
        r.location.range.start.line.hash(&mut h);
        r.location.range.start.character.hash(&mut h);
        r.message.hash(&mut h);
      }
    }
  }
  format!("{:016x}", h.finish())
}

/// `textDocument/diagnostic`.
pub(crate) fn pull(s: &Snapshot, p: &DocumentDiagnosticParams) -> DocumentDiagnosticReportResult {
  let Some(file) = s.ws.lookup(&p.text_document.uri) else {
    return DocumentDiagnosticReportResult::Report(DocumentDiagnosticReport::Full(
      RelatedFullDocumentDiagnosticReport::default(),
    ));
  };
  let diagnostics = collect(s, file);
  let id = result_id(&diagnostics);
  let report = if p.previous_result_id.as_deref() == Some(id.as_str()) {
    DocumentDiagnosticReport::Unchanged(RelatedUnchangedDocumentDiagnosticReport {
      related_documents: None,
      unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport { result_id: id },
    })
  } else {
    DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
      related_documents: None,
      full_document_diagnostic_report: FullDocumentDiagnosticReport {
        result_id: Some(id),
        items: diagnostics,
      },
    })
  };
  DocumentDiagnosticReportResult::Report(report)
}

/// `workspace/diagnostic`: returns diagnostics across every editable file in
/// the workspace, skipping unchanged files when `previous_result_ids` matches.
pub(crate) fn workspace_pull(
  s: &Snapshot,
  p: &lsp_types::WorkspaceDiagnosticParams,
) -> lsp_types::WorkspaceDiagnosticReportResult {
  let prev: BTreeMap<&str, &str> = p
    .previous_result_ids
    .iter()
    .map(|r| (r.uri.as_str(), r.value.as_str()))
    .collect();
  let mut items = Vec::new();
  for (id, file) in s.ws.files() {
    if s.cancelled() {
      break;
    }
    if file.origin.read_only {
      continue;
    }
    let diagnostics = collect(s, id);
    let rid = result_id(&diagnostics);
    if prev.get(file.uri.as_str()) == Some(&rid.as_str()) {
      items.push(lsp_types::WorkspaceDocumentDiagnosticReport::Unchanged(
        lsp_types::WorkspaceUnchangedDocumentDiagnosticReport {
          uri: file.uri.clone(),
          version: file.version.map(i64::from),
          unchanged_document_diagnostic_report: UnchangedDocumentDiagnosticReport { result_id: rid },
        },
      ));
    } else {
      items.push(lsp_types::WorkspaceDocumentDiagnosticReport::Full(
        lsp_types::WorkspaceFullDocumentDiagnosticReport {
          uri: file.uri.clone(),
          version: file.version.map(i64::from),
          full_document_diagnostic_report: FullDocumentDiagnosticReport {
            result_id: Some(rid),
            items: diagnostics,
          },
        },
      ));
    }
  }
  lsp_types::WorkspaceDiagnosticReportResult::Report(lsp_types::WorkspaceDiagnosticReport { items })
}

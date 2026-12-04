//! Diagnostics: the check pipeline's (every syntax error, shadowed native,
//! lowering and type error), the lints, and the failures of the last run
//! of a script. A client that pulls diagnostics (LSP 3.17) asks per
//! document; any other has them pushed by a thread of their own,
//! debounced so a burst of edits is checked once, and only when they
//! changed.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hash::{Hash as _, Hasher as _};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use kda_pact_ir::{LowerErrorKind, ModuleData};
use kda_pact_repl::check::{DiagnosticKind, Related, Severity};
use kda_pact_target::{TargetDiagnostic, TargetItem, check_target, parse_module_meta};
use lsp_server::{Message, Notification};
use lsp_types::notification::{Notification as _, PublishDiagnostics};
use lsp_types::{
  Diagnostic, DiagnosticRelatedInformation, DiagnosticSeverity, DocumentDiagnosticParams, DocumentDiagnosticReport,
  DocumentDiagnosticReportResult, FullDocumentDiagnosticReport, Location, NumberOrString, PublishDiagnosticsParams,
  RelatedFullDocumentDiagnosticReport, RelatedUnchangedDocumentDiagnosticReport, UnchangedDocumentDiagnosticReport,
  Uri,
};

use crate::actions::{closest, modules_with, names_in_scope};
use crate::lints;
use crate::model::{ModName, Target};
use crate::server::Snapshot;
use crate::syntax_diag;
use crate::workspace::{FileId, Workspace, key};

/// How long the documents must stay unchanged before they are checked.
const DEBOUNCE: Duration = Duration::from_millis(120);

pub(crate) const SOURCE: &str = "pact";

/// The diagnostic codes quick fixes key on.
pub(crate) mod code {
  pub(crate) const SYNTAX: &str = "syntax";
  pub(crate) const UNCLOSED_DELIMITER: &str = "unclosed-delimiter";
  pub(crate) const MISMATCHED_DELIMITER: &str = "mismatched-delimiter";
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
  pub(crate) const ZK_TAINT_LEAK: &str = kda_pact_target::DIAG_ZK_TAINT_LEAK;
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
    LowerErrorKind::NoSuchModuleMember(..) | LowerErrorKind::InvalidImports(..) => code::NO_SUCH_MEMBER,
    LowerErrorKind::NotImplemented { .. } => code::NOT_IMPLEMENTED,
    _ => "lowering",
  }
}

/// Every diagnostic of the file: pinpoint syntax errors, check-pipeline
/// lowering/type diagnostics (enriched with suggestions), error-tolerant
/// unresolved-symbol diagnostics, lints, and the last run's failures.
pub(crate) fn collect(s: &Snapshot, file: FileId) -> Vec<Diagnostic> {
  let ws = &s.ws;
  if ws.read_only(file) {
    return Vec::new();
  }
  let f = ws.file(file);
  let model = &f.model;
  let profile = s.config.target_profile();
  let lower_options = s.config.lower_options();
  let entry = s.analyses.get(ws, file, &profile, lower_options);
  let name = f.name();

  // Pinpoint, human-readable syntax diagnostics replace raw parser output.
  let mut out: Vec<Diagnostic> = syntax_diag::diagnostics(model, &f.uri);
  let mut covered_resolution: Vec<lsp_types::Range> = Vec::new();

  for d in &entry.analysis.diagnostics {
    if !d.span.source.as_str().is_empty() && d.span.source.as_str() != name {
      continue;
    }
    if matches!(d.kind, DiagnosticKind::Syntax) {
      continue;
    }
    let range = lsp_types::Range {
      start: model.lines.line_col_position(&model.text, d.span.start),
      end: model.lines.line_col_position(&model.text, d.span.end),
    };
    let (diag_code, severity, message) = match &d.kind {
      DiagnosticKind::Syntax => continue,
      DiagnosticKind::Shadowing => ("native-shadowing", DiagnosticSeverity::ERROR, d.message.clone()),
      DiagnosticKind::Lowering(k) => {
        let c = lowering_code(k);
        if matches!(c, code::UNBOUND | code::NO_SUCH_MEMBER) {
          covered_resolution.push(range);
        }
        let offset = model.offset(range.start);
        (
          c,
          DiagnosticSeverity::ERROR,
          format_lowering_error(ws, file, offset, k, &d.message),
        )
      },
      DiagnosticKind::NotChecked(k) => {
        let offset = model.offset(range.start);
        if matches!(
          k,
          LowerErrorKind::NoSuchModule(_) | LowerErrorKind::ModuleDoesNotExist(_)
        ) && let Some(r) = model.ref_at(offset)
          && let Target::Global { owner } = &r.target
        {
          // Pact's resolver falls back to module lookup for any unbound bare
          // variable. When the token is in variable position (not `use`,
          // `implements`, or `module{...}`), report an undefined symbol error
          // unless an earlier unresolved `use`/`load` could supply it.
          covered_resolution.push(range);
          let ident = model.slice(&r.span);
          if ws.has_unresolved_import_for(file, *owner, ident, r.span.start) {
            ("not-checked", DiagnosticSeverity::WARNING, d.message.clone())
          } else {
            (
              code::UNBOUND,
              DiagnosticSeverity::ERROR,
              format_unbound_symbol(ws, file, offset, ident),
            )
          }
        } else {
          ("not-checked", DiagnosticSeverity::WARNING, d.message.clone())
        }
      },
      DiagnosticKind::Type => (
        "type",
        match d.severity {
          Severity::Error => DiagnosticSeverity::ERROR,
          Severity::Warning => DiagnosticSeverity::WARNING,
        },
        d.message.clone(),
      ),
    };
    out.push(Diagnostic {
      range,
      severity: Some(severity),
      code: Some(NumberOrString::String(diag_code.to_owned())),
      source: Some(SOURCE.to_owned()),
      message,
      related_information: related(ws, file, &d.related),
      ..Diagnostic::default()
    });
  }

  // Target metadata, compatibility, and ZK privacy taint diagnostics.
  collect_target_diagnostics(model, &name, &entry.analysis, &profile, &mut out);

  // Error-tolerant undefined-symbol pass: reports undefined names even inside
  // syntax-broken forms (e.g. an unclosed `(`) and catches 2nd/3rd undefined
  // symbols after `lower()` stopped at the first error in a module.
  out.extend(unresolved_ref_diagnostics(ws, file, &covered_resolution));
  out.extend(lints::lints(ws, file, s.config.lints));
  for run_diag in s.runs.get(&f.uri) {
    let already_reported = out.iter().any(|existing| {
      existing.severity == Some(DiagnosticSeverity::ERROR) && ranges_overlap(&existing.range, &run_diag.range)
    });
    if !already_reported {
      out.push(run_diag);
    }
  }
  out.sort_by_key(|d| (d.range.start.line, d.range.start.character));
  out
}

fn collect_target_diagnostics(
  model: &crate::model::FileModel,
  name: &str,
  analysis: &kda_pact_repl::check::Analysis,
  profile: &kda_pact_target::TargetProfile,
  out: &mut Vec<Diagnostic>,
) {
  let mut push = |fallback: &kda_pact_ir::Span, target_diags: Vec<TargetDiagnostic>| {
    for td in target_diags {
      if let Some(span) = &td.span
        && !span.source.as_str().is_empty()
        && span.source.as_str() != name
      {
        continue;
      }
      out.push(target_diagnostic_to_lsp(model, fallback, &td));
    }
  };
  for analyzed in &analysis.modules {
    match &analyzed.data {
      ModuleData::Module(module) => {
        let (meta, mut target_diags) = parse_module_meta(module);
        target_diags.extend(check_target(TargetItem::Module(module, &meta), profile));
        push(&module.span, target_diags);
      },
      ModuleData::Interface(interface) => {
        push(&interface.span, check_target(TargetItem::Interface(interface), profile));
      },
    }
  }
  for (span, extended) in &analysis.forms {
    push(span, check_target(TargetItem::Form(extended, span), profile));
  }
}

fn target_diagnostic_to_lsp(
  model: &crate::model::FileModel,
  fallback_span: &kda_pact_ir::Span,
  td: &TargetDiagnostic,
) -> Diagnostic {
  let span = td.span.as_ref().unwrap_or(fallback_span);
  let range = lsp_types::Range {
    start: model.lines.line_col_position(&model.text, span.start),
    end: model.lines.line_col_position(&model.text, span.end),
  };
  let severity = match td.severity {
    kda_pact_target::DiagnosticSeverity::Error => DiagnosticSeverity::ERROR,
    kda_pact_target::DiagnosticSeverity::Warning => DiagnosticSeverity::WARNING,
    kda_pact_target::DiagnosticSeverity::Info => DiagnosticSeverity::INFORMATION,
  };
  let message = match &td.hint {
    Some(hint) => format!("{}\nhint: {hint}", td.message),
    None => td.message.clone(),
  };
  let data = td
    .wrappable_value
    .then(|| serde_json::json!({ "zkDiscloseWrappable": true }));
  Diagnostic {
    range,
    severity: Some(severity),
    code: Some(NumberOrString::String(td.code.to_owned())),
    source: Some(SOURCE.to_owned()),
    message,
    data,
    ..Diagnostic::default()
  }
}

fn format_lowering_error(ws: &Workspace, file: FileId, offset: u32, kind: &LowerErrorKind, fallback: &str) -> String {
  match kind {
    LowerErrorKind::UnboundTermVariable(name) => format_unbound_symbol(ws, file, offset, name),
    LowerErrorKind::UnboundTypeVariable(name) => format_unbound_type(ws, file, offset, name),
    LowerErrorKind::NoSuchModuleMember(module, member) => {
      let mod_name = to_mod_name(module);
      format_no_such_member(ws, file, &mod_name, member)
    },
    LowerErrorKind::InvalidImports(module, members) => {
      let mod_name = to_mod_name(module);
      if let [only] = members.as_slice() {
        format_no_such_member(ws, file, &mod_name, only)
      } else {
        let list: Vec<&str> = members.iter().map(|m| &**m).collect();
        format!("Module `{module}` has no members: {}", list.join(", "))
      }
    },
    LowerErrorKind::NotImplemented {
      module,
      interface,
      member,
    } => format!("Module `{module}` does not implement `{member}` from interface `{interface}`"),
    LowerErrorKind::InvalidManagedArg(arg) => {
      format!("Invalid `@managed` argument `{arg}`: no parameter with this name")
    },
    LowerErrorKind::EmptyBindingBody => "Binding expression requires a body".to_owned(),
    LowerErrorKind::DuplicateDefinition(q) => format!("Duplicate definition `{q}`"),
    LowerErrorKind::RecursionDetected(m, names) => {
      let list: Vec<&str> = names.iter().map(|n| &**n).collect();
      format!(
        "Recursion is not allowed in Pact: cycle in `{m}` involving {}",
        list.join(", ")
      )
    },
    _ => fallback.to_owned(),
  }
}

fn format_unbound_symbol(ws: &Workspace, file: FileId, offset: u32, name: &str) -> String {
  let mut msg = format!("Undefined symbol `{name}`");
  let providers: Vec<String> = modules_with(ws, name)
    .into_iter()
    .map(|(f, m)| ws.module_decl(f, m).name.to_string())
    .take(2)
    .collect();
  if !providers.is_empty() {
    let mods = providers
      .iter()
      .map(|m| format!("`{m}`"))
      .collect::<Vec<_>>()
      .join(" or ");
    let _ = write!(msg, "; defined in {mods} (use Quick Fix to import)");
    return msg;
  }
  let scope = names_in_scope(ws, file, offset);
  let suggestions = closest(name, scope.iter().map(String::as_str));
  if !suggestions.is_empty() {
    let joined = suggestions
      .iter()
      .map(|s| format!("`{s}`"))
      .collect::<Vec<_>>()
      .join(", ");
    let _ = write!(msg, "; did you mean {joined}?");
  }
  msg
}

fn format_unbound_type(ws: &Workspace, file: FileId, offset: u32, name: &str) -> String {
  let mut msg = format!("Unknown schema or type `{name}`");
  let mut candidates = names_in_scope(ws, file, offset);
  for prim in [
    "integer", "decimal", "string", "bool", "time", "guard", "keyset", "unit", "list", "object",
  ] {
    candidates.push(prim.to_owned());
  }
  let suggestions = closest(name, candidates.iter().map(String::as_str));
  if !suggestions.is_empty() {
    let joined = suggestions
      .iter()
      .map(|s| format!("`{s}`"))
      .collect::<Vec<_>>()
      .join(", ");
    let _ = write!(msg, "; did you mean {joined}?");
  }
  msg
}

fn format_no_such_member(ws: &Workspace, file: FileId, module: &ModName, member: &str) -> String {
  let mut msg = format!("Module `{module}` has no member `{member}`");
  if let Some((f, m)) = ws.find_module(file, module) {
    let members: Vec<&str> = ws
      .module_decl(f, m)
      .defs
      .clone()
      .map(|d| ws.def(f, d).name.as_str())
      .collect();
    let suggestions = closest(member, members.into_iter());
    if !suggestions.is_empty() {
      let joined = suggestions
        .iter()
        .map(|s| format!("`{s}`"))
        .collect::<Vec<_>>()
        .join(", ");
      let _ = write!(msg, "; did you mean {joined}?");
    }
  }
  msg
}

fn to_mod_name(module: &kda_pact_value::ModuleName) -> ModName {
  ModName {
    namespace: module.namespace.as_ref().map(|ns| (*ns.0).to_owned()),
    name: (*module.name).to_owned(),
  }
}

fn unresolved_ref_diagnostics(ws: &Workspace, file: FileId, covered: &[lsp_types::Range]) -> Vec<Diagnostic> {
  let model = ws.model(file);
  let mut out = Vec::new();
  for r in &model.refs {
    if ws.resolve(file, r).is_some() {
      continue;
    }
    let range = model.range(&r.span);
    if covered.iter().any(|c| ranges_overlap(c, &range)) {
      continue;
    }
    let text = model.slice(&r.span);
    if text.is_empty() {
      continue;
    }
    match &r.target {
      Target::Global { owner } => {
        if ws.has_unresolved_import_for(file, *owner, text, r.span.start) {
          continue;
        }
        out.push(Diagnostic {
          range,
          severity: Some(DiagnosticSeverity::ERROR),
          code: Some(NumberOrString::String(code::UNBOUND.to_owned())),
          source: Some(SOURCE.to_owned()),
          message: format_unbound_symbol(ws, file, r.span.start, text),
          ..Diagnostic::default()
        });
      },
      Target::Member(m) => {
        if ws.find_module(file, m).is_none() {
          continue;
        }
        // Guard against `ns.mod` where `ns` happens to share a name with an un-namespaced module.
        if m.namespace.is_none()
          && ws
            .all_modules()
            .any(|(f, mi)| ws.module_decl(f, mi).name.namespace.as_deref() == Some(m.name.as_str()))
        {
          continue;
        }
        out.push(Diagnostic {
          range,
          severity: Some(DiagnosticSeverity::ERROR),
          code: Some(NumberOrString::String(code::NO_SUCH_MEMBER.to_owned())),
          source: Some(SOURCE.to_owned()),
          message: format_no_such_member(ws, file, m, text),
          ..Diagnostic::default()
        });
      },
      Target::Dynamic(local_idx) => {
        let Some(local) = model.locals.get(*local_idx as usize) else {
          continue;
        };
        if local.interfaces.is_empty() || !local.interfaces.iter().all(|i| ws.find_module(file, i).is_some()) {
          continue;
        }
        let message = if let [only] = local.interfaces.as_slice() {
          format_no_such_member(ws, file, only, text)
        } else {
          let ifaces = local
            .interfaces
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
          format!("Interfaces `{ifaces}` have no member `{text}`")
        };
        out.push(Diagnostic {
          range,
          severity: Some(DiagnosticSeverity::ERROR),
          code: Some(NumberOrString::String(code::NO_SUCH_MEMBER.to_owned())),
          source: Some(SOURCE.to_owned()),
          message,
          ..Diagnostic::default()
        });
      },
      Target::Local(_) | Target::Def(_) | Target::Native | Target::TypeName | Target::Namespace | Target::Module(_) => {
      },
    }
  }
  out
}

fn ranges_overlap(a: &lsp_types::Range, b: &lsp_types::Range) -> bool {
  a.start < b.end && b.start < a.end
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

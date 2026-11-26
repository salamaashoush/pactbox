//! Code lenses: how many references each module and definition has, and
//! "Run" on a REPL script, on each of its transactions and on each
//! expectation (`kda_pact_repl::select` finds them). Running is the
//! `pact.run` command: the script runs in-process in a fresh REPL
//! session, the whole of it or only the unit at a line with the forms
//! before it as setup; the failures become diagnostics until the
//! document changes, and a summary is shown.
//!
//! "Verify" on a module with `@model` annotations is the `pact.verify`
//! command: a session loads the module as a script of the workspace that
//! `load`s its file sets it up (or the file alone when none does),
//! `kda-pact-verify` checks it, and each failure becomes a diagnostic with
//! the counterexample beside it.

use kda_pact_repl::ReplConfig;
use kda_pact_repl::select::{TestSelector, UnitKind, UnitOutcome, list_tests, run_file_selected};
use kda_pact_repl::test_runner::{FileReport, FileStatus, run_file};
use lsp_types::{
  CodeLens, CodeLensParams, Command, Diagnostic, DiagnosticSeverity, ExecuteCommandParams, MessageType, NumberOrString,
  Position, ShowMessageParams,
};
use serde_json::{Value, json};

use crate::diagnostics::{SOURCE, code};
use crate::model::FileModel;
use crate::navigation::declaration;
use crate::navigation::load_target;
use crate::server::{RUN_COMMAND, SHOW_REFERENCES_COMMAND, Snapshot, VERIFY_COMMAND};
use crate::workspace::FileId;

fn reference_lens(model: &FileModel, uri: &lsp_types::Uri, span: &crate::model::Span) -> CodeLens {
  CodeLens {
    range: model.range(span),
    command: None,
    data: Some(json!({"uri": uri.as_str(), "offset": span.start})),
  }
}

fn run_lens(
  model: &FileModel,
  uri: &lsp_types::Uri,
  span: &crate::model::Span,
  title: String,
  line: Option<u32>,
) -> CodeLens {
  let mut arguments = vec![Value::String(uri.as_str().to_owned())];
  if let Some(line) = line {
    arguments.push(json!(line));
  }
  CodeLens {
    range: model.range(span),
    command: Some(Command {
      title,
      command: RUN_COMMAND.to_owned(),
      arguments: Some(arguments),
    }),
    data: None,
  }
}

pub(crate) fn lenses(s: &Snapshot, p: &CodeLensParams) -> Option<Vec<CodeLens>> {
  let ws = &s.ws;
  let file = ws.lookup(&p.text_document.uri)?;
  let f = ws.file(file);
  let model = &f.model;
  let mut out = Vec::new();
  if s.config.code_lens.references {
    for m in &model.modules {
      out.push(reference_lens(model, &f.uri, &m.name_span));
    }
    for d in &model.defs {
      out.push(reference_lens(model, &f.uri, &d.name_span));
    }
  }
  if s.config.code_lens.run && f.path.is_some() {
    for m in model.modules.iter().filter(|m| m.has_models && !m.interface) {
      out.push(CodeLens {
        range: model.range(&m.name_span),
        command: Some(Command {
          title: "Verify".to_owned(),
          command: VERIFY_COMMAND.to_owned(),
          arguments: Some(vec![json!(f.uri.as_str()), json!(m.name.to_string())]),
        }),
        data: None,
      });
    }
  }
  if s.config.code_lens.run && model.script && f.path.is_some() {
    let start = 0..0;
    out.push(run_lens(model, &f.uri, &start, "Run file".to_owned(), None));
    for unit in list_tests(&f.name(), &model.text) {
      let line = model.lines.position(&model.text, unit.bytes.start).line;
      let title = match unit.kind {
        UnitKind::Transaction => "Run transaction",
        _ => "Run test",
      };
      out.push(run_lens(model, &f.uri, &unit.bytes, title.to_owned(), Some(line)));
    }
  }
  Some(out)
}

/// Counts the references of the symbol a lens is on.
pub(crate) fn resolve(s: &Snapshot, lens: &CodeLens) -> CodeLens {
  let mut lens = lens.clone();
  let ws = &s.ws;
  let found = lens.data.as_ref().and_then(|data| {
    let uri: lsp_types::Uri = data.get("uri")?.as_str()?.parse().ok()?;
    let offset = u32::try_from(data.get("offset")?.as_u64()?).ok()?;
    let file = ws.lookup(&uri)?;
    let symbol = ws.symbol_at(file, offset)?;
    Some((uri, symbol))
  });
  let Some((uri, symbol)) = found else {
    return lens;
  };
  let refs = ws.references(symbol, false);
  let locations: Vec<lsp_types::Location> = refs
    .iter()
    .map(|(f, span)| lsp_types::Location {
      uri: ws.file(*f).uri.clone(),
      range: ws.model(*f).range(span),
    })
    .collect();
  let at = declaration(ws, symbol).map_or(lens.range.start, |(f, span)| ws.model(f).range(&span).start);
  lens.command = Some(Command {
    title: match refs.len() {
      1 => "1 reference".to_owned(),
      n => format!("{n} references"),
    },
    command: SHOW_REFERENCES_COMMAND.to_owned(),
    arguments: Some(vec![json!(uri.as_str()), json!(at), json!(locations)]),
  });
  lens
}

pub(crate) struct Executed {
  pub(crate) result: Value,
  pub(crate) message: ShowMessageParams,
}

fn position(model: &FileModel, at: kda_pact_ir::LineCol) -> Position {
  model.lines.line_col_position(&model.text, at)
}

fn run_diagnostic(model: &FileModel, span: &kda_pact_ir::Span, message: String, code: &str) -> Diagnostic {
  Diagnostic {
    range: lsp_types::Range::new(position(model, span.start), position(model, span.end)),
    severity: Some(DiagnosticSeverity::ERROR),
    code: Some(NumberOrString::String(code.to_owned())),
    source: Some(SOURCE.to_owned()),
    message,
    ..Diagnostic::default()
  }
}

/// The failures of a run as diagnostics of the script `path`.
fn run_diagnostics(model: &FileModel, path: &str, report: &FileReport) -> Vec<Diagnostic> {
  let own = |span: &kda_pact_ir::Span| span.source.as_str() == path;
  let mut out = Vec::new();
  for r in report.failures() {
    if own(&r.location)
      && let kda_pact_repl::TestOutcome::Failed(why) = &r.outcome
    {
      out.push(run_diagnostic(
        model,
        &r.location,
        format!("{} failed: {why}", r.name),
        code::TEST_FAILED,
      ));
    }
  }
  if let (FileStatus::Error(e) | FileStatus::Panicked(e), Some(span)) = (&report.status, &report.error_span)
    && own(span)
  {
    out.push(run_diagnostic(model, span, e.trim_end().to_owned(), code::TEST_FAILED));
  }
  out
}

fn file_error(report: &FileReport) -> Option<String> {
  match &report.status {
    FileStatus::Error(e) | FileStatus::Panicked(e) => Some(e.clone()),
    FileStatus::Passed | FileStatus::Failed => None,
  }
}

/// `pact.run` and `pact.verify`.
pub(crate) fn execute(s: &Snapshot, p: &ExecuteCommandParams) -> Result<Executed, String> {
  match p.command.as_str() {
    RUN_COMMAND => run(s, p),
    VERIFY_COMMAND => verify(s, p),
    other => Err(format!("unknown command {other}")),
  }
}

/// The script that sets up the module of `file`: the first workspace
/// script, by path, that `load`s it.
fn setup_script(ws: &crate::workspace::Workspace, file: FileId) -> Option<std::path::PathBuf> {
  let target = ws.file(file).path.as_ref()?;
  let mut scripts: Vec<std::path::PathBuf> = ws
    .files()
    .filter(|(id, f)| f.model.script && f.model.loads.iter().any(|(_, p)| load_target(ws, *id, p) == *target))
    .filter_map(|(_, f)| f.path.clone())
    .collect();
  scripts.sort();
  scripts.into_iter().next()
}

/// `pact.verify uri module`.
fn verify(s: &Snapshot, p: &ExecuteCommandParams) -> Result<Executed, String> {
  let (Some(uri), Some(module)) = (
    p.arguments
      .first()
      .and_then(Value::as_str)
      .and_then(|u| u.parse::<lsp_types::Uri>().ok()),
    p.arguments.get(1).and_then(Value::as_str),
  ) else {
    return Err("pact.verify takes the URI of a file and a module name".to_owned());
  };
  let name = kda_pact_value::ModuleName::parse(module).ok_or("not a module name")?;
  let ws = &s.ws;
  let file = ws.lookup(&uri).ok_or("the file is not in the workspace")?;
  let f = ws.file(file);
  let path = f.path.clone().ok_or("only a file on disk can be verified")?;
  let mut repl = kda_pact_repl::Repl::new(ReplConfig::default(), kda_pact_repl::Discard);
  let loaded = match setup_script(ws, file) {
    Some(script) => repl.run_file(&script.to_string_lossy()).map(|()| script),
    None => repl.load(&path.to_string_lossy()).map(|()| path.clone()),
  };
  let setup = loaded.map_err(|e| format!("loading {module} failed: {}", e.to_string().trim_end()))?;
  let report = repl
    .verify(&name, &s.config.verify.options())
    .ok_or_else(|| format!("{} does not load {module}", setup.display()))?;
  let own = path.to_string_lossy();
  let model = &f.model;
  let diagnostics: Vec<Diagnostic> = report
    .lines
    .iter()
    .filter_map(|line| {
      let span = line.span.as_ref().filter(|s| s.source.as_str() == own)?;
      let (headline, detail) = line.text.split_once('\n').unwrap_or((&line.text, ""));
      let range = lsp_types::Range::new(position(model, span.start), position(model, span.end));
      Some(Diagnostic {
        range,
        severity: Some(match line.kind {
          kda_pact_verify::LineKind::Failure => DiagnosticSeverity::ERROR,
          kda_pact_verify::LineKind::Warning => DiagnosticSeverity::WARNING,
        }),
        code: Some(NumberOrString::String(code::VERIFICATION.to_owned())),
        source: Some(SOURCE.to_owned()),
        message: headline.to_owned(),
        related_information: (!detail.trim().is_empty()).then(|| {
          vec![lsp_types::DiagnosticRelatedInformation {
            location: lsp_types::Location {
              uri: uri.clone(),
              range,
            },
            message: detail.trim_end().to_owned(),
          }]
        }),
        ..Diagnostic::default()
      })
    })
    .collect();
  let failures = diagnostics.len();
  let checks: Vec<Value> = report
    .checks
    .iter()
    .map(|check| {
      let message = report
        .lines
        .iter()
        .find(|l| l.span.as_ref() == Some(&check.span))
        .map(|l| l.text.as_str());
      let range = (check.span.source.as_str() == own)
        .then(|| lsp_types::Range::new(position(model, check.span.start), position(model, check.span.end)));
      json!({
        "function": &*check.function,
        "kind": check_kind(check.kind),
        "verdict": verdict(&check.verdict),
        "detail": verdict_detail(&check.verdict),
        "message": message,
        "range": range,
      })
    })
    .collect();
  s.runs.set(&uri, diagnostics);
  let (typ, text) = if report.failed() {
    (MessageType::ERROR, report.summary())
  } else {
    (MessageType::INFO, report.summary())
  };
  Ok(Executed {
    result: json!({
      "module": module,
      "failed": report.failed(),
      "failures": failures,
      "summary": report.summary(),
      "checks": checks,
    }),
    message: ShowMessageParams { typ, message: text },
  })
}

fn check_kind(kind: kda_pact_verify::CheckKind) -> &'static str {
  match kind {
    kda_pact_verify::CheckKind::Property => "property",
    kda_pact_verify::CheckKind::SucceedsWhen => "succeeds-when",
    kda_pact_verify::CheckKind::FailsWhen => "fails-when",
    kda_pact_verify::CheckKind::Invariant => "invariant",
  }
}

fn verdict(v: &kda_pact_verify::Verdict) -> &'static str {
  use kda_pact_verify::Verdict;
  match v {
    Verdict::Verified => "verified",
    Verdict::Falsified { .. } => "falsified",
    Verdict::Vacuous => "vacuous",
    Verdict::InvalidProperty => "invalid-property",
    Verdict::Unknown(_) => "unknown",
    Verdict::Unsupported(_) => "unsupported",
  }
}

/// The reason behind a verdict, or how a counterexample replayed.
fn verdict_detail(v: &kda_pact_verify::Verdict) -> Option<String> {
  use kda_pact_verify::{Replay, Verdict};
  match v {
    Verdict::Falsified {
      replay: Replay::Confirmed,
    } => Some("counterexample confirmed by the evaluator".to_owned()),
    Verdict::Falsified {
      replay: Replay::Diverged(reason),
    } => Some(format!("counterexample not reproduced by the evaluator: {reason}")),
    Verdict::Unknown(reason) | Verdict::Unsupported(reason) => Some(reason.clone()),
    Verdict::Falsified {
      replay: Replay::Skipped,
    }
    | Verdict::Verified
    | Verdict::Vacuous
    | Verdict::InvalidProperty => None,
  }
}

/// `pact.run uri [line]`: runs the script as saved, the whole of it, or
/// with a zero-based line the transaction or expectation there.
fn run(s: &Snapshot, p: &ExecuteCommandParams) -> Result<Executed, String> {
  let uri: lsp_types::Uri = p
    .arguments
    .first()
    .and_then(Value::as_str)
    .and_then(|u| u.parse().ok())
    .ok_or("pact.run takes the URI of a script")?;
  let line = p
    .arguments
    .get(1)
    .and_then(Value::as_u64)
    .and_then(|l| u32::try_from(l).ok());
  let ws = &s.ws;
  let file: FileId = ws.lookup(&uri).ok_or("the script is not in the workspace")?;
  let f = ws.file(file);
  let path = f.path.clone().ok_or("only a script on disk can run")?;
  let name = path.to_string_lossy().into_owned();
  let short = path
    .file_name()
    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
  match line {
    None => {
      let report = run_file(&path, ReplConfig::default());
      s.runs.set(&uri, run_diagnostics(&f.model, &name, &report));
      let passed = report.passed_count();
      let failed = report.results.len() - passed;
      let error = file_error(&report);
      let (typ, text) = match &error {
        Some(e) => (
          MessageType::ERROR,
          format!("{short}: {}", e.lines().next().unwrap_or_default()),
        ),
        None if failed > 0 => (MessageType::ERROR, format!("{short}: {passed} passed, {failed} failed")),
        None => (MessageType::INFO, format!("{short}: {passed} passed")),
      };
      Ok(Executed {
        result: json!({"passed": passed, "failed": failed, "error": error}),
        message: ShowMessageParams { typ, message: text },
      })
    },
    Some(line) => {
      let report =
        run_file_selected(&path, &[TestSelector::Line(line + 1)], ReplConfig::default()).map_err(|e| e.to_string())?;
      s.runs.set(&uri, run_diagnostics(&f.model, &name, &report.file));
      let unit = &report.units[0];
      let label = unit.unit.path.as_deref().unwrap_or(unit.unit.kind.as_str());
      let (typ, text, status) = match &unit.outcome {
        UnitOutcome::Passed => (MessageType::INFO, format!("{label}: passed"), "passed"),
        UnitOutcome::Failed(f) => (MessageType::ERROR, format!("{label}: {}", f.join("; ")), "failed"),
        UnitOutcome::Error(e) => (
          MessageType::ERROR,
          format!("{label}: {}", e.lines().next().unwrap_or_default()),
          "error",
        ),
      };
      Ok(Executed {
        result: json!({"unit": unit.unit.path, "status": status}),
        message: ShowMessageParams { typ, message: text },
      })
    },
  }
}

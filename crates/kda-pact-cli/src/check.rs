//! `pact check`: every syntax error, shadowed native, type error, and
//! target/privacy diagnostic in each file, nothing run.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use kda_pact_packages::PackageHost;
use kda_pact_project::{MANIFEST, Manifest, find_root};
use kda_pact_repl::check::{
  CheckOptions, Diagnostic, Disk, Host, Severity, ZkStdlibMode, analyze, analyze_with_target,
};
use kda_pact_repl::test_runner;
use kda_pact_syntax::Entry;
use kda_pact_target::{DiagnosticSeverity, TargetDiagnostic, TargetId, module_uses_zk};
use serde_json::json;

use crate::extended_check::{analyze_extended, analyze_extended_parsed, parse_and_detect_extended};
use crate::style::Style;

#[derive(Args)]
pub(crate) struct CheckArgs {
  /// Files or directories to check; `.pact` files as programs, others as
  /// REPL scripts.
  #[arg(default_value = ".")]
  paths: Vec<PathBuf>,

  /// Compilation target (`kadena`, `kadena-zk`, `midnight`, `zk-circuit`).
  /// Defaults to `[project].target` in `pact.toml`, or `kadena`.
  #[arg(long, value_name = "ID")]
  target: Option<String>,

  /// Require strict Pact 5.4.1 syntax (disable extended types and syntax sugars).
  #[arg(long)]
  strict: bool,

  /// Report format.
  #[arg(long, value_enum, default_value_t = Format::Human)]
  format: Format,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
  /// `path:line:col: severity: message`, lines and columns from 1.
  Human,
  Json,
}

struct FileReport {
  path: String,
  diagnostics: Vec<Diagnostic>,
  target_diagnostics: Vec<TargetDiagnostic>,
}

/// Reads the nearest `pact.toml` manifest, if any.
pub(crate) fn project_manifest() -> Option<Manifest> {
  let cwd = std::env::current_dir().ok()?;
  let root = find_root(&cwd)?;
  let path = root.join(MANIFEST);
  let text = std::fs::read_to_string(&path).ok()?;
  Manifest::parse(&path.display().to_string(), &text).ok()
}

/// Reads `[project].target` from the nearest `pact.toml`, if any.
pub(crate) fn project_default_target() -> Option<TargetId> {
  Some(project_manifest()?.project?.target)
}

fn resolve_target(explicit: Option<&str>) -> TargetId {
  explicit
    .map(TargetId::new)
    .or_else(project_default_target)
    .unwrap_or_else(TargetId::kadena)
}

fn check_file(
  name: String,
  text: &str,
  entry: Entry,
  host: &dyn Host,
  target: &TargetId,
  check_opts: &CheckOptions,
  strict: bool,
) -> FileReport {
  let is_non_default_target = target.as_str() != TargetId::KADENA;
  if !strict && is_non_default_target {
    let (_, result) = analyze_extended(&name, text, host, target, ZkStdlibMode::Auto);
    return FileReport {
      path: name,
      diagnostics: result.analysis.diagnostics,
      target_diagnostics: result.target_diagnostics,
    };
  }
  if !strict {
    let (parsed, uses_extended) = parse_and_detect_extended(text, entry);
    if uses_extended {
      let result = analyze_extended_parsed(&name, text, &parsed, host, target, ZkStdlibMode::Auto);
      return FileReport {
        path: name,
        diagnostics: result.analysis.diagnostics,
        target_diagnostics: result.target_diagnostics,
      };
    }
  }
  if is_non_default_target || module_uses_zk(text) {
    let result = analyze_with_target(&name, text, host, None, check_opts);
    FileReport {
      path: name,
      diagnostics: result.analysis.diagnostics,
      target_diagnostics: result.target_diagnostics,
    }
  } else {
    FileReport {
      path: name.clone(),
      diagnostics: analyze(&name, text, host).diagnostics,
      target_diagnostics: Vec::new(),
    }
  }
}

pub(crate) fn run(args: &CheckArgs, style: Style) -> ExitCode {
  let files = match test_runner::discover(&args.paths, &["pact", "repl"]) {
    Ok(f) => f,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let packages = match crate::package::locked_here().map(|r| PackageHost::new(&r)).transpose() {
    Ok(p) => p,
    Err(e) => {
      eprintln!("pact: packages: {e}");
      None
    },
  };
  let host: &dyn Host = packages.as_ref().map_or(&Disk, |p| p);
  let target = resolve_target(args.target.as_deref());
  let check_opts = CheckOptions::for_target(target.clone()).with_zk_stdlib_mode(ZkStdlibMode::Auto);

  let mut reports = Vec::with_capacity(files.len());
  let mut unreadable = false;
  for file in &files {
    let name = file.to_string_lossy().into_owned();
    let entry = if file.extension().is_some_and(|e| e == "repl") {
      Entry::Repl
    } else {
      Entry::Program
    };
    match std::fs::read_to_string(file) {
      Ok(text) => reports.push(check_file(name, &text, entry, host, &target, &check_opts, args.strict)),
      Err(e) => {
        eprintln!("pact: {name}: {e}");
        unreadable = true;
      },
    }
  }

  let mut errors = 0usize;
  let mut warnings = 0usize;
  for report in &reports {
    for d in &report.diagnostics {
      match d.severity {
        Severity::Error => errors += 1,
        Severity::Warning => warnings += 1,
      }
    }
    for d in &report.target_diagnostics {
      match d.severity {
        DiagnosticSeverity::Error => errors += 1,
        DiagnosticSeverity::Warning => warnings += 1,
        DiagnosticSeverity::Info => {},
      }
    }
  }

  match args.format {
    Format::Human => {
      for report in &reports {
        for d in &report.diagnostics {
          crate::outln!("{}", human(&report.path, d, style));
        }
        for d in &report.target_diagnostics {
          crate::outln!("{}", format_target_diagnostic(&report.path, d, style));
        }
      }
      if errors + warnings > 0 {
        eprintln!(
          "{} error{}, {warnings} warning{}",
          errors,
          plural(errors),
          plural(warnings)
        );
      }
    },
    Format::Json => crate::outln!("{}", to_json(&reports, errors, warnings)),
  }
  if errors > 0 || unreadable {
    ExitCode::FAILURE
  } else {
    ExitCode::SUCCESS
  }
}

fn plural(n: usize) -> &'static str {
  if n == 1 { "" } else { "s" }
}

pub(crate) fn human(path: &str, d: &Diagnostic, style: Style) -> String {
  let severity = match d.severity {
    Severity::Error => style.fail(d.severity.as_str()),
    Severity::Warning => style.warn(d.severity.as_str()),
  };
  // A message over several lines continues indented under its location.
  let message = d.message.replace('\n', "\n  ");
  format!(
    "{path}:{}:{}: {severity}: {message}",
    d.span.start.line + 1,
    d.span.start.col + 1
  )
}

/// Renders a [`TargetDiagnostic`] with span, severity, diagnostic code,
/// message, and optional remediation hint.
pub(crate) fn format_target_diagnostic(fallback_path: &str, d: &TargetDiagnostic, style: Style) -> String {
  let severity = match d.severity {
    DiagnosticSeverity::Error => style.fail("error"),
    DiagnosticSeverity::Warning => style.warn("warning"),
    DiagnosticSeverity::Info => style.dim("info"),
  };
  let message = d.message.replace('\n', "\n  ");
  let loc = match &d.span {
    Some(span) => {
      let src = if span.source.as_str().is_empty() {
        fallback_path
      } else {
        span.source.as_str()
      };
      format!("{src}:{}:{}", span.start.line + 1, span.start.col + 1)
    },
    None => fallback_path.to_owned(),
  };
  match &d.hint {
    Some(hint) => format!("{loc}: {severity}[{}]: {message}\n  hint: {hint}", d.code),
    None => format!("{loc}: {severity}[{}]: {message}", d.code),
  }
}

/// Serializes a [`TargetDiagnostic`] to JSON using 1-based line/column spans.
pub(crate) fn target_diagnostic_to_json(d: &TargetDiagnostic) -> serde_json::Value {
  let (start, end) = match &d.span {
    Some(span) => (
      json!({ "line": span.start.line + 1, "col": span.start.col + 1 }),
      json!({ "line": span.end.line + 1, "col": span.end.col + 1 }),
    ),
    None => (serde_json::Value::Null, serde_json::Value::Null),
  };
  json!({
    "code": d.code,
    "severity": d.severity.to_string(),
    "message": d.message,
    "hint": d.hint,
    "start": start,
    "end": end,
  })
}

fn to_json(reports: &[FileReport], errors: usize, warnings: usize) -> serde_json::Value {
  let files: Vec<serde_json::Value> = reports
    .iter()
    .map(|report| {
      let mut diagnostics: Vec<serde_json::Value> = report
        .diagnostics
        .iter()
        .map(|d| {
          json!({
            "severity": d.severity.as_str(),
            "message": d.message,
            "start": { "line": d.span.start.line + 1, "col": d.span.start.col + 1 },
            "end": { "line": d.span.end.line + 1, "col": d.span.end.col + 1 },
          })
        })
        .collect();
      diagnostics.extend(report.target_diagnostics.iter().map(target_diagnostic_to_json));
      json!({ "path": report.path, "diagnostics": diagnostics })
    })
    .collect();
  json!({
    "files": files,
    "summary": { "files": reports.len(), "errors": errors, "warnings": warnings },
  })
}

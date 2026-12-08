//! `pact check`: every syntax error, shadowed native, type error, and
//! target/privacy diagnostic in each file, nothing run.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use pactbox_ir::LowerOptions;
use pactbox_packages::PackageHost;
use pactbox_project::{MANIFEST, Manifest, find_root};
use pactbox_repl::check::{CheckOptions, Diagnostic, Disk, Host, Severity, ZkStdlibMode, analyze, analyze_with_target};
use pactbox_repl::test_runner;
use pactbox_target::{DiagnosticSeverity, TargetDiagnostic, TargetId, module_uses_zk};
use serde_json::json;

use crate::style::Style;
use crate::ui;

#[derive(Args)]
pub(crate) struct CheckArgs {
  /// Files or directories to check; `.pact` files as programs, others as
  /// REPL scripts.
  #[arg(default_value = ".")]
  paths: Vec<PathBuf>,

  /// Compilation target (`kadena`, `kadena-zk`, `midnight`, `zk-circuit`),
  /// which opts into the extended language. Defaults to `[project].target`
  /// in `pact.toml`, or `kadena`; without either, or `[language]` in
  /// `pact.toml`, files are checked as Pact 5.
  #[arg(long, value_name = "ID")]
  target: Option<String>,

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

/// The target a command runs under and the language it parses: `--target`,
/// else `[project].target`, else `kadena`. Naming a target or choosing a
/// non-Kadena one opts into the extended language; otherwise `[language]`
/// decides, and without it the language is Pact 5's.
pub(crate) fn resolve_language(explicit: Option<&str>) -> (TargetId, LowerOptions) {
  let manifest = project_manifest();
  let target = explicit
    .map(TargetId::new)
    .or_else(|| {
      manifest
        .as_ref()
        .and_then(|m| m.project.as_ref())
        .map(|p| p.target.clone())
    })
    .unwrap_or_else(TargetId::kadena);
  let lower = if explicit.is_some() || target.as_str() != TargetId::KADENA {
    LowerOptions::extended()
  } else {
    manifest.as_ref().map_or_default(Manifest::lower_options)
  };
  (target, lower)
}

fn check_file(name: String, text: &str, host: &dyn Host, options: &CheckOptions) -> FileReport {
  if options.lower == LowerOptions::default() && options.target.as_str() == TargetId::KADENA && !module_uses_zk(text) {
    return FileReport {
      path: name.clone(),
      diagnostics: analyze(&name, text, host).diagnostics,
      target_diagnostics: Vec::new(),
    };
  }
  let result = analyze_with_target(&name, text, host, None, options);
  FileReport {
    path: name,
    diagnostics: result.analysis.diagnostics,
    target_diagnostics: result.target_diagnostics,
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
  let (target, lower) = resolve_language(args.target.as_deref());
  let check_opts = CheckOptions {
    lower,
    ..CheckOptions::for_target(target).with_zk_stdlib_mode(ZkStdlibMode::Auto)
  };

  let mut reports = Vec::with_capacity(files.len());
  let mut unreadable = false;
  for file in &files {
    let name = file.to_string_lossy().into_owned();
    match std::fs::read_to_string(file) {
      Ok(text) => reports.push(check_file(name, &text, host, &check_opts)),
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
      if style.is_rich_tty() {
        if errors + warnings == 0 {
          if !unreadable {
            crate::outln!("{}", ui::success("0 errors, 0 warnings"));
          }
        } else {
          let summary = format!(
            "{errors} error{}, {warnings} warning{}",
            plural(errors),
            plural(warnings)
          );
          if errors > 0 {
            crate::outln!("{}", ui::failure(&summary));
          } else {
            crate::outln!("{}", ui::warning(&summary));
          }
        }
      } else if errors + warnings > 0 {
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
  let code = style.cyan(&format!("[{}]", d.code));
  match &d.hint {
    Some(hint) => format!("{loc}: {severity}{code}: {message}\n  {} {hint}", style.cyan("hint:")),
    None => format!("{loc}: {severity}{code}: {message}"),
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

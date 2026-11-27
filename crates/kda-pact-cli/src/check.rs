//! `pact check`: every syntax error, shadowed native and type error in each
//! file, nothing run.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use kda_pact_packages::PackageHost;
use kda_pact_repl::check::{Diagnostic, Disk, Host, Severity, analyze};
use kda_pact_repl::test_runner;
use serde_json::json;

use crate::style::Style;

#[derive(Args)]
pub(crate) struct CheckArgs {
  /// Files or directories to check; `.pact` files as programs, others as
  /// REPL scripts.
  #[arg(default_value = ".")]
  paths: Vec<PathBuf>,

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
  let mut reports = Vec::with_capacity(files.len());
  let mut unreadable = false;
  for file in &files {
    let name = file.to_string_lossy().into_owned();
    match std::fs::read_to_string(file) {
      Ok(text) => {
        let diagnostics = analyze(&name, &text, host).diagnostics;
        reports.push((name, diagnostics));
      },
      Err(e) => {
        eprintln!("pact: {name}: {e}");
        unreadable = true;
      },
    }
  }
  let count = |s: Severity| {
    reports
      .iter()
      .flat_map(|(_, ds)| ds)
      .filter(|d| d.severity == s)
      .count()
  };
  let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
  match args.format {
    Format::Human => {
      for (path, ds) in &reports {
        for d in ds {
          crate::outln!("{}", human(path, d, style));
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

fn human(path: &str, d: &Diagnostic, style: Style) -> String {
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

fn to_json(reports: &[(String, Vec<Diagnostic>)], errors: usize, warnings: usize) -> serde_json::Value {
  let files: Vec<serde_json::Value> = reports
    .iter()
    .map(|(path, ds)| {
      let diagnostics: Vec<serde_json::Value> = ds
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
      json!({ "path": path, "diagnostics": diagnostics })
    })
    .collect();
  json!({
    "files": files,
    "summary": { "files": reports.len(), "errors": errors, "warnings": warnings },
  })
}

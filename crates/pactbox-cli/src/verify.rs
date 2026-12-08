//! `pact verify`: loads each file as `pact run` does, in a fresh session,
//! then checks the properties and invariants of its modules with
//! `pactbox-verify` and prints what failed in Pact 4's format, or every
//! check as JSON. A `.pact` file that a `.repl` script under the current
//! directory loads is set up by that script, as the editor sets it up.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use pactbox_ir::LineCol;
use pactbox_repl::{Discard, Repl};
use pactbox_value::ModuleName;
use pactbox_verify::{LineKind, SolverConfig, VerifyOptions, VerifyReport};
use serde_json::json;

use crate::SessionArgs;
use crate::style::Style;
use crate::ui;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Solver {
  Z3,
  Cvc5,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
  /// Pact 4's failure lines and a summary per module.
  Human,
  /// One object per module with every check.
  Json,
}

#[derive(Args)]
pub(crate) struct VerifyArgs {
  /// Scripts that load the modules to verify.
  #[arg(required = true)]
  files: Vec<PathBuf>,

  /// Verify only this module. Repeatable; by default every loaded module
  /// with `@model` annotations is verified.
  #[arg(short, long = "module", value_name = "NAME")]
  modules: Vec<String>,

  /// The SMT solver.
  #[arg(long, value_enum, default_value_t = Solver::Z3)]
  solver: Solver,

  /// The solver's executable, when it is not the solver's name on `PATH`.
  #[arg(long, value_name = "PATH")]
  solver_path: Option<PathBuf>,

  /// How long one check may take, in milliseconds.
  #[arg(long, value_name = "MS")]
  timeout: Option<u64>,

  /// Write every solver query to this directory as an SMT-LIB2 script.
  #[arg(long, value_name = "DIR")]
  smt_dir: Option<PathBuf>,

  /// Report counterexamples without running them in the evaluator.
  #[arg(long)]
  no_replay: bool,

  /// Report format.
  #[arg(long, value_enum, default_value_t = Format::Human)]
  format: Format,

  #[command(flatten)]
  session: SessionArgs,
}

impl VerifyArgs {
  fn options(&self) -> VerifyOptions {
    let mut solver = match self.solver {
      Solver::Z3 => SolverConfig::z3(),
      Solver::Cvc5 => SolverConfig::cvc5(),
    };
    if let Some(p) = &self.solver_path {
      solver.program.clone_from(p);
    }
    if let Some(t) = self.timeout {
      solver.timeout_ms = t;
    }
    VerifyOptions {
      solver,
      smt_dir: self.smt_dir.clone(),
      replay: !self.no_replay,
    }
  }
}

/// Whether the solver's executable exists, so a missing one is one clear
/// error rather than a failure on every check.
fn solver_found(options: &VerifyOptions) -> Result<(), String> {
  let program = &options.solver.program;
  let found = if program.components().count() > 1 {
    program.is_file()
  } else {
    std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
  };
  if found {
    Ok(())
  } else {
    Err(format!(
      "the solver `{}` was not found; install it or name it with --solver-path",
      program.display()
    ))
  }
}

/// The script that sets up a `.pact` file, if one under the current
/// directory loads it.
fn setup_script(file: &Path) -> std::io::Result<Option<PathBuf>> {
  if file.extension().is_none_or(|e| e != "pact") {
    return Ok(None);
  }
  pactbox_repl::setup::find_setup_script(file, Path::new("."))
}

/// A module's report with every check, as the editor's `pact.verify`
/// returns it, and the file and script it came from.
fn to_json(report: &VerifyReport, file: &Path, setup: Option<&Path>) -> serde_json::Value {
  let position = |at: LineCol| json!({ "line": at.line, "character": at.col });
  let checks: Vec<serde_json::Value> = report
    .check_summaries()
    .into_iter()
    .map(|check| {
      json!({
        "function": check.function,
        "kind": check.kind,
        "verdict": check.verdict,
        "detail": check.detail,
        "message": check.message,
        "counterexample": check.counterexample,
        "file": check.span.source.as_str(),
        "range": { "start": position(check.span.start), "end": position(check.span.end) },
      })
    })
    .collect();
  json!({
    "module": report.module.to_string(),
    "file": file.to_string_lossy(),
    "setup": setup.map(|s| s.to_string_lossy()),
    "failed": report.failed(),
    "failures": report.lines.iter().filter(|l| l.kind == LineKind::Failure).count(),
    "summary": report.summary(),
    "checks": checks,
  })
}

fn render_rich(report: &VerifyReport) {
  for l in &report.lines {
    let loc = match &l.span {
      Some(s) => ui::dim(&format!("{}:{}:{}:", s.source, s.start.line + 1, s.start.col)),
      None => ui::dim(":"),
    };
    let label = match l.kind {
      LineKind::Failure => ui::red("OutputFailure"),
      LineKind::Warning => ui::yellow("OutputWarning"),
    };
    crate::outln!("{loc}{label}: {}", l.text);
  }
  let summary = report.summary();
  if report.failed() {
    crate::outln!("{}", ui::failure(&ui::red(&summary)));
  } else {
    crate::outln!("{}", ui::success(&ui::green(&summary)));
  }
}

pub(crate) fn run(args: &VerifyArgs, style: Style) -> ExitCode {
  let options = args.options();
  if let Err(e) = solver_found(&options) {
    eprintln!("pact: {e}");
    return ExitCode::from(2);
  }
  let mut requested = Vec::new();
  for m in &args.modules {
    let Some(name) = ModuleName::parse(m) else {
      eprintln!("pact: `{m}` is not a module name");
      return ExitCode::from(2);
    };
    requested.push(name);
  }
  let mut found = vec![false; requested.len()];
  let mut load_failed = false;
  let mut failed = false;
  let mut reports = Vec::new();
  for file in &args.files {
    let setup = match setup_script(file) {
      Ok(s) => s,
      Err(e) => {
        eprintln!("pact: {e}");
        return ExitCode::from(2);
      },
    };
    let script = setup.as_deref().unwrap_or(file);
    let mut repl = Repl::new(args.session.config(false), Discard);
    if let Err(e) = repl.run_file(&script.to_string_lossy()) {
      eprintln!("{}", e.to_string().trim_end());
      eprintln!("{}", style.error("Load failed"));
      load_failed = true;
      continue;
    }
    let names = if requested.is_empty() {
      repl.modules_with_models()
    } else {
      requested.clone()
    };
    for name in names {
      let Some(report) = repl.verify(&name, &options) else {
        continue;
      };
      if let Some(i) = requested.iter().position(|r| *r == name) {
        found[i] = true;
      }
      failed |= report.failed();
      match args.format {
        Format::Human if style.is_rich_tty() => render_rich(&report),
        Format::Human => crate::out!("{}", report.render()),
        Format::Json => reports.push(to_json(&report, file, setup.as_deref())),
      }
    }
  }
  if args.format == Format::Json {
    crate::outln!("{}", serde_json::Value::Array(reports));
  }
  for (name, found) in requested.iter().zip(&found) {
    if !found {
      eprintln!("pact: no file loads the module {name}");
      load_failed = true;
    }
  }
  if load_failed {
    ExitCode::from(2)
  } else if failed {
    ExitCode::FAILURE
  } else {
    ExitCode::SUCCESS
  }
}

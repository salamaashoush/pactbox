//! `pact verify`: loads each file as `pact run` does, in a fresh session,
//! then checks the properties and invariants of its modules with
//! `kda-pact-verify` and prints what failed in Pact 4's format.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, ValueEnum};
use kda_pact_repl::{Discard, Repl};
use kda_pact_value::ModuleName;
use kda_pact_verify::{SolverConfig, VerifyOptions};

use crate::SessionArgs;
use crate::style::Style;

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Solver {
  Z3,
  Cvc5,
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
  for file in &args.files {
    let mut repl = Repl::new(args.session.config(false), Discard);
    if let Err(e) = repl.run_file(&file.to_string_lossy()) {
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
      crate::out!("{}", report.render());
    }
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

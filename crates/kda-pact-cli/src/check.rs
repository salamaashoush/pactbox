//! `pact check`: every syntax error in each file, nothing run.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use kda_pact_repl::check::syntax_errors;

use crate::style::Style;

#[derive(Args)]
pub(crate) struct CheckArgs {
  /// Files to check; `.pact` files as programs, others as REPL scripts.
  #[arg(required = true)]
  files: Vec<PathBuf>,
}

pub(crate) fn run(args: &CheckArgs, style: Style) -> ExitCode {
  let mut errors = 0usize;
  for file in &args.files {
    let name = file.to_string_lossy();
    let text = match std::fs::read_to_string(file) {
      Ok(t) => t,
      Err(e) => {
        eprintln!("pact: {name}: {e}");
        errors += 1;
        continue;
      },
    };
    for e in syntax_errors(&name, &text) {
      crate::out!("{}", style.out_error_block(&e));
      errors += 1;
    }
  }
  if errors == 0 {
    ExitCode::SUCCESS
  } else {
    eprintln!(
      "{}",
      style.error(&format!("{errors} error{}", if errors == 1 { "" } else { "s" }))
    );
    ExitCode::FAILURE
  }
}

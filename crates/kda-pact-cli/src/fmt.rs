//! `pact fmt`: formats `.pact` and `.repl` files in place, or standard
//! input to standard output.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Args;
use kda_pact_fmt::{FormatOptions, format};
use kda_pact_repl::test_runner;
use kda_pact_syntax::Entry;

use crate::style::Style;

#[derive(Args)]
pub(crate) struct FmtArgs {
  /// Files or directories to format; without any, standard input is
  /// formatted to standard output.
  paths: Vec<PathBuf>,

  /// Change nothing: list the files that are not formatted and fail if
  /// there are any.
  #[arg(long)]
  check: bool,

  /// The column limit lines are fitted to.
  #[arg(long, value_name = "N", default_value_t = FormatOptions::default().width)]
  width: usize,

  /// Read standard input as a REPL script rather than a program.
  #[arg(long)]
  repl: bool,
}

fn entry(path: &Path) -> Entry {
  if path.extension().is_some_and(|e| e == "repl") {
    Entry::Repl
  } else {
    Entry::Program
  }
}

pub(crate) fn run(args: &FmtArgs, style: Style) -> ExitCode {
  if args.paths.is_empty() {
    return stdin(args, style);
  }
  let files = match test_runner::discover(&args.paths, &["pact", "repl"]) {
    Ok(f) => f,
    Err(e) => {
      eprintln!("pact: {e}");
      return ExitCode::from(2);
    },
  };
  let mut failed = false;
  for file in &files {
    let name = file.display();
    let src = match std::fs::read_to_string(file) {
      Ok(s) => s,
      Err(e) => {
        eprintln!("pact: {name}: {e}");
        failed = true;
        continue;
      },
    };
    let options = FormatOptions {
      width: args.width,
      entry: entry(file),
      ..FormatOptions::default()
    };
    let formatted = match format(&src, &options) {
      Ok(f) => f,
      Err(e) => {
        eprintln!("{}", style.error(&format!("{name}:{e}")));
        failed = true;
        continue;
      },
    };
    if formatted == src {
      continue;
    }
    if args.check {
      crate::outln!("{name}");
      failed = true;
    } else if let Err(e) = std::fs::write(file, formatted) {
      eprintln!("pact: {name}: {e}");
      failed = true;
    }
  }
  if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn stdin(args: &FmtArgs, style: Style) -> ExitCode {
  let mut src = String::new();
  if let Err(e) = std::io::stdin().read_to_string(&mut src) {
    eprintln!("pact: standard input: {e}");
    return ExitCode::from(2);
  }
  let options = FormatOptions {
    width: args.width,
    entry: if args.repl { Entry::Repl } else { Entry::Program },
    ..FormatOptions::default()
  };
  match format(&src, &options) {
    Ok(formatted) if args.check => {
      if formatted == src {
        ExitCode::SUCCESS
      } else {
        crate::outln!("<stdin>");
        ExitCode::FAILURE
      }
    },
    Ok(formatted) => {
      crate::out!("{formatted}");
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("{}", style.error(&format!("<stdin>:{e}")));
      ExitCode::FAILURE
    },
  }
}

//! Prints a file formatted, until `pact fmt` exists.
//!
//! cargo run -p kda-pact-fmt --example fmt -- FILE [WIDTH]

use std::process::ExitCode;

use kda_pact_fmt::{FormatOptions, format};
use kda_pact_syntax::Entry;

fn main() -> ExitCode {
  let mut args = std::env::args().skip(1);
  let Some(path) = args.next() else {
    eprintln!("usage: fmt FILE [WIDTH]");
    return ExitCode::from(2);
  };
  let src = match std::fs::read_to_string(&path) {
    Ok(s) => s,
    Err(e) => {
      eprintln!("{path}: {e}");
      return ExitCode::from(2);
    },
  };
  let mut options = FormatOptions::default();
  if std::path::Path::new(&path).extension().is_some_and(|e| e == "repl") {
    options.entry = Entry::Repl;
  }
  if let Some(width) = args.next().and_then(|w| w.parse().ok()) {
    options.width = width;
  }
  match format(&src, &options) {
    Ok(out) => {
      print!("{out}");
      ExitCode::SUCCESS
    },
    Err(e) => {
      eprintln!("{path}:{e}");
      ExitCode::FAILURE
    },
  }
}

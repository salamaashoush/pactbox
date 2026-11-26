//! The prompt. Input whose only problem is a form still open at the end
//! continues on the next line; Ctrl-C drops the pending input and Ctrl-D
//! leaves. History lives in the user's data directory.

use std::path::PathBuf;
use std::process::ExitCode;

use kda_pact_repl::{Console, Repl, ReplConfig, ReplError, is_incomplete};
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

use crate::style::Style;

const PROMPT: &str = "pact> ";
const CONTINUE: &str = "....> ";

fn history_file() -> Option<PathBuf> {
  Some(dirs::data_dir()?.join("kadena-rs").join("pact_history"))
}

pub(crate) fn run(config: ReplConfig, style: Style) -> ExitCode {
  let mut editor = match DefaultEditor::new() {
    Ok(e) => e,
    Err(e) => {
      eprintln!("pact: cannot start the line editor: {e}");
      return ExitCode::FAILURE;
    },
  };
  let history = history_file();
  if let Some(h) = &history {
    // A missing history file is the first session, not an error.
    let _ = editor.load_history(h);
  }
  let mut repl = Repl::new(config, Console::Interactive);
  let mut pending = String::new();
  loop {
    let prompt = if pending.is_empty() { PROMPT } else { CONTINUE };
    match editor.readline(prompt) {
      Ok(line) => {
        if line.trim().is_empty() && pending.is_empty() {
          continue;
        }
        if !pending.is_empty() {
          pending.push('\n');
        }
        pending.push_str(&line);
        if is_incomplete(&pending) {
          continue;
        }
        let _ = editor.add_history_entry(pending.as_str());
        match repl.eval(&pending) {
          Ok(()) => {},
          Err(e @ (ReplError::Io { .. } | ReplError::Abort(_))) => crate::outln!("{e}"),
          Err(e) => crate::out!("{}", style.out_error_block(&e.to_string())),
        }
        pending.clear();
      },
      Err(ReadlineError::Interrupted) => pending.clear(),
      Err(ReadlineError::Eof) => break,
      Err(e) => {
        eprintln!("pact: {e}");
        break;
      },
    }
  }
  if let Some(h) = &history {
    if let Some(dir) = h.parent() {
      let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = editor.save_history(h) {
      eprintln!("pact: cannot save history to {}: {e}", h.display());
    }
  }
  ExitCode::SUCCESS
}

//! The prompt. Input whose only problem is a form still open at the end
//! continues on the next line; Ctrl-C drops the pending input and Ctrl-D
//! leaves. History lives in the user's data directory.
//!
//! Interactive `:commands` (`:target`, `:witness`, `:audit`, `:constraints`,
//! `:stats`, `:ledger`, `:zkir`, `:prove`, `:help`) dispatch directly to the
//! underlying multi-target REPL natives before form evaluation.

use std::path::PathBuf;
use std::process::ExitCode;

use kda_pact_repl::{Console, Repl, ReplConfig, ReplError, is_incomplete};
use kda_pact_target::TargetId;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

use crate::style::Style;

const CONTINUE: &str = "....> ";

fn history_file() -> Option<PathBuf> {
  Some(dirs::data_dir()?.join("kadena-rs").join("pact_history"))
}

fn prompt_for(target: &TargetId) -> String {
  if target.as_str() == TargetId::KADENA {
    "pact> ".to_owned()
  } else {
    format!("pact[{target}]> ")
  }
}

fn quote_pact_string(s: &str) -> String {
  let mut out = String::with_capacity(s.len().saturating_add(2));
  out.push('"');
  for ch in s.chars() {
    match ch {
      '\\' => out.push_str("\\\\"),
      '"' => out.push_str("\\\""),
      other => out.push(other),
    }
  }
  out.push('"');
  out
}

fn print_help() {
  crate::outln!("Interactive multi-target REPL commands:");
  crate::outln!("  :target [kadena|kadena-zk|midnight|zk-circuit]  Show or switch active target");
  crate::outln!("  :witness <name> <expr> | :witness {{...}} | :witness clear");
  crate::outln!("                                                  Set or clear private witnesses");
  crate::outln!("  :audit <module> [fn]                            Run privacy/uniqueness audit");
  crate::outln!("  :constraints <module> <fn>                      Show circuit constraints / ZKIR stats");
  crate::outln!("  :stats <module> <fn>                            Alias for :constraints");
  crate::outln!("  :ledger <module> [field]                        Inspect target ledger state");
  crate::outln!("  :zkir [on|off]                                  Enable or disable live ZKIR v3.2 checks");
  crate::outln!("  :prove [check|prove|prove-onchain|on|off]       Set Kadena ZK execution mode");
  crate::outln!("  :help                                           Show this help message");
}

fn translate_witness_command(rest: &str) -> Option<String> {
  if rest.is_empty() {
    crate::outln!("usage: :witness <name> <expr> | :witness {{...}} | :witness clear");
    None
  } else if rest == "clear" {
    Some("(env-witness {})".to_owned())
  } else if rest.starts_with('{') {
    Some(format!("(env-witness {rest})"))
  } else if let Some((name, value_expr)) = rest.split_once(char::is_whitespace) {
    let val = value_expr.trim();
    if val.is_empty() {
      crate::outln!("usage: :witness <name> <expr>");
      None
    } else {
      Some(format!("(env-witness {{ {}: {val} }})", quote_pact_string(name)))
    }
  } else {
    crate::outln!("usage: :witness <name> <expr> | :witness {{...}} | :witness clear");
    None
  }
}

/// Translates an interactive `:command` into an equivalent Pact REPL expression
/// (or prints help/usage directly when `None`).
fn translate_colon_command(repl: &Repl, line: &str) -> Option<String> {
  let trimmed = line.trim();
  let (cmd, rest) = match trimmed.split_once(char::is_whitespace) {
    Some((c, r)) => (c, r.trim()),
    None => (trimmed, ""),
  };
  let parts: Vec<&str> = rest.split_whitespace().collect();

  match cmd {
    ":help" | ":h" => {
      print_help();
      None
    },
    ":target" => match parts.as_slice() {
      [] => {
        crate::outln!("target: {}", repl.target_id());
        None
      },
      [target] => Some(format!("(env-target {})", quote_pact_string(target))),
      _ => {
        crate::outln!("usage: :target [kadena|kadena-zk|midnight|zk-circuit]");
        None
      },
    },
    ":witness" => translate_witness_command(rest),
    ":audit" => match parts.as_slice() {
      [module] => Some(format!("(zk-audit {})", quote_pact_string(module))),
      [module, func] => Some(format!(
        "(zk-audit {} {})",
        quote_pact_string(module),
        quote_pact_string(func)
      )),
      _ => {
        crate::outln!("usage: :audit <module> [fn]");
        None
      },
    },
    ":constraints" | ":stats" => {
      if let [module, func] = parts.as_slice() {
        Some(format!(
          "(zk-stats {} {})",
          quote_pact_string(module),
          quote_pact_string(func)
        ))
      } else {
        crate::outln!("usage: {cmd} <module> <fn>");
        None
      }
    },
    ":ledger" => match parts.as_slice() {
      [module] => Some(format!("(env-ledger-state {})", quote_pact_string(module))),
      [module, field] => Some(format!(
        "(env-ledger-state {} {})",
        quote_pact_string(module),
        quote_pact_string(field)
      )),
      _ => {
        crate::outln!("usage: :ledger <module> [field]");
        None
      },
    },
    ":zkir" => match parts.as_slice() {
      [] | ["on" | "true"] => Some("(env-zk-verify true)".to_owned()),
      ["off" | "false"] => Some("(env-zk-verify false)".to_owned()),
      _ => {
        crate::outln!("usage: :zkir [on|off]");
        None
      },
    },
    ":prove" => match parts.as_slice() {
      [] | ["on" | "prove"] => Some("(env-zk-mode \"prove\")".to_owned()),
      ["off" | "check"] => Some("(env-zk-mode \"check\")".to_owned()),
      ["prove-onchain" | "onchain"] => Some("(env-zk-mode \"prove-onchain\")".to_owned()),
      _ => {
        crate::outln!("usage: :prove [check|prove|prove-onchain|on|off]");
        None
      },
    },
    other => {
      crate::outln!("unknown command `{other}` (type `:help` for available commands)");
      None
    },
  }
}

fn eval_and_report(repl: &mut Repl, code: &str, style: Style) {
  match repl.eval(code) {
    Ok(()) => {},
    Err(e @ (ReplError::Io { .. } | ReplError::Abort(_))) => crate::outln!("{e}"),
    Err(e) => crate::out!("{}", style.out_error_block(&e.to_string())),
  }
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
    let prompt = if pending.is_empty() {
      prompt_for(&repl.target_id())
    } else {
      CONTINUE.to_owned()
    };
    match editor.readline(&prompt) {
      Ok(line) => {
        if line.trim().is_empty() && pending.is_empty() {
          continue;
        }
        if pending.is_empty() && line.trim_start().starts_with(':') {
          let _ = editor.add_history_entry(line.as_str());
          if let Some(code) = translate_colon_command(&repl, &line) {
            eval_and_report(&mut repl, &code, style);
          }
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
        eval_and_report(&mut repl, &pending, style);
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

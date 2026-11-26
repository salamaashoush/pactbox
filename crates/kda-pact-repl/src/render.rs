//! Error text and the reference's located error block (`replError`).

use std::fmt::Write as _;
use std::rc::Rc;

use kda_pact_ir::{LowerErrorKind, Span};
use kda_pact_syntax::{ErrorAt, Parse, SyntaxError};
use kda_pact_vm::error::render_fqn_hash;
use kda_pact_vm::state::StackFrame;
use kda_pact_vm::{ErrorKind, PactError};

use crate::source::Source;

/// An error's message without its location, as the REPL renders it (the
/// reference's `Pretty` instances, which differ from the on-chain text) and
/// as `expect` and `expect-failure` quote it.
#[must_use]
pub fn message(e: &PactError) -> String {
  e.to_string()
}

/// `Char.digitToInt`'s abort on a number literal: a Haskell exception in
/// the reference, which no Pact handler sees and which ends a script.
pub(crate) fn is_abort(e: &PactError) -> bool {
  matches!(&e.kind, ErrorKind::Lower(l) if matches!(l.kind, LowerErrorKind::InvalidDigit(_)))
}

/// A parse or lex failure in the REPL's wording, as the evaluator carries
/// errors. A parse error spans the token it failed at and a lexer error
/// sits at its offset; one at the end of input sits at `eof`, which the
/// reference puts at the start of the file.
pub(crate) fn syntax_error(src: &Source, parsed: &Parse, e: &SyntaxError, eof: u32) -> Box<PactError> {
  let (start, end) = match e.at {
    ErrorAt::Token(t) => {
      let t = t as usize;
      (parsed.tokens.starts[t], parsed.tokens.starts[t + 1])
    },
    ErrorAt::Offset(o) => (o, o),
    ErrorAt::Eof => (eof, eof),
  };
  let span = Span {
    start,
    end,
    line: src.lines.line_col(&src.text, start).line,
  };
  Box::new(PactError::new(
    ErrorKind::Syntax(e.repl_message(&src.text, &parsed.tokens).into()),
    Vec::new(),
    span,
  ))
}

/// The reference's error block:
///
/// ```text
/// <file>:<line+1>:<col>: <message>
///  N | <source line>
///    | <carets>
///   at(<frame>):<file>:<span>
/// ```
///
/// Only `max 1 (endLine - startLine)` source lines are shown, so a span
/// over three lines shows two; the caret count uses the end line's column.
/// Every line ends in a newline and the frames are the last line, so
/// without frames the block ends in an empty line. `frames` holds the
/// source of each of `e`'s frames, which may differ from `src`.
#[must_use]
pub(crate) fn located(e: &PactError, src: &Rc<Source>, frames: &[Rc<Source>]) -> String {
  let info = src.span_info(e.repl_span());
  let mut out = format!(
    "{}:{}:{}: {}\n",
    src.name,
    info.start_line + 1,
    info.start_col,
    message(e)
  );
  let width = (info.end_line + 1).to_string().len() + 1;
  let shown = info.end_line.saturating_sub(info.start_line).max(1);
  for line in info.start_line..info.start_line + shown {
    let Some(text) = src.line(line) else { break };
    let _ = writeln!(out, "{:>width$} | {text}", line + 1);
  }
  let carets = info.end_col.saturating_sub(info.start_col).max(1);
  let _ = writeln!(
    out,
    "{} | {}{}",
    " ".repeat(width),
    " ".repeat(info.start_col as usize),
    "^".repeat(carets as usize)
  );
  let frames: Vec<String> = e.stack.iter().zip(frames).rev().map(|(f, src)| frame(f, src)).collect();
  out.push_str(&frames.join("\n"));
  out.push('\n');
  out
}

/// `  at(m.f.{hash} args):file:span`. The reference abbreviates long
/// arguments (`AbbrevPretty`); the value crate has no abbreviated rendering
/// yet, so arguments print in full.
fn frame(f: &StackFrame, src: &Source) -> String {
  let mut app = format!("({}", render_fqn_hash(&f.name));
  for a in &f.args {
    let _ = write!(app, " {a}");
  }
  app.push(')');
  format!("  at{app}:{}:{}", src.name, src.span_info(f.span))
}

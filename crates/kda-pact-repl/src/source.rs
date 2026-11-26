//! Loaded source files and the positions the REPL reports in them.

use std::fmt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::Span;
use kda_pact_syntax::{Entry, LineIndex};

/// The name the reference gives code typed at the prompt; `load` resolves
/// paths from it against the working directory.
pub const INTERACTIVE: &str = "(interactive)";

/// A file's text, under the name it was loaded by.
#[derive(Debug)]
pub struct Source {
  pub name: Arc<str>,
  pub text: String,
  pub lines: LineIndex,
}

impl Source {
  #[must_use]
  pub fn new(name: &str, text: impl Into<String>) -> Rc<Self> {
    let text = text.into();
    let lines = LineIndex::new(&text);
    Rc::new(Self {
      name: Arc::from(name),
      text,
      lines,
    })
  }

  /// `.pact` files are programs that see only the core natives; anything
  /// else is a REPL script.
  #[must_use]
  pub fn is_pact(&self) -> bool {
    Path::new(&*self.name).extension().is_some_and(|e| e == "pact")
  }

  #[must_use]
  pub fn entry(&self) -> Entry {
    if self.is_pact() { Entry::Program } else { Entry::Repl }
  }

  #[must_use]
  pub fn span_info(&self, span: Span) -> SpanInfo {
    self.span_info_of(span.start, span.end)
  }

  #[must_use]
  pub fn span_info_of(&self, start: u32, end: u32) -> SpanInfo {
    let s = self.lines.line_col(&self.text, start);
    let e = self.lines.line_col(&self.text, end.max(start));
    SpanInfo {
      start_line: s.line,
      start_col: s.col,
      end_line: e.line,
      end_col: e.col,
    }
  }

  #[must_use]
  pub fn location(&self, span: Span) -> Location {
    Location {
      file: self.name.clone(),
      span: self.span_info(span),
    }
  }

  /// The text of the zero-based line, without its line break.
  #[must_use]
  pub fn line(&self, line: u32) -> Option<&str> {
    self.text.split('\n').nth(line as usize)
  }
}

/// Zero-based lines and code-point columns, rendered `sl:sc-el:ec` as the
/// reference's `SpanInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanInfo {
  pub start_line: u32,
  pub start_col: u32,
  pub end_line: u32,
  pub end_col: u32,
}

impl fmt::Display for SpanInfo {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "{}:{}-{}:{}",
      self.start_line, self.start_col, self.end_line, self.end_col
    )
  }
}

/// A span in a named file, rendered `file:sl:sc-el:ec`.
#[derive(Clone, Debug)]
pub struct Location {
  pub file: Arc<str>,
  pub span: SpanInfo,
}

impl fmt::Display for Location {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}:{}", self.file, self.span)
  }
}

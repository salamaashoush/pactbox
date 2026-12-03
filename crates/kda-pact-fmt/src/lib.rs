//! A source formatter for Pact.
//!
//! The formatter works on the lossless syntax tree from `kda-pact-syntax`
//! and lays it out with a Wadler/Lindig document algebra, so every line
//! break is a width decision rather than a copy of the input. It prints
//! every significant token exactly as written, keeps every comment, and
//! refuses source with syntax errors.

mod doc;
mod layout;

use kda_pact_syntax::{Entry, LineIndex, ParseOptions, parse_with};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatOptions {
  /// The column limit lines are fitted to.
  pub width: usize,
  /// What the source is: transaction code (`.pact`) or a REPL script
  /// (`.repl`), which may also define functions and constants at top level.
  pub entry: Entry,
  /// Opt-in syntax extensions passed to the parser.
  pub parse_options: ParseOptions,
}

impl Default for FormatOptions {
  fn default() -> Self {
    Self {
      width: 100,
      entry: Entry::Program,
      parse_options: ParseOptions::default(),
    }
  }
}

/// The source does not parse, so it is left alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatError {
  /// Zero-based line and column of the first error.
  pub line: u32,
  pub col: u32,
  pub message: String,
  /// How many errors the parser reported in total.
  pub count: usize,
}

impl std::fmt::Display for FormatError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}:{}: {}", self.line + 1, self.col + 1, self.message)?;
    if self.count > 1 {
      write!(f, " (and {} more errors)", self.count - 1)?;
    }
    Ok(())
  }
}

impl std::error::Error for FormatError {}

/// Formats `src`, or reports its first syntax error.
///
/// # Errors
///
/// When `src` does not lex or parse as `options.entry`.
pub fn format(src: &str, options: &FormatOptions) -> Result<String, FormatError> {
  let parsed = parse_with(src, options.entry, options.parse_options);
  if let Some(e) = parsed.errors.first() {
    let at = e.position(src, &parsed.tokens, &LineIndex::new(src));
    return Err(FormatError {
      line: at.line,
      col: at.col,
      message: e.message(src, &parsed.tokens),
      count: parsed.errors.len(),
    });
  }
  let doc = layout::Layout { src, parse: &parsed }.source_file();
  Ok(doc::print(&doc, options.width))
}

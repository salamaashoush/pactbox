//! LSP positions over the syntax crate's line index: the conversions live
//! there, this only maps them to and from `lsp_types`.

use std::ops::Range;

use kda_pact_syntax::{LineCol, LineIndex};
use lsp_types::Position;

#[derive(Clone, Debug)]
pub(crate) struct Lines(LineIndex);

fn position(at: LineCol) -> Position {
  Position {
    line: at.line,
    character: at.col,
  }
}

impl Lines {
  pub(crate) fn new(text: &str) -> Self {
    Self(LineIndex::new(text))
  }

  pub(crate) fn position(&self, text: &str, offset: u32) -> Position {
    position(self.0.utf16(text, offset))
  }

  pub(crate) fn range(&self, text: &str, range: Range<u32>) -> lsp_types::Range {
    lsp_types::Range {
      start: self.position(text, range.start),
      end: self.position(text, range.end),
    }
  }

  /// The byte offset of `pos`, clamped to its line and to the text.
  pub(crate) fn offset(&self, text: &str, pos: Position) -> u32 {
    self.0.offset_of_utf16(
      text,
      LineCol {
        line: pos.line,
        col: pos.character,
      },
    )
  }

  /// The LSP position of a zero-based line and code-point column.
  pub(crate) fn line_col_position(&self, text: &str, at: LineCol) -> Position {
    self.position(text, self.0.offset_of(text, at))
  }
}

pub(crate) fn to_u32(i: usize) -> u32 {
  u32::try_from(i).unwrap_or(u32::MAX)
}

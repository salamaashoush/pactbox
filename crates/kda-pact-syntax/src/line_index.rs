/// A zero-based line and column, the column counted in Unicode scalar
/// values, as the reference reports positions. Lines break only at `\n`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LineCol {
  pub line: u32,
  pub col: u32,
}

/// Converts byte offsets to positions, built once per text when a position
/// is needed.
#[derive(Clone, Debug)]
pub struct LineIndex {
  line_starts: Vec<u32>,
  /// Whether each line is ASCII, where a column is a byte count. Lowering
  /// asks for a position per node, and transaction code is often one long
  /// line.
  ascii: Vec<bool>,
}

impl LineIndex {
  #[must_use]
  pub fn new(src: &str) -> Self {
    let mut line_starts = vec![0];
    let mut ascii = Vec::new();
    let mut line_ascii = true;
    for (i, b) in src.bytes().enumerate() {
      if b == b'\n' {
        line_starts.push(to_u32(i + 1));
        ascii.push(line_ascii);
        line_ascii = true;
      } else {
        line_ascii &= b.is_ascii();
      }
    }
    ascii.push(line_ascii);
    Self { line_starts, ascii }
  }

  #[must_use]
  pub fn line_col(&self, src: &str, offset: u32) -> LineCol {
    let line = self.line_starts.partition_point(|&s| s <= offset) - 1;
    let start = self.line_starts[line] as usize;
    let end = (offset as usize).min(src.len());
    let col = if self.ascii[line] {
      end.saturating_sub(start)
    } else {
      src.get(start..end).map_or(0, |s| s.chars().count())
    };
    LineCol {
      line: to_u32(line),
      col: to_u32(col),
    }
  }
}

impl LineIndex {
  fn line_text<'s>(&self, src: &'s str, line: usize) -> &'s str {
    let start = self.line_starts[line] as usize;
    let end = self.line_starts.get(line + 1).map_or(src.len(), |&e| e as usize);
    let text = src.get(start..end).unwrap_or_default();
    text.strip_suffix('\n').unwrap_or(text)
  }

  /// The line and UTF-16 column of `offset`, as editors count positions.
  #[must_use]
  pub fn utf16(&self, src: &str, offset: u32) -> LineCol {
    let offset = offset.min(to_u32(src.len()));
    let line = self.line_starts.partition_point(|&s| s <= offset) - 1;
    let start = self.line_starts[line];
    let col = if self.ascii[line] {
      offset - start
    } else {
      to_u32(
        src
          .get(start as usize..offset as usize)
          .unwrap_or_default()
          .encode_utf16()
          .count(),
      )
    };
    LineCol {
      line: to_u32(line),
      col,
    }
  }

  /// The byte offset of a line and UTF-16 column, clamped to the line and
  /// to the text and moved back to a character boundary.
  #[must_use]
  pub fn offset_of_utf16(&self, src: &str, at: LineCol) -> u32 {
    self.offset_where(src, at, |c| to_u32(c.len_utf16()))
  }

  /// The byte offset of a line and code-point column, clamped like
  /// [`offset_of_utf16`](Self::offset_of_utf16).
  #[must_use]
  pub fn offset_of(&self, src: &str, at: LineCol) -> u32 {
    self.offset_where(src, at, |_| 1)
  }

  fn offset_where(&self, src: &str, at: LineCol, width: impl Fn(char) -> u32) -> u32 {
    let Some(&start) = self.line_starts.get(at.line as usize) else {
      return to_u32(src.len());
    };
    let line = self.line_text(src, at.line as usize);
    if self.ascii[at.line as usize] {
      return start + at.col.min(to_u32(line.len()));
    }
    let mut units = 0;
    for (i, c) in line.char_indices() {
      if units >= at.col {
        return start + to_u32(i);
      }
      units += width(c);
    }
    start + to_u32(line.len())
  }
}

fn to_u32(i: usize) -> u32 {
  u32::try_from(i).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
  use super::{LineCol, LineIndex};

  #[test]
  fn utf16_and_code_point_columns_round_trip() {
    let text = "(a \u{1F600} b)\n\u{e9}x\n";
    let index = LineIndex::new(text);
    let b = u32::try_from(text.find('b').unwrap()).unwrap();
    assert_eq!(index.utf16(text, b), LineCol { line: 0, col: 6 });
    assert_eq!(index.line_col(text, b), LineCol { line: 0, col: 5 });
    assert_eq!(index.offset_of_utf16(text, LineCol { line: 0, col: 6 }), b);
    assert_eq!(index.offset_of(text, LineCol { line: 0, col: 5 }), b);
    let x = u32::try_from(text.find('x').unwrap()).unwrap();
    assert_eq!(index.utf16(text, x), LineCol { line: 1, col: 1 });
    assert_eq!(index.offset_of_utf16(text, LineCol { line: 0, col: 99 }), b + 2);
    assert_eq!(
      index.offset_of_utf16(text, LineCol { line: 9, col: 0 }),
      u32::try_from(text.len()).unwrap()
    );
  }
}

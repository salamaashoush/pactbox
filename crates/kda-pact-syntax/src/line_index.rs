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

fn to_u32(i: usize) -> u32 {
  u32::try_from(i).unwrap_or(u32::MAX)
}

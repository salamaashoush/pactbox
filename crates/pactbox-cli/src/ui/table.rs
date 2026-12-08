//! Borderless, width-aware, ANSI-safe columnar tables modeled on `ferridriver`.
//!
//! Empty tables produce zero output (never an orphan header). Columns align by
//! visible display width via `console::measure_text_width`, and an optional
//! `.flex(col)` column absorbs overflow first with ellipsis truncation that
//! preserves ANSI reset sequences.

use console::{Alignment, Style, measure_text_width, pad_str, truncate_str};

use super::width;

const GUTTER: usize = 2;
const MIN_COL: usize = 8;

/// A borderless columnar table with `ALL CAPS` dim bold headers.
pub(crate) struct Table {
  headers: Vec<String>,
  rows: Vec<Vec<String>>,
  indent: usize,
  flex: Option<usize>,
  right_align: Vec<bool>,
}

impl Table {
  pub(crate) fn new(headers: &[&str]) -> Self {
    Self {
      headers: headers.iter().map(|h| h.to_ascii_uppercase()).collect(),
      rows: Vec::new(),
      indent: 2,
      flex: None,
      right_align: vec![false; headers.len()],
    }
  }

  /// Marks a column to absorb horizontal overflow first when the terminal is narrow.
  pub(crate) const fn flex(mut self, col: usize) -> Self {
    self.flex = Some(col);
    self
  }

  /// Right-aligns a numeric column (e.g., gas, size, balance).
  pub(crate) fn right_align(mut self, col: usize) -> Self {
    if let Some(slot) = self.right_align.get_mut(col) {
      *slot = true;
    }
    self
  }

  /// Appends a row of pre-styled or plain cells.
  pub(crate) fn row<I, S>(&mut self, cells: I)
  where
    I: IntoIterator<Item = S>,
    S: Into<String>,
  {
    self.rows.push(cells.into_iter().map(Into::into).collect());
  }

  pub(crate) fn is_empty(&self) -> bool {
    self.rows.is_empty()
  }

  /// Renders the table into lines for the current terminal width.
  pub(crate) fn render(&self) -> Vec<String> {
    self.render_for_width(width())
  }

  /// Renders the table for an explicit column budget (used by unit tests).
  pub(crate) fn render_for_width(&self, max_width: usize) -> Vec<String> {
    if self.rows.is_empty() || self.headers.is_empty() {
      return Vec::new();
    }
    let cols = self.headers.len();
    let mut widths: Vec<usize> = self.headers.iter().map(|h| measure_text_width(h)).collect();
    for row in &self.rows {
      for (i, cell) in row.iter().take(cols).enumerate() {
        widths[i] = widths[i].max(measure_text_width(cell));
      }
    }

    let gutter_total = GUTTER.saturating_mul(cols.saturating_sub(1));
    let budget = max_width.saturating_sub(self.indent + gutter_total);
    shrink_widths(&mut widths, budget, self.flex);

    let header_style = Style::new().dim().bold();
    let mut lines = Vec::with_capacity(self.rows.len() + 1);

    let header_cells: Vec<String> = self
      .headers
      .iter()
      .map(|h| header_style.apply_to(h).to_string())
      .collect();
    lines.push(format_row(&header_cells, &widths, &self.right_align, self.indent));

    for row in &self.rows {
      lines.push(format_row(row, &widths, &self.right_align, self.indent));
    }
    lines
  }

  /// Prints the rendered table directly to stdout (broken-pipe safe).
  pub(crate) fn print(&self) {
    for line in self.render() {
      crate::outln!("{line}");
    }
  }
}

fn shrink_widths(widths: &mut [usize], budget: usize, flex: Option<usize>) {
  let total: usize = widths.iter().sum();
  if total <= budget {
    return;
  }
  let mut overflow = total - budget;

  if let Some(col) = flex
    && let Some(w) = widths.get_mut(col)
  {
    let reducible = w.saturating_sub(MIN_COL);
    let cut = overflow.min(reducible);
    *w -= cut;
    overflow -= cut;
  }

  while overflow > 0 {
    let Some((idx, &widest)) = widths
      .iter()
      .enumerate()
      .filter(|&(_, &w)| w > MIN_COL)
      .max_by_key(|&(_, &w)| w)
    else {
      break;
    };
    let cut = overflow.min(widest - MIN_COL).min(1);
    widths[idx] -= cut;
    overflow -= cut;
  }
}

fn format_row(cells: &[String], widths: &[usize], right_align: &[bool], indent: usize) -> String {
  let mut line = String::new();
  for _ in 0..indent {
    line.push(' ');
  }
  let last = widths.len().saturating_sub(1);
  for (i, &w) in widths.iter().enumerate() {
    if i > 0 {
      for _ in 0..GUTTER {
        line.push(' ');
      }
    }
    let raw = cells.get(i).map_or("", String::as_str);
    let fitted = if measure_text_width(raw) > w {
      truncate_str(raw, w, "…")
    } else {
      std::borrow::Cow::Borrowed(raw)
    };
    let right = right_align.get(i).copied().unwrap_or(false);
    if i == last && !right {
      line.push_str(&fitted);
    } else {
      let align = if right { Alignment::Right } else { Alignment::Left };
      line.push_str(&pad_str(&fitted, w, align, None));
    }
  }
  line.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn empty_table_produces_no_lines() {
    let table = Table::new(&["NAME", "VALUE"]);
    assert!(table.is_empty());
    assert_eq!(table.render_for_width(80), Vec::<String>::new());
  }

  #[test]
  fn table_aligns_columns_and_shrinks_flex_column() {
    console::set_colors_enabled(false);
    let mut table = Table::new(&["Name", "Account", "Balance"]).flex(1).right_align(2);
    table.row([
      "alice",
      "k:177ee714d1103ae991994ee1b20f58ca3d4f985d223d0dbc9a",
      "1000 KDA",
    ]);
    table.row(["bob", "k:1ebd37572f541a1bcadce73133d6c27c74b05d90b9ed8d258c", "250 KDA"]);

    let lines = table.render_for_width(50);
    assert_eq!(lines.len(), 3);
    assert!(lines[0].starts_with("  NAME"));
    assert!(lines[1].contains("…"));
    assert!(lines[1].ends_with("1000 KDA"));
    assert!(lines[2].ends_with(" 250 KDA"));
    for line in &lines {
      assert!(measure_text_width(line) <= 50, "line exceeded width: {line}");
    }
  }
}

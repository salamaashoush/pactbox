//! The subset of Haskell's prettyprinter (1.7) that renders values, laid out
//! as `layoutPretty defaultLayoutOptions` does: 80 columns, ribbon 1.0.
//!
//! Only guards break lines, through `group`ed key and argument lists, but a
//! newline inside a string becomes a soft `line` that a fitting group turns
//! into a space, so the layout has to be the reference's algorithm rather
//! than a fixed rendering.

pub(crate) enum Doc {
  Empty,
  /// Text without newlines.
  Text(String),
  /// A hard line break.
  Line,
  /// The first document normally, the second when flattened by a group.
  FlatAlt(Box<Doc>, Box<Doc>),
  Cat(Vec<Doc>),
  /// Sets the indentation to the current column.
  Align(Box<Doc>),
  /// Laid out flat if it fits, otherwise as is.
  Group(Box<Doc>),
}

const PAGE_WIDTH: i64 = 80;

/// Documents nest as deep as the values they render, so they are taken
/// apart iteratively rather than by the recursive default drop.
impl Drop for Doc {
  fn drop(&mut self) {
    let mut pending = Vec::new();
    self.take_children(&mut pending);
    while let Some(mut doc) = pending.pop() {
      doc.take_children(&mut pending);
    }
  }
}

impl Doc {
  pub(crate) fn text(s: impl Into<String>) -> Self {
    let s = s.into();
    if s.is_empty() { Self::Empty } else { Self::Text(s) }
  }

  /// `pretty :: Text`: each newline becomes a `line`.
  pub(crate) fn pretty_text(s: &str) -> Self {
    let mut parts = Vec::new();
    for (i, piece) in s.split('\n').enumerate() {
      if i > 0 {
        parts.push(Self::line());
      }
      parts.push(Self::text(piece));
    }
    Self::Cat(parts)
  }

  /// `line`: a break, or a space when flattened.
  pub(crate) fn line() -> Self {
    Self::FlatAlt(Box::new(Self::Line), Box::new(Self::Text(" ".into())))
  }

  /// `line'`: a break, or nothing when flattened.
  pub(crate) fn line_() -> Self {
    Self::FlatAlt(Box::new(Self::Line), Box::new(Self::Empty))
  }

  pub(crate) fn group(self) -> Self {
    Self::Group(Box::new(self))
  }

  pub(crate) fn align(self) -> Self {
    Self::Align(Box::new(self))
  }

  /// `encloseSep l r s ds`.
  pub(crate) fn enclose_sep(l: Doc, r: Doc, sep: &str, ds: Vec<Doc>) -> Self {
    match ds.len() {
      0 => Self::Cat(vec![l, r]),
      1 => {
        let mut parts = vec![l];
        parts.extend(ds);
        parts.push(r);
        Self::Cat(parts)
      },
      _ => {
        let mut lines = Vec::new();
        let mut l = Some(l);
        for (i, d) in ds.into_iter().enumerate() {
          if i > 0 {
            lines.push(Self::line_());
          }
          let lead = l.take().unwrap_or_else(|| Self::text(sep));
          lines.push(Self::Cat(vec![lead, d]));
        }
        Self::Cat(vec![Self::Cat(lines).group(), r])
      },
    }
  }

  /// `align . list`: the default `prettyList`.
  pub(crate) fn list(ds: Vec<Doc>) -> Self {
    let flat_alt = |a: &str, b: &str| Self::FlatAlt(Box::new(Self::text(a)), Box::new(Self::text(b)));
    Self::enclose_sep(flat_alt("[ ", "["), flat_alt(" ]", "]"), ", ", ds)
      .group()
      .align()
  }

  fn take_children(&mut self, into: &mut Vec<Doc>) {
    match self {
      Self::FlatAlt(a, b) => {
        into.push(std::mem::replace(&mut **a, Self::Empty));
        into.push(std::mem::replace(&mut **b, Self::Empty));
      },
      Self::Cat(ds) => into.append(ds),
      Self::Align(d) | Self::Group(d) => into.push(std::mem::replace(&mut **d, Self::Empty)),
      Self::Empty | Self::Text(_) | Self::Line => {},
    }
  }

  pub(crate) fn render(&self) -> String {
    let mut layout = Layout {
      out: String::new(),
      pending_indent: None,
      column: 0,
    };
    let mut stack = vec![Item {
      indent: 0,
      flat: false,
      doc: self,
    }];
    while let Some(item) = stack.pop() {
      layout.step(item, &mut stack);
    }
    layout.out
  }
}

#[derive(Clone, Copy)]
struct Item<'d> {
  indent: i64,
  flat: bool,
  doc: &'d Doc,
}

struct Layout {
  out: String,
  /// A line break was written; its indentation is written only once text
  /// follows on the same line, so no line ends in spaces.
  pending_indent: Option<i64>,
  column: i64,
}

impl Layout {
  fn step<'d>(&mut self, item: Item<'d>, stack: &mut Vec<Item<'d>>) {
    let Item { indent, flat, doc } = item;
    match doc {
      Doc::Empty => {},
      Doc::Text(s) => {
        if let Some(n) = self.pending_indent.take() {
          self
            .out
            .extend(std::iter::repeat_n(' ', usize::try_from(n).unwrap_or(0)));
        }
        self.out.push_str(s);
        self.column += width(s);
      },
      // A flattened group never reaches a hard line: `fits` rejects it.
      Doc::Line => {
        self.out.push('\n');
        self.pending_indent = Some(indent);
        self.column = indent;
      },
      Doc::FlatAlt(a, b) => stack.push(Item {
        indent,
        flat,
        doc: if flat { b } else { a },
      }),
      Doc::Cat(ds) => stack.extend(ds.iter().rev().map(|doc| Item { indent, flat, doc })),
      Doc::Align(d) => stack.push(Item {
        indent: self.column,
        flat,
        doc: d,
      }),
      Doc::Group(d) => {
        let flat_item = Item {
          indent,
          flat: true,
          doc: d,
        };
        let fits = flat || fits(PAGE_WIDTH - self.column, vec![flat_item], stack);
        stack.push(Item {
          indent,
          flat: fits,
          doc: d,
        });
      },
    }
  }
}

fn width(s: &str) -> i64 {
  i64::try_from(s.chars().count()).unwrap_or(i64::MAX)
}

/// Whether the stream starting with `local` and continuing with `rest`
/// (read from the top) fits in `w` columns up to its first line break.
///
/// A group met in `rest` is laid out as the real layout would: flat if that
/// fits from where it starts. Its available width there equals what remains
/// of `w`, so if its flat form fits, the whole check succeeds.
fn fits<'d>(mut w: i64, mut local: Vec<Item<'d>>, rest: &[Item<'d>]) -> bool {
  let mut next_rest = rest.len();
  loop {
    if w < 0 {
      return false;
    }
    let item = match local.pop() {
      Some(item) => item,
      None if next_rest == 0 => return true,
      None => {
        next_rest -= 1;
        rest[next_rest]
      },
    };
    let Item { indent, flat, doc } = item;
    match doc {
      Doc::Empty => {},
      Doc::Text(s) => w -= width(s),
      Doc::Line => return !flat,
      Doc::FlatAlt(a, b) => local.push(Item {
        indent,
        flat,
        doc: if flat { b } else { a },
      }),
      Doc::Cat(ds) => local.extend(ds.iter().rev().map(|doc| Item { indent, flat, doc })),
      // Indentation only matters after a line break, where checking stops.
      Doc::Align(d) => local.push(Item { indent, flat, doc: d }),
      Doc::Group(d) => {
        if !flat {
          let mut trial = local.clone();
          trial.push(Item {
            indent,
            flat: true,
            doc: d,
          });
          let rest = &rest[..next_rest];
          if kda_pact_syntax::stack::grow(|| fits(w, trial, rest)) {
            return true;
          }
        }
        local.push(Item { indent, flat, doc: d });
      },
    }
  }
}

/// `text <> pretty items`, an error message ending in a list, as the
/// reference's REPL lays it out: in 80 columns from the start of the
/// message, so a list that does not fit after the text breaks one item per
/// line, aligned, and a single item is spaced inside its brackets.
#[must_use]
pub fn text_and_list(text: &str, items: &[String]) -> String {
  let doc = Doc::Cat(vec![
    Doc::pretty_text(text),
    Doc::list(items.iter().map(|i| Doc::pretty_text(i)).collect()),
  ]);
  doc.render()
}

#[cfg(test)]
mod tests {
  use super::{Doc, text_and_list};

  #[test]
  fn list_breaks_aligned_when_too_wide() {
    let keys: Vec<Doc> = ["a".repeat(40), "b".repeat(40)].into_iter().map(Doc::text).collect();
    let doc = Doc::Cat(vec![Doc::text("x: "), Doc::list(keys)]);
    assert_eq!(
      doc.render(),
      format!("x: [ {}\n   , {} ]", "a".repeat(40), "b".repeat(40))
    );
    let short = Doc::Cat(vec![Doc::text("x: "), Doc::list(vec![Doc::text("a"), Doc::text("b")])]);
    assert_eq!(short.render(), "x: [a, b]");
    assert_eq!(Doc::list(Vec::new()).render(), "[]");
  }

  #[test]
  fn soft_newlines_flatten_only_inside_fitting_groups() {
    assert_eq!(Doc::pretty_text("a\nb").render(), "a\nb");
    assert_eq!(Doc::list(vec![Doc::pretty_text("a\nb")]).render(), "[a b]");
  }

  #[test]
  fn messages_ending_in_lists() {
    let one = ["nonexistent".to_owned()];
    assert_eq!(text_and_list("short: ", &one), "short: [nonexistent]");
    let long = "x".repeat(81);
    assert_eq!(text_and_list(&long, &one), format!("{long}[ nonexistent ]"));
    let two = ["a".to_owned(), "b".to_owned()];
    assert_eq!(
      text_and_list(&long, &two),
      format!("{long}[ a\n{}, b ]", " ".repeat(81))
    );
  }
}

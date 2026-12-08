//! A Wadler/Lindig document algebra and its printer.
//!
//! Newlines are lazy: a break only records that the next text must start a
//! new line, so no line ever ends in whitespace and consecutive breaks
//! collapse into one unless a [`Doc::Blank`] asks for an empty line.

pub(crate) const INDENT: usize = 2;

#[derive(Debug)]
pub(crate) enum Doc<'a> {
  Nil,
  Text(&'a str),
  /// A space, dropped when it would start a line.
  Space,
  /// A space when its group is flat, otherwise a newline.
  Line,
  /// Always a newline.
  Hard,
  /// An empty line before whatever comes next.
  Blank,
  /// A line comment. An own-line comment starts a line; a trailing one
  /// follows a space. Either way the next text starts a new line, so a
  /// group containing one never prints flat.
  Comment {
    text: &'a str,
    own_line: bool,
  },
  /// Indents the lines inside by one step.
  Nest(Box<Doc<'a>>),
  /// Indents the lines inside to the column where it starts.
  Align(Box<Doc<'a>>),
  /// Prints flat if everything up to the next possible break fits.
  Group(Box<Doc<'a>>),
  /// Items separated by spaces, breaking before an item only when it does
  /// not fit on the current line.
  Fill(Vec<Doc<'a>>),
  Concat(Vec<Doc<'a>>),
}

pub(crate) fn concat(docs: Vec<Doc<'_>>) -> Doc<'_> {
  Doc::Concat(docs)
}

pub(crate) fn nest(doc: Doc<'_>) -> Doc<'_> {
  Doc::Nest(Box::new(doc))
}

pub(crate) fn align(doc: Doc<'_>) -> Doc<'_> {
  Doc::Align(Box::new(doc))
}

pub(crate) fn group(doc: Doc<'_>) -> Doc<'_> {
  Doc::Group(Box::new(doc))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
  Flat,
  Break,
}

enum Cmd<'d, 'a> {
  Doc {
    indent: usize,
    mode: Mode,
    doc: &'d Doc<'a>,
  },
  Fill {
    indent: usize,
    mode: Mode,
    items: &'d [Doc<'a>],
    next: usize,
  },
}

static SPACE: Doc<'static> = Doc::Space;
static LINE: Doc<'static> = Doc::Line;

pub(crate) fn print(doc: &Doc<'_>, width: usize) -> String {
  let mut p = Printer {
    width,
    out: String::new(),
    col: 0,
    started: false,
    pending_nl: 0,
    pending_indent: None,
    stack: vec![Cmd::Doc {
      indent: 0,
      mode: Mode::Break,
      doc,
    }],
  };
  p.run();
  if !p.out.is_empty() {
    p.out.push('\n');
  }
  p.out
}

struct Printer<'d, 'a> {
  width: usize,
  out: String,
  col: usize,
  started: bool,
  /// Newlines owed before the next text: 1 for a line break, 2 for a
  /// blank line.
  pending_nl: u8,
  /// The indentation of the owed line, when a break decided it; otherwise
  /// the next text's own indentation.
  pending_indent: Option<usize>,
  stack: Vec<Cmd<'d, 'a>>,
}

fn width_of(s: &str) -> usize {
  s.chars().count()
}

impl<'d, 'a> Printer<'d, 'a> {
  fn run(&mut self) {
    while let Some(cmd) = self.stack.pop() {
      match cmd {
        Cmd::Doc { indent, mode, doc } => self.doc(indent, mode, doc),
        Cmd::Fill {
          indent,
          mode,
          items,
          next,
        } => self.fill(indent, mode, items, next),
      }
    }
  }

  fn doc(&mut self, indent: usize, mode: Mode, doc: &'d Doc<'a>) {
    match doc {
      Doc::Nil => {},
      Doc::Text(s) => self.text(s, indent),
      Doc::Space => self.space(),
      Doc::Line => match mode {
        Mode::Flat => self.space(),
        Mode::Break => self.newline(indent),
      },
      Doc::Hard => self.newline(indent),
      Doc::Blank => {
        if self.started || self.pending_nl > 0 {
          self.pending_nl = 2;
          self.pending_indent.get_or_insert(indent);
        }
      },
      Doc::Comment { text, own_line } => {
        if *own_line {
          if self.pending_nl == 0 && self.started {
            self.newline(indent);
          }
        } else {
          self.space();
        }
        self.text(text, indent);
        self.pending_nl = 1;
        self.pending_indent = None;
      },
      Doc::Nest(d) => self.push(indent + INDENT, mode, d),
      Doc::Align(d) => {
        let column = self.column(indent);
        self.push(column, mode, d);
      },
      Doc::Group(d) => {
        let mode = if mode == Mode::Flat || self.fits(d, self.room(indent)) {
          Mode::Flat
        } else {
          Mode::Break
        };
        self.push(indent, mode, d);
      },
      Doc::Fill(items) => self.stack.push(Cmd::Fill {
        indent,
        mode,
        items,
        next: 0,
      }),
      Doc::Concat(docs) => {
        for d in docs.iter().rev() {
          self.push(indent, mode, d);
        }
      },
    }
  }

  fn fill(&mut self, indent: usize, mode: Mode, items: &'d [Doc<'a>], next: usize) {
    let Some(item) = items.get(next) else { return };
    self.stack.push(Cmd::Fill {
      indent,
      mode,
      items,
      next: next + 1,
    });
    if mode == Mode::Flat {
      if next > 0 {
        self.space();
      }
      self.push(indent, Mode::Flat, item);
      return;
    }
    if next > 0 {
      if self.pending_nl == 0 && self.fits(item, self.room(indent).saturating_sub(1)) {
        self.space();
        self.push(indent, Mode::Flat, item);
        return;
      }
      self.newline(indent);
    }
    let mode = if self.fits(item, self.room(indent)) {
      Mode::Flat
    } else {
      Mode::Break
    };
    self.push(indent, mode, item);
  }

  fn push(&mut self, indent: usize, mode: Mode, doc: &'d Doc<'a>) {
    self.stack.push(Cmd::Doc { indent, mode, doc });
  }

  fn column(&self, indent: usize) -> usize {
    if self.pending_nl > 0 {
      self.pending_indent.unwrap_or(indent)
    } else {
      self.col
    }
  }

  fn room(&self, indent: usize) -> usize {
    self.width.saturating_sub(self.column(indent))
  }

  fn newline(&mut self, indent: usize) {
    self.pending_nl = self.pending_nl.max(1);
    self.pending_indent = Some(indent);
  }

  fn space(&mut self) {
    if self.pending_nl == 0 && self.started && !self.out.ends_with(' ') {
      self.out.push(' ');
      self.col += 1;
    }
  }

  fn text(&mut self, s: &str, indent: usize) {
    if self.pending_nl > 0 {
      if !self.out.is_empty() {
        // A space printed before something that then had to start a line.
        while self.out.ends_with(' ') {
          self.out.pop();
        }
        for _ in 0..self.pending_nl {
          self.out.push('\n');
        }
        let indent = self.pending_indent.unwrap_or(indent);
        self.out.extend(std::iter::repeat_n(' ', indent));
        self.col = indent;
      }
      self.pending_nl = 0;
      self.pending_indent = None;
    }
    self.out.push_str(s);
    self.started = true;
    match s.rfind('\n') {
      Some(i) => self.col = width_of(&s[i + 1..]),
      None => self.col += width_of(s),
    }
  }

  /// Whether `doc` printed flat, followed by the rest of the stack up to
  /// its first line break, fits in `room` columns.
  fn fits(&self, doc: &'d Doc<'a>, room: usize) -> bool {
    let mut room = isize::try_from(room).unwrap_or(isize::MAX);
    let mut local: Vec<(Mode, &Doc<'_>)> = vec![(Mode::Flat, doc)];
    let mut rest = self.stack.len();
    loop {
      let (mode, doc) = if let Some(x) = local.pop() {
        x
      } else {
        if rest == 0 {
          return true;
        }
        rest -= 1;
        match &self.stack[rest] {
          Cmd::Doc { mode, doc, .. } => (*mode, *doc),
          Cmd::Fill { mode, items, next, .. } => {
            if *next >= items.len() {
              continue;
            }
            if *mode == Mode::Break {
              return true;
            }
            for item in items[*next..].iter().rev() {
              local.push((Mode::Flat, item));
              local.push((Mode::Flat, &SPACE));
            }
            continue;
          },
        }
      };
      match doc {
        Doc::Nil => {},
        Doc::Text(s) => {
          let first = s.split('\n').next().unwrap_or("");
          room -= isize::try_from(width_of(first)).unwrap_or(isize::MAX);
          if room < 0 {
            return false;
          }
          if first.len() < s.len() {
            return true;
          }
        },
        Doc::Space | Doc::Line if mode == Mode::Flat => {
          room -= 1;
          if room < 0 {
            return false;
          }
        },
        Doc::Space => room -= 1,
        Doc::Line | Doc::Hard | Doc::Blank | Doc::Comment { .. } => return mode == Mode::Break,
        Doc::Nest(d) | Doc::Align(d) | Doc::Group(d) => local.push((mode, d)),
        Doc::Fill(items) => match mode {
          Mode::Flat => {
            for (i, item) in items.iter().enumerate().rev() {
              local.push((Mode::Flat, item));
              if i > 0 {
                local.push((Mode::Flat, &SPACE));
              }
            }
          },
          Mode::Break => {
            local.push((Mode::Break, &LINE));
            if let Some(first) = items.first() {
              local.push((Mode::Break, first));
            }
          },
        },
        Doc::Concat(docs) => {
          for d in docs.iter().rev() {
            local.push((mode, d));
          }
        },
      }
    }
  }
}

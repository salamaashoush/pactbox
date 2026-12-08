//! Stream-aware terminal colours, synchronized with [`crate::ui`] policy
//! (`--color`, `NO_COLOR`, `CLICOLOR_FORCE`, and agent-session detection).

use crate::ui;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
  out: bool,
  err: bool,
  rich: bool,
}

const RED: &str = "\x1b[1;31m";
const GREEN: &str = "\x1b[1;32m";
const YELLOW: &str = "\x1b[1;33m";
const CYAN: &str = "\x1b[36m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";

fn paint(on: bool, code: &str, text: &str) -> String {
  if on {
    format!("{code}{text}{RESET}")
  } else {
    text.to_owned()
  }
}

impl Style {
  pub(crate) fn detect() -> Self {
    Self {
      out: console::colors_enabled(),
      err: console::colors_enabled_stderr(),
      rich: ui::is_rich_tty(),
    }
  }

  pub(crate) const fn plain_uncolored() -> Self {
    Self {
      out: false,
      err: false,
      rich: false,
    }
  }

  #[cfg(test)]
  pub(crate) fn plain() -> Self {
    Self::plain_uncolored()
  }

  /// Returns a `Style` whose `out` stream mirrors `self.err` so formatters
  /// targeting stderr (such as `check::human` called from `build` / `zk`)
  /// respect stderr's TTY state instead of stdout's.
  pub(crate) const fn for_stderr(self) -> Self {
    Self {
      out: self.err,
      err: self.err,
      rich: self.err && self.rich,
    }
  }

  /// For stderr.
  pub(crate) fn error(self, text: &str) -> String {
    paint(self.err, RED, text)
  }

  /// A rendered error for stderr, its header line highlighted.
  pub(crate) fn error_block(self, block: &str) -> String {
    match block.split_once('\n') {
      Some((head, rest)) => format!("{}\n{rest}", paint(self.err, RED, head)),
      None => paint(self.err, RED, block),
    }
  }

  /// A rendered error for stdout, its header line highlighted.
  pub(crate) fn out_error_block(self, block: &str) -> String {
    match block.split_once('\n') {
      Some((head, rest)) => format!("{}\n{rest}", paint(self.out, RED, head)),
      None => paint(self.out, RED, block),
    }
  }

  pub(crate) fn pass(self, text: &str) -> String {
    paint(self.out, GREEN, text)
  }

  pub(crate) fn fail(self, text: &str) -> String {
    paint(self.out, RED, text)
  }

  pub(crate) fn warn(self, text: &str) -> String {
    paint(self.out, YELLOW, text)
  }

  pub(crate) fn cyan(self, text: &str) -> String {
    paint(self.out, CYAN, text)
  }

  pub(crate) fn bold(self, text: &str) -> String {
    paint(self.out, BOLD, text)
  }

  pub(crate) fn dim(self, text: &str) -> String {
    paint(self.out, DIM, text)
  }

  pub(crate) const fn colors_stdout(self) -> bool {
    self.out
  }

  /// True when structured rich TTY formatting (tables, banners, badges) is active.
  pub(crate) const fn is_rich_tty(self) -> bool {
    self.rich
  }
}

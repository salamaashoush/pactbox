//! Terminal colours, used only on a stream that is a terminal and only when
//! `NO_COLOR` is unset.

use std::io::IsTerminal;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Style {
  out: bool,
  err: bool,
}

const RED: &str = "\x1b[1;31m";
const GREEN: &str = "\x1b[1;32m";
const YELLOW: &str = "\x1b[1;33m";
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
    let allowed = std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    Self {
      out: allowed && std::io::stdout().is_terminal(),
      err: allowed && std::io::stderr().is_terminal(),
    }
  }

  pub(crate) const fn plain_uncolored() -> Self {
    Self { out: false, err: false }
  }

  #[cfg(test)]
  pub(crate) fn plain() -> Self {
    Self::plain_uncolored()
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

  pub(crate) fn dim(self, text: &str) -> String {
    paint(self.out, DIM, text)
  }

  pub(crate) const fn colors_stdout(self) -> bool {
    self.out
  }
}

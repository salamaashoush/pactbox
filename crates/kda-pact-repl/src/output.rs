//! Where `print`, warnings and traced results go.
//!
//! The reference has two channels: print (`print`, warnings), shown in
//! every mode, and trace (top-level results, `load` banners), shown at the
//! prompt and, for scripts, only under `--trace`.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use crate::source::Location;

pub trait Output {
  fn print(&mut self, at: &Location, text: &str);
  fn trace(&mut self, at: &Location, text: &str);
}

/// Standard output, laid out as the reference's `pact` binary does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
  /// The prompt: both channels, bare.
  Interactive,
  /// A script without `--trace`: printed lines only, bare.
  Script,
  /// A script with `--trace`: both channels, each line prefixed
  /// `file:sl:sc-el:ec:Print: ` or `...:Trace: `.
  Traced,
}

impl Console {
  fn write(self, at: &Location, tag: &str, text: &str) {
    let mut out = std::io::stdout().lock();
    // A closed stdout must not abort a script; there is nowhere to report it.
    let _ = match self {
      Self::Traced => writeln!(out, "{at}:{tag}: {text}"),
      Self::Interactive | Self::Script => writeln!(out, "{text}"),
    };
  }
}

impl Output for Console {
  fn print(&mut self, at: &Location, text: &str) {
    self.write(at, "Print", text);
  }

  fn trace(&mut self, at: &Location, text: &str) {
    if *self != Self::Script {
      self.write(at, "Trace", text);
    }
  }
}

/// Drops everything, as the reference's test harness does.
#[derive(Clone, Copy, Debug, Default)]
pub struct Discard;

impl Output for Discard {
  fn print(&mut self, _: &Location, _: &str) {}
  fn trace(&mut self, _: &Location, _: &str) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
  Print,
  Trace,
}

/// Keeps every line, for tests and for runners that show output only on
/// failure. Clones share one buffer, so the caller keeps a handle while the
/// REPL owns another.
#[derive(Clone, Debug, Default)]
pub struct Capture {
  lines: Rc<RefCell<Vec<(Channel, Location, String)>>>,
}

impl Capture {
  #[must_use]
  pub fn lines(&self) -> Vec<(Channel, Location, String)> {
    self.lines.borrow().clone()
  }

  /// The text of every line on one channel, in order.
  #[must_use]
  pub fn texts(&self, channel: Channel) -> Vec<String> {
    self
      .lines
      .borrow()
      .iter()
      .filter(|(c, _, _)| *c == channel)
      .map(|(_, _, t)| t.clone())
      .collect()
  }
}

impl Output for Capture {
  fn print(&mut self, at: &Location, text: &str) {
    self
      .lines
      .borrow_mut()
      .push((Channel::Print, at.clone(), text.to_owned()));
  }

  fn trace(&mut self, at: &Location, text: &str) {
    self
      .lines
      .borrow_mut()
      .push((Channel::Trace, at.clone(), text.to_owned()));
  }
}

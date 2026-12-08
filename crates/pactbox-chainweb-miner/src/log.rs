//! Mining log writer: structured semantic output (`✓`/`✗`/`!`/`·`) on
//! interactive human terminals, and crisp, zero-ANSI, line-oriented logs on
//! pipes, CI, `NO_COLOR`, and coding-agent sessions.

use std::fmt;
use std::io::Write;
use std::str::FromStr;
use std::sync::Arc;

use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
  Error,
  Warn,
  Info,
  Debug,
}

impl FromStr for Level {
  type Err = String;

  /// The level names chainweb-mining-client reads, either case; any other
  /// name logs everything but debug messages, as its `Other` level does.
  fn from_str(s: &str) -> Result<Self, String> {
    Ok(match s.to_ascii_lowercase().as_str() {
      "error" => Self::Error,
      "warn" | "warning" => Self::Warn,
      "debug" => Self::Debug,
      _ => Self::Info,
    })
  }
}

impl fmt::Display for Level {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Error => "error",
      Self::Warn => "warn",
      Self::Info => "info",
      Self::Debug => "debug",
    })
  }
}

/// A logger with its tags; tagging makes a new one.
#[derive(Clone, Debug)]
pub struct Logger {
  level: Level,
  tags: Arc<[String]>,
}

impl Logger {
  #[must_use]
  pub fn new(level: Level) -> Self {
    Self {
      level,
      tags: Arc::from(Vec::new()),
    }
  }

  #[must_use]
  pub fn tagged(&self, tag: impl Into<String>) -> Self {
    let mut tags = self.tags.to_vec();
    tags.push(tag.into());
    Self {
      level: self.level,
      tags: Arc::from(tags),
    }
  }

  #[must_use]
  pub fn enabled(&self, level: Level) -> bool {
    level <= self.level
  }

  pub fn log(&self, level: Level, message: impl fmt::Display) {
    self.emit(level, false, &message.to_string());
  }

  /// Logs a solved block / solution event (`✓` on rich TTY, `Info` line off-TTY).
  pub fn solved(&self, message: impl fmt::Display) {
    self.emit(Level::Info, true, &message.to_string());
  }

  pub fn error(&self, message: impl fmt::Display) {
    self.log(Level::Error, message);
  }

  pub fn warn(&self, message: impl fmt::Display) {
    self.log(Level::Warn, message);
  }

  pub fn info(&self, message: impl fmt::Display) {
    self.log(Level::Info, message);
  }

  pub fn debug(&self, message: impl fmt::Display) {
    self.log(Level::Debug, message);
  }

  fn emit(&self, level: Level, solved: bool, message: &str) {
    if !self.enabled(level) {
      return;
    }
    let now = jiff::Timestamp::now();
    let line = self.format_line(now, level, solved, message, ui::is_rich_tty());
    // A log line that cannot be written is dropped; mining goes on.
    let _ = std::io::stdout().lock().write_all(line.as_bytes());
  }

  pub(crate) fn format_line(
    &self,
    now: jiff::Timestamp,
    level: Level,
    solved: bool,
    message: &str,
    rich: bool,
  ) -> String {
    if rich {
      let time = ui::dim(&now.strftime("%H:%M:%S").to_string());
      let glyph = if solved {
        ui::glyph_ok()
      } else {
        match level {
          Level::Error => ui::glyph_fail(),
          Level::Warn => ui::glyph_warn(),
          Level::Info | Level::Debug => ui::glyph_info(),
        }
      };
      let tag_part = if self.tags.is_empty() {
        String::new()
      } else {
        format!("{}{}{} ", ui::dim("["), ui::cyan(&self.tags.join(" · ")), ui::dim("]"))
      };
      let body = match level {
        Level::Error => ui::red(message),
        Level::Warn => ui::yellow(message),
        Level::Debug => ui::dim(message),
        Level::Info => message.to_owned(),
      };
      format!("{time} {glyph} {tag_part}{body}\n")
    } else {
      let time = now.strftime("%Y-%m-%dT%H:%M:%S%.6fZ");
      let name = match level {
        Level::Debug => "Debug",
        Level::Info => "Info ",
        Level::Warn => "Warn ",
        Level::Error => "Error",
      };
      if self.tags.is_empty() {
        format!("{time} {name} {message}\n")
      } else {
        format!("{time} {name} [{}] {message}\n", self.tags.join("|"))
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn plain_lines_have_no_ansi_and_preserve_structure() {
    let ts = jiff::Timestamp::from_second(1_700_000_000).expect("timestamp");
    let root = Logger::new(Level::Debug);
    let plain = root.format_line(ts, Level::Info, false, "hello", false);
    assert!(!plain.contains('\x1b'));
    assert!(plain.contains("Info  hello\n"), "{plain}");

    let tagged = root.tagged("Thread 0").tagged("cpu");
    let line = tagged.format_line(ts, Level::Warn, false, "slow", false);
    assert!(!line.contains('\x1b'));
    assert!(line.contains("Warn  [Thread 0|cpu] slow\n"), "{line}");
  }

  #[test]
  fn rich_lines_use_semantic_glyphs() {
    let ts = jiff::Timestamp::from_second(1_700_000_000).expect("timestamp");
    let log = Logger::new(Level::Debug).tagged("cpu");
    let ok = log.format_line(ts, Level::Info, true, "Solved block on chain 0", true);
    assert!(ok.contains('✓'), "{ok}");
    assert!(ok.contains("Solved block on chain 0"), "{ok}");

    let err = log.format_line(ts, Level::Error, false, "connection refused", true);
    assert!(err.contains('✗'), "{err}");

    let warn = log.format_line(ts, Level::Warn, false, "retrying", true);
    assert!(warn.contains('!'), "{warn}");

    let info = log.format_line(ts, Level::Info, false, "mining", true);
    assert!(info.contains('·'), "{info}");
  }
}

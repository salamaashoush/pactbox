//! The log, as chainweb-mining-client writes it to standard output: the
//! time, the level and the stack of tags in brackets, oldest first,
//! colored when standard output is a terminal.

use std::fmt;
use std::io::{IsTerminal, Write};
use std::str::FromStr;
use std::sync::{Arc, LazyLock};

static COLOR: LazyLock<bool> = LazyLock::new(|| std::io::stdout().is_terminal());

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
    if !self.enabled(level) {
      return;
    }
    let time = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.6fZ");
    let (name, code) = match level {
      Level::Debug => ("Debug", 94),
      Level::Info => ("Info ", 93),
      Level::Warn => ("Warn ", 95),
      Level::Error => ("Error", 91),
    };
    let tags: Vec<String> = self.tags.iter().map(|t| paint(32, t)).collect();
    let line = format!(
      "{} {} [{}] {message}\n",
      paint(36, &time.to_string()),
      paint(code, name),
      tags.join("|")
    );
    // A log line that cannot be written is dropped; mining goes on.
    let _ = std::io::stdout().lock().write_all(line.as_bytes());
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
}

fn paint(code: u8, text: &str) -> String {
  if *COLOR {
    format!("\x1b[{code}m{text}\x1b[0m")
  } else {
    text.to_owned()
  }
}

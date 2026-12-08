//! Logging as chainweb-node's `logging` configuration sets it up, on
//! `tracing`: a threshold (`logger.log_level`), where messages go and how
//! they are written (`backend`), and filter rules that hold a component's
//! messages to a stricter level (`filter`). A component is a `tracing`
//! target: `cut`, `pact`, `mempool`, `miner`, `p2p`, `backup`, `node`.

use std::fmt;
use std::fs::OpenOptions;
use std::io::IsTerminal;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;

use pactbox_value::json::Json;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::fmt::writer::BoxMakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use super::At;

/// chainweb-node's log levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
  Quiet,
  Error,
  Warn,
  Info,
  Debug,
}

impl FromStr for Level {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    match s.to_lowercase().as_str() {
      "quiet" => Ok(Self::Quiet),
      "error" => Ok(Self::Error),
      "warn" | "warning" => Ok(Self::Warn),
      "info" => Ok(Self::Info),
      "debug" => Ok(Self::Debug),
      _ => Err(format!("unknown log level: {s}")),
    }
  }
}

impl fmt::Display for Level {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Quiet => "quiet",
      Self::Error => "error",
      Self::Warn => "warn",
      Self::Info => "info",
      Self::Debug => "debug",
    })
  }
}

impl Level {
  fn filter(self) -> LevelFilter {
    match self {
      Self::Quiet => LevelFilter::OFF,
      Self::Error => LevelFilter::ERROR,
      Self::Warn => LevelFilter::WARN,
      Self::Info => LevelFilter::INFO,
      Self::Debug => LevelFilter::DEBUG,
    }
  }
}

/// Where messages go: `stdout`, `stderr` or `file:<path>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handle {
  Stdout,
  Stderr,
  File(PathBuf),
}

impl FromStr for Handle {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    match s {
      "stdout" => Ok(Self::Stdout),
      "stderr" => Ok(Self::Stderr),
      _ => match s.strip_prefix("file:") {
        Some(path) => Ok(Self::File(PathBuf::from(path))),
        None => Err(format!(
          "log handle {s}: only stdout, stderr and file:<path> are supported"
        )),
      },
    }
  }
}

impl fmt::Display for Handle {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Stdout => f.write_str("stdout"),
      Self::Stderr => f.write_str("stderr"),
      Self::File(p) => write!(f, "file:{}", p.display()),
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
  Text,
  Json,
}

impl FromStr for Format {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    match s.to_lowercase().as_str() {
      "text" => Ok(Self::Text),
      "json" => Ok(Self::Json),
      _ => Err(format!("unknown log format: {s}")),
    }
  }
}

impl fmt::Display for Format {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Text => "text",
      Self::Json => "json",
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
  Auto,
  On,
  Off,
}

impl FromStr for Color {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    match s.to_lowercase().as_str() {
      "auto" => Ok(Self::Auto),
      "always" | "true" | "on" => Ok(Self::On),
      "never" | "false" | "off" => Ok(Self::Off),
      _ => Err(format!("unknown color option: {s}")),
    }
  }
}

impl fmt::Display for Color {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Auto => "auto",
      Self::On => "true",
      Self::Off => "false",
    })
  }
}

/// A filter rule: the component's messages above `level` are dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
  pub component: String,
  pub level: Level,
}

impl FromStr for Rule {
  type Err = String;

  /// `--log-filter-rule`'s `KEY:VALUE:LOGLEVEL`, `KEY` being `component`.
  fn from_str(s: &str) -> Result<Self, String> {
    match s.split(':').collect::<Vec<_>>().as_slice() {
      ["component", value, level] => Ok(Self {
        component: (*value).to_owned(),
        level: level.parse()?,
      }),
      [_, _, _] => Err(format!("log filter rule {s}: only the key component is supported")),
      [_, _, _, _] => Err(format!("log filter rule {s}: a rate is not supported")),
      _ => Err(format!("expecting KEY:VALUE:LOGLEVEL[:RATE], but got {s}")),
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logging {
  pub level: Level,
  pub handle: Handle,
  pub format: Format,
  pub color: Color,
  pub rules: Vec<Rule>,
  /// The level of components no rule names.
  pub default: Level,
}

fn rule_of(json: &Json, path: &str) -> Result<Rule, String> {
  let text = |key: &str| {
    json
      .get(key)
      .and_then(Json::as_str)
      .ok_or_else(|| format!("{path}.{key}: expected a string"))
  };
  if text("key")? != "component" {
    return Err(format!("{path}.key: only the key component is supported"));
  }
  match json.get("rate") {
    None => {},
    Some(Json::Number(r)) if matches!(r.as_str(), "1" | "1.0") => {},
    Some(_) => return Err(format!("{path}.rate: a rate other than 1 is not supported")),
  }
  Ok(Rule {
    component: text("value")?.to_owned(),
    level: text("level")?.parse()?,
  })
}

impl Logging {
  pub(super) fn of(tree: &Json) -> Result<Self, String> {
    let at = At { tree };
    let rules = at
      .json("logging.filter.rules")?
      .as_array()
      .ok_or("logging.filter.rules: expected a list")?
      .iter()
      .enumerate()
      .map(|(i, r)| rule_of(r, &format!("logging.filter.rules[{i}]")))
      .collect::<Result<_, _>>()?;
    Ok(Self {
      level: at.text("logging.logger.log_level")?.parse()?,
      handle: at.text("logging.backend.handle")?.parse()?,
      format: at.text("logging.backend.format")?.parse()?,
      color: at.text("logging.backend.color")?.parse()?,
      rules,
      default: at.text("logging.filter.default")?.parse()?,
    })
  }

  pub(super) fn write(&self, put: &mut impl FnMut(&str, Json)) {
    put("logging.logger.log_level", Json::String(self.level.to_string()));
    put("logging.backend.handle", Json::String(self.handle.to_string()));
    put("logging.backend.format", Json::String(self.format.to_string()));
    put("logging.backend.color", Json::String(self.color.to_string()));
    put("logging.filter.default", Json::String(self.default.to_string()));
    let rules = self
      .rules
      .iter()
      .map(|r| {
        Json::Object(
          [
            ("key".to_owned(), Json::String("component".to_owned())),
            ("value".to_owned(), Json::String(r.component.clone())),
            ("level".to_owned(), Json::String(r.level.to_string())),
            ("rate".to_owned(), Json::Number("1".to_owned())),
          ]
          .into_iter()
          .collect(),
        )
      })
      .collect();
    put("logging.filter.rules", Json::Array(rules));
  }

  /// What passes: each component at the stricter of the threshold and its
  /// rule, the rest at the stricter of the threshold and the default.
  #[must_use]
  pub fn targets(&self) -> Targets {
    let mut targets = Targets::new().with_default(self.level.min(self.default).filter());
    for r in &self.rules {
      targets = targets.with_target(r.component.clone(), self.level.min(r.level).filter());
    }
    targets
  }

  /// Installs the logger for the process.
  ///
  /// # Errors
  ///
  /// A log file that cannot be opened, or a logger already installed.
  pub fn install(&self) -> Result<(), String> {
    let (writer, terminal) = match &self.handle {
      Handle::Stdout => (BoxMakeWriter::new(std::io::stdout), std::io::stdout().is_terminal()),
      Handle::Stderr => (BoxMakeWriter::new(std::io::stderr), std::io::stderr().is_terminal()),
      Handle::File(path) => {
        let file = OpenOptions::new()
          .create(true)
          .append(true)
          .open(path)
          .map_err(|e| format!("{}: {e}", path.display()))?;
        (BoxMakeWriter::new(Mutex::new(file)), false)
      },
    };
    let ansi = match self.color {
      Color::Auto => crate::ui::should_ansi_for_terminal(terminal),
      Color::On => true,
      Color::Off => false,
    };
    let registry = tracing_subscriber::registry().with(self.targets());
    let installed = match self.format {
      Format::Text => registry
        .with(tracing_subscriber::fmt::layer().with_writer(writer).with_ansi(ansi))
        .try_init(),
      Format::Json => registry
        .with(
          tracing_subscriber::fmt::layer()
            .json()
            .with_ansi(false)
            .with_writer(writer),
        )
        .try_init(),
    };
    installed.map_err(|e| e.to_string())
  }
}

//! The server's YAML configuration, read as the reference's `Config`
//! decoder reads it, with the reference's text for each failure.

use std::fmt;
use std::path::{Path, PathBuf};

use kda_pact_api::{PathElement, YamlError, parse_yaml};
use kda_pact_value::json::{Json, decimal_from_number};
use kda_pact_value::show;

/// `port` and `verbose` are required; the others may be absent or `null`.
/// Keys the reference's Pact 4 server read (`gasRate`, `entity`,
/// `pragmas`, `execConfig`) are ignored, as Pact 5 ignores them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
  /// Any 64-bit integer is accepted here; one that is not a TCP port fails
  /// when the server binds, as in the reference.
  pub port: i64,
  /// The directory of `pactdb.sqlite`; without one the database is held in
  /// memory.
  pub persist_dir: Option<PathBuf>,
  /// The directory of `pact-server.log`; without one requests are logged
  /// to stdout.
  pub log_dir: Option<PathBuf>,
  /// Read and required, but changes nothing.
  pub verbose: bool,
  /// Read, but every command runs with free gas.
  pub gas_limit: Option<i64>,
}

/// Why a configuration could not be read. `Display` is the reference's
/// `prettyPrintParseException`, which `pact -s` prints before exiting with
/// status 0; YAML syntax errors carry this parser's own message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
  NotFound(PathBuf),
  Io(String),
  Yaml(YamlError),
  /// aeson's path and message.
  Decode {
    path: Option<&'static str>,
    message: String,
  },
}

impl fmt::Display for ConfigError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NotFound(p) => write!(f, "YAML exception:\nYaml file not found: {}", p.display()),
      Self::Io(e) => write!(f, "YAML exception:\n{e}"),
      Self::Yaml(YamlError::Syntax(e)) => write!(f, "YAML parse exception:\n{e}"),
      Self::Yaml(YamlError::MultipleDocuments) => f.write_str("Multiple YAML documents encountered"),
      Self::Yaml(YamlError::UnknownAlias(a)) => write!(f, "Unknown alias `{a}`"),
      Self::Yaml(YamlError::NonStringKey(path)) => {
        f.write_str("Error in $")?;
        for e in path.iter().rev() {
          match e {
            PathElement::Index(i) => write!(f, "[{i}]")?,
            PathElement::Key(k) => write_key(f, k)?,
          }
        }
        f.write_str(": Non-string keys are not supported")
      },
      Self::Decode { path, message } => {
        write!(
          f,
          "Aeson exception:\nError in ${}: {message}",
          path.map_or(String::new(), |k| format!(".{k}"))
        )
      },
    }
  }
}

impl std::error::Error for ConfigError {}

/// aeson's rendering of an object key in a path.
fn write_key(f: &mut fmt::Formatter<'_>, k: &str) -> fmt::Result {
  let mut chars = k.chars();
  if chars.next().is_some_and(char::is_alphabetic) && chars.all(char::is_alphanumeric) {
    return write!(f, ".{k}");
  }
  f.write_str("['")?;
  for c in k.chars() {
    match c {
      '\'' => f.write_str("\\'")?,
      '\\' => f.write_str("\\\\")?,
      c => write!(f, "{c}")?,
    }
  }
  f.write_str("']")
}

impl ServerConfig {
  /// Reads the configuration file at `path`.
  ///
  /// # Errors
  ///
  /// A missing or unreadable file, malformed YAML, or a document the
  /// reference's decoder rejects.
  pub fn load(path: &Path) -> Result<Self, ConfigError> {
    let text = match std::fs::read_to_string(path) {
      Ok(t) => t,
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ConfigError::NotFound(path.to_owned())),
      Err(e) => return Err(ConfigError::Io(e.to_string())),
    };
    Self::from_yaml(&text)
  }

  /// Reads a configuration document.
  ///
  /// # Errors
  ///
  /// Malformed YAML, or a document the reference's decoder rejects.
  pub fn from_yaml(text: &str) -> Result<Self, ConfigError> {
    let doc = parse_yaml(text).map_err(ConfigError::Yaml)?;
    let Json::Object(fields) = &doc else {
      return Err(ConfigError::Decode {
        path: None,
        message: format!(
          "parsing Config failed, expected Object, but encountered {}",
          type_name(&doc)
        ),
      });
    };
    let required = |key: &'static str| {
      fields.get(key).ok_or_else(|| ConfigError::Decode {
        path: None,
        message: format!("key \"{key}\" not found"),
      })
    };
    let optional = |key: &'static str| fields.get(key).filter(|j| !matches!(j, Json::Null));
    let port = int("port", required("port")?)?;
    let persist_dir = optional("persistDir").map(|j| string("persistDir", j)).transpose()?;
    let log_dir = optional("logDir").map(|j| string("logDir", j)).transpose()?;
    let verbose = match required("verbose")? {
      Json::Bool(b) => *b,
      j => return Err(mismatch("verbose", "expected Bool", j)),
    };
    let gas_limit = optional("gasLimit").map(|j| int("gasLimit", j)).transpose()?;
    Ok(Self {
      port,
      persist_dir,
      log_dir,
      verbose,
      gas_limit,
    })
  }
}

fn type_name(j: &Json) -> &'static str {
  match j {
    Json::Null => "Null",
    Json::Bool(_) => "Boolean",
    Json::Number(_) => "Number",
    Json::String(_) => "String",
    Json::Array(_) => "Array",
    Json::Object(_) => "Object",
  }
}

fn mismatch(key: &'static str, expected: &str, j: &Json) -> ConfigError {
  ConfigError::Decode {
    path: Some(key),
    message: format!("{expected}, but encountered {}", type_name(j)),
  }
}

fn string(key: &'static str, j: &Json) -> Result<PathBuf, ConfigError> {
  match j {
    Json::String(s) => Ok(PathBuf::from(s)),
    j => Err(mismatch(key, "expected String", j)),
  }
}

/// aeson's `Int`: a number whose value is a whole number in range.
fn int(key: &'static str, j: &Json) -> Result<i64, ConfigError> {
  let Json::Number(n) = j else {
    return Err(mismatch(key, "parsing Int failed, expected Number", j));
  };
  let value = decimal_from_number(n);
  value
    .as_ref()
    .filter(|d| d.places() == 0)
    .and_then(|d| d.mantissa().to_i64())
    .ok_or_else(|| ConfigError::Decode {
      path: Some(key),
      message: format!(
        "parsing Int failed, value is either floating or will cause over or underflow {}",
        value.map_or_else(|| n.clone(), |d| show::scientific(&d))
      ),
    })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn err(text: &str) -> String {
    ServerConfig::from_yaml(text).unwrap_err().to_string()
  }

  #[test]
  fn reads_the_reference_keys() {
    let c = ServerConfig::from_yaml("port: 8080\nverbose: yes\npersistDir: db\nlogDir: null\ngasRate: 3\n").unwrap();
    assert_eq!(
      c,
      ServerConfig {
        port: 8080,
        persist_dir: Some("db".into()),
        log_dir: None,
        verbose: true,
        gas_limit: None,
      }
    );
  }

  /// Recorded from `pact -s` 5.4.1.
  #[test]
  fn reports_the_reference_errors() {
    assert_eq!(
      err("port: 1"),
      "Aeson exception:\nError in $: key \"verbose\" not found"
    );
    assert_eq!(
      err("verbose: false"),
      "Aeson exception:\nError in $: key \"port\" not found"
    );
    assert_eq!(
      err("port: \"x\"\nverbose: false"),
      "Aeson exception:\nError in $.port: parsing Int failed, expected Number, but encountered String"
    );
    assert_eq!(
      err("port: 18093\nverbose: 1"),
      "Aeson exception:\nError in $.verbose: expected Bool, but encountered Number"
    );
    assert_eq!(
      err("[1,2]"),
      "Aeson exception:\nError in $: parsing Config failed, expected Object, but encountered Array"
    );
    assert_eq!(
      err(""),
      "Aeson exception:\nError in $: parsing Config failed, expected Object, but encountered Null"
    );
    assert_eq!(
      err("port: 18094.5\nverbose: false"),
      "Aeson exception:\nError in $.port: parsing Int failed, value is either floating or will cause over or underflow 18094.5"
    );
    assert_eq!(
      err("port: 99999999999999999999\nverbose: false"),
      "Aeson exception:\nError in $.port: parsing Int failed, value is either floating or will cause over or underflow 9.9999999999999999999e19"
    );
    assert_eq!(
      err("port: 1\nverbose: false\ngasLimit: \"x\""),
      "Aeson exception:\nError in $.gasLimit: parsing Int failed, expected Number, but encountered String"
    );
    assert_eq!(
      err("port: 1\nverbose: false\npersistDir: 5"),
      "Aeson exception:\nError in $.persistDir: expected String, but encountered Number"
    );
    assert_eq!(
      ServerConfig::load(Path::new("nonexist.yaml")).unwrap_err().to_string(),
      "YAML exception:\nYaml file not found: nonexist.yaml"
    );
  }
}

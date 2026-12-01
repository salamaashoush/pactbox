//! Version parsing, legacy Haskell Pact rejection, and project version-file discovery.

use std::cmp::Ordering;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Parsed semantic version `major.minor.patch` with optional pre-release suffix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
  pub major: u64,
  pub minor: u64,
  pub patch: u64,
  pub pre: Option<String>,
}

impl Version {
  /// Parses `0.1.0`, `v0.1.0`, or `0.1.0-rc.1`.
  ///
  /// # Errors
  ///
  /// Malformed version string or rejected legacy Haskell Pact 4.x/5.x request.
  pub fn parse(raw: &str) -> Result<Self, String> {
    let trimmed = raw.trim().trim_start_matches('v');
    if trimmed.is_empty() {
      return Err("empty version string".to_owned());
    }
    let (core, pre) = match trimmed.split_once('-') {
      Some((c, p)) if !p.is_empty() => (c, Some(p.to_owned())),
      Some(_) => return Err(format!("invalid version `{raw}`: trailing hyphen")),
      None => (trimmed, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
      // Check if someone wrote legacy "4.13" or "5.4" to give a clear message.
      if let Some(first) = parts.first().and_then(|p| p.parse::<u64>().ok()) {
        reject_legacy_haskell(first, raw)?;
      }
      return Err(format!("invalid version `{raw}`: expected major.minor.patch"));
    }
    let major = parts[0]
      .parse::<u64>()
      .map_err(|_| format!("invalid major version in `{raw}`"))?;
    let minor = parts[1]
      .parse::<u64>()
      .map_err(|_| format!("invalid minor version in `{raw}`"))?;
    let patch = parts[2]
      .parse::<u64>()
      .map_err(|_| format!("invalid patch version in `{raw}`"))?;
    reject_legacy_haskell(major, raw)?;
    Ok(Self {
      major,
      minor,
      patch,
      pre,
    })
  }
}

fn reject_legacy_haskell(major: u64, raw: &str) -> Result<(), String> {
  if major == 4 || major == 5 {
    return Err(format!(
      "version `{raw}` looks like a legacy Haskell Pact {major}.x release; \
       this pactup manages the Rust Kadena toolchain only — use the archived \
       kadena-community/pactup if you need legacy Haskell binaries"
    ));
  }
  Ok(())
}

impl Ord for Version {
  fn cmp(&self, other: &Self) -> Ordering {
    (self.major, self.minor, self.patch)
      .cmp(&(other.major, other.minor, other.patch))
      .then_with(|| match (&self.pre, &other.pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => a.cmp(b),
      })
  }
}

impl PartialOrd for Version {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

impl fmt::Display for Version {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.pre {
      Some(pre) => write!(f, "{}.{}.{}-{pre}", self.major, self.minor, self.patch),
      None => write!(f, "{}.{}.{}", self.major, self.minor, self.patch),
    }
  }
}

/// A version request discovered from a project file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoveredVersion {
  pub version: String,
  pub source: PathBuf,
}

/// Walks up from `start` looking for a version pin in priority order:
/// `pact.toml` (`[toolchain].pact`), `.pact-version`, `.pactrc`, `package.json` (`engines.pact`).
///
/// # Errors
///
/// Malformed `pact.toml` or `package.json` where a version pin was expected.
pub fn discover_version(start: &Path) -> Result<Option<DiscoveredVersion>, String> {
  let mut dir = Some(start);
  while let Some(current) = dir {
    let manifest = current.join("pact.toml");
    if manifest.is_file() {
      let text = fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
      if let Some(pin) = read_pact_toml(&text, &manifest)? {
        return Ok(Some(DiscoveredVersion {
          version: pin,
          source: manifest,
        }));
      }
    }
    for name in [".pact-version", ".pactrc"] {
      let file = current.join(name);
      if file.is_file() {
        let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(pin) = first_pin_line(&text) {
          return Ok(Some(DiscoveredVersion {
            version: pin,
            source: file,
          }));
        }
      }
    }
    let pkg = current.join("package.json");
    if pkg.is_file() {
      let text = fs::read_to_string(&pkg).map_err(|e| format!("{}: {e}", pkg.display()))?;
      if let Some(pin) = read_package_json(&text, &pkg)? {
        return Ok(Some(DiscoveredVersion {
          version: pin,
          source: pkg,
        }));
      }
    }
    dir = current.parent();
  }
  Ok(None)
}

fn read_pact_toml(text: &str, path: &Path) -> Result<Option<String>, String> {
  let doc: toml_edit::DocumentMut = text
    .parse()
    .map_err(|e| format!("{}: invalid TOML: {e}", path.display()))?;
  let Some(value) = doc
    .get("toolchain")
    .and_then(|t| t.get("pact"))
    .and_then(|v| v.as_str())
  else {
    return Ok(None);
  };
  let trimmed = value.trim();
  Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn read_package_json(text: &str, path: &Path) -> Result<Option<String>, String> {
  let parsed: serde_json::Value =
    serde_json::from_str(text).map_err(|e| format!("{}: invalid JSON: {e}", path.display()))?;
  let Some(value) = parsed
    .get("engines")
    .and_then(|e| e.get("pact"))
    .and_then(serde_json::Value::as_str)
  else {
    return Ok(None);
  };
  let trimmed = value.trim();
  Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
}

fn first_pin_line(text: &str) -> Option<String> {
  text
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty() && !line.starts_with('#'))
    .map(str::to_owned)
}

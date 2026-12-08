//! `pact.lock`: every resolved package with its source pinned (a path, a
//! git commit, or a network's module hashes) and the checksum of its
//! files, and per real network the binding in force and the hashes of the
//! modules that must already be there.
//!
//! The file is TOML, written in one canonical order (packages and networks
//! by name, a version marker first) so that a change shows as the lines it
//! changes. `source` is a URL-like string with a scheme, which leaves room
//! for a registry later.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::str::FromStr;

use pactbox_chainweb_version::ChainId;
use pactbox_project::Chains;
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::checksum::Checksum;

/// The format this crate reads and writes.
pub const LOCK_VERSION: i64 = 1;

/// The lock's file name, beside `pact.toml`.
pub const LOCK: &str = "pact.lock";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
  /// A directory, relative to the lock's own with `/` separators.
  Path(String),
  /// A repository at a full commit.
  Git { url: String, commit: String },
  /// Modules already deployed on a network.
  Chain { network: String },
}

impl fmt::Display for Source {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Path(p) => write!(f, "path+{p}"),
      Self::Git { url, commit } => write!(f, "git+{url}#{commit}"),
      Self::Chain { network } => write!(f, "chain+{network}"),
    }
  }
}

impl FromStr for Source {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    let (scheme, rest) = s
      .split_once('+')
      .ok_or_else(|| format!("`{s}`: expected <scheme>+<location>"))?;
    match scheme {
      "path" => Ok(Self::Path(rest.to_owned())),
      "git" => {
        let (url, commit) = rest
          .rsplit_once('#')
          .ok_or_else(|| format!("`{s}`: a git source ends with #<commit>"))?;
        if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
          return Err(format!("`{s}`: `{commit}` is not a full commit"));
        }
        Ok(Self::Git {
          url: url.to_owned(),
          commit: commit.to_owned(),
        })
      },
      "chain" => Ok(Self::Chain {
        network: rest.to_owned(),
      }),
      other => Err(format!("`{s}`: unknown source `{other}`")),
    }
  }
}

/// A module an on-chain source pins: its hash on some of a network's
/// chains, and the checksum of the code it was fetched with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedModule {
  pub name: String,
  /// The module hash, base64url, as `describe-module` gives it.
  pub hash: String,
  pub code: Checksum,
  pub chains: Chains,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedPackage {
  pub name: String,
  /// The manifest's `version`; an on-chain source has none.
  pub version: Option<String>,
  pub source: Source,
  /// The tag a git dependency asked for, which resolved to the commit.
  pub tag: Option<String>,
  /// The package's directory within a git source.
  pub member: Option<String>,
  /// Of the package's files; an on-chain source pins its modules instead.
  pub checksum: Option<Checksum>,
  pub modules: Vec<LockedModule>,
  /// By name, sorted.
  pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockedNetwork {
  /// The network id.
  pub name: String,
  /// Home namespaces and where they are deployed on this network.
  pub bind: BTreeMap<String, String>,
  /// Modules that must be on this network, and their hashes.
  pub existing: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lock {
  /// Sorted by name, one entry each.
  pub packages: Vec<LockedPackage>,
  /// Sorted by name.
  pub networks: Vec<LockedNetwork>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockError {
  /// The key path, `package[2].checksum`.
  pub at: String,
  pub message: String,
}

impl fmt::Display for LockError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if self.at.is_empty() {
      write!(f, "{LOCK}: {}", self.message)
    } else {
      write!(f, "{LOCK}: {}: {}", self.at, self.message)
    }
  }
}

impl std::error::Error for LockError {}

fn fail<T>(at: &str, message: impl Into<String>) -> Result<T, LockError> {
  Err(LockError {
    at: at.to_owned(),
    message: message.into(),
  })
}

impl Lock {
  #[must_use]
  pub fn package(&self, name: &str) -> Option<&LockedPackage> {
    self.packages.iter().find(|p| p.name == name)
  }

  #[must_use]
  pub fn network(&self, name: &str) -> Option<&LockedNetwork> {
    self.networks.iter().find(|n| n.name == name)
  }

  /// # Errors
  ///
  /// Text that is not TOML, an unknown version, or an entry with a
  /// missing, unknown or malformed key.
  pub fn parse(text: &str) -> Result<Self, LockError> {
    let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| LockError {
      at: String::new(),
      message: e.message().to_owned(),
    })?;
    let root = doc.as_table();
    keys(root, "", &["version", "package", "network"])?;
    match root.get("version").and_then(Item::as_integer) {
      Some(LOCK_VERSION) => {},
      Some(v) => {
        return fail(
          "version",
          format!("version {v} is newer than this pact reads ({LOCK_VERSION})"),
        );
      },
      None => return fail("version", "missing"),
    }
    let mut lock = Self::default();
    for (i, t) in array_of_tables(root, "package")?.into_iter().enumerate() {
      lock.packages.push(package(t, &format!("package[{i}]"))?);
    }
    for (i, t) in array_of_tables(root, "network")?.into_iter().enumerate() {
      lock.networks.push(network(t, &format!("network[{i}]"))?);
    }
    let mut names: Vec<&str> = lock.packages.iter().map(|p| p.name.as_str()).collect();
    names.sort_unstable();
    if let Some(twice) = names.windows(2).find_map(|w| match w {
      [a, b] if a == b => Some(*a),
      _ => None,
    }) {
      return fail("package", format!("`{twice}` is locked twice"));
    }
    Ok(lock)
  }
}

fn keys(t: &Table, at: &str, allowed: &[&str]) -> Result<(), LockError> {
  match t.iter().find(|(k, _)| !allowed.contains(k)) {
    Some((k, _)) => fail(at, format!("unknown key `{k}`")),
    None => Ok(()),
  }
}

fn array_of_tables<'a>(t: &'a Table, key: &str) -> Result<Vec<&'a Table>, LockError> {
  match t.get(key) {
    None => Ok(Vec::new()),
    Some(Item::ArrayOfTables(a)) => Ok(a.iter().collect()),
    Some(_) => fail(key, "expected [[...]] tables"),
  }
}

fn string(t: &Table, at: &str, key: &str) -> Result<Option<String>, LockError> {
  match t.get(key) {
    None => Ok(None),
    Some(i) => match i.as_str() {
      Some(s) => Ok(Some(s.to_owned())),
      None => fail(&format!("{at}.{key}"), "expected a string"),
    },
  }
}

fn required(t: &Table, at: &str, key: &str) -> Result<String, LockError> {
  string(t, at, key)?.map_or_else(|| fail(&format!("{at}.{key}"), "missing"), Ok)
}

fn parsed<T: FromStr<Err = String>>(t: &Table, at: &str, key: &str) -> Result<Option<T>, LockError> {
  string(t, at, key)?
    .map(|s| s.parse().or_else(|e| fail(&format!("{at}.{key}"), e)))
    .transpose()
}

fn strings(t: &Table, at: &str, key: &str) -> Result<Vec<String>, LockError> {
  let Some(item) = t.get(key) else {
    return Ok(Vec::new());
  };
  let Some(a) = item.as_array() else {
    return fail(&format!("{at}.{key}"), "expected an array of strings");
  };
  a.iter()
    .map(|v| v.as_str().map(str::to_owned))
    .collect::<Option<Vec<_>>>()
    .map_or_else(|| fail(&format!("{at}.{key}"), "expected an array of strings"), Ok)
}

fn string_map(t: &Table, at: &str, key: &str) -> Result<BTreeMap<String, String>, LockError> {
  let Some(item) = t.get(key) else {
    return Ok(BTreeMap::new());
  };
  let Some(table) = item.as_table_like() else {
    return fail(&format!("{at}.{key}"), "expected a table of strings");
  };
  table
    .iter()
    .map(|(k, v)| v.as_str().map(|v| (k.to_owned(), v.to_owned())))
    .collect::<Option<BTreeMap<_, _>>>()
    .map_or_else(|| fail(&format!("{at}.{key}"), "expected a table of strings"), Ok)
}

fn package(t: &Table, at: &str) -> Result<LockedPackage, LockError> {
  keys(
    t,
    at,
    &[
      "name",
      "version",
      "source",
      "tag",
      "member",
      "checksum",
      "module",
      "dependencies",
    ],
  )?;
  let source: Source = parsed(t, at, "source")?.map_or_else(|| fail(&format!("{at}.source"), "missing"), Ok)?;
  let checksum = parsed(t, at, "checksum")?;
  let mut modules = Vec::new();
  for (i, m) in array_of_tables(t, "module")?.into_iter().enumerate() {
    modules.push(module(m, &format!("{at}.module[{i}]"))?);
  }
  match (&source, &checksum, modules.is_empty()) {
    (Source::Chain { .. }, None, false) | (Source::Path(_) | Source::Git { .. }, Some(_), true) => {},
    (Source::Chain { .. }, _, _) => return fail(at, "an on-chain source pins modules and has no checksum"),
    _ => return fail(at, "a path or git source has a checksum and no modules"),
  }
  let mut dependencies = strings(t, at, "dependencies")?;
  dependencies.sort();
  Ok(LockedPackage {
    name: required(t, at, "name")?,
    version: string(t, at, "version")?,
    source,
    tag: string(t, at, "tag")?,
    member: string(t, at, "member")?,
    checksum,
    modules,
    dependencies,
  })
}

fn module(t: &Table, at: &str) -> Result<LockedModule, LockError> {
  keys(t, at, &["name", "hash", "code", "chains"])?;
  let chains = match t.get("chains") {
    Some(i) if i.as_str() == Some("all") => Chains::All,
    Some(i) => match i.as_array().and_then(|a| {
      a.iter()
        .map(|v| v.as_integer().and_then(|n| u32::try_from(n).ok()))
        .collect::<Option<Vec<u32>>>()
    }) {
      Some(ids) => Chains::Only(ids.into_iter().map(ChainId).collect()),
      None => return fail(&format!("{at}.chains"), "expected \"all\" or an array of chain ids"),
    },
    None => return fail(&format!("{at}.chains"), "missing"),
  };
  Ok(LockedModule {
    name: required(t, at, "name")?,
    hash: required(t, at, "hash")?,
    code: parsed(t, at, "code")?.map_or_else(|| fail(&format!("{at}.code"), "missing"), Ok)?,
    chains,
  })
}

fn network(t: &Table, at: &str) -> Result<LockedNetwork, LockError> {
  keys(t, at, &["name", "bind", "existing"])?;
  Ok(LockedNetwork {
    name: required(t, at, "name")?,
    bind: string_map(t, at, "bind")?,
    existing: string_map(t, at, "existing")?,
  })
}

fn quote(s: &str) -> String {
  Value::from(s).to_string()
}

fn quoted_key(s: &str) -> String {
  toml_edit::Key::new(s).display_repr().into_owned()
}

impl fmt::Display for Lock {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    writeln!(f, "# Written by pact; edit pact.toml instead.")?;
    writeln!(f, "version = {LOCK_VERSION}")?;
    let mut packages: Vec<&LockedPackage> = self.packages.iter().collect();
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    for p in packages {
      let mut s = String::new();
      writeln!(s, "\n[[package]]")?;
      writeln!(s, "name = {}", quote(&p.name))?;
      if let Some(v) = &p.version {
        writeln!(s, "version = {}", quote(v))?;
      }
      writeln!(s, "source = {}", quote(&p.source.to_string()))?;
      if let Some(t) = &p.tag {
        writeln!(s, "tag = {}", quote(t))?;
      }
      if let Some(m) = &p.member {
        writeln!(s, "member = {}", quote(m))?;
      }
      if let Some(c) = &p.checksum {
        writeln!(s, "checksum = {}", quote(&c.to_string()))?;
      }
      if !p.dependencies.is_empty() {
        let deps: Vec<String> = p.dependencies.iter().map(|d| quote(d)).collect();
        writeln!(s, "dependencies = [{}]", deps.join(", "))?;
      }
      for m in &p.modules {
        writeln!(s, "\n[[package.module]]")?;
        writeln!(s, "name = {}", quote(&m.name))?;
        writeln!(s, "hash = {}", quote(&m.hash))?;
        writeln!(s, "code = {}", quote(&m.code.to_string()))?;
        match &m.chains {
          Chains::All => writeln!(s, "chains = \"all\"")?,
          Chains::Only(ids) => {
            let ids: Vec<String> = ids.iter().map(|c| c.0.to_string()).collect();
            writeln!(s, "chains = [{}]", ids.join(", "))?;
          },
        }
      }
      f.write_str(&s)?;
    }
    let mut networks: Vec<&LockedNetwork> = self.networks.iter().collect();
    networks.sort_by(|a, b| a.name.cmp(&b.name));
    let table = |map: &BTreeMap<String, String>| {
      let entries: Vec<String> = map
        .iter()
        .map(|(k, v)| format!("{} = {}", quoted_key(k), quote(v)))
        .collect();
      format!("{{ {} }}", entries.join(", "))
    };
    for n in networks {
      writeln!(f, "\n[[network]]")?;
      writeln!(f, "name = {}", quote(&n.name))?;
      if !n.bind.is_empty() {
        writeln!(f, "bind = {}", table(&n.bind))?;
      }
      if !n.existing.is_empty() {
        writeln!(f, "existing = {}", table(&n.existing))?;
      }
    }
    Ok(())
  }
}

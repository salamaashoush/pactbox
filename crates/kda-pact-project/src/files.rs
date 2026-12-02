//! A project on disk: its manifest, the contract files its globs match,
//! and the code and data files its `[[deploy]]` steps name, all read once
//! so that planning reads nothing.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kda_pact_api::parse_yaml;
use kda_pact_value::json::Json;

use crate::MANIFEST;
use crate::error::ManifestErrors;
use crate::manifest::{Code, Data, Manifest};

/// A source file, its path relative to the project root with `/`
/// separators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
  pub path: String,
  pub text: String,
}

#[derive(Clone, Debug)]
pub struct ProjectFiles {
  pub root: PathBuf,
  pub manifest: Manifest,
  /// In path order.
  pub contracts: Vec<SourceFile>,
  /// Each `[[deploy]]` step's code and data, by step name.
  pub steps: BTreeMap<String, (String, Option<Json>)>,
}

#[derive(Debug)]
pub enum LoadError {
  NotFound(PathBuf),
  Io { path: PathBuf, error: std::io::Error },
  Manifest(ManifestErrors),
  Data { path: PathBuf, message: String },
  NoProject(PathBuf),
}

impl fmt::Display for LoadError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NotFound(dir) => write!(f, "no {MANIFEST} in {} or any directory above it", dir.display()),
      Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
      Self::Manifest(e) => write!(f, "{e}"),
      Self::Data { path, message } => write!(f, "{}: {message}", path.display()),
      Self::NoProject(path) => write!(f, "{}: deploying needs a [project] table", path.display()),
    }
  }
}

impl std::error::Error for LoadError {}

/// The directory holding `pact.toml`, from `start` upwards.
#[must_use]
pub fn find_root(start: &Path) -> Option<PathBuf> {
  start
    .ancestors()
    .find(|d| d.join(MANIFEST).is_file())
    .map(Path::to_path_buf)
}

impl ProjectFiles {
  /// Reads the project whose `pact.toml` is in `root`.
  ///
  /// # Errors
  ///
  /// An unreadable file, an invalid manifest, a manifest with no
  /// `[project]`, or step data that is not YAML.
  pub fn load(root: &Path) -> Result<Self, LoadError> {
    let manifest_path = root.join(MANIFEST);
    let text = read(&manifest_path)?;
    let mut paths = Vec::new();
    walk(root, root, &mut paths)?;
    Self::assemble(root, &text, paths, &|path| read(&root.join(path)))
  }

  /// A project whose files are in memory, by path relative to the root,
  /// `pact.toml` among them: as the browser holds a project.
  ///
  /// # Errors
  ///
  /// As for [`ProjectFiles::load`], a missing file included.
  pub fn from_memory(files: &BTreeMap<String, String>) -> Result<Self, LoadError> {
    let root = PathBuf::new();
    let get = |path: &str| {
      files.get(path).cloned().ok_or_else(|| LoadError::Io {
        path: PathBuf::from(path),
        error: std::io::ErrorKind::NotFound.into(),
      })
    };
    let manifest = get(MANIFEST)?;
    Self::assemble(&root, &manifest, files.keys().cloned().collect(), &get)
  }

  /// The project from its manifest's text and the paths of its files,
  /// reading only the ones the manifest names.
  fn assemble(
    root: &Path,
    text: &str,
    mut paths: Vec<String>,
    read: &dyn Fn(&str) -> Result<String, LoadError>,
  ) -> Result<Self, LoadError> {
    let manifest_path = root.join(MANIFEST);
    let manifest = Manifest::parse(&manifest_path.display().to_string(), text).map_err(LoadError::Manifest)?;
    let Some(project) = &manifest.project else {
      return Err(LoadError::NoProject(manifest_path));
    };
    paths.sort();
    let mut contracts = Vec::new();
    for path in paths {
      if project.contracts.iter().any(|g| glob_matches(g, &path)) {
        let text = read(&path)?;
        contracts.push(SourceFile { path, text });
      }
    }
    let mut steps = BTreeMap::new();
    for step in &manifest.deploy {
      let code = match &step.code {
        Code::Inline(c) => c.clone(),
        Code::File(f) => read(f)?,
      };
      let data = match &step.data {
        None => None,
        Some(Data::Inline(j)) => Some(j.clone()),
        Some(Data::File(f)) => {
          let text = read(f)?;
          Some(parse_yaml(&text).map_err(|e| LoadError::Data {
            path: root.join(f),
            message: e.to_string(),
          })?)
        },
      };
      steps.insert(step.name.clone(), (code, data));
    }
    Ok(Self {
      root: root.to_path_buf(),
      manifest,
      contracts,
      steps,
    })
  }
}

/// Every project file's modification time, by path: what `pact dev`
/// compares to tell that something changed.
#[must_use]
pub fn stamps(root: &Path) -> BTreeMap<String, SystemTime> {
  let mut paths = Vec::new();
  if walk(root, root, &mut paths).is_err() {
    return BTreeMap::new();
  }
  paths
    .into_iter()
    .filter_map(|p| {
      let modified = std::fs::metadata(root.join(&p)).and_then(|m| m.modified()).ok()?;
      Some((p, modified))
    })
    .collect()
}

fn read(path: &Path) -> Result<String, LoadError> {
  std::fs::read_to_string(path).map_err(|error| LoadError::Io {
    path: path.to_path_buf(),
    error,
  })
}

/// Every file under `dir`, relative to `root`, skipping hidden entries
/// (`.git`, `.pact`), build/dependency trees, and deploy journals.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), LoadError> {
  const IGNORED_DIRS: &[&str] = &["node_modules", "target", "dist", "deployments", "build", "coverage"];
  let io = |error| LoadError::Io {
    path: dir.to_path_buf(),
    error,
  };
  for entry in std::fs::read_dir(dir).map_err(io)? {
    let entry = entry.map_err(io)?;
    let name = entry.file_name();
    let name = name.to_string_lossy();
    if name.starts_with('.') {
      continue;
    }
    let path = entry.path();
    let kind = entry.file_type().map_err(io)?;
    if kind.is_dir() {
      if IGNORED_DIRS.contains(&name.as_ref()) {
        continue;
      }
      walk(root, &path, out)?;
    } else if kind.is_file()
      && let Ok(rel) = path.strip_prefix(root)
    {
      let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
      out.push(parts.join("/"));
    }
  }
  Ok(())
}

/// A manifest glob: `/`-separated segments where `**` matches any number
/// of segments, `*` any run of characters within one, and `?` one.
#[must_use]
pub fn glob_matches(pattern: &str, path: &str) -> bool {
  let pattern: Vec<&str> = pattern.split('/').collect();
  let path: Vec<&str> = path.split('/').collect();
  segments(&pattern, &path)
}

fn segments(pattern: &[&str], path: &[&str]) -> bool {
  match pattern.split_first() {
    None => path.is_empty(),
    Some((&"**", rest)) => (0..=path.len()).any(|skip| segments(rest, &path[skip..])),
    Some((p, rest)) => path.split_first().is_some_and(|(s, tail)| {
      let p: Vec<char> = p.chars().collect();
      let s: Vec<char> = s.chars().collect();
      segment(&p, &s) && segments(rest, tail)
    }),
  }
}

fn segment(pattern: &[char], text: &[char]) -> bool {
  match pattern.split_first() {
    None => text.is_empty(),
    Some(('*', rest)) => (0..=text.len()).any(|skip| segment(rest, &text[skip..])),
    Some(('?', rest)) => text.split_first().is_some_and(|(_, tail)| segment(rest, tail)),
    Some((c, rest)) => text
      .split_first()
      .is_some_and(|(t, tail)| t == c && segment(rest, tail)),
  }
}

#[cfg(test)]
mod tests {
  use super::glob_matches;

  #[test]
  fn globs_match_segments() {
    assert!(glob_matches("pact/**/*.pact", "pact/todos.pact"));
    assert!(glob_matches("pact/**/*.pact", "pact/a/b/todos.pact"));
    assert!(!glob_matches("pact/**/*.pact", "pact/todos.repl"));
    assert!(!glob_matches("pact/*.pact", "pact/a/todos.pact"));
    assert!(glob_matches("pact/t?dos.pact", "pact/todos.pact"));
    assert!(!glob_matches("pact/*.pact", "other/todos.pact"));
  }
}

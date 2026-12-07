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

/// Modification times of the project files `pact dev` watches: `pact.toml`,
/// `pact.lock`, `.pact/deployments`, configured contract/test `.pact` files,
/// and any file referenced by `[[deploy]]` steps (never `src/` unless
/// explicitly configured, and never `[codegen] out` or `vendor/`).
#[must_use]
pub fn stamps(root: &Path) -> BTreeMap<String, SystemTime> {
  let mut out = BTreeMap::new();
  record_file(root, MANIFEST, &mut out);
  record_file(root, "pact.lock", &mut out);
  let deployments = root.join(".pact").join("deployments");
  if deployments.is_dir() {
    let mut deploy_files = Vec::new();
    let _ = walk_deployments(root, &deployments, &mut deploy_files);
    for p in deploy_files {
      record_file(root, &p, &mut out);
    }
  }
  let manifest_path = root.join(MANIFEST);
  let Ok(text) = std::fs::read_to_string(&manifest_path) else {
    return out;
  };
  let Ok(manifest) = Manifest::parse(&manifest_path.display().to_string(), &text) else {
    return out;
  };
  let Some(project) = &manifest.project else {
    return out;
  };
  let codegen_out = normalize_rel(&manifest.codegen.out);
  let watches_src = project
    .contracts
    .iter()
    .chain(&project.tests)
    .any(|g| starts_with_dir(g, "src"));
  let mut paths = Vec::new();
  if walk_scoped(root, root, codegen_out, !watches_src, &mut paths).is_ok() {
    for p in paths {
      if is_under(&p, codegen_out) {
        continue;
      }
      let is_contract = project.contracts.iter().any(|g| glob_matches(g, &p));
      let is_test_pact = Path::new(&p)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pact"))
        && project.tests.iter().any(|g| glob_matches(g, &p));
      if is_contract || is_test_pact {
        record_file(root, &p, &mut out);
      }
    }
  }
  for step in &manifest.deploy {
    if let Code::File(f) = &step.code {
      let rel = normalize_rel(f);
      if !is_under(rel, codegen_out) {
        record_file(root, rel, &mut out);
      }
    }
    if let Some(Data::File(f)) = &step.data {
      let rel = normalize_rel(f);
      if !is_under(rel, codegen_out) {
        record_file(root, rel, &mut out);
      }
    }
  }
  out
}

fn record_file(root: &Path, rel: &str, out: &mut BTreeMap<String, SystemTime>) {
  if let Ok(meta) = std::fs::metadata(root.join(rel))
    && meta.is_file()
    && let Ok(modified) = meta.modified()
  {
    out.insert(rel.to_owned(), modified);
  }
}

fn normalize_rel(path: &str) -> &str {
  let trimmed = path.trim_start_matches("./").trim_end_matches('/');
  if trimmed == "." { "" } else { trimmed }
}

fn is_under(path: &str, prefix: &str) -> bool {
  if prefix.is_empty() {
    return false;
  }
  path == prefix || path.strip_prefix(prefix).is_some_and(|rest| rest.starts_with('/'))
}

fn starts_with_dir(glob: &str, dir: &str) -> bool {
  let trimmed = glob.trim_start_matches("./");
  trimmed == dir || trimmed.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

fn walk_deployments(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), LoadError> {
  let io = |error| LoadError::Io {
    path: dir.to_path_buf(),
    error,
  };
  for entry in std::fs::read_dir(dir).map_err(io)? {
    let entry = entry.map_err(io)?;
    let name = entry.file_name();
    let name = name.to_string_lossy();
    if name == "journal.lock" {
      continue;
    }
    let path = entry.path();
    let kind = entry.file_type().map_err(io)?;
    if kind.is_dir() {
      walk_deployments(root, &path, out)?;
    } else if kind.is_file()
      && let Ok(rel) = path.strip_prefix(root)
    {
      out.push(rel_slash(rel));
    }
  }
  Ok(())
}

fn rel_slash(rel: &Path) -> String {
  rel
    .components()
    .map(|c| c.as_os_str().to_string_lossy().into_owned())
    .collect::<Vec<_>>()
    .join("/")
}

fn read(path: &Path) -> Result<String, LoadError> {
  std::fs::read_to_string(path).map_err(|error| LoadError::Io {
    path: path.to_path_buf(),
    error,
  })
}

const IGNORED_DIRS: &[&str] = &[
  "node_modules",
  "target",
  "dist",
  "deployments",
  "build",
  "coverage",
  "vendor",
];

/// Every file under `dir`, relative to `root`, skipping hidden entries
/// (`.git`, `.pact`), build/dependency trees, vendored packages, and deploy
/// journals.
fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), LoadError> {
  walk_scoped(root, dir, "", false, out)
}

fn walk_scoped(
  root: &Path,
  dir: &Path,
  skip_rel: &str,
  skip_top_src: bool,
  out: &mut Vec<String>,
) -> Result<(), LoadError> {
  let io = |error| LoadError::Io {
    path: dir.to_path_buf(),
    error,
  };
  let at_root = dir == root;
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
      if IGNORED_DIRS.contains(&name.as_ref()) || (at_root && skip_top_src && name.as_ref() == "src") {
        continue;
      }
      if !skip_rel.is_empty()
        && let Ok(rel) = path.strip_prefix(root)
        && is_under(&rel_slash(rel), skip_rel)
      {
        continue;
      }
      walk_scoped(root, &path, skip_rel, skip_top_src, out)?;
    } else if kind.is_file()
      && let Ok(rel) = path.strip_prefix(root)
    {
      out.push(rel_slash(rel));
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
  use std::path::PathBuf;

  use super::{ProjectFiles, glob_matches, stamps};

  #[test]
  fn globs_match_segments() {
    assert!(glob_matches("pact/**/*.pact", "pact/todos.pact"));
    assert!(glob_matches("pact/**/*.pact", "pact/a/b/todos.pact"));
    assert!(!glob_matches("pact/**/*.pact", "pact/todos.repl"));
    assert!(!glob_matches("pact/*.pact", "pact/a/todos.pact"));
    assert!(glob_matches("pact/t?dos.pact", "pact/todos.pact"));
    assert!(!glob_matches("pact/*.pact", "other/todos.pact"));
  }

  fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kda-pact-project-files-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
  }

  #[test]
  fn vendor_dir_is_ignored_by_load_and_stamps() {
    let root = scratch("vendor");
    std::fs::create_dir_all(root.join("pact")).unwrap();
    std::fs::create_dir_all(root.join("vendor/kip")).unwrap();
    std::fs::write(
      root.join("pact.toml"),
      "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"**/*.pact\"]\n",
    )
    .unwrap();
    std::fs::write(
      root.join("pact/app.pact"),
      "(module app G (defcap G () true) (defun ok:bool () true))\n",
    )
    .unwrap();
    std::fs::write(
      root.join("vendor/kip/dep.pact"),
      "(module dep G (defcap G () true) (defun ok:bool () true))\n",
    )
    .unwrap();

    let loaded = ProjectFiles::load(&root).unwrap();
    let contract_paths: Vec<&str> = loaded.contracts.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(contract_paths, vec!["pact/app.pact"]);

    let watched = stamps(&root);
    assert!(watched.contains_key("pact.toml"));
    assert!(watched.contains_key("pact/app.pact"));
    assert!(!watched.contains_key("vendor/kip/dep.pact"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn stamps_watches_only_project_inputs_not_src_or_codegen_out() {
    let root = scratch("scoped");
    std::fs::create_dir_all(root.join("pact")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::create_dir_all(root.join("src/pact")).unwrap();
    std::fs::create_dir_all(root.join("generated")).unwrap();
    std::fs::create_dir_all(root.join(".pact/deployments/local")).unwrap();
    std::fs::write(
      root.join("pact.toml"),
      r#"
[project]
name = "app"
namespace = "free"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl", "tests/**/*.pact"]

[codegen]
out = "generated"
"#,
    )
    .unwrap();
    std::fs::write(root.join("pact.lock"), "version = 1\n").unwrap();
    std::fs::write(root.join("pact/app.pact"), "(module app G (defcap G () true))\n").unwrap();
    std::fs::write(root.join("pact/app.repl"), "(load \"app.pact\")\n").unwrap();
    std::fs::write(root.join("tests/helper.pact"), "(module helper G (defcap G () true))\n").unwrap();
    std::fs::write(root.join("src/App.tsx"), "export const App = () => null;\n").unwrap();
    std::fs::write(root.join("src/pact/app.ts"), "export const app = {};\n").unwrap();
    std::fs::write(root.join("generated/app.ts"), "export const app = {};\n").unwrap();
    std::fs::write(root.join("generated/fake.pact"), "(module fake G (defcap G () true))\n").unwrap();
    std::fs::write(root.join(".pact/deployments/local/journal.jsonl"), "{}\n").unwrap();
    std::fs::write(root.join(".pact/deployments/local/journal.lock"), "").unwrap();
    std::fs::write(root.join(".pact/devnet.log"), "log\n").unwrap();

    let watched = stamps(&root);
    assert!(watched.contains_key("pact.toml"));
    assert!(watched.contains_key("pact.lock"));
    assert!(watched.contains_key("pact/app.pact"));
    assert!(watched.contains_key("tests/helper.pact"));
    assert!(watched.contains_key(".pact/deployments/local/journal.jsonl"));
    assert!(!watched.contains_key(".pact/deployments/local/journal.lock"));
    assert!(!watched.contains_key(".pact/devnet.log"));
    assert!(!watched.contains_key("pact/app.repl"));
    assert!(!watched.contains_key("src/App.tsx"));
    assert!(!watched.contains_key("src/pact/app.ts"));
    assert!(!watched.contains_key("generated/app.ts"));
    assert!(!watched.contains_key("generated/fake.pact"));
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn stamps_still_tracks_manifest_when_invalid() {
    let root = scratch("invalid-manifest");
    std::fs::write(root.join("pact.toml"), "[project\nbroken = ").unwrap();
    let watched = stamps(&root);
    assert!(watched.contains_key("pact.toml"));
    let _ = std::fs::remove_dir_all(&root);
  }
}

//! Which script sets up a module file: a `.pact` file is usually run
//! through a `.repl` script that loads it after preparing what it needs
//! (keysets, namespaces, data), so tools that act on the module (`pact
//! verify`, the editor's Verify) run that script rather than the file
//! alone.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use kda_pact_syntax::ast::{Expr, Item, NameParts, SourceFile};
use kda_pact_syntax::{Entry, parse};

use crate::host::resolve;

/// `path` with `.` and inner `..` components removed.
#[must_use]
pub fn normalize(path: &Path) -> PathBuf {
  let mut out = PathBuf::new();
  for c in path.components() {
    match c {
      Component::CurDir => {},
      Component::ParentDir => {
        if !out.pop() {
          out.push("..");
        }
      },
      c => out.push(c),
    }
  }
  out
}

/// The file `(load path)` in the script `script` reads.
#[must_use]
pub fn load_target(script: &str, path: &str) -> PathBuf {
  load_target_with(script, path, &BTreeMap::new())
}

/// The file `(load path)` in `script` reads, resolving `@pkg/...` against
/// `packages`.
#[must_use]
pub fn load_target_with(script: &str, path: &str, packages: &BTreeMap<String, String>) -> PathBuf {
  normalize(Path::new(&resolve(script, path, packages)))
}

/// The paths a script loads with a top-level `(load "path")`.
#[must_use]
pub fn loads(text: &str) -> Vec<String> {
  let parsed = parse(text, Entry::Repl);
  SourceFile::new(text, &parsed)
    .items()
    .filter_map(|item| {
      let Item::Expr(Expr::App(app)) = item else { return None };
      let Some(Expr::Var(head)) = app.head() else { return None };
      let Some(NameParts::Bare(head)) = head.parts() else {
        return None;
      };
      if head.text() != "load" {
        return None;
      }
      let Some(Expr::String(arg)) = app.args().next() else {
        return None;
      };
      arg.token()?.string_value()
    })
    .collect()
}

/// The script that sets up `target`: of `scripts`, each with the paths it
/// loads, the first by path that loads `target`.
pub fn setup_script<'a>(target: &Path, scripts: impl IntoIterator<Item = (&'a Path, &'a [String])>) -> Option<PathBuf> {
  let mut found: Vec<&Path> = scripts
    .into_iter()
    .filter(|(script, loads)| {
      let name = script.to_string_lossy();
      loads.iter().any(|l| load_target(&name, l) == target)
    })
    .map(|(script, _)| script)
    .collect();
  found.sort();
  found.first().map(|p| p.to_path_buf())
}

/// [`setup_script`] over the `.repl` scripts under `dir`, for the file
/// `target`; paths are compared absolute, and the script is named
/// relative to the current directory when it is under it.
///
/// # Errors
///
/// `dir` or a directory under it cannot be read.
pub fn find_setup_script(target: &Path, dir: &Path) -> std::io::Result<Option<PathBuf>> {
  let cwd = std::env::current_dir()?;
  let target = normalize(&cwd.join(target));
  let scripts = crate::test_runner::discover(&[cwd.join(dir)], &["repl"])?;
  let loaded: Vec<(PathBuf, Vec<String>)> = scripts
    .into_iter()
    .filter_map(|s| {
      let text = std::fs::read_to_string(&s).ok()?;
      Some((normalize(&s), loads(&text)))
    })
    .collect();
  let found = setup_script(&target, loaded.iter().map(|(p, l)| (p.as_path(), l.as_slice())));
  Ok(found.map(|s| s.strip_prefix(&cwd).map_or_else(|_| s.clone(), Path::to_path_buf)))
}

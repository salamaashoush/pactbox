//! Inputs from the reference checkout beside this repository.

use std::path::{Path, PathBuf};

pub use kda_pact_conformance::{corpus, reference_binary};

/// The reference's own Pact test files.
#[must_use]
pub fn pact_tests() -> PathBuf {
  kda_pact_conformance::refs_dir().join("pact-5/pact-tests/pact-tests")
}

/// Reads a fixture.
///
/// # Errors
///
/// The file cannot be read.
pub fn read(path: &Path) -> Result<String, String> {
  std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every `.pact` file under `dir`, sorted, following symlinks.
#[must_use]
pub fn pact_files(dir: &Path) -> Vec<PathBuf> {
  let mut out = Vec::new();
  collect(dir, &mut out);
  out.sort();
  out
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
  let Ok(entries) = std::fs::read_dir(dir) else { return };
  for entry in entries.flatten() {
    let path = entry.path();
    if path.is_dir() {
      collect(&path, out);
    } else if path.extension().is_some_and(|e| e == "pact") {
      out.push(path);
    }
  }
}

//! Inputs from the reference checkout beside this repository.

use std::path::{Path, PathBuf};

/// `KADENA_REFS`, or `../kadena-refs` beside the workspace.
#[must_use]
pub fn refs() -> PathBuf {
  std::env::var_os("KADENA_REFS").map_or_else(
    || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../kadena-refs"),
    PathBuf::from,
  )
}

/// `PACT_ORACLE`, or the reference binary in the checkout.
#[must_use]
pub fn reference_binary() -> PathBuf {
  std::env::var_os("PACT_ORACLE").map_or_else(|| refs().join("bin/pact-5.4.1/pact"), PathBuf::from)
}

/// The reference's own Pact test files.
#[must_use]
pub fn pact_tests() -> PathBuf {
  refs().join("pact-5/pact-tests/pact-tests")
}

/// The mainnet module corpus.
#[must_use]
pub fn corpus() -> PathBuf {
  std::env::var_os("PACT_CORPUS").map_or_else(|| refs().join("pact-corpus"), PathBuf::from)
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

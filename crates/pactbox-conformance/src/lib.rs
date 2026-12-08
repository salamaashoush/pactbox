//! The reference checkout beside this repository (`KADENA_REFS`, or
//! `../kadena-refs`), for the tests that run the reference's own suites and
//! the tools that read its data.
//!
//! A test that needs the checkout asks for it through [`pact_tests`] or
//! [`refs`] and returns early, after saying so on stderr, when it is absent.

use std::path::{Path, PathBuf};

/// `KADENA_REFS`, or `../kadena-refs` beside the workspace, whether or not
/// it exists.
#[must_use]
pub fn refs_dir() -> PathBuf {
  std::env::var_os("KADENA_REFS").map_or_else(
    || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../kadena-refs"),
    PathBuf::from,
  )
}

/// The reference checkout, or `None` after a note on stderr naming the
/// test that is skipped.
#[must_use]
pub fn refs(test: &str) -> Option<PathBuf> {
  let dir = refs_dir();
  if dir.is_dir() {
    Some(dir)
  } else {
    eprintln!(
      "{test}: skipped, no reference checkout at {} (set KADENA_REFS)",
      dir.display()
    );
    None
  }
}

/// The reference's `pact-tests` directory (the one holding `pact-tests`,
/// `gas-goldens`, `cont-scripts` and the other suites' data), or `None`
/// after a note on stderr.
#[must_use]
pub fn pact_tests(test: &str) -> Option<PathBuf> {
  refs(test).map(|r| r.join("pact-5/pact-tests"))
}

/// `PACT_ORACLE`, or the reference binary in the checkout.
#[must_use]
pub fn reference_binary() -> PathBuf {
  std::env::var_os("PACT_ORACLE").map_or_else(|| refs_dir().join("bin/pact-5.4.1/pact"), PathBuf::from)
}

/// `PACT_CORPUS`, or the mainnet module corpus in the checkout.
#[must_use]
pub fn corpus() -> PathBuf {
  std::env::var_os("PACT_CORPUS").map_or_else(|| refs_dir().join("pact-corpus"), PathBuf::from)
}

//! Recordings of real Chainweb nodes that tests replay without the
//! network: mainnet headers and blocks, a development node's Pact
//! databases and blocks, and a development node's service API answers.
//! `README.md` has the provenance of each.

use std::path::PathBuf;

/// The path of the recording `name`, relative to `fixtures/`.
#[must_use]
pub fn path(name: &str) -> PathBuf {
  PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures")).join(name)
}

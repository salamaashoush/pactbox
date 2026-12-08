//! Recordings of real Chainweb nodes that tests replay without the
//! network: mainnet headers and blocks, a development node's Pact
//! databases and blocks, a development node's service API answers, and a
//! block repeating a command that a development node accepted.
//! `README.md` has the provenance of each.

use std::path::PathBuf;

/// The path of the recording `name`, relative to `fixtures/`; or under
/// `$PACTBOX_CHAINWEB_FIXTURES` when a fresh recording of that name is there,
/// which is how `just revolution-live` replays the same tests against a
/// recording made a moment ago.
#[must_use]
pub fn path(name: &str) -> PathBuf {
  if let Some(fresh) = std::env::var_os("PACTBOX_CHAINWEB_FIXTURES").map(|d| PathBuf::from(d).join(name))
    && fresh.exists()
  {
    return fresh;
  }
  PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures")).join(name)
}

/// The text of the recording `name`.
///
/// # Panics
///
/// When it cannot be read.
#[must_use]
pub fn read(name: &str) -> String {
  let path = path(name);
  std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

//! Headers read from a chainweb-node's own block database, for the SPV
//! proof window below an imported block.
//!
//! Mainnet accepts proofs that lead 525,600 blocks back, too many headers
//! to page from a peer for every chain. chainweb-node keeps them in the
//! `RocksDB` directory `<database>/0/rocksDb`, compacted databases
//! included, each under `-BlockHeader/<chain>/header$`, its height big
//! endian and its hash. The database needs no trust: a header is taken only
//! when it hashes to the parent the header above it names.

use std::path::{Path, PathBuf};

use pactbox_chainweb_header::BlockHeader;
use rocksdb::{DB, Options};

use crate::StoreError;

/// The block database beside a node's Pact databases, `0/rocksDb` beside
/// `0/sqlite`.
#[must_use]
pub fn headers_beside(databases: &Path) -> Option<PathBuf> {
  let dir = databases.canonicalize().ok()?.parent()?.join("rocksDb");
  dir.is_dir().then_some(dir)
}

/// The ancestors of `child` from height `lowest`, or from where the
/// database starts, up to its parent. A compacted database keeps the window
/// below its own compaction height, which starts above `lowest` for a block
/// older than that; the store knows what it lacks
/// ([`StoreError::HistoryTooShort`]).
///
/// # Errors
///
/// A database that does not open, lacks the parent, or holds another header
/// under a hash.
pub(crate) fn ancestors(dir: &Path, child: &BlockHeader, lowest: u64) -> Result<Vec<BlockHeader>, StoreError> {
  let mut options = Options::default();
  options.set_max_open_files(256);
  let db = DB::open_for_read_only(&options, dir, false)?;
  let chain = child.chain();
  let mut key = format!("-BlockHeader/{chain}/header$").into_bytes();
  let prefix = key.len();
  let mut found = Vec::new();
  let (mut height, mut hash) = (child.height(), child.parent());
  while height > lowest {
    height -= 1;
    key.truncate(prefix);
    key.extend_from_slice(&height.to_be_bytes());
    key.extend_from_slice(&hash.0);
    let Some(bytes) = db.get_pinned(&key)? else {
      if found.is_empty() {
        return Err(StoreError::NotAHistory { chain, height });
      }
      break;
    };
    let header = BlockHeader::decode(&bytes)
      .map(|(header, _)| header)
      .filter(|h| h.hash() == hash && h.height() == height && h.chain() == chain)
      .ok_or(StoreError::NotAHistory { chain, height })?;
    hash = header.parent();
    found.push(header);
  }
  found.reverse();
  Ok(found)
}

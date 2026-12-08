//! The order Chainweb's mempool visits transactions in when nothing else
//! orders them: that of a Haskell `HashMap` keyed by transaction hash
//! ([`pactbox_chainweb_version::hash_map`]). It decides which of the
//! transactions with one gas price fill a block and in what order, the
//! order `getPending` lists hashes in, and the order reintroduced
//! transactions join the recent log; so it is computed here as a sort key
//! rather than left to a map.
//!
//! A transaction hash hashes as `hashWithSalt defaultSalt` of the `Int`
//! its first eight bytes read as little-endian (`Hashable
//! TransactionHash`, and the same for a `HashableTrans`).

use pactbox_chainweb_version::hash_map::{hash_int, order_key};
use pactbox_crypto::PactHash;

/// The `HashMap` hash of a transaction hash.
#[must_use]
pub fn haskell_hash(hash: &PactHash) -> u64 {
  let mut first = [0; 8];
  first.copy_from_slice(&hash.as_bytes()[..8]);
  hash_int(u64::from_le_bytes(first))
}

/// A key whose order is the `HashMap`'s. Equal hashes, which a `HashMap`
/// keeps in insertion order, fall back to the transaction hash.
#[must_use]
pub fn key(hash: &PactHash) -> (u128, PactHash) {
  (order_key(haskell_hash(hash)), *hash)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_transaction_hashes_as_its_first_eight_bytes() {
    let mut bytes = [0xff; 32];
    bytes[..8].copy_from_slice(&0x0102_0304_0506_0708_u64.to_le_bytes());
    let hash = PactHash::from_bytes(bytes);
    assert_eq!(haskell_hash(&hash), hash_int(0x0102_0304_0506_0708));
    assert_eq!(key(&hash), (order_key(hash_int(0x0102_0304_0506_0708)), hash));
  }
}

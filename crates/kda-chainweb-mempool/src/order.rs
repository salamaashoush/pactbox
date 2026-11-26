//! The order Chainweb's mempool visits transactions in when nothing else
//! orders them: that of a Haskell `HashMap` keyed by transaction hash.
//! It decides which of the transactions with one gas price fill a block
//! and in what order, the order `getPending` lists hashes in, and the
//! order reintroduced transactions join the recent log; so it is
//! computed here as a sort key rather than left to a map.
//!
//! The pinned dependencies are hashable 1.5.1.0 (without its random
//! seed) and unordered-containers 0.2.21 on a 64-bit machine. A
//! transaction hash hashes as `hashWithSalt defaultSalt` of the `Int` its
//! first eight bytes read as little-endian (`Hashable TransactionHash`,
//! and the same for a `HashableTrans`); a `HashMap` lists its keys by the
//! five-bit groups of that hash from the lowest, each group in ascending
//! order.

use kda_pact_crypto::PactHash;

/// hashable's `defaultSalt` on 64-bit machines, 14695981039346656037.
const DEFAULT_SALT: u64 = 0xcbf2_9ce4_8422_2325;
const BITS_PER_SUBKEY: u32 = 5;
const SUBKEY_MASK: u64 = (1 << BITS_PER_SUBKEY) - 1;

fn mul_fold(x: u64, y: u64) -> u64 {
  let bytes = (u128::from(x) * u128::from(y)).to_le_bytes();
  let half = |range: std::ops::Range<usize>| {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[range]);
    u64::from_le_bytes(word)
  };
  half(8..16) ^ half(0..8)
}

fn shift_xor(n: u32, w: u64) -> u64 {
  w ^ (w >> n)
}

fn shift_xor_multiply(n: u32, k: u64, w: u64) -> u64 {
  shift_xor(n, w).wrapping_mul(k)
}

/// The `MurmurHash3` finaliser, hashable's `avalanche`.
fn avalanche(z0: u64) -> u64 {
  let z1 = shift_xor_multiply(33, 0xff51_afd7_ed55_8ccd, z0);
  let z2 = shift_xor_multiply(33, 0xc4ce_b9fe_1a85_ec53, z1);
  shift_xor(33, z2)
}

/// hashable's `mixHash`, which `hashInt salt x` is with `hi` the salt.
fn mix_hash(hi: u64, lo: u64) -> u64 {
  avalanche(lo.swap_bytes().wrapping_add(hi).wrapping_add(mul_fold(hi, lo)))
}

/// The `HashMap` hash of a transaction hash.
#[must_use]
pub fn haskell_hash(hash: &PactHash) -> u64 {
  let mut first = [0; 8];
  first.copy_from_slice(&hash.as_bytes()[..8]);
  mix_hash(DEFAULT_SALT, u64::from_le_bytes(first))
}

/// A key whose order is the `HashMap`'s: the hash's five-bit groups from
/// the lowest, most significant first. Equal hashes, which a `HashMap`
/// keeps in insertion order, fall back to the transaction hash.
#[must_use]
pub fn key(hash: &PactHash) -> (u128, PactHash) {
  let h = haskell_hash(hash);
  let groups = u64::BITS.div_ceil(BITS_PER_SUBKEY);
  let mut key = 0u128;
  for i in 0..groups {
    key = (key << BITS_PER_SUBKEY) | u128::from((h >> (i * BITS_PER_SUBKEY)) & SUBKEY_MASK);
  }
  (key, *hash)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_mixer_matches_hashable() {
    // `avalanche 0` is 0 and `mixHash 0 0` with it.
    assert_eq!(mix_hash(0, 0), 0);
    // `byteSwap 1 + 0 + mulFold 0 1` = 2^56, then MurmurHash3's finaliser.
    assert_eq!(mix_hash(0, 1), avalanche(1 << 56));
  }

  #[test]
  fn keys_order_by_the_lowest_group_first() {
    let with_first = |b: u8| {
      let mut bytes = [0; 32];
      bytes[0] = b;
      PactHash::from_bytes(bytes)
    };
    let hashes: Vec<PactHash> = (0..=255).map(with_first).collect();
    let mut sorted = hashes.clone();
    sorted.sort_by_key(key);
    for pair in sorted.windows(2) {
      let (a, b) = (haskell_hash(&pair[0]), haskell_hash(&pair[1]));
      let first_difference = (0..13).find(|i| (a >> (i * 5)) & 31 != (b >> (i * 5)) & 31);
      let i = first_difference.expect("distinct hashes");
      assert!((a >> (i * 5)) & 31 < (b >> (i * 5)) & 31);
    }
  }
}

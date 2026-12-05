//! The order a Haskell `HashMap` lists its keys in, under the dependencies
//! chainweb-node pins: hashable 1.5.1.0 (without its random seed) and
//! unordered-containers 0.2.21, on a 64-bit machine. Chainweb writes and
//! hashes several maps in that order: a cut's chains (its JSON and its id)
//! and the mempool's transactions by hash.
//!
//! A key whose hash is `hashWithSalt defaultSalt` of a machine integer
//! (a `Word32` chain id, the first eight bytes of a transaction hash)
//! hashes to [`hash_int`] of it (the Revolution branch's networks hash a
//! chain id otherwise, [`chain_order_on`]); a `HashMap` lists its keys by the five-bit
//! groups of that hash from the lowest, each group in ascending order,
//! which [`order_key`] turns into a sort key.

use crate::ChainId;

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

/// `hashWithSalt defaultSalt` of a machine integer.
#[must_use]
pub fn hash_int(x: u64) -> u64 {
  mix_hash(DEFAULT_SALT, x)
}

/// A key whose order is the `HashMap`'s for keys of this hash: the hash's
/// five-bit groups from the lowest, most significant first.
#[must_use]
pub fn order_key(hash: u64) -> u128 {
  let groups = u64::BITS.div_ceil(BITS_PER_SUBKEY);
  let mut key = 0u128;
  for i in 0..groups {
    key = (key << BITS_PER_SUBKEY) | u128::from((hash >> (i * BITS_PER_SUBKEY)) & SUBKEY_MASK);
  }
  key
}

/// Where a key comes in a `HashMap` or `HashSet` whose `Hashable` instance
/// xors the salt into the key's first machine word, as Chainweb's Merkle
/// hashes (block hashes) do; `word` is that word, little-endian.
#[must_use]
pub fn xor_salted_order(word: u64) -> u128 {
  order_key(DEFAULT_SALT ^ word)
}

/// Where a chain comes in a `HashMap ChainId`: a chain id hashes as its
/// `Word32` does (`deriving anyclass Hashable`).
#[must_use]
pub fn chain_order(chain: ChainId) -> u128 {
  order_key(hash_int(u64::from(chain.0)))
}

/// Where a chain comes in a `HashMap ChainId` written by `network`'s
/// nodes. chainweb-node 3.2.1 hashes a chain id as above; the Chainweb
/// Revolution branch, which defines `evm-development` and `evm-testnet`,
/// derives the instance from `Word32`'s, whose hash is the number itself.
#[must_use]
pub fn chain_order_on(network: &str, chain: ChainId) -> u128 {
  match network {
    "evm-development" | "evm-testnet" => order_key(u64::from(chain.0)),
    _ => chain_order(chain),
  }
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
    let mut hashes: Vec<u64> = (0..=255).map(hash_int).collect();
    hashes.sort_by_key(|h| order_key(*h));
    for pair in hashes.windows(2) {
      let (a, b) = (pair[0], pair[1]);
      let first_difference = (0..13).find(|i| (a >> (i * 5)) & 31 != (b >> (i * 5)) & 31);
      let i = first_difference.expect("distinct hashes");
      assert!((a >> (i * 5)) & 31 < (b >> (i * 5)) & 31);
    }
  }
}

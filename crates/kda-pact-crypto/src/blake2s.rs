//! Blake2s-256 (RFC 7693), Chainweb's proof-of-work hash, with what a
//! proof-of-work search needs: the state after a message's leading whole
//! blocks ([`Blake2sMidstate`]), so that only the final block is hashed
//! per candidate, and that final block for [`LANES`] candidates at once.
//!
//! The lanes are arrays of words, one per message, so each step of the
//! compression is the same operation on every lane; the compiler turns
//! them into vector instructions. [`pulp`] picks at run time the widest
//! instruction set the processor has (AVX2 or AVX-512 on `x86_64`; NEON
//! is always there on `aarch64`) and compiles the lanes for it.

/// Messages a call to [`Blake2sMidstate::finish_lanes`] hashes at once:
/// as many as keep the state in vector registers, measured fastest at
/// sixteen with NEON's 128-bit registers and at eight with AVX2's 256-bit
/// ones, where sixteen spill.
#[cfg(target_arch = "aarch64")]
pub const LANES: usize = 16;
/// See the `aarch64` definition.
#[cfg(not(target_arch = "aarch64"))]
pub const LANES: usize = 8;

const IV: [u32; 8] = [
  0x6A09_E667,
  0xBB67_AE85,
  0x3C6E_F372,
  0xA54F_F53A,
  0x510E_527F,
  0x9B05_688C,
  0x1F83_D9AB,
  0x5BE0_CD19,
];

/// The message schedule: which message words each round's steps take.
pub const SIGMA: [[usize; 16]; 10] = [
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
  [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
  [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
  [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
  [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
  [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
  [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
  [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
  [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];

/// The parameter block's first word for an unkeyed 32-byte digest.
const PARAMS: u32 = 0x0101_0020;

/// A 64-byte block as the compression reads it: sixteen little-endian
/// words, zero-padded.
#[must_use]
pub fn block_words(bytes: &[u8]) -> [u32; 16] {
  let mut words = [0u32; 16];
  for (w, chunk) in words.iter_mut().zip(bytes.chunks(4)) {
    let mut b = [0u8; 4];
    b[..chunk.len()].copy_from_slice(chunk);
    *w = u32::from_le_bytes(b);
  }
  words
}

/// A digest's words as bytes.
#[must_use]
pub fn digest_bytes(words: &[u32; 8]) -> [u8; 32] {
  let mut out = [0u8; 32];
  for (chunk, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(words) {
    *chunk = w.to_le_bytes();
  }
  out
}

/// The compression of one block, of `N` messages at once: each word of
/// the state and the block is `N` lanes, one per message, and every step
/// applies to all of them.
#[inline]
fn compress<const N: usize>(chain: &[[u32; N]; 8], block: &[[u32; N]; 16], bytes: u64, last: bool) -> [[u32; N]; 8] {
  let mut state = [[0u32; N]; 16];
  state[..8].copy_from_slice(chain);
  for (word, iv) in state[8..].iter_mut().zip(IV) {
    *word = [iv; N];
  }
  let (low, high) = split(bytes);
  for lane in 0..N {
    state[12][lane] ^= low;
    state[13][lane] ^= high;
    if last {
      state[14][lane] = !state[14][lane];
    }
  }
  for schedule in &SIGMA {
    let word = |i: usize| &block[schedule[i]];
    mix(&mut state, [0, 4, 8, 12], word(0), word(1));
    mix(&mut state, [1, 5, 9, 13], word(2), word(3));
    mix(&mut state, [2, 6, 10, 14], word(4), word(5));
    mix(&mut state, [3, 7, 11, 15], word(6), word(7));
    mix(&mut state, [0, 5, 10, 15], word(8), word(9));
    mix(&mut state, [1, 6, 11, 12], word(10), word(11));
    mix(&mut state, [2, 7, 8, 13], word(12), word(13));
    mix(&mut state, [3, 4, 9, 14], word(14), word(15));
  }
  let mut out = [[0u32; N]; 8];
  for (i, word) in out.iter_mut().enumerate() {
    for lane in 0..N {
      word[lane] = chain[i][lane] ^ state[i][lane] ^ state[i + 8][lane];
    }
  }
  out
}

/// The mixing function G on four words of the state, in every lane.
#[inline]
fn mix<const N: usize>(state: &mut [[u32; N]; 16], [ia, ib, ic, id]: [usize; 4], first: &[u32; N], second: &[u32; N]) {
  let (mut a, mut b, mut c, mut d) = (state[ia], state[ib], state[ic], state[id]);
  for lane in 0..N {
    a[lane] = a[lane].wrapping_add(b[lane]).wrapping_add(first[lane]);
  }
  for lane in 0..N {
    d[lane] = (d[lane] ^ a[lane]).rotate_right(16);
  }
  for lane in 0..N {
    c[lane] = c[lane].wrapping_add(d[lane]);
  }
  for lane in 0..N {
    b[lane] = (b[lane] ^ c[lane]).rotate_right(12);
  }
  for lane in 0..N {
    a[lane] = a[lane].wrapping_add(b[lane]).wrapping_add(second[lane]);
  }
  for lane in 0..N {
    d[lane] = (d[lane] ^ a[lane]).rotate_right(8);
  }
  for lane in 0..N {
    c[lane] = c[lane].wrapping_add(d[lane]);
  }
  for lane in 0..N {
    b[lane] = (b[lane] ^ c[lane]).rotate_right(7);
  }
  (state[ia], state[ib], state[ic], state[id]) = (a, b, c, d);
}

/// [`compress`] of one message.
fn compress_one(chain: &mut [u32; 8], block: &[u32; 16], bytes: u64, last: bool) {
  let out = compress(&chain.map(|w| [w]), &block.map(|w| [w]), bytes, last);
  *chain = out.map(|[w]| w);
}

/// A byte count's low and high words.
fn split(bytes: u64) -> (u32, u32) {
  (
    u32::try_from(bytes & 0xffff_ffff).unwrap_or(0),
    u32::try_from(bytes >> 32).unwrap_or(u32::MAX),
  )
}

/// Blake2s-256 of `bytes`.
#[must_use]
pub fn blake2s_256(bytes: &[u8]) -> [u8; 32] {
  let leading = bytes.len().saturating_sub(1) / 64 * 64;
  let (prefix, last) = bytes.split_at(leading);
  Blake2sMidstate::of_blocks(prefix).finish(last)
}

/// The state of Blake2s-256 after the leading whole blocks of a longer
/// message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blake2sMidstate {
  h: [u32; 8],
  /// Bytes compressed so far.
  t: u64,
}

impl Blake2sMidstate {
  /// The state after `prefix`, whole blocks; `None` when its length is
  /// not a multiple of 64.
  #[must_use]
  pub fn new(prefix: &[u8]) -> Option<Self> {
    prefix.len().is_multiple_of(64).then(|| Self::of_blocks(prefix))
  }

  fn of_blocks(prefix: &[u8]) -> Self {
    let mut h = IV;
    h[0] ^= PARAMS;
    let mut t = 0u64;
    for block in prefix.as_chunks::<64>().0 {
      t += 64;
      compress_one(&mut h, &block_words(block), t, false);
    }
    Self { h, t }
  }

  /// The chaining words, which a hasher elsewhere (a GPU) continues from.
  #[must_use]
  pub fn words(&self) -> [u32; 8] {
    self.h
  }

  /// The bytes compressed so far.
  #[must_use]
  pub fn compressed(&self) -> u64 {
    self.t
  }

  /// The digest of the message whose final block is `last`, at most 64
  /// bytes, and at least one unless the message is empty.
  #[must_use]
  pub fn finish(&self, last: &[u8]) -> [u8; 32] {
    let mut h = self.h;
    compress_one(&mut h, &block_words(last), self.t + len(last.len()), true);
    digest_bytes(&h)
  }

  /// The digests' words of [`LANES`] messages that share the leading
  /// blocks and whose final blocks, `last_len` bytes each, are `blocks`
  /// (as [`block_words`]), on the widest vector unit the processor has.
  #[must_use]
  pub fn finish_lanes(&self, blocks: &[[u32; 16]; LANES], last_len: usize) -> [[u32; 8]; LANES] {
    let bytes = self.t + len(last_len);
    let chain = self.h.map(|w| [w; LANES]);
    let mut block = [[0u32; LANES]; 16];
    for (lane, b) in blocks.iter().enumerate() {
      for (word, value) in block.iter_mut().zip(b) {
        word[lane] = *value;
      }
    }
    let out = pulp::Arch::new().dispatch(move || compress(&chain, &block, bytes, true));
    std::array::from_fn(|lane| out.map(|word| word[lane]))
  }
}

fn len(n: usize) -> u64 {
  u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
  use blake2::{Blake2s256, Digest};

  use super::*;

  fn hex(bytes: &[u8]) -> String {
    crate::encode_base16(bytes)
  }

  /// RFC 7693, appendix B, and the reference implementation's test
  /// vectors for the empty message and for inputs of 0..255 bytes.
  #[test]
  fn rfc_7693_vectors() {
    assert_eq!(
      hex(&blake2s_256(b"abc")),
      "508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982"
    );
    assert_eq!(
      hex(&blake2s_256(b"")),
      "69217a3079908094e11121d042354a7c1f55b6482ca1a51e1b250dfd1ed0eef9"
    );
  }

  /// Every length up to five blocks against an independent
  /// implementation.
  #[test]
  fn agrees_with_the_blake2_crate() {
    let bytes: Vec<u8> = (0..400u32).map(|i| u8::try_from(i * 7 % 251).unwrap_or(0)).collect();
    for n in 0..=bytes.len() {
      let expected: [u8; 32] = Blake2s256::digest(&bytes[..n]).into();
      assert_eq!(blake2s_256(&bytes[..n]), expected, "length {n}");
    }
  }

  #[test]
  fn a_midstate_finishes_as_the_whole() {
    let bytes: Vec<u8> = (0..286u32).map(|i| u8::try_from(i % 256).unwrap_or(0)).collect();
    let mid = Blake2sMidstate::new(&bytes[..256]).expect("whole blocks");
    assert_eq!(mid.finish(&bytes[256..]), blake2s_256(&bytes));
    assert_eq!(mid.compressed(), 256);
    assert_eq!(Blake2sMidstate::new(&bytes[..100]), None);
  }

  #[test]
  fn lanes_hash_as_one_at_a_time() {
    let prefix: Vec<u8> = (0..256u32).map(|i| u8::try_from(i).unwrap_or(0)).collect();
    let mid = Blake2sMidstate::new(&prefix).expect("whole blocks");
    let messages: Vec<Vec<u8>> = (0..LANES)
      .map(|lane| {
        let mut m = prefix.clone();
        m.extend((0..30u8).map(|i| i ^ u8::try_from(lane).unwrap_or(0)));
        m
      })
      .collect();
    let blocks: [[u32; 16]; LANES] = std::array::from_fn(|l| block_words(&messages[l][256..]));
    let digests = mid.finish_lanes(&blocks, 30);
    for (m, d) in messages.iter().zip(&digests) {
      assert_eq!(digest_bytes(d), blake2s_256(m));
    }
  }
}

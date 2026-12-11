//! FIPS 205's SHA-2 instantiation (section 11.2): `F`, `H`, `T_l` and `PRF`
//! over compressed addresses, `H_msg` and `PRF_msg`.
//!
//! `F`, `H`, `T_l` and `PRF` all hash `PK.seed` padded to a whole block
//! first, so that block is compressed once per key ([`Hashes::new`]) and
//! every call starts from the saved state. What follows fits one block for
//! `F`, `PRF` and `H`, so each is one compression.

use zeroize::Zeroize;

use super::sha2::{IV256, IV512, LANES, Sha2, Sha256, Sha512};

/// An address in its 22-byte compressed form (`ADRSc`): the layer, the low
/// 64 bits of the tree address, the type, and the three type-specific words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Adrs(pub(super) [u8; 22]);

pub(super) const WOTS_HASH: u8 = 0;
pub(super) const WOTS_PK: u8 = 1;
pub(super) const TREE: u8 = 2;
pub(super) const FORS_TREE: u8 = 3;
pub(super) const FORS_ROOTS: u8 = 4;
pub(super) const WOTS_PRF: u8 = 5;
pub(super) const FORS_PRF: u8 = 6;

impl Adrs {
  pub(super) fn new(layer: u32, tree: u64) -> Self {
    let mut a = Self::default();
    a.0[0] = layer.to_be_bytes()[3];
    a.0[1..9].copy_from_slice(&tree.to_be_bytes());
    a
  }

  /// The type, with the three words after it cleared.
  pub(super) fn typed(self, kind: u8) -> Self {
    let mut a = self;
    a.0[9] = kind;
    a.0[10..].fill(0);
    a
  }

  pub(super) fn set_key_pair(&mut self, i: u32) {
    self.0[10..14].copy_from_slice(&i.to_be_bytes());
  }

  pub(super) fn key_pair(self) -> u32 {
    u32::from_be_bytes([self.0[10], self.0[11], self.0[12], self.0[13]])
  }

  /// The chain address, or a tree node's height.
  pub(super) fn set_word2(&mut self, i: u32) {
    self.0[14..18].copy_from_slice(&i.to_be_bytes());
  }

  /// The hash address, or a tree node's index.
  pub(super) fn set_word3(&mut self, i: u32) {
    self.0[18..22].copy_from_slice(&i.to_be_bytes());
  }
}

/// A hash value as the big-endian words its `n` bytes make, the form
/// SHA-256 states and blocks hold it in. A WOTS+ chain stays in this form
/// from one `F` to the next.
pub(super) type Words = [u32; 8];

pub(super) fn to_words<const N: usize>(v: &[u8; N]) -> Words {
  let mut w = [0u32; 8];
  for (word, bytes) in w.iter_mut().zip(v.as_chunks::<4>().0) {
    *word = u32::from_be_bytes(*bytes);
  }
  w
}

pub(super) fn from_words<const N: usize>(w: &Words) -> [u8; N] {
  let mut out = [0u8; N];
  for (bytes, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(w) {
    *bytes = word.to_be_bytes();
  }
  out
}

/// Where `PRF` and `F` over secret values do their hashing: `PRF`'s
/// blocks, which hold `SK.seed` and are written once (each call writes
/// only the address), and `F`'s blocks and states, which hold WOTS+ chain
/// values and FORS secrets. A unit of work keeps one across its hashes and
/// it is wiped once, on drop, rather than a temporary at every hash.
pub(super) struct SecretScratch {
  prf: [[u32; 16]; LANES],
  blocks: [[u32; 16]; LANES],
  pub(super) states: [Words; LANES],
}

impl SecretScratch {
  /// Scratch for `F` alone, as verification hashes public values.
  pub(super) fn new() -> Self {
    Self {
      prf: [[0; 16]; LANES],
      blocks: [[0; 16]; LANES],
      states: [[0; 8]; LANES],
    }
  }

  pub(super) fn with_seed<const N: usize>(sk_seed: &[u8; N]) -> Self {
    let mut seed = to_words(sk_seed);
    let mut scratch = Self::new();
    scratch.prf = [Hashes::<N>::f_words_block(&Adrs::default(), &seed); LANES];
    seed.zeroize();
    scratch
  }
}

impl Drop for SecretScratch {
  fn drop(&mut self) {
    self.prf.zeroize();
    self.blocks.zeroize();
    self.states.zeroize();
  }
}

/// Writes `adrs` over the first 22 bytes of an `F` or `PRF` block in
/// words, keeping the value that follows it.
#[inline]
fn set_block_adrs(block: &mut [u32; 16], adrs: &Adrs) {
  let a = &adrs.0;
  for (i, word) in block.iter_mut().take(5).enumerate() {
    *word = u32::from_be_bytes([a[4 * i], a[4 * i + 1], a[4 * i + 2], a[4 * i + 3]]);
  }
  block[5] = (u32::from(a[20]) << 24) | (u32::from(a[21]) << 16) | (block[5] & 0xffff);
}

/// The hash functions of one key, with `PK.seed`'s block absorbed.
pub(super) struct Hashes<const N: usize> {
  pub(super) sha: Sha2,
  pub(super) pk_seed: [u8; N],
  seeded256: [u32; 8],
  seeded512: [u64; 8],
}

/// SHA-256 serves every hash of security category 1 (`n` = 16); categories
/// 3 and 5 use SHA-512 for `H`, `T_l`, `H_msg` and `PRF_msg`.
pub(super) const fn wide(n: usize) -> bool {
  n > 16
}

impl<const N: usize> Hashes<N> {
  pub(super) fn new(sha: Sha2, pk_seed: &[u8; N]) -> Self {
    let mut block = [0u8; 64];
    block[..N].copy_from_slice(pk_seed);
    let mut seeded256 = IV256;
    sha.compress256(&mut seeded256, &block);
    let mut seeded512 = IV512;
    if wide(N) {
      let mut block = [0u8; 128];
      block[..N].copy_from_slice(pk_seed);
      sha.compress512(&mut seeded512, &block);
    }
    Self {
      sha,
      pk_seed: *pk_seed,
      seeded256,
      seeded512,
    }
  }

  /// The one block after `PK.seed`'s of a SHA-256 call on `adrs || m`.
  #[inline]
  fn block256(adrs: &Adrs, parts: [&[u8]; 2]) -> [u8; 64] {
    let mut block = [0u8; 64];
    block[..22].copy_from_slice(&adrs.0);
    let mut at = 22;
    for p in parts {
      block[at..at + p.len()].copy_from_slice(p);
      at += p.len();
    }
    block[at] = 0x80;
    block[56..].copy_from_slice(&(((64 + at) as u64) * 8).to_be_bytes());
    block
  }

  #[inline]
  fn block512(adrs: &Adrs, l: &[u8; N], r: &[u8; N]) -> [u8; 128] {
    let mut block = [0u8; 128];
    block[..22].copy_from_slice(&adrs.0);
    block[22..22 + N].copy_from_slice(l);
    block[22 + N..22 + 2 * N].copy_from_slice(r);
    block[22 + 2 * N] = 0x80;
    block[112..].copy_from_slice(&(((128 + 22 + 2 * N) as u128) * 8).to_be_bytes());
    block
  }

  #[inline]
  fn trunc256(state: &[u32; 8]) -> [u8; N] {
    let mut out = [0u8; N];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(state) {
      *chunk = word.to_be_bytes();
    }
    out
  }

  #[inline]
  fn trunc512(state: &[u64; 8]) -> [u8; N] {
    let mut out = [0u8; N];
    for (chunk, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(state) {
      *chunk = word.to_be_bytes();
    }
    out
  }

  /// `F(PK.seed, ADRS, M1)`, and `PRF(PK.seed, SK.seed, ADRS)` with `m` the
  /// secret seed.
  pub(super) fn f(&self, adrs: &Adrs, m: &[u8; N]) -> [u8; N] {
    let mut state = self.seeded256;
    self.sha.compress256(&mut state, &Self::block256(adrs, [m, &[]]));
    Self::trunc256(&state)
  }

  /// `F`'s block after `PK.seed`'s, as words: the address, then `m`
  /// shifted by the address's two bytes past a word boundary.
  #[inline]
  fn f_words_block(adrs: &Adrs, m: &Words) -> [u32; 16] {
    let q = N / 4;
    let a = &adrs.0;
    let mut w = [0u32; 16];
    for (i, word) in w.iter_mut().take(5).enumerate() {
      *word = u32::from_be_bytes([a[4 * i], a[4 * i + 1], a[4 * i + 2], a[4 * i + 3]]);
    }
    w[5] = (u32::from(a[20]) << 24) | (u32::from(a[21]) << 16) | (m[0] >> 16);
    for i in 1..q {
      w[5 + i] = (m[i - 1] << 16) | (m[i] >> 16);
    }
    w[5 + q] = (m[q - 1] << 16) | 0x8000;
    w[15] = u32::try_from((64 + 22 + N) * 8).unwrap_or(0);
    w
  }

  /// `PRF(PK.seed, SK.seed, ADRS)` for four addresses, into
  /// `scratch.states`.
  #[inline]
  pub(super) fn prf4(&self, scratch: &mut SecretScratch, adrs: &[Adrs; LANES]) {
    for (block, a) in scratch.prf.iter_mut().zip(adrs) {
      set_block_adrs(block, a);
    }
    scratch.states = [self.seeded256; LANES];
    self.sha.compress256x4_words(&mut scratch.states, &scratch.prf);
  }

  /// `PRF(PK.seed, SK.seed, ADRS)` into `scratch.states[0]`.
  #[inline]
  pub(super) fn prf1(&self, scratch: &mut SecretScratch, adrs: &Adrs) {
    set_block_adrs(&mut scratch.prf[0], adrs);
    scratch.states[0] = self.seeded256;
    self.sha.compress256_words(&mut scratch.states[0], &scratch.prf[0]);
  }

  /// `F` of four values in [`Words`], each lane's value from `m(lane)`,
  /// into `scratch.states`.
  #[inline]
  pub(super) fn f4_words(&self, scratch: &mut SecretScratch, adrs: &[Adrs; LANES], m: impl Fn(usize) -> Words) {
    for (l, block) in scratch.blocks.iter_mut().enumerate() {
      *block = Self::f_words_block(&adrs[l], &m(l));
    }
    scratch.states = [self.seeded256; LANES];
    self.sha.compress256x4_words(&mut scratch.states, &scratch.blocks);
  }

  /// `F` of each lane's `scratch.states`, in place.
  #[inline]
  pub(super) fn f4_states(&self, scratch: &mut SecretScratch, adrs: &[Adrs; LANES]) {
    for ((block, a), m) in scratch.blocks.iter_mut().zip(adrs).zip(&scratch.states) {
      *block = Self::f_words_block(a, m);
    }
    scratch.states = [self.seeded256; LANES];
    self.sha.compress256x4_words(&mut scratch.states, &scratch.blocks);
  }

  /// `F` of one value in [`Words`], into `scratch.states[0]`.
  #[inline]
  pub(super) fn f1_words(&self, scratch: &mut SecretScratch, adrs: &Adrs, m: &Words) {
    scratch.blocks[0] = Self::f_words_block(adrs, m);
    scratch.states[0] = self.seeded256;
    self.sha.compress256_words(&mut scratch.states[0], &scratch.blocks[0]);
  }

  /// [`Self::f`] four times.
  pub(super) fn f4(&self, adrs: &[Adrs; LANES], m: &[[u8; N]; LANES]) -> [[u8; N]; LANES] {
    let mut states = [self.seeded256; LANES];
    let blocks = core::array::from_fn(|l| Self::block256(&adrs[l], [&m[l], &[]]));
    self.sha.compress256x4(&mut states, &blocks);
    core::array::from_fn(|l| Self::trunc256(&states[l]))
  }

  /// `H(PK.seed, ADRS, l || r)`.
  pub(super) fn h(&self, adrs: &Adrs, l: &[u8; N], r: &[u8; N]) -> [u8; N] {
    if wide(N) {
      let mut state = self.seeded512;
      self.sha.compress512(&mut state, &Self::block512(adrs, l, r));
      Self::trunc512(&state)
    } else {
      let mut state = self.seeded256;
      self.sha.compress256(&mut state, &Self::block256(adrs, [l, r]));
      Self::trunc256(&state)
    }
  }

  /// [`Self::h`] four times.
  pub(super) fn h4(&self, adrs: &[Adrs; LANES], l: &[[u8; N]; LANES], r: &[[u8; N]; LANES]) -> [[u8; N]; LANES] {
    if wide(N) {
      let mut states = [self.seeded512; LANES];
      let blocks = core::array::from_fn(|i| Self::block512(&adrs[i], &l[i], &r[i]));
      self.sha.compress512x4(&mut states, &blocks);
      core::array::from_fn(|i| Self::trunc512(&states[i]))
    } else {
      let mut states = [self.seeded256; LANES];
      let blocks = core::array::from_fn(|i| Self::block256(&adrs[i], [&l[i], &r[i]]));
      self.sha.compress256x4(&mut states, &blocks);
      core::array::from_fn(|i| Self::trunc256(&states[i]))
    }
  }

  /// `T_l(PK.seed, ADRS, M_l)` over `values` in order.
  pub(super) fn t(&self, adrs: &Adrs, values: &[[u8; N]]) -> [u8; N] {
    if wide(N) {
      let mut h = Sha512::resume(self.sha, self.seeded512, 128);
      h.update(&adrs.0);
      for v in values {
        h.update(v);
      }
      let d = h.finalize();
      core::array::from_fn(|i| d[i])
    } else {
      let mut h = Sha256::resume(self.sha, self.seeded256, 64);
      h.update(&adrs.0);
      for v in values {
        h.update(v);
      }
      let d = h.finalize();
      core::array::from_fn(|i| d[i])
    }
  }

  /// [`Self::t`] four times over messages of one length, in lockstep.
  pub(super) fn t4(&self, adrs: &[Adrs; LANES], values: [&[[u8; N]]; LANES]) -> [[u8; N]; LANES] {
    if wide(N) {
      let mut states = [self.seeded512; LANES];
      lockstep::<N, 128>(adrs, values, |blocks| self.sha.compress512x4(&mut states, blocks));
      core::array::from_fn(|i| Self::trunc512(&states[i]))
    } else {
      let mut states = [self.seeded256; LANES];
      lockstep::<N, 64>(adrs, values, |blocks| self.sha.compress256x4(&mut states, blocks));
      core::array::from_fn(|i| Self::trunc256(&states[i]))
    }
  }

  /// `H_msg(R, PK.seed, PK.root, M)`: MGF1 over `R || PK.seed || hash(R ||
  /// PK.seed || PK.root || M)`, `out.len()` bytes.
  pub(super) fn h_msg(&self, r: &[u8; N], pk_root: &[u8; N], msg: &[&[u8]], out: &mut [u8]) {
    if wide(N) {
      let mut h = Sha512::new(self.sha);
      for p in [r.as_slice(), &self.pk_seed, pk_root]
        .into_iter()
        .chain(msg.iter().copied())
      {
        h.update(p);
      }
      let inner = h.finalize();
      for (counter, chunk) in out.chunks_mut(64).enumerate() {
        let mut h = Sha512::new(self.sha);
        h.update(r);
        h.update(&self.pk_seed);
        h.update(&inner);
        h.update(&u32::try_from(counter).unwrap_or(u32::MAX).to_be_bytes());
        chunk.copy_from_slice(&h.finalize()[..chunk.len()]);
      }
    } else {
      let mut h = Sha256::new(self.sha);
      for p in [r.as_slice(), &self.pk_seed, pk_root]
        .into_iter()
        .chain(msg.iter().copied())
      {
        h.update(p);
      }
      let inner = h.finalize();
      for (counter, chunk) in out.chunks_mut(32).enumerate() {
        let mut h = Sha256::new(self.sha);
        h.update(r);
        h.update(&self.pk_seed);
        h.update(&inner);
        h.update(&u32::try_from(counter).unwrap_or(u32::MAX).to_be_bytes());
        chunk.copy_from_slice(&h.finalize()[..chunk.len()]);
      }
    }
  }

  /// `PRF_msg(SK.prf, opt_rand, M)`: HMAC over `opt_rand || M`, truncated.
  /// Each pad, which holds `SK.prf`, is compressed directly rather than
  /// through a hasher's buffer, so the pad and the keyed states are the
  /// only copies to wipe.
  pub(super) fn prf_msg(&self, sk_prf: &[u8; N], opt_rand: &[u8; N], msg: &[&[u8]]) -> [u8; N] {
    if wide(N) {
      let mut pad = [0x36u8; 128];
      for (p, k) in pad.iter_mut().zip(sk_prf) {
        *p ^= k;
      }
      let mut keyed = IV512;
      self.sha.compress512(&mut keyed, &pad);
      let mut inner = Sha512::resume(self.sha, keyed, 128);
      inner.update(opt_rand);
      for p in msg {
        inner.update(p);
      }
      let mut inner = inner.finalize();
      for p in &mut pad {
        *p ^= 0x36 ^ 0x5c;
      }
      keyed = IV512;
      self.sha.compress512(&mut keyed, &pad);
      let mut outer = Sha512::resume(self.sha, keyed, 128);
      outer.update(&inner);
      pad.zeroize();
      keyed.zeroize();
      inner.zeroize();
      let d = outer.finalize();
      core::array::from_fn(|i| d[i])
    } else {
      let mut pad = [0x36u8; 64];
      for (p, k) in pad.iter_mut().zip(sk_prf) {
        *p ^= k;
      }
      let mut keyed = IV256;
      self.sha.compress256(&mut keyed, &pad);
      let mut inner = Sha256::resume(self.sha, keyed, 64);
      inner.update(opt_rand);
      for p in msg {
        inner.update(p);
      }
      let mut inner = inner.finalize();
      for p in &mut pad {
        *p ^= 0x36 ^ 0x5c;
      }
      keyed = IV256;
      self.sha.compress256(&mut keyed, &pad);
      let mut outer = Sha256::resume(self.sha, keyed, 64);
      outer.update(&inner);
      pad.zeroize();
      keyed.zeroize();
      inner.zeroize();
      let d = outer.finalize();
      core::array::from_fn(|i| d[i])
    }
  }
}

/// Feeds four messages of equal length (`adrs[l]` then `values[l]`) through
/// `compress` block by block, after a first block already absorbed, and
/// pads them.
fn lockstep<const N: usize, const B: usize>(
  adrs: &[Adrs; LANES],
  values: [&[[u8; N]]; LANES],
  mut compress: impl FnMut(&[[u8; B]; LANES]),
) {
  let len_bytes = if B == 64 { 8 } else { 16 };
  let message = 22 + values[0].len() * N;
  let mut blocks = [[0u8; B]; LANES];
  let mut at = 0;
  let mut feed = |parts: [&[u8]; LANES]| {
    let len = parts[0].len();
    let mut done = 0;
    while done < len {
      let take = (B - at).min(len - done);
      for (block, part) in blocks.iter_mut().zip(parts) {
        block[at..at + take].copy_from_slice(&part[done..done + take]);
      }
      at += take;
      done += take;
      if at == B {
        compress(&blocks);
        at = 0;
      }
    }
  };
  feed(core::array::from_fn(|l| adrs[l].0.as_slice()));
  for (i, _) in values[0].iter().enumerate() {
    feed(core::array::from_fn(|l| values[l][i].as_slice()));
  }
  let used = message % B;
  let pad_len = if used + 1 + len_bytes <= B {
    B - used
  } else {
    2 * B - used
  };
  let mut tail = [0u8; 2 * 128];
  tail[0] = 0x80;
  let bits = (((B + message) as u128) * 8).to_be_bytes();
  tail[pad_len - len_bytes..pad_len].copy_from_slice(&bits[16 - len_bytes..]);
  feed([&tail[..pad_len]; LANES]);
}

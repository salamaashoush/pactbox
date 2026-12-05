//! SHA-256 and SHA-512 compression for SLH-DSA, one or four independent
//! messages at a time.
//!
//! SLH-DSA hashes millions of one-block messages that share their first
//! block (`PK.seed` and its padding), so it works on compression states and
//! padded blocks directly. Four messages compressed together hide the
//! latency of the hardware SHA-2 instructions (aarch64 `SHA256H` and
//! `SHA512H`, x86 SHA-NI), and become four SIMD lanes in a WebAssembly
//! build with `simd128`. Every path produces the same bytes; the tests check
//! each against the portable one.

pub(super) const LANES: usize = 4;

pub(super) const IV256: [u32; 8] = [
  0x6a09_e667,
  0xbb67_ae85,
  0x3c6e_f372,
  0xa54f_f53a,
  0x510e_527f,
  0x9b05_688c,
  0x1f83_d9ab,
  0x5be0_cd19,
];

pub(super) const IV512: [u64; 8] = [
  0x6a09_e667_f3bc_c908,
  0xbb67_ae85_84ca_a73b,
  0x3c6e_f372_fe94_f82b,
  0xa54f_f53a_5f1d_36f1,
  0x510e_527f_ade6_82d1,
  0x9b05_688c_2b3e_6c1f,
  0x1f83_d9ab_fb41_bd6b,
  0x5be0_cd19_137e_2179,
];

pub(super) const K32: [u32; 64] = [
  0x428a_2f98,
  0x7137_4491,
  0xb5c0_fbcf,
  0xe9b5_dba5,
  0x3956_c25b,
  0x59f1_11f1,
  0x923f_82a4,
  0xab1c_5ed5,
  0xd807_aa98,
  0x1283_5b01,
  0x2431_85be,
  0x550c_7dc3,
  0x72be_5d74,
  0x80de_b1fe,
  0x9bdc_06a7,
  0xc19b_f174,
  0xe49b_69c1,
  0xefbe_4786,
  0x0fc1_9dc6,
  0x240c_a1cc,
  0x2de9_2c6f,
  0x4a74_84aa,
  0x5cb0_a9dc,
  0x76f9_88da,
  0x983e_5152,
  0xa831_c66d,
  0xb003_27c8,
  0xbf59_7fc7,
  0xc6e0_0bf3,
  0xd5a7_9147,
  0x06ca_6351,
  0x1429_2967,
  0x27b7_0a85,
  0x2e1b_2138,
  0x4d2c_6dfc,
  0x5338_0d13,
  0x650a_7354,
  0x766a_0abb,
  0x81c2_c92e,
  0x9272_2c85,
  0xa2bf_e8a1,
  0xa81a_664b,
  0xc24b_8b70,
  0xc76c_51a3,
  0xd192_e819,
  0xd699_0624,
  0xf40e_3585,
  0x106a_a070,
  0x19a4_c116,
  0x1e37_6c08,
  0x2748_774c,
  0x34b0_bcb5,
  0x391c_0cb3,
  0x4ed8_aa4a,
  0x5b9c_ca4f,
  0x682e_6ff3,
  0x748f_82ee,
  0x78a5_636f,
  0x84c8_7814,
  0x8cc7_0208,
  0x90be_fffa,
  0xa450_6ceb,
  0xbef9_a3f7,
  0xc671_78f2,
];

pub(super) const K64: [u64; 80] = [
  0x428a_2f98_d728_ae22,
  0x7137_4491_23ef_65cd,
  0xb5c0_fbcf_ec4d_3b2f,
  0xe9b5_dba5_8189_dbbc,
  0x3956_c25b_f348_b538,
  0x59f1_11f1_b605_d019,
  0x923f_82a4_af19_4f9b,
  0xab1c_5ed5_da6d_8118,
  0xd807_aa98_a303_0242,
  0x1283_5b01_4570_6fbe,
  0x2431_85be_4ee4_b28c,
  0x550c_7dc3_d5ff_b4e2,
  0x72be_5d74_f27b_896f,
  0x80de_b1fe_3b16_96b1,
  0x9bdc_06a7_25c7_1235,
  0xc19b_f174_cf69_2694,
  0xe49b_69c1_9ef1_4ad2,
  0xefbe_4786_384f_25e3,
  0x0fc1_9dc6_8b8c_d5b5,
  0x240c_a1cc_77ac_9c65,
  0x2de9_2c6f_592b_0275,
  0x4a74_84aa_6ea6_e483,
  0x5cb0_a9dc_bd41_fbd4,
  0x76f9_88da_8311_53b5,
  0x983e_5152_ee66_dfab,
  0xa831_c66d_2db4_3210,
  0xb003_27c8_98fb_213f,
  0xbf59_7fc7_beef_0ee4,
  0xc6e0_0bf3_3da8_8fc2,
  0xd5a7_9147_930a_a725,
  0x06ca_6351_e003_826f,
  0x1429_2967_0a0e_6e70,
  0x27b7_0a85_46d2_2ffc,
  0x2e1b_2138_5c26_c926,
  0x4d2c_6dfc_5ac4_2aed,
  0x5338_0d13_9d95_b3df,
  0x650a_7354_8baf_63de,
  0x766a_0abb_3c77_b2a8,
  0x81c2_c92e_47ed_aee6,
  0x9272_2c85_1482_353b,
  0xa2bf_e8a1_4cf1_0364,
  0xa81a_664b_bc42_3001,
  0xc24b_8b70_d0f8_9791,
  0xc76c_51a3_0654_be30,
  0xd192_e819_d6ef_5218,
  0xd699_0624_5565_a910,
  0xf40e_3585_5771_202a,
  0x106a_a070_32bb_d1b8,
  0x19a4_c116_b8d2_d0c8,
  0x1e37_6c08_5141_ab53,
  0x2748_774c_df8e_eb99,
  0x34b0_bcb5_e19b_48a8,
  0x391c_0cb3_c5c9_5a63,
  0x4ed8_aa4a_e341_8acb,
  0x5b9c_ca4f_7763_e373,
  0x682e_6ff3_d6b2_b8a3,
  0x748f_82ee_5def_b2fc,
  0x78a5_636f_4317_2f60,
  0x84c8_7814_a1f0_ab72,
  0x8cc7_0208_1a64_39ec,
  0x90be_fffa_2363_1e28,
  0xa450_6ceb_de82_bde9,
  0xbef9_a3f7_b2c6_7915,
  0xc671_78f2_e372_532b,
  0xca27_3ece_ea26_619c,
  0xd186_b8c7_21c0_c207,
  0xeada_7dd6_cde0_eb1e,
  0xf57d_4f7f_ee6e_d178,
  0x06f0_67aa_7217_6fba,
  0x0a63_7dc5_a2c8_98a6,
  0x113f_9804_bef9_0dae,
  0x1b71_0b35_131c_471b,
  0x28db_77f5_2304_7d84,
  0x32ca_ab7b_40c7_2493,
  0x3c9e_be0a_15c9_bebc,
  0x431d_67c4_9c10_0d4c,
  0x4cc5_d4be_cb3e_42b6,
  0x597f_299c_fc65_7e2a,
  0x5fcb_6fab_3ad6_faec,
  0x6c44_198c_4a47_5817,
];

/// Which compression functions this machine runs: the hardware
/// instructions where the processor has them, the portable code otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sha2 {
  sha256_hw: bool,
  sha512_hw: bool,
}

impl Sha2 {
  pub(super) fn detect() -> Self {
    #[cfg(target_arch = "aarch64")]
    {
      Self {
        sha256_hw: std::arch::is_aarch64_feature_detected!("sha2"),
        sha512_hw: std::arch::is_aarch64_feature_detected!("sha3"),
      }
    }
    #[cfg(target_arch = "x86_64")]
    {
      Self {
        sha256_hw: std::arch::is_x86_feature_detected!("sha")
          && std::arch::is_x86_feature_detected!("sse4.1")
          && std::arch::is_x86_feature_detected!("ssse3"),
        sha512_hw: false,
      }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
      Self {
        sha256_hw: false,
        sha512_hw: false,
      }
    }
  }

  /// The portable code alone, which the tests hold the hardware paths to.
  #[cfg(test)]
  pub(super) const fn portable() -> Self {
    Self {
      sha256_hw: false,
      sha512_hw: false,
    }
  }

  #[inline]
  pub(super) fn compress256(self, state: &mut [u32; 8], block: &[u8; 64]) {
    self.compress256_words(state, &words(block));
  }

  #[inline]
  pub(super) fn compress256x4(self, states: &mut [[u32; 8]; LANES], blocks: &[[u8; 64]; LANES]) {
    self.compress256x4_words(states, &blocks.each_ref().map(words));
  }

  /// [`Self::compress256`] on a block given as its sixteen big-endian
  /// words.
  #[inline]
  pub(super) fn compress256_words(self, state: &mut [u32; 8], block: &[u32; 16]) {
    if self.sha256_hw {
      arch::compress256::<1>(core::array::from_mut(state), core::array::from_ref(block));
    } else {
      soft_compress256(state, block);
    }
  }

  #[inline]
  pub(super) fn compress256x4_words(self, states: &mut [[u32; 8]; LANES], blocks: &[[u32; 16]; LANES]) {
    if self.sha256_hw {
      arch::compress256::<LANES>(states, blocks);
    } else {
      simd::compress256x4(states, blocks);
    }
  }

  #[inline]
  pub(super) fn compress512(self, state: &mut [u64; 8], block: &[u8; 128]) {
    if self.sha512_hw {
      arch::compress512::<1>(core::array::from_mut(state), core::array::from_ref(block));
    } else {
      soft_compress512(state, block);
    }
  }

  #[inline]
  pub(super) fn compress512x4(self, states: &mut [[u64; 8]; LANES], blocks: &[[u8; 128]; LANES]) {
    if self.sha512_hw {
      arch::compress512::<LANES>(states, blocks);
    } else {
      for (state, block) in states.iter_mut().zip(blocks) {
        soft_compress512(state, block);
      }
    }
  }
}

/// A block's sixteen big-endian words.
#[inline]
pub(super) fn words(block: &[u8; 64]) -> [u32; 16] {
  let mut w = [0u32; 16];
  for (word, bytes) in w.iter_mut().zip(block.as_chunks::<4>().0) {
    *word = u32::from_be_bytes(*bytes);
  }
  w
}

pub(super) fn soft_compress256(state: &mut [u32; 8], block: &[u32; 16]) {
  let mut w = [0u32; 64];
  w[..16].copy_from_slice(block);
  for i in 16..64 {
    let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
    let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
    w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
  }
  // The working variables `a` to `h` of FIPS 180-4, as `v[0]` to `v[7]`.
  let mut v = *state;
  for (k, wi) in K32.iter().zip(w) {
    let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
    let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
    let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(*k).wrapping_add(wi);
    let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
    let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
    v = [
      t1.wrapping_add(s0.wrapping_add(maj)),
      v[0],
      v[1],
      v[2],
      v[3].wrapping_add(t1),
      v[4],
      v[5],
      v[6],
    ];
  }
  for (s, x) in state.iter_mut().zip(v) {
    *s = s.wrapping_add(x);
  }
}

pub(super) fn soft_compress512(state: &mut [u64; 8], block: &[u8; 128]) {
  let mut w = [0u64; 80];
  for (i, word) in block.as_chunks::<8>().0.iter().enumerate() {
    w[i] = u64::from_be_bytes(*word);
  }
  for i in 16..80 {
    let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
    let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
    w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
  }
  let mut v = *state;
  for (k, wi) in K64.iter().zip(w) {
    let s1 = v[4].rotate_right(14) ^ v[4].rotate_right(18) ^ v[4].rotate_right(41);
    let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
    let t1 = v[7].wrapping_add(s1).wrapping_add(ch).wrapping_add(*k).wrapping_add(wi);
    let s0 = v[0].rotate_right(28) ^ v[0].rotate_right(34) ^ v[0].rotate_right(39);
    let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
    v = [
      t1.wrapping_add(s0.wrapping_add(maj)),
      v[0],
      v[1],
      v[2],
      v[3].wrapping_add(t1),
      v[4],
      v[5],
      v[6],
    ];
  }
  for (s, x) in state.iter_mut().zip(v) {
    *s = s.wrapping_add(x);
  }
}

/// Four SHA-256 compressions in the four 32-bit lanes of WebAssembly's
/// 128-bit vectors.
#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod simd {
  use core::arch::wasm32::{
    u32x4, u32x4_add, u32x4_extract_lane, u32x4_shl, u32x4_shr, u32x4_splat, v128, v128_and, v128_andnot, v128_or,
    v128_xor,
  };

  use super::{K32, LANES};

  #[inline]
  fn rotr(x: v128, n: u32) -> v128 {
    v128_or(u32x4_shr(x, n), u32x4_shl(x, 32 - n))
  }

  pub(super) fn compress256x4(states: &mut [[u32; 8]; LANES], blocks: &[[u32; 16]; LANES]) {
    let mut w = [u32x4(0, 0, 0, 0); 64];
    for (i, slot) in w.iter_mut().enumerate().take(16) {
      *slot = u32x4(blocks[0][i], blocks[1][i], blocks[2][i], blocks[3][i]);
    }
    for i in 16..64 {
      let s0 = v128_xor(
        v128_xor(rotr(w[i - 15], 7), rotr(w[i - 15], 18)),
        u32x4_shr(w[i - 15], 3),
      );
      let s1 = v128_xor(
        v128_xor(rotr(w[i - 2], 17), rotr(w[i - 2], 19)),
        u32x4_shr(w[i - 2], 10),
      );
      w[i] = u32x4_add(u32x4_add(w[i - 16], s0), u32x4_add(w[i - 7], s1));
    }
    let lanes = |j: usize| u32x4(states[0][j], states[1][j], states[2][j], states[3][j]);
    let init = [
      lanes(0),
      lanes(1),
      lanes(2),
      lanes(3),
      lanes(4),
      lanes(5),
      lanes(6),
      lanes(7),
    ];
    let mut v = init;
    for (k, wi) in K32.iter().zip(w) {
      let s1 = v128_xor(v128_xor(rotr(v[4], 6), rotr(v[4], 11)), rotr(v[4], 25));
      let ch = v128_xor(v128_and(v[4], v[5]), v128_andnot(v[6], v[4]));
      let t1 = u32x4_add(u32x4_add(u32x4_add(v[7], s1), u32x4_add(ch, u32x4_splat(*k))), wi);
      let s0 = v128_xor(v128_xor(rotr(v[0], 2), rotr(v[0], 13)), rotr(v[0], 22));
      let maj = v128_xor(
        v128_xor(v128_and(v[0], v[1]), v128_and(v[0], v[2])),
        v128_and(v[1], v[2]),
      );
      v = [
        u32x4_add(t1, u32x4_add(s0, maj)),
        v[0],
        v[1],
        v[2],
        u32x4_add(v[3], t1),
        v[4],
        v[5],
        v[6],
      ];
    }
    for (j, (x, start)) in v.iter().zip(init).enumerate() {
      let sum = u32x4_add(*x, start);
      states[0][j] = u32x4_extract_lane::<0>(sum);
      states[1][j] = u32x4_extract_lane::<1>(sum);
      states[2][j] = u32x4_extract_lane::<2>(sum);
      states[3][j] = u32x4_extract_lane::<3>(sum);
    }
  }
}

#[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
mod simd {
  use super::{LANES, soft_compress256};

  pub(super) fn compress256x4(states: &mut [[u32; 8]; LANES], blocks: &[[u32; 16]; LANES]) {
    for (state, block) in states.iter_mut().zip(blocks) {
      soft_compress256(state, block);
    }
  }
}

/// The SHA-256 (`SHA256H`, `SHA256H2`, `SHA256SU0`, `SHA256SU1`) and
/// SHA-512 (`SHA512H`, `SHA512H2`, `SHA512SU0`, `SHA512SU1`) instructions,
/// `L` independent messages interleaved round by round.
#[cfg(target_arch = "aarch64")]
#[expect(
  unsafe_code,
  reason = "std::arch SHA-2 intrinsics: a target_feature function called after runtime detection, and vector loads and stores"
)]
mod arch {
  use core::arch::aarch64::{
    uint32x4_t, uint64x2_t, vaddq_u32, vaddq_u64, vextq_u64, vld1q_u8, vld1q_u32, vld1q_u64, vreinterpretq_u64_u8,
    vrev64q_u8, vsha256h2q_u32, vsha256hq_u32, vsha256su0q_u32, vsha256su1q_u32, vsha512h2q_u64, vsha512hq_u64,
    vsha512su0q_u64, vsha512su1q_u64, vst1q_u32, vst1q_u64,
  };

  use super::{K32, K64};

  pub(super) fn compress256<const L: usize>(states: &mut [[u32; 8]; L], blocks: &[[u32; 16]; L]) {
    // SAFETY: `Sha2::detect` found the `sha2` feature before choosing this
    // path.
    unsafe { compress256_sha2(states, blocks) }
  }

  pub(super) fn compress512<const L: usize>(states: &mut [[u64; 8]; L], blocks: &[[u8; 128]; L]) {
    // SAFETY: `Sha2::detect` found the `sha3` feature (which carries the
    // SHA-512 instructions) before choosing this path.
    unsafe { compress512_sha3(states, blocks) }
  }

  #[inline]
  fn load32(p: &[u32]) -> uint32x4_t {
    assert!(p.len() >= 4);
    // SAFETY: four readable `u32`s, checked above.
    unsafe { vld1q_u32(p.as_ptr()) }
  }

  #[inline]
  fn load64(p: &[u64]) -> uint64x2_t {
    assert!(p.len() >= 2);
    // SAFETY: two readable `u64`s, checked above.
    unsafe { vld1q_u64(p.as_ptr()) }
  }

  #[inline]
  fn load8(p: &[u8]) -> core::arch::aarch64::uint8x16_t {
    assert!(p.len() >= 16);
    // SAFETY: sixteen readable bytes, checked above.
    unsafe { vld1q_u8(p.as_ptr()) }
  }

  #[target_feature(enable = "sha2")]
  fn compress256_sha2<const L: usize>(states: &mut [[u32; 8]; L], blocks: &[[u32; 16]; L]) {
    let mut abcd: [uint32x4_t; L] = core::array::from_fn(|l| load32(&states[l][0..4]));
    let mut efgh: [uint32x4_t; L] = core::array::from_fn(|l| load32(&states[l][4..8]));
    let (abcd0, efgh0) = (abcd, efgh);
    let mut s: [[uint32x4_t; 4]; L] = core::array::from_fn(|l| core::array::from_fn(|i| load32(&blocks[l][4 * i..])));
    for t in (0..64).step_by(16) {
      for q in 0..4 {
        for l in 0..L {
          if t > 0 {
            s[l][q] = vsha256su1q_u32(
              vsha256su0q_u32(s[l][q], s[l][(q + 1) % 4]),
              s[l][(q + 2) % 4],
              s[l][(q + 3) % 4],
            );
          }
          let wk = vaddq_u32(s[l][q], load32(&K32[t + 4 * q..]));
          let prev = abcd[l];
          abcd[l] = vsha256hq_u32(prev, efgh[l], wk);
          efgh[l] = vsha256h2q_u32(efgh[l], prev, wk);
        }
      }
    }
    for l in 0..L {
      let (lo, hi) = states[l].split_at_mut(4);
      // SAFETY: each half of the state holds four `u32`s.
      unsafe {
        vst1q_u32(lo.as_mut_ptr(), vaddq_u32(abcd[l], abcd0[l]));
        vst1q_u32(hi.as_mut_ptr(), vaddq_u32(efgh[l], efgh0[l]));
      }
    }
  }

  #[target_feature(enable = "sha3")]
  fn compress512_sha3<const L: usize>(states: &mut [[u64; 8]; L], blocks: &[[u8; 128]; L]) {
    let mut ab: [uint64x2_t; L] = core::array::from_fn(|l| load64(&states[l][0..2]));
    let mut cd: [uint64x2_t; L] = core::array::from_fn(|l| load64(&states[l][2..4]));
    let mut ef: [uint64x2_t; L] = core::array::from_fn(|l| load64(&states[l][4..6]));
    let mut gh: [uint64x2_t; L] = core::array::from_fn(|l| load64(&states[l][6..8]));
    let start = (ab, cd, ef, gh);
    let mut msg: [[uint64x2_t; 8]; L] =
      core::array::from_fn(|l| core::array::from_fn(|i| vreinterpretq_u64_u8(vrev64q_u8(load8(&blocks[l][16 * i..])))));
    for t in (0..80).step_by(16) {
      for q in 0..8 {
        for l in 0..L {
          let w = &mut msg[l];
          if t > 0 {
            w[q] = vsha512su1q_u64(
              vsha512su0q_u64(w[q], w[(q + 1) % 8]),
              w[(q + 7) % 8],
              vextq_u64(w[(q + 4) % 8], w[(q + 5) % 8], 1),
            );
          }
          let initial = vaddq_u64(w[q], load64(&K64[t + 2 * q..]));
          // The four register roles rotate every two rounds: (ab, cd, ef,
          // gh), then (gh, ab, cd, ef), and so on.
          let (x0, x1, x2, x3) = match q % 4 {
            0 => (&mut ab[l], &mut cd[l], &mut ef[l], &mut gh[l]),
            1 => (&mut gh[l], &mut ab[l], &mut cd[l], &mut ef[l]),
            2 => (&mut ef[l], &mut gh[l], &mut ab[l], &mut cd[l]),
            _ => (&mut cd[l], &mut ef[l], &mut gh[l], &mut ab[l]),
          };
          let sum = vaddq_u64(vextq_u64(initial, initial, 1), *x3);
          let intermed = vsha512hq_u64(sum, vextq_u64(*x2, *x3, 1), vextq_u64(*x1, *x2, 1));
          *x3 = vsha512h2q_u64(intermed, *x1, *x0);
          *x1 = vaddq_u64(*x1, intermed);
        }
      }
    }
    for l in 0..L {
      let out = [
        vaddq_u64(ab[l], start.0[l]),
        vaddq_u64(cd[l], start.1[l]),
        vaddq_u64(ef[l], start.2[l]),
        vaddq_u64(gh[l], start.3[l]),
      ];
      for (i, v) in out.into_iter().enumerate() {
        let slot = &mut states[l][2 * i..2 * i + 2];
        // SAFETY: two writable `u64`s.
        unsafe { vst1q_u64(slot.as_mut_ptr(), v) };
      }
    }
  }
}

/// SHA-NI's SHA-256 instructions, `L` independent messages interleaved.
/// SHA-512 has no instructions on most x86 processors and stays portable.
#[cfg(target_arch = "x86_64")]
#[expect(
  unsafe_code,
  reason = "std::arch SHA-NI intrinsics: a target_feature function called after runtime detection, and vector loads and stores"
)]
mod arch {
  use core::arch::x86_64::{
    __m128i, _mm_add_epi32, _mm_alignr_epi8, _mm_blend_epi16, _mm_loadu_si128, _mm_set_epi32, _mm_sha256msg1_epu32,
    _mm_sha256msg2_epu32, _mm_sha256rnds2_epu32, _mm_shuffle_epi32, _mm_storeu_si128,
  };

  use super::K32;

  pub(super) fn compress256<const L: usize>(states: &mut [[u32; 8]; L], blocks: &[[u32; 16]; L]) {
    // SAFETY: `Sha2::detect` found SHA-NI, SSSE3 and SSE4.1 before choosing
    // this path.
    unsafe { compress256_shani(states, blocks) }
  }

  pub(super) fn compress512<const L: usize>(states: &mut [[u64; 8]; L], blocks: &[[u8; 128]; L]) {
    for (state, block) in states.iter_mut().zip(blocks) {
      super::soft_compress512(state, block);
    }
  }

  #[inline]
  fn load(p: &[u8]) -> __m128i {
    assert!(p.len() >= 16);
    // SAFETY: sixteen readable bytes, checked above; the load is unaligned.
    unsafe { _mm_loadu_si128(p.as_ptr().cast()) }
  }

  #[inline]
  fn load_words(p: &[u32]) -> __m128i {
    assert!(p.len() >= 4);
    // SAFETY: four readable `u32`s, checked above; the load is unaligned.
    unsafe { _mm_loadu_si128(p.as_ptr().cast()) }
  }

  #[target_feature(enable = "sha,sse2,ssse3,sse4.1")]
  fn compress256_shani<const L: usize>(states: &mut [[u32; 8]; L], blocks: &[[u32; 16]; L]) {
    let mut abef = [_mm_set_epi32(0, 0, 0, 0); L];
    let mut cdgh = abef;
    for l in 0..L {
      let words: [u8; 32] = core::array::from_fn(|i| states[l][i / 4].to_le_bytes()[i % 4]);
      let dcba = load(&words[0..16]);
      let efgh = load(&words[16..32]);
      let cdab = _mm_shuffle_epi32(dcba, 0xB1);
      let efgh = _mm_shuffle_epi32(efgh, 0x1B);
      abef[l] = _mm_alignr_epi8(cdab, efgh, 8);
      cdgh[l] = _mm_blend_epi16(efgh, cdab, 0xF0);
    }
    let (abef0, cdgh0) = (abef, cdgh);
    let mut w: [[__m128i; 4]; L] = core::array::from_fn(|l| core::array::from_fn(|i| load_words(&blocks[l][4 * i..])));
    for r in 0..16 {
      let q = r % 4;
      let k = [K32[4 * r + 3], K32[4 * r + 2], K32[4 * r + 1], K32[4 * r]].map(u32::cast_signed);
      let kv = _mm_set_epi32(k[0], k[1], k[2], k[3]);
      for l in 0..L {
        if r >= 4 {
          let t1 = _mm_sha256msg1_epu32(w[l][q], w[l][(q + 1) % 4]);
          let t2 = _mm_alignr_epi8(w[l][(q + 3) % 4], w[l][(q + 2) % 4], 4);
          w[l][q] = _mm_sha256msg2_epu32(_mm_add_epi32(t1, t2), w[l][(q + 3) % 4]);
        }
        let t1 = _mm_add_epi32(w[l][q], kv);
        cdgh[l] = _mm_sha256rnds2_epu32(cdgh[l], abef[l], t1);
        let t2 = _mm_shuffle_epi32(t1, 0x0E);
        abef[l] = _mm_sha256rnds2_epu32(abef[l], cdgh[l], t2);
      }
    }
    for l in 0..L {
      let abef = _mm_add_epi32(abef[l], abef0[l]);
      let cdgh = _mm_add_epi32(cdgh[l], cdgh0[l]);
      let feba = _mm_shuffle_epi32(abef, 0x1B);
      let dchg = _mm_shuffle_epi32(cdgh, 0xB1);
      let dcba = _mm_blend_epi16(feba, dchg, 0xF0);
      let hgef = _mm_alignr_epi8(dchg, feba, 8);
      let mut out = [0u8; 32];
      // SAFETY: two sixteen-byte writes into a 32-byte buffer.
      unsafe {
        _mm_storeu_si128(out.as_mut_ptr().cast(), dcba);
        _mm_storeu_si128(out[16..].as_mut_ptr().cast(), hgef);
      }
      for (i, word) in out.as_chunks::<4>().0.iter().enumerate() {
        states[l][i] = u32::from_le_bytes(*word);
      }
    }
  }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod arch {
  pub(super) fn compress256<const L: usize>(states: &mut [[u32; 8]; L], blocks: &[[u32; 16]; L]) {
    for (state, block) in states.iter_mut().zip(blocks) {
      super::soft_compress256(state, block);
    }
  }

  pub(super) fn compress512<const L: usize>(states: &mut [[u64; 8]; L], blocks: &[[u8; 128]; L]) {
    for (state, block) in states.iter_mut().zip(blocks) {
      super::soft_compress512(state, block);
    }
  }
}

/// SHA-256 or SHA-512 over a message given in parts, from the initial
/// state or a state that has already absorbed whole blocks.
pub(super) struct Sha256 {
  sha: Sha2,
  state: [u32; 8],
  buf: [u8; 64],
  used: usize,
  total: u64,
}

impl Sha256 {
  pub(super) fn new(sha: Sha2) -> Self {
    Self::resume(sha, IV256, 0)
  }

  /// Continues from `state` after `absorbed` bytes, a multiple of 64.
  pub(super) fn resume(sha: Sha2, state: [u32; 8], absorbed: u64) -> Self {
    Self {
      sha,
      state,
      buf: [0; 64],
      used: 0,
      total: absorbed,
    }
  }

  pub(super) fn update(&mut self, mut data: &[u8]) {
    self.total += data.len() as u64;
    while !data.is_empty() {
      let take = (64 - self.used).min(data.len());
      self.buf[self.used..self.used + take].copy_from_slice(&data[..take]);
      self.used += take;
      data = &data[take..];
      if self.used == 64 {
        self.sha.compress256(&mut self.state, &self.buf);
        self.used = 0;
      }
    }
  }

  pub(super) fn finalize(mut self) -> [u8; 32] {
    let bits = self.total * 8;
    let used = self.used;
    self.buf[used] = 0x80;
    self.buf[used + 1..].fill(0);
    if used + 1 > 56 {
      self.sha.compress256(&mut self.state, &self.buf);
      self.buf.fill(0);
    }
    self.buf[56..].copy_from_slice(&bits.to_be_bytes());
    self.sha.compress256(&mut self.state, &self.buf);
    let mut out = [0u8; 32];
    for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
      *chunk = word.to_be_bytes();
    }
    out
  }
}

pub(super) struct Sha512 {
  sha: Sha2,
  state: [u64; 8],
  buf: [u8; 128],
  used: usize,
  total: u128,
}

impl Sha512 {
  pub(super) fn new(sha: Sha2) -> Self {
    Self::resume(sha, IV512, 0)
  }

  /// Continues from `state` after `absorbed` bytes, a multiple of 128.
  pub(super) fn resume(sha: Sha2, state: [u64; 8], absorbed: u128) -> Self {
    Self {
      sha,
      state,
      buf: [0; 128],
      used: 0,
      total: absorbed,
    }
  }

  pub(super) fn update(&mut self, mut data: &[u8]) {
    self.total += data.len() as u128;
    while !data.is_empty() {
      let take = (128 - self.used).min(data.len());
      self.buf[self.used..self.used + take].copy_from_slice(&data[..take]);
      self.used += take;
      data = &data[take..];
      if self.used == 128 {
        self.sha.compress512(&mut self.state, &self.buf);
        self.used = 0;
      }
    }
  }

  pub(super) fn finalize(mut self) -> [u8; 64] {
    let bits = self.total * 8;
    let used = self.used;
    self.buf[used] = 0x80;
    self.buf[used + 1..].fill(0);
    if used + 1 > 112 {
      self.sha.compress512(&mut self.state, &self.buf);
      self.buf.fill(0);
    }
    self.buf[112..].copy_from_slice(&bits.to_be_bytes());
    self.sha.compress512(&mut self.state, &self.buf);
    let mut out = [0u8; 64];
    for (chunk, word) in out.as_chunks_mut::<8>().0.iter_mut().zip(self.state) {
      *chunk = word.to_be_bytes();
    }
    out
  }
}

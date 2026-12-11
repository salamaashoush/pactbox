#[cfg(feature = "precomputed-tables")]
use std::cell::RefCell;
#[cfg(feature = "precomputed-tables")]
use std::sync::OnceLock;

#[cfg(feature = "precomputed-tables")]
use sha3::digest::{ExtendableOutput, Update, XofReader};
#[cfg(feature = "precomputed-tables")]
use shake::Shake256;
use zeroize::Zeroize;

use crate::{blake2b_256, encode_base16};

/// RFC 8032 Section 5.2 domain separation string for pure Ed448 (`phflag = 0`, empty context).
const DOM4_PREFIX: &[u8; 10] = b"SigEd448\x00\x00";

/// Field prime `p = 2^448 - 2^224 - 1` represented in 8 × 56-bit limbs.
const MASK56: u64 = (1u64 << 56) - 1;
const P_LIMBS: [u64; 8] = [MASK56, MASK56, MASK56, MASK56, MASK56 - 1, MASK56, MASK56, MASK56];

/// Curve constant `-d = 39081` for Edwards448 (`x^2 + y^2 = 1 + d*x^2*y^2`, `d = -39081`).
const NEG_D: u64 = 39081;

/// Group order `L = 2^446 - 13818066809895115352007386748515426880336692474882178609894547503885`.
const L_LIMBS: [u64; 7] = [
  0x2378_c292_ab58_44f3,
  0x216c_c272_8dc5_8f55,
  0xc44e_db49_aed6_3690,
  0xffff_ffff_7cca_23e9,
  0xffff_ffff_ffff_ffff,
  0xffff_ffff_ffff_ffff,
  0x3fff_ffff_ffff_ffff,
];

/// `C = 2^446 - L` (224 bits, 4 × 64-bit limbs).
#[cfg(feature = "precomputed-tables")]
const C_LIMBS: [u64; 4] = [
  0xdc87_3d6d_54a7_bb0d,
  0xde93_3d8d_723a_70aa,
  0x3bb1_24b6_5129_c96f,
  0x0000_0000_8335_dc16,
];

/// `C4 = 2^448 - 4*L = 4*C` (226 bits, 4 × 64-bit limbs).
#[cfg(feature = "precomputed-tables")]
const C4_LIMBS: [u64; 4] = [
  0x721c_f5b5_529e_ec34,
  0x7a4c_f635_c8e9_c2ab,
  0xeec4_92d9_44a7_25bf,
  0x0000_0002_0cd7_7058,
];

/// Basepoint coordinates (RFC 8032 Section 5.2).
const BASE_X: Fe448 = Fe448([
  0x0026_a82b_c70c_c05e,
  0x0080_e18b_0093_8e26,
  0x00f7_2ab6_6511_433b,
  0x00a3_d3a4_6412_ae1a,
  0x000f_1767_ea6d_e324,
  0x0036_da9e_1465_7047,
  0x00ed_221d_15a6_22bf,
  0x004f_1970_c66b_ed0d,
]);

const BASE_Y: Fe448 = Fe448([
  0x0008_795b_f230_fa14,
  0x0013_2c4e_d7c8_ad98,
  0x001c_e67c_39c4_fdbd,
  0x0005_a0c2_d73a_d3ff,
  0x00a3_9840_8778_9c1e,
  0x00c7_624b_ea73_736c,
  0x0024_8876_2037_56c9,
  0x0069_3f46_716e_b6bc,
]);

#[inline]
#[expect(
  clippy::cast_possible_truncation,
  reason = "limb arithmetic intentionally extracts the low 64 bits; carries are shifted out separately"
)]
const fn low_u64(v: u128) -> u64 {
  v as u64
}

#[inline]
fn read_le_u64(bytes: &[u8], offset: usize) -> u64 {
  let mut buf = [0u8; 8];
  buf.copy_from_slice(&bytes[offset..offset + 8]);
  u64::from_le_bytes(buf)
}

#[cfg(feature = "precomputed-tables")]
#[inline]
fn sq4(x: [u64; 4]) -> [u128; 7] {
  let x0 = u128::from(x[0]);
  let x1 = u128::from(x[1]);
  let x2 = u128::from(x[2]);
  let x3 = u128::from(x[3]);
  let x0_2 = x0 << 1;
  let x1_2 = x1 << 1;
  let x2_2 = x2 << 1;
  [
    x0 * x0,
    x0_2 * x1,
    x0_2 * x2 + x1 * x1,
    x0_2 * x3 + x1_2 * x2,
    x1_2 * x3 + x2 * x2,
    x2_2 * x3,
    x3 * x3,
  ]
}

/// Element of `GF(2^448 - 2^224 - 1)` in radix-2^56 limbs (each limb `< 2^56`).
#[derive(Clone, Copy)]
struct Fe448([u64; 8]);

impl Fe448 {
  const ZERO: Self = Self([0; 8]);
  const ONE: Self = Self([1, 0, 0, 0, 0, 0, 0, 0]);

  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn carry_reduce(mut c: [u128; 8]) -> Self {
    let mut carry = 0u128;
    for limb in &mut c {
      let v = *limb + carry;
      *limb = v & u128::from(MASK56);
      carry = v >> 56;
    }
    c[0] += carry;
    c[4] += carry;
    let mut out = [0u64; 8];
    let mut carry2 = 0u64;
    for i in 0..8 {
      let v = low_u64(c[i]) + carry2;
      out[i] = v & MASK56;
      carry2 = v >> 56;
    }
    out[0] += carry2;
    out[4] += carry2;
    Self(out)
  }

  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn weak_reduce(mut limbs: [u64; 8]) -> Self {
    let mut carry = 0u64;
    for limb in &mut limbs {
      let v = *limb + carry;
      *limb = v & MASK56;
      carry = v >> 56;
    }
    limbs[0] += carry;
    limbs[4] += carry;
    let mut carry2 = 0u64;
    for limb in &mut limbs {
      let v = *limb + carry2;
      *limb = v & MASK56;
      carry2 = v >> 56;
    }
    limbs[0] += carry2;
    limbs[4] += carry2;
    Self(limbs)
  }

  #[cfg(not(feature = "precomputed-tables"))]
  fn weak_reduce(limbs: [u64; 8]) -> Self {
    Self::carry_reduce(limbs.map(u128::from))
  }

  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn add(self, rhs: Self) -> Self {
    let mut out = [0u64; 8];
    for i in 0..8 {
      out[i] = self.0[i] + rhs.0[i];
    }
    Self::weak_reduce(out)
  }

  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn sub(self, rhs: Self) -> Self {
    // Adding `2*P` guarantees every limb stays non-negative since `rhs.0[i] <= MASK56`.
    let mut out = [0u64; 8];
    for i in 0..8 {
      out[i] = self.0[i] + (P_LIMBS[i] << 1) - rhs.0[i];
    }
    Self::weak_reduce(out)
  }

  #[cfg_attr(feature = "precomputed-tables", inline)]
  fn neg(self) -> Self {
    Self::ZERO.sub(self)
  }

  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn mul_small(self, c: u64) -> Self {
    let mut acc = [0u128; 8];
    let c = u128::from(c);
    for i in 0..8 {
      acc[i] = u128::from(self.0[i]) * c;
    }
    Self::carry_reduce(acc)
  }

  #[cfg(not(feature = "precomputed-tables"))]
  fn mul_small(self, c: u64) -> Self {
    self.mul(Self([c, 0, 0, 0, 0, 0, 0, 0]))
  }

  /// Goldilocks Karatsuba multiplication (`phi = 2^224`, `phi^2 = phi + 1 mod p`):
  /// 3 half-size 4×4 multiplications = 48 `u64×u64→u128` products.
  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn mul(self, rhs: Self) -> Self {
    let a = self.0;
    let b = rhs.0;
    let a_sum = [a[0] + a[4], a[1] + a[5], a[2] + a[6], a[3] + a[7]];
    let b_sum = [b[0] + b[4], b[1] + b[5], b[2] + b[6], b[3] + b[7]];

    let mut m0 = [0u128; 7];
    let mut m1 = [0u128; 7];
    let mut m2 = [0u128; 7];
    for i in 0..4 {
      let ai_lo = u128::from(a[i]);
      let ai_hi = u128::from(a[i + 4]);
      let term_sum = u128::from(a_sum[i]);
      for j in 0..4 {
        m0[i + j] += ai_lo * u128::from(b[j]);
        m1[i + j] += ai_hi * u128::from(b[j + 4]);
        m2[i + j] += term_sum * u128::from(b_sum[j]);
      }
    }

    let mut lo = [0u128; 7];
    let mut hi = [0u128; 7];
    for k in 0..7 {
      lo[k] = m0[k] + m1[k];
      hi[k] = m2[k] - m0[k];
    }

    let mut c = [0u128; 8];
    for j in 0..3 {
      c[j] = lo[j] + hi[j + 4];
      c[j + 4] = hi[j] + lo[j + 4] + hi[j + 4];
    }
    c[3] = lo[3];
    c[7] = hi[3];
    Self::carry_reduce(c)
  }

  /// Compact Goldilocks multiplication for size-constrained wasm builds.
  #[cfg(not(feature = "precomputed-tables"))]
  #[inline(never)]
  fn mul(self, rhs: Self) -> Self {
    let mut full = [0u128; 15];
    for i in 0..8 {
      let ai = u128::from(self.0[i]);
      for j in 0..8 {
        full[i + j] += ai * u128::from(rhs.0[j]);
      }
    }
    let mut c = [0u128; 8];
    c.copy_from_slice(&full[..8]);
    for i in 0..7 {
      let hi = full[8 + i];
      c[i] += hi;
      if i < 4 {
        c[i + 4] += hi;
      } else {
        c[i - 4] += hi;
        c[i] += hi;
      }
    }
    Self::carry_reduce(c)
  }

  /// Goldilocks Karatsuba squaring: 3 half-size 4-limb squarings = 30 `u64×u64→u128` products.
  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn sq(self) -> Self {
    let a = self.0;
    let a_sum = [a[0] + a[4], a[1] + a[5], a[2] + a[6], a[3] + a[7]];

    let m0 = sq4([a[0], a[1], a[2], a[3]]);
    let m1 = sq4([a[4], a[5], a[6], a[7]]);
    let m2 = sq4(a_sum);

    let mut lo = [0u128; 7];
    let mut hi = [0u128; 7];
    for k in 0..7 {
      lo[k] = m0[k] + m1[k];
      hi[k] = m2[k] - m0[k];
    }

    let mut c = [0u128; 8];
    for j in 0..3 {
      c[j] = lo[j] + hi[j + 4];
      c[j + 4] = hi[j] + lo[j + 4] + hi[j + 4];
    }
    c[3] = lo[3];
    c[7] = hi[3];
    Self::carry_reduce(c)
  }

  #[cfg(not(feature = "precomputed-tables"))]
  fn sq(self) -> Self {
    self.mul(self)
  }

  #[inline]
  fn sq_n(mut self, n: usize) -> Self {
    for _ in 0..n {
      self = self.sq();
    }
    self
  }

  /// Computes `self^((p - 3) / 4)` in 445 squarings and 13 multiplications.
  #[cfg(feature = "precomputed-tables")]
  fn pow_p_minus_3_over_4(self) -> Self {
    let x2 = self.sq().mul(self);
    let x3 = x2.sq().mul(self);
    let x6 = x3.sq_n(3).mul(x3);
    let x12 = x6.sq_n(6).mul(x6);
    let x24 = x12.sq_n(12).mul(x12);
    let x27 = x24.sq_n(3).mul(x3);
    let x54 = x27.sq_n(27).mul(x27);
    let x55 = x54.sq().mul(self);
    let x110 = x55.sq_n(55).mul(x55);
    let x111 = x110.sq().mul(self);
    let x222 = x111.sq_n(111).mul(x111);
    let x223 = x222.sq().mul(self);
    x223.sq_n(223).mul(x222)
  }

  /// Compact `self^((p - 3) / 4)` for size-constrained wasm builds:
  /// `(p - 3) / 4 = 2^446 - 2^222 - 1` has 223 ones, one zero, and 222 ones.
  #[cfg(not(feature = "precomputed-tables"))]
  #[inline(never)]
  fn pow_p_minus_3_over_4(self) -> Self {
    let mut acc = Self::ONE;
    for i in 0..446 {
      acc = acc.sq();
      if i != 223 {
        acc = acc.mul(self);
      }
    }
    acc
  }

  /// Multiplicative inverse `self^(p - 2)` via `p - 2 = 4 * ((p - 3) / 4) + 1`.
  fn inv(self) -> Self {
    self.pow_p_minus_3_over_4().sq_n(2).mul(self)
  }

  /// Reduces canonically into `[0, p - 1]` in constant time.
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn canonical(self) -> Self {
    let r = Self::weak_reduce(self.0);
    let mut diff = [0u64; 8];
    let mut borrow = 0u64;
    for i in 0..8 {
      let sub = P_LIMBS[i] + borrow;
      let d = r.0[i].wrapping_sub(sub);
      borrow = u64::from(r.0[i] < sub);
      diff[i] = d & MASK56;
    }
    let keep_diff = borrow.wrapping_sub(1);
    let mut out = [0u64; 8];
    for i in 0..8 {
      out[i] = (r.0[i] & !keep_diff) | (diff[i] & keep_diff);
    }
    Self(out)
  }

  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn to_bytes(self) -> [u8; 56] {
    let c = self.canonical().0;
    let mut out = [0u8; 56];
    for i in 0..8 {
      let bytes = c[i].to_le_bytes();
      out[i * 7..(i + 1) * 7].copy_from_slice(&bytes[..7]);
    }
    out
  }

  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn from_bytes_canonical(bytes: &[u8]) -> Option<Self> {
    let mut limbs = [0u64; 8];
    for i in 0..8 {
      let mut buf = [0u8; 8];
      buf[..7].copy_from_slice(&bytes[i * 7..(i + 1) * 7]);
      limbs[i] = u64::from_le_bytes(buf);
    }
    if Self(limbs).canonical().0 != limbs {
      return None;
    }
    Some(Self(limbs))
  }

  fn is_zero(self) -> bool {
    let c = self.canonical().0;
    (c[0] | c[1] | c[2] | c[3] | c[4] | c[5] | c[6] | c[7]) == 0
  }

  fn is_odd(self) -> u8 {
    u8::from((self.canonical().0[0] & 1) != 0)
  }

  fn ct_eq(self, rhs: Self) -> bool {
    self.sub(rhs).is_zero()
  }

  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn ct_select(a: Self, b: Self, choice: u64) -> Self {
    let mut out = [0u64; 8];
    for i in 0..8 {
      out[i] = (a.0[i] & !choice) | (b.0[i] & choice);
    }
    Self(out)
  }
}

/// Scalar modulo the Edwards448 prime order `L` in 7 × 64-bit little-endian limbs.
///
/// Neither `Copy` nor `Clone`, and zeroed on drop: the secret scalar and the nonce are scalars,
/// and an implicit copy would leave one behind.
struct Scalar448([u64; 7]);

impl Drop for Scalar448 {
  fn drop(&mut self) {
    self.0.zeroize();
  }
}

impl Scalar448 {
  /// Adds `hi * C4` into `dst` (for folding limbs at or above bit 448). The product is formed
  /// apart and added in one full-length carry chain, so no loop's length depends on the value:
  /// the scalars reduced here are secret when signing.
  #[cfg(feature = "precomputed-tables")]
  fn fold_c4(dst: &mut [u64], hi: &[u64]) {
    let mut prod = [0u64; 12];
    for (i, &word) in hi.iter().enumerate() {
      let xi = u128::from(word);
      let mut carry = 0u128;
      for (j, &c) in C4_LIMBS.iter().enumerate() {
        let sum = u128::from(prod[i + j]) + xi * u128::from(c) + carry;
        prod[i + j] = low_u64(sum);
        carry = sum >> 64;
      }
      prod[i + 4] = low_u64(carry);
    }
    let mut carry = 0u128;
    for (limb, &p) in dst.iter_mut().zip(&prod) {
      let sum = u128::from(*limb) + u128::from(p) + carry;
      *limb = low_u64(sum);
      carry = sum >> 64;
    }
    prod.zeroize();
  }

  /// Reduces an arbitrary 912-bit (15 × 64-bit limbs) integer modulo `L` in constant time.
  #[cfg(feature = "precomputed-tables")]
  fn reduce_wide(x: &[u64; 15]) -> Self {
    let mut x1 = [0u64; 12];
    x1[..7].copy_from_slice(&x[..7]);
    Self::fold_c4(&mut x1, &x[7..]);

    let mut x2 = [0u64; 9];
    x2[..7].copy_from_slice(&x1[..7]);
    Self::fold_c4(&mut x2, &x1[7..]);

    let hi = (x2[6] >> 62) | (x2[7] << 2);
    let mut x3 = [0u64; 7];
    x3.copy_from_slice(&x2[..7]);
    x3[6] &= 0x3fff_ffff_ffff_ffff;

    let mut carry = 0u128;
    for j in 0..4 {
      let sum = u128::from(x3[j]) + u128::from(hi) * u128::from(C_LIMBS[j]) + carry;
      x3[j] = low_u64(sum);
      carry = sum >> 64;
    }
    for limb in &mut x3[4..7] {
      let sum = u128::from(*limb) + carry;
      *limb = low_u64(sum);
      carry = sum >> 64;
    }

    let out = Self::sub_l_if_ge(x3);
    x1.zeroize();
    x2.zeroize();
    x3.zeroize();
    out
  }

  /// Compact constant-time bit-shift reduction modulo `L` for size-constrained wasm builds.
  #[cfg(not(feature = "precomputed-tables"))]
  #[inline(never)]
  fn reduce_wide(x: &[u64; 15]) -> Self {
    let mut rem = Self([0u64; 7]);
    for bit_idx in (0..912).rev() {
      let in_bit = (x[bit_idx / 64] >> (bit_idx % 64)) & 1;
      let mut carry = in_bit;
      for limb in &mut rem.0 {
        let next = *limb >> 63;
        *limb = (*limb << 1) | carry;
        carry = next;
      }
      rem = Self::sub_l_if_ge(rem.0);
    }
    rem
  }

  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn sub_l_if_ge(limbs: [u64; 7]) -> Self {
    let mut diff = [0u64; 7];
    let mut borrow = 0u64;
    for i in 0..7 {
      let (d1, b1) = limbs[i].overflowing_sub(L_LIMBS[i]);
      let (d2, b2) = d1.overflowing_sub(borrow);
      diff[i] = d2;
      borrow = u64::from(b1) + u64::from(b2);
    }
    let keep_diff = borrow.wrapping_sub(1);
    let mut out = [0u64; 7];
    for i in 0..7 {
      out[i] = (limbs[i] & !keep_diff) | (diff[i] & keep_diff);
    }
    Self(out)
  }

  fn from_le_bytes_mod_order(bytes: &[u8]) -> Self {
    let mut wide = [0u64; 15];
    for (i, chunk) in bytes.chunks(8).enumerate() {
      let mut buf = [0u8; 8];
      buf[..chunk.len()].copy_from_slice(chunk);
      wide[i] = u64::from_le_bytes(buf);
    }
    Self::reduce_wide(&wide)
  }

  fn from_bytes_mod_order_wide(bytes: &[u8; 114]) -> Self {
    Self::from_le_bytes_mod_order(bytes)
  }

  /// Parses a canonical 57-byte scalar: byte 56 MUST be `0x00` and value `< L`.
  fn from_canonical_bytes(bytes: &[u8]) -> Option<Self> {
    if bytes[56] != 0 {
      return None;
    }
    let mut limbs = [0u64; 7];
    for (i, limb) in limbs.iter_mut().enumerate() {
      *limb = read_le_u64(bytes, i * 8);
    }
    if (limbs[6] >> 62) != 0 || Self::sub_l_if_ge(limbs).0 != limbs {
      return None;
    }
    Some(Self(limbs))
  }

  fn from_clamped_bytes(bytes: &[u8; 57]) -> Self {
    Self::from_le_bytes_mod_order(bytes)
  }

  fn to_bytes(&self) -> [u8; 57] {
    let mut out = [0u8; 57];
    for i in 0..7 {
      out[i * 8..(i + 1) * 8].copy_from_slice(&self.0[i].to_le_bytes());
    }
    out[56] = 0;
    out
  }

  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn add(&self, rhs: &Self) -> Self {
    let mut sum = [0u64; 7];
    let mut carry = 0u64;
    for i in 0..7 {
      let (s1, c1) = self.0[i].overflowing_add(rhs.0[i]);
      let (s2, c2) = s1.overflowing_add(carry);
      sum[i] = s2;
      carry = u64::from(c1) + u64::from(c2);
    }
    Self::sub_l_if_ge(sum)
  }

  #[cfg(feature = "precomputed-tables")]
  fn mul(&self, rhs: &Self) -> Self {
    let mut prod = [0u64; 15];
    for i in 0..7 {
      let ai = u128::from(self.0[i]);
      let mut carry = 0u128;
      for j in 0..7 {
        let sum = u128::from(prod[i + j]) + ai * u128::from(rhs.0[j]) + carry;
        prod[i + j] = low_u64(sum);
        carry = sum >> 64;
      }
      prod[i + 7] = low_u64(carry);
    }
    let out = Self::reduce_wide(&prod);
    prod.zeroize();
    out
  }

  /// Compact constant-time double-and-add scalar multiplication mod `L` for size-constrained wasm builds.
  #[cfg(not(feature = "precomputed-tables"))]
  #[inline(never)]
  fn mul(&self, rhs: &Self) -> Self {
    let mut acc = Self([0; 7]);
    for i in (0..446).rev() {
      acc = acc.add(&acc);
      let bit = (self.0[i / 64] >> (i % 64)) & 1;
      let mask = 0u64.wrapping_sub(bit);
      let added = acc.add(rhs);
      for j in 0..7 {
        acc.0[j] = (acc.0[j] & !mask) | (added.0[j] & mask);
      }
    }
    acc
  }

  /// Non-adjacent form with window width `w` in `2..=6` (for variable-time verification).
  #[cfg(feature = "precomputed-tables")]
  fn to_wnaf(&self, width: u32) -> [i8; 447] {
    let mut naf = [0i8; 447];
    let mut limbs = self.0;
    let half = 1u64 << (width - 1);
    let modulus = 1u64 << width;
    let mask = modulus - 1;
    for slot in &mut naf {
      if (limbs[0] & 1) != 0 {
        let rem = limbs[0] & mask;
        if rem < half {
          *slot = i8::try_from(rem).unwrap_or(0);
          let mut borrow = rem;
          for limb in &mut limbs {
            let (v, b) = limb.overflowing_sub(borrow);
            *limb = v;
            borrow = u64::from(b);
            if borrow == 0 {
              break;
            }
          }
        } else {
          let mag = modulus - rem;
          *slot = -i8::try_from(mag).unwrap_or(0);
          let mut carry = mag;
          for limb in &mut limbs {
            let (v, c) = limb.overflowing_add(carry);
            *limb = v;
            carry = u64::from(c);
            if carry == 0 {
              break;
            }
          }
        }
      }
      for j in 0..6 {
        limbs[j] = (limbs[j] >> 1) | (limbs[j + 1] << 63);
      }
      limbs[6] >>= 1;
    }
    naf
  }
}

/// Affine Edwards448 point `(x, y)` with `Z = 1`.
#[cfg(feature = "precomputed-tables")]
#[derive(Clone, Copy)]
struct Affine448 {
  x: Fe448,
  y: Fe448,
}

#[cfg(feature = "precomputed-tables")]
impl Affine448 {
  const IDENTITY: Self = Self {
    x: Fe448::ZERO,
    y: Fe448::ONE,
  };

  #[inline]
  fn neg(self) -> Self {
    Self {
      x: self.x.neg(),
      y: self.y,
    }
  }

  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn ct_select(a: Self, b: Self, choice: u64) -> Self {
    Self {
      x: Fe448::ct_select(a.x, b.x, choice),
      y: Fe448::ct_select(a.y, b.y, choice),
    }
  }
}

/// Projective Edwards448 point `(X : Y : Z)` representing `(X/Z, Y/Z)` on `x^2 + y^2 = 1 + d*x^2*y^2`.
#[derive(Clone, Copy)]
struct Edwards448Point {
  x: Fe448,
  y: Fe448,
  z: Fe448,
}

impl Edwards448Point {
  const IDENTITY: Self = Self {
    x: Fe448::ZERO,
    y: Fe448::ONE,
    z: Fe448::ONE,
  };
  const BASEPOINT: Self = Self {
    x: BASE_X,
    y: BASE_Y,
    z: Fe448::ONE,
  };

  #[inline]
  fn neg(self) -> Self {
    Self {
      x: self.x.neg(),
      y: self.y,
      z: self.z,
    }
  }

  /// Complete projective point doubling (RFC 8032 Section 5.2.4, 3M + 4S).
  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn double(self) -> Self {
    let xy_sq = self.x.add(self.y).sq();
    let xx = self.x.sq();
    let yy = self.y.sq();
    let sum_sq = xx.add(yy);
    let zz = self.z.sq();
    let j = sum_sq.sub(zz.add(zz));
    let x3 = xy_sq.sub(sum_sq).mul(j);
    let y3 = sum_sq.mul(xx.sub(yy));
    let z3 = sum_sq.mul(j);
    Self { x: x3, y: y3, z: z3 }
  }

  /// Edwards448 unified addition is complete for doubling too; reusing `add` saves wasm size.
  #[cfg(not(feature = "precomputed-tables"))]
  fn double(self) -> Self {
    self.add(self)
  }

  /// Complete projective point addition (RFC 8032 Section 5.2.4, 10M + 1S + 1*d).
  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn add(self, rhs: Self) -> Self {
    let zz = self.z.mul(rhs.z);
    let zz_sq = zz.sq();
    let xx = self.x.mul(rhs.x);
    let yy = self.y.mul(rhs.y);
    let dxy = xx.mul(yy).mul_small(NEG_D).neg();
    let f = zz_sq.sub(dxy);
    let g = zz_sq.add(dxy);
    let cross = self.x.add(self.y).mul(rhs.x.add(rhs.y));
    let x3 = zz.mul(f).mul(cross.sub(xx).sub(yy));
    let y3 = zz.mul(g).mul(yy.sub(xx));
    let z3 = f.mul(g);
    Self { x: x3, y: y3, z: z3 }
  }

  /// Complete mixed projective + affine point addition (`rhs.z = 1`, 9M + 1S + 1*d).
  #[cfg(feature = "precomputed-tables")]
  #[inline]
  fn add_affine(self, rhs: Affine448) -> Self {
    let zz = self.z;
    let zz_sq = zz.sq();
    let xx = self.x.mul(rhs.x);
    let yy = self.y.mul(rhs.y);
    let dxy = xx.mul(yy).mul_small(NEG_D).neg();
    let f = zz_sq.sub(dxy);
    let g = zz_sq.add(dxy);
    let cross = self.x.add(self.y).mul(rhs.x.add(rhs.y));
    let x3 = zz.mul(f).mul(cross.sub(xx).sub(yy));
    let y3 = zz.mul(g).mul(yy.sub(xx));
    let z3 = f.mul(g);
    Self { x: x3, y: y3, z: z3 }
  }

  #[cfg(not(feature = "precomputed-tables"))]
  #[cfg_attr(feature = "precomputed-tables", inline)]
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn ct_select(a: Self, b: Self, choice: u64) -> Self {
    Self {
      x: Fe448::ct_select(a.x, b.x, choice),
      y: Fe448::ct_select(a.y, b.y, choice),
      z: Fe448::ct_select(a.z, b.z, choice),
    }
  }

  fn eq_projective(self, rhs: Self) -> bool {
    self.x.mul(rhs.z).ct_eq(rhs.x.mul(self.z)) && self.y.mul(rhs.z).ct_eq(rhs.y.mul(self.z))
  }

  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn compress(self) -> [u8; 57] {
    let z_inv = self.z.inv();
    let x = self.x.mul(z_inv);
    let y = self.y.mul(z_inv);
    let mut out = [0u8; 57];
    out[..56].copy_from_slice(&y.to_bytes());
    out[56] = x.is_odd() << 7;
    out
  }

  /// RFC 8032 Section 5.2.3 strict point decompression, except that a point with `x = 0` (the
  /// identity and the order-2 point `(0, -1)`) is refused whatever its sign bit: libdecaf's decoder
  /// takes the inverse square root of `(1 - y^2)(1 - d*y^2)`, which fails at zero, and Haskell nodes
  /// verify with libdecaf.
  #[cfg_attr(not(feature = "precomputed-tables"), inline(never))]
  fn decompress(bytes: &[u8]) -> Option<Self> {
    if bytes[56] & 0x7f != 0 {
      return None;
    }
    let sign = bytes[56] >> 7;
    let y = Fe448::from_bytes_canonical(&bytes[..56])?;
    let y2 = y.sq();
    // Curve equation: `x^2 = (y^2 - 1) / (d*y^2 - 1) = (1 - y^2) / (1 + 39081*y^2)`.
    let u = Fe448::ONE.sub(y2);
    let v = Fe448::ONE.add(y2.mul_small(NEG_D));
    let u2 = u.sq();
    let u3 = u2.mul(u);
    let u5 = u3.mul(u2);
    let v3 = v.sq().mul(v);
    let mut x = u3.mul(v).mul(u5.mul(v3).pow_p_minus_3_over_4());
    if !v.mul(x.sq()).ct_eq(u) {
      return None;
    }
    if x.is_zero() {
      return None;
    }
    if x.is_odd() != sign {
      x = x.neg();
    }
    Some(Self { x, y, z: Fe448::ONE })
  }

  /// Batch-normalizes a slice of projective points into affine coordinates using Montgomery's
  /// trick (1 field inversion for the entire slice).
  #[cfg(feature = "precomputed-tables")]
  fn batch_to_affine(points: &[Self]) -> Vec<Affine448> {
    let n = points.len();
    if n == 0 {
      return Vec::new();
    }
    let mut prods = Vec::with_capacity(n);
    let mut acc = Fe448::ONE;
    for p in points {
      acc = acc.mul(p.z);
      prods.push(acc);
    }
    let mut inv_acc = acc.inv();
    let mut out = vec![Affine448::IDENTITY; n];
    for i in (0..n).rev() {
      let prev = if i == 0 { Fe448::ONE } else { prods[i - 1] };
      let z_inv = inv_acc.mul(prev);
      inv_acc = inv_acc.mul(points[i].z);
      out[i] = Affine448 {
        x: points[i].x.mul(z_inv),
        y: points[i].y.mul(z_inv),
      };
    }
    out
  }
}

/// Constant-time basepoint scalar multiplication `[s]B`.
#[cfg(feature = "precomputed-tables")]
fn mul_base(scalar: &Scalar448) -> Edwards448Point {
  // 112 radix-16 signed-digit windows: `table[w][j]` = `(j + 1) * 16^w * B` for `j in 0..8`.
  // Built once via Montgomery batch inversion so signing does 112 mixed additions and 0 doublings.
  static TABLE: OnceLock<Vec<[Affine448; 8]>> = OnceLock::new();
  let table = TABLE.get_or_init(|| {
    let mut proj = Vec::with_capacity(112 * 8);
    let mut base = Edwards448Point::BASEPOINT;
    for _ in 0..112 {
      let mut cur = base;
      for _ in 0..8 {
        proj.push(cur);
        cur = cur.add(base);
      }
      base = base.double().double().double().double();
    }
    let affine = Edwards448Point::batch_to_affine(&proj);
    (0..112).map(|w| std::array::from_fn(|j| affine[w * 8 + j])).collect()
  });

  // Recode 448-bit scalar into 112 signed radix-16 digits in `[-8, 8]`.
  let mut bytes = scalar.to_bytes();
  let mut digits = [0i8; 112];
  let mut carry = 0i8;
  for i in 0..56 {
    let lo = (bytes[i] & 0x0f).cast_signed() + carry;
    carry = (lo + 8) >> 4;
    digits[2 * i] = lo - (carry << 4);

    let hi = (bytes[i] >> 4).cast_signed() + carry;
    carry = (hi + 8) >> 4;
    digits[2 * i + 1] = hi - (carry << 4);
  }
  debug_assert_eq!(carry, 0);

  let mut acc = Edwards448Point::IDENTITY;
  for (w, &d) in digits.iter().enumerate() {
    let d_i64 = i64::from(d);
    let sign_i64 = d_i64 >> 63; // 0 if d >= 0, -1 if d < 0
    let sign_mask = sign_i64.cast_unsigned();
    let abs = (d_i64 ^ sign_i64).wrapping_sub(sign_i64).cast_unsigned();
    let mut selected = Affine448::IDENTITY;
    for (j, &pt) in table[w].iter().enumerate() {
      let eq = (abs ^ (j as u64 + 1)).wrapping_sub(1) >> 63;
      let mask = 0u64.wrapping_sub(eq);
      selected = Affine448::ct_select(selected, pt, mask);
    }
    let neg_sel = selected.neg();
    let signed = Affine448::ct_select(selected, neg_sel, sign_mask);
    acc = acc.add_affine(signed);
  }
  bytes.zeroize();
  digits.zeroize();
  acc
}

/// Compact constant-time binary scalar multiplication for size-constrained wasm builds.
#[cfg(not(feature = "precomputed-tables"))]
#[inline(never)]
fn scalar_mul(point: Edwards448Point, scalar: &Scalar448) -> Edwards448Point {
  let mut acc = Edwards448Point::IDENTITY;
  for i in (0..446).rev() {
    acc = acc.double();
    let bit = (scalar.0[i / 64] >> (i % 64)) & 1;
    let mask = 0u64.wrapping_sub(bit);
    let added = acc.add(point);
    acc = Edwards448Point::ct_select(acc, added, mask);
  }
  acc
}

#[cfg(not(feature = "precomputed-tables"))]
fn mul_base(scalar: &Scalar448) -> Edwards448Point {
  scalar_mul(Edwards448Point::BASEPOINT, scalar)
}

/// Variable-time simultaneous double-scalar multiplication `[s]B + [k]P` via wNAF.
#[cfg(feature = "precomputed-tables")]
fn vartime_double_scalar_mul_basepoint(s: &Scalar448, p: &Edwards448Point, k: &Scalar448) -> Edwards448Point {
  static BASE_ODD: OnceLock<[Affine448; 8]> = OnceLock::new();
  let base_table = BASE_ODD.get_or_init(|| {
    let b2 = Edwards448Point::BASEPOINT.double();
    let mut proj = [Edwards448Point::BASEPOINT; 8];
    for i in 1..8 {
      proj[i] = proj[i - 1].add(b2);
    }
    let aff = Edwards448Point::batch_to_affine(&proj);
    std::array::from_fn(|i| aff[i])
  });

  let p2 = p.double();
  let mut p_table = [*p; 4];
  for i in 1..4 {
    p_table[i] = p_table[i - 1].add(p2);
  }

  let s_naf = s.to_wnaf(5);
  let k_naf = k.to_wnaf(4);

  let mut top = 446usize;
  while top > 0 && s_naf[top] == 0 && k_naf[top] == 0 {
    top -= 1;
  }

  let mut acc = Edwards448Point::IDENTITY;
  for i in (0..=top).rev() {
    acc = acc.double();
    let sd = s_naf[i];
    if sd > 0 {
      acc = acc.add_affine(base_table[usize::from((sd.unsigned_abs() - 1) / 2)]);
    } else if sd < 0 {
      acc = acc.add_affine(base_table[usize::from((sd.unsigned_abs() - 1) / 2)].neg());
    }
    let kd = k_naf[i];
    if kd > 0 {
      acc = acc.add(p_table[usize::from((kd.unsigned_abs() - 1) / 2)]);
    } else if kd < 0 {
      acc = acc.add(p_table[usize::from((kd.unsigned_abs() - 1) / 2)].neg());
    }
  }
  acc
}

/// Compact double-scalar multiplication `[s]B + [k]P` reusing `scalar_mul` for size-constrained wasm builds.
#[cfg(not(feature = "precomputed-tables"))]
fn vartime_double_scalar_mul_basepoint(s: &Scalar448, p: &Edwards448Point, k: &Scalar448) -> Edwards448Point {
  scalar_mul(Edwards448Point::BASEPOINT, s).add(scalar_mul(*p, k))
}

#[cfg(feature = "precomputed-tables")]
fn shake256_114(chunks: &[&[u8]]) -> [u8; 114] {
  let mut h = Shake256::default();
  for chunk in chunks {
    h.update(chunk);
  }
  let mut out = [0u8; 114];
  h.finalize_xof().read(&mut out);
  out
}

/// Compact looped SHAKE256 (rate 136 bytes, 114-byte output) for size-constrained wasm builds,
/// avoiding `keccak`'s unrolled 24-round permutation (~3.5 KB gzipped).
#[cfg(not(feature = "precomputed-tables"))]
#[inline(never)]
fn shake256_114(chunks: &[&[u8]]) -> [u8; 114] {
  const PI: [u8; 24] = [
    10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1,
  ];
  const RHO: [u8; 24] = [
    1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44,
  ];

  fn keccak_f1600(st: &mut [u64; 25]) {
    let mut lfsr = 0x01u8;
    for _ in 0..24 {
      let mut bc = [0u64; 5];
      for x in 0..5 {
        bc[x] = st[x] ^ st[x + 5] ^ st[x + 10] ^ st[x + 15] ^ st[x + 20];
      }
      for x in 0..5 {
        let t = bc[(x + 4) % 5] ^ bc[(x + 1) % 5].rotate_left(1);
        for y in 0..5 {
          st[x + y * 5] ^= t;
        }
      }
      let mut cur = st[1];
      for i in 0..24 {
        let j = usize::from(PI[i]);
        let tmp = st[j];
        st[j] = cur.rotate_left(u32::from(RHO[i]));
        cur = tmp;
      }
      for y in (0..25).step_by(5) {
        let row = [st[y], st[y + 1], st[y + 2], st[y + 3], st[y + 4]];
        for x in 0..5 {
          st[y + x] ^= (!row[(x + 1) % 5]) & row[(x + 2) % 5];
        }
      }
      let mut rc = 0u64;
      for j in 0..7u32 {
        let bit = lfsr & 1;
        lfsr = (lfsr << 1) ^ if (lfsr & 0x80) != 0 { 0x71 } else { 0 };
        if bit != 0 {
          rc ^= 1u64 << ((1u32 << j) - 1);
        }
      }
      st[0] ^= rc;
    }
  }

  let mut state = [0u64; 25];
  let mut pos = 0usize;
  for chunk in chunks {
    for &b in *chunk {
      state[pos / 8] ^= u64::from(b) << ((pos % 8) * 8);
      pos += 1;
      if pos == 136 {
        keccak_f1600(&mut state);
        pos = 0;
      }
    }
  }
  state[pos / 8] ^= 0x1fu64 << ((pos % 8) * 8);
  state[135 / 8] ^= 0x80u64 << ((135 % 8) * 8);
  keccak_f1600(&mut state);

  let mut out = [0u8; 114];
  for (i, dst) in out.iter_mut().enumerate() {
    *dst = state[i / 8].to_le_bytes()[i % 8];
  }
  out
}

/// Decompressed public keys multiplied by cofactor 4, most recent per slot:
/// decompression costs a field square root, and signers repeat across transactions.
#[cfg(feature = "precomputed-tables")]
const KEY_SLOTS: usize = 256;

#[cfg(feature = "precomputed-tables")]
type KeySlot = Option<([u8; 57], Edwards448Point)>;

#[cfg(feature = "precomputed-tables")]
thread_local! {
  static KEYS: RefCell<Box<[KeySlot]>> = RefCell::new(vec![None; KEY_SLOTS].into_boxed_slice());
}

#[cfg(feature = "precomputed-tables")]
fn decompress_key_cofactored(public_key: &[u8; 57]) -> Option<Edwards448Point> {
  KEYS.with_borrow_mut(|keys| {
    let slot = &mut keys[usize::from(public_key[0]) % KEY_SLOTS];
    if let Some((key, point4)) = slot
      && key == public_key
    {
      return Some(*point4);
    }
    let point4 = Edwards448Point::decompress(public_key)?.double().double();
    *slot = Some((*public_key, point4));
    Some(point4)
  })
}

#[cfg(not(feature = "precomputed-tables"))]
fn decompress_key_cofactored(public_key: &[u8; 57]) -> Option<Edwards448Point> {
  Some(Edwards448Point::decompress(public_key)?.double().double())
}

/// Verifies an Ed448 signature according to RFC 8032 Section 5.2.7 and Haskell `crypton`'s
/// `Crypto.PubKey.Ed448.verify` (`decaf_ed448_verify`): strict canonical point encodings with
/// `x != 0` for both `A` and `R`, canonical scalar `S < L` with `S[56] == 0`, and cofactored
/// verification `[4][S]B - [k]([4]A) == [4]R`.
///
/// Transactions sign their 32-byte [`crate::PactHash`].
#[must_use]
pub fn verify_ed448(public_key: &[u8; 57], message: &[u8], signature: &[u8; 114]) -> bool {
  let (r_bytes, s_bytes) = signature.split_at(57);

  let Some(s) = Scalar448::from_canonical_bytes(s_bytes) else {
    return false;
  };
  let Some(a4) = decompress_key_cofactored(public_key) else {
    return false;
  };
  let Some(r4) = Edwards448Point::decompress(r_bytes).map(|p| p.double().double()) else {
    return false;
  };

  let k_hash = shake256_114(&[DOM4_PREFIX, r_bytes, public_key, message]);
  let k = Scalar448::from_bytes_mod_order_wide(&k_hash);

  // `[4][S]B - [k]([4]A) == [4]R`
  let s2 = s.add(&s);
  let s4 = s2.add(&s2);
  let check = vartime_double_scalar_mul_basepoint(&s4, &a4.neg(), &k);
  check.eq_projective(r4)
}

/// An Ed448 key pair; the secret is the RFC 8032 57-byte seed.
#[derive(Clone)]
pub struct Ed448Keypair {
  pub secret: [u8; 57],
  pub public: [u8; 57],
}

impl std::fmt::Debug for Ed448Keypair {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Ed448Keypair")
      .field("public", &encode_base16(&self.public))
      .finish_non_exhaustive()
  }
}

impl Drop for Ed448Keypair {
  fn drop(&mut self) {
    self.secret.zeroize();
  }
}

/// Expands a 57-byte Ed448 seed into `(clamped scalar, nonce prefix, public key)`.
fn expand_and_public(secret: &[u8; 57]) -> (Scalar448, [u8; 57], [u8; 57]) {
  let mut h = shake256_114(&[secret]);
  let mut clamped_bytes = [0u8; 57];
  clamped_bytes.copy_from_slice(&h[..57]);
  clamped_bytes[0] &= 0xfc;
  clamped_bytes[55] |= 0x80;
  clamped_bytes[56] = 0x00;
  let mut prefix = [0u8; 57];
  prefix.copy_from_slice(&h[57..]);
  let scalar = Scalar448::from_clamped_bytes(&clamped_bytes);
  h.zeroize();
  clamped_bytes.zeroize();
  let public = mul_base(&scalar).compress();
  (scalar, prefix, public)
}

/// Derives the 57-byte RFC 8032 public key from a 57-byte Ed448 secret seed.
#[must_use]
pub fn ed448_public_key(secret: &[u8; 57]) -> [u8; 57] {
  let (_, mut prefix, public) = expand_and_public(secret);
  prefix.zeroize();
  public
}

/// Deterministic RFC 8032 Section 5.2.6 Ed448 signing (empty context).
#[must_use]
pub fn ed448_sign(secret: &[u8; 57], message: &[u8]) -> [u8; 114] {
  let (a, mut prefix, public) = expand_and_public(secret);

  let mut r_hash = shake256_114(&[DOM4_PREFIX, &prefix, message]);
  prefix.zeroize();
  let r = Scalar448::from_bytes_mod_order_wide(&r_hash);
  r_hash.zeroize();

  let big_r = mul_base(&r).compress();
  let k_hash = shake256_114(&[DOM4_PREFIX, &big_r, &public, message]);
  let k = Scalar448::from_bytes_mod_order_wide(&k_hash);

  let s = r.add(&k.mul(&a));

  let mut out = [0u8; 114];
  out[..57].copy_from_slice(&big_r);
  out[57..].copy_from_slice(&s.to_bytes());
  out
}

/// A fresh Ed448 key pair from the operating system's random source.
///
/// # Errors
/// When the operating system cannot supply randomness.
pub fn generate_ed448_keypair() -> Result<Ed448Keypair, getrandom::Error> {
  let mut secret = [0u8; 57];
  getrandom::fill(&mut secret)?;
  Ok(Ed448Keypair {
    public: ed448_public_key(&secret),
    secret,
  })
}

/// Pact keyset digest of a 57-byte Ed448 public key: Blake2b-256 of the raw 57 bytes.
#[must_use]
pub fn ed448_keyset_key(public_key: &[u8; 57]) -> [u8; 32] {
  blake2b_256(public_key)
}

/// Lowercase 64-hex Pact keyset key derived from a 57-byte Ed448 public key.
#[must_use]
pub fn ed448_keyset_key_hex(public_key: &[u8; 57]) -> String {
  encode_base16(&ed448_keyset_key(public_key))
}

/// True when `s` is a 57-byte Ed448 public key in lowercase hex (114 hex digits).
#[must_use]
pub fn is_ed448_public_key_format(s: &str) -> bool {
  s.len() == 114 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
  use num_bigint::BigUint;

  use super::*;
  use crate::decode_base16;

  fn hex<const N: usize>(s: &str) -> [u8; N] {
    decode_base16(s.as_bytes()).unwrap().try_into().unwrap()
  }

  // RFC 8032 Section 7.4 test 1 (empty message) — also `ed448KeyPair` in pact-5#34 `SigsBench.hs`.
  const SK_1: &str = "6c82a562cb808d10d632be89c8513ebf6c929f34ddfa8c9f63c9960ef6e348a3528c8a3fcc2f044e39a3fc5b94492f8f032e7549a20098f95b";
  const PK_1: &str = "5fd7449b59b461fd2ce787ec616ad46a1da1342485a70e1f8a0ea75d80e96778edf124769b46c7061bd6783df1e50f6cd1fa1abeafe8256180";
  const SIG_1: &str = "533a37f6bbe457251f023c0d88f976ae2dfb504a843e34d2074fd823d41a591f2b233f034f628281f2fd7a22ddd47d7828c59bd0a21bfd3980ff0d2028d4b18a9df63e006c5d1c2d345b925d8dc00b4104852db99ac5c7cdda8530a113a0f4dbb61149f05a7363268c71d95808ff2e652600";

  // RFC 8032 Section 7.4 test 2 (1-byte message 0x03).
  const SK_2: &str = "c4eab05d357007c632f3dbb48489924d552b08fe0c353a0d4a1f00acda2c463afbea67c5e8d2877c5e3bc397a659949ef8021e954e0a12274e";
  const PK_2: &str = "43ba28f430cdff456ae531545f7ecd0ac834a55d9358c0372bfa0c6c6798c0866aea01eb00742802b8438ea4cb82169c235160627b4c3a9480";
  const SIG_2: &str = "26b8f91727bd62897af15e41eb43c377efb9c610d48f2335cb0bd0087810f4352541b143c4b981b7e18f62de8ccdf633fc1bf037ab7cd779805e0dbcc0aae1cbcee1afb2e027df36bc04dcecbf154336c19f0af7e0a6472905e799f1953d2a0ff3348ab21aa4adafd1d234441cf807c03a00";

  // OpenSSL 4.1.0 cross-checked 32-byte message (0x00..0x1f) with SK_1.
  const SIG_32B: &str = "5c54f6ce7569f44fcb841b10c85366239609562f375e865c68aaf2af6c5ce558b3a26efabd3244ac7be2239711612f58cfb4176122dfde9500389a0a328320c27cff0d7f476531cdbfeef01abe264ccca7b502f3d726d8f5b392842166c26ab57eec258efb632d0f16ca23155871134d2500";

  #[test]
  fn derives_and_signs_like_rfc8032_and_openssl() {
    let sk1 = hex::<57>(SK_1);
    let pk1 = hex::<57>(PK_1);
    let sig1 = hex::<114>(SIG_1);
    assert_eq!(ed448_public_key(&sk1), pk1);
    assert_eq!(ed448_sign(&sk1, b""), sig1);
    assert!(verify_ed448(&pk1, b"", &sig1));

    let sk2 = hex::<57>(SK_2);
    let pk2 = hex::<57>(PK_2);
    let sig2 = hex::<114>(SIG_2);
    assert_eq!(ed448_public_key(&sk2), pk2);
    assert_eq!(ed448_sign(&sk2, &[0x03]), sig2);
    assert!(verify_ed448(&pk2, &[0x03], &sig2));

    let hash_msg: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap());
    let expected_sig = hex::<114>(SIG_32B);
    assert_eq!(ed448_sign(&sk1, &hash_msg), expected_sig);
    assert!(verify_ed448(&pk1, &hash_msg, &expected_sig));
  }

  #[test]
  fn roundtrip_random_keypairs() {
    for i in 0..8u8 {
      let pair = generate_ed448_keypair().unwrap();
      let msg = [i; 32];
      let sig = ed448_sign(&pair.secret, &msg);
      assert!(verify_ed448(&pair.public, &msg, &sig));
      assert!(!verify_ed448(&pair.public, &[i ^ 1; 32], &sig));
      let mut bad_sig = sig;
      bad_sig[0] ^= 1;
      assert!(!verify_ed448(&pair.public, &msg, &bad_sig));
      let mut bad_s = sig;
      bad_s[100] ^= 1;
      assert!(!verify_ed448(&pair.public, &msg, &bad_s));
    }
  }

  #[test]
  fn rejects_non_canonical_s_and_bad_points() {
    let pk = hex::<57>(PK_1);
    let sig = hex::<114>(SIG_1);

    // S + L must be rejected (strict RFC 8032 / crypton check `S < L`).
    let order = BigUint::parse_bytes(
      b"3fffffffffffffffffffffffffffffffffffffffffffffffffffffff7cca23e9c44edb49aed63690216cc2728dc58f552378c292ab5844f3",
      16,
    )
    .unwrap();
    let s_plus_l = BigUint::from_bytes_le(&sig[57..]) + &order;
    let mut malleated = sig;
    let bytes = s_plus_l.to_bytes_le();
    malleated[57..57 + bytes.len()].copy_from_slice(&bytes);
    assert!(!verify_ed448(&pk, b"", &malleated));

    // Non-zero byte 56 in S must be rejected.
    let mut bad_top = sig;
    bad_top[113] = 1;
    assert!(!verify_ed448(&pk, b"", &bad_top));

    // Non-zero low bits in byte 56 of public key or R must be rejected.
    let mut bad_pk = pk;
    bad_pk[56] |= 0x01;
    assert!(!verify_ed448(&bad_pk, b"", &sig));

    let mut bad_r = sig;
    bad_r[56] |= 0x02;
    assert!(!verify_ed448(&pk, b"", &bad_r));

    // Non-canonical y == p in public key must be rejected.
    let mut p_bytes = [0xffu8; 57];
    p_bytes[28] = 0xfe;
    p_bytes[56] = 0x00;
    assert!(Edwards448Point::decompress(&p_bytes).is_none());
    assert!(!verify_ed448(&p_bytes, b"", &sig));

    // x == 0 with sign bit 1 (`y = 1, sign = 1`) must be rejected.
    let mut zero_x_neg = [0u8; 57];
    zero_x_neg[0] = 1;
    zero_x_neg[56] = 0x80;
    assert!(Edwards448Point::decompress(&zero_x_neg).is_none());

    // x == 0 with sign bit 0 too, as libdecaf refuses it: the identity and `(0, -1)`.
    let mut identity = [0u8; 57];
    identity[0] = 1;
    assert!(Edwards448Point::decompress(&identity).is_none());
    let mut order_two = p_bytes;
    order_two[0] = 0xfe;
    assert!(Edwards448Point::decompress(&order_two).is_none());
  }

  #[test]
  fn wide_reduction_matches_big_integer_remainder() {
    let order = BigUint::parse_bytes(
      b"3fffffffffffffffffffffffffffffffffffffffffffffffffffffff7cca23e9c44edb49aed63690216cc2728dc58f552378c292ab5844f3",
      16,
    )
    .unwrap();
    let mut inputs = vec![[0xffu8; 114], [0u8; 114]];
    for multiple in [1u32, 2, 4, 1 << 20] {
      let mut bytes = [0u8; 114];
      let le = (&order * multiple).to_bytes_le();
      bytes[..le.len()].copy_from_slice(&le);
      inputs.push(bytes);
    }
    for seed in 0..64u8 {
      inputs.push(shake256_114(&[b"reduce", &[seed]]));
    }
    for bytes in inputs {
      let expected = (BigUint::from_bytes_le(&bytes) % &order).to_bytes_le();
      let mut want = [0u8; 57];
      want[..expected.len()].copy_from_slice(&expected);
      assert_eq!(Scalar448::from_bytes_mod_order_wide(&bytes).to_bytes(), want);
    }
  }

  #[test]
  fn keyset_digest_is_blake2b_256_of_57_raw_bytes() {
    let pk = hex::<57>(PK_1);
    let digest = ed448_keyset_key_hex(&pk);
    assert_eq!(digest.len(), 64);
    assert_eq!(digest, encode_base16(&blake2b_256(&pk)));
    assert!(is_ed448_public_key_format(PK_1));
    assert!(!is_ed448_public_key_format(&digest));
    assert!(!is_ed448_public_key_format(&PK_1.to_uppercase()));
  }

  #[test]
  fn identity_and_basepoint_order() {
    // [L]B == IDENTITY
    let mut acc = Edwards448Point::IDENTITY;
    let mut base = Edwards448Point::BASEPOINT;
    for i in 0..446 {
      if ((L_LIMBS[i / 64] >> (i % 64)) & 1) == 1 {
        acc = acc.add(base);
      }
      base = base.double();
    }
    assert!(acc.eq_projective(Edwards448Point::IDENTITY));
  }
}

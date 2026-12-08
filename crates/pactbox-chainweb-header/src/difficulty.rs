//! Proof of work and the difficulty adjustment, in Chainweb's exact
//! integer arithmetic.
//!
//! Targets, difficulties and weights are 256-bit words, little endian, and
//! every operation Chainweb does on them wraps modulo 2^256: a weight
//! overflows, and an adjusted target that does not fit (or that a negative
//! epoch duration makes negative) is reduced into the word rather than
//! clamped. The adjustments are rationals Chainweb rounds once at the end,
//! so they are computed here over wider naturals and rounded the same way.

use std::cmp::Ordering;

use pactbox_chainweb_version::{HashTarget, MAX_TARGET};
use pactbox_crypto::blake2s_256;

/// Divisions Chainweb's arithmetic cannot do. In the reference these are
/// exceptions, which reject the header without a failure list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArithmeticError {
  /// A target of zero, whose difficulty is undefined.
  ZeroTarget,
  /// An epoch of no duration under the legacy adjustment, or an adjustment
  /// that rounds the difficulty to zero.
  ZeroDivisor,
}

/// The proof-of-work hash of a header's bytes without its hash.
#[must_use]
pub fn pow_hash(bytes_without_hash: &[u8]) -> [u8; 32] {
  blake2s_256(bytes_without_hash)
}

/// Whether a proof-of-work hash, read as a little-endian number, meets the
/// target.
#[must_use]
pub fn meets_target(target: &HashTarget, pow: &[u8; 32]) -> bool {
  Nat::from_word(pow) <= Nat::from_word(target)
}

/// The difficulty of a target: the largest target divided by it.
///
/// # Errors
///
/// A target of zero.
pub fn difficulty(target: &HashTarget) -> Result<[u8; 32], ArithmeticError> {
  let (q, _) = Nat::from_word(&MAX_TARGET)
    .div_rem(&Nat::from_word(target))
    .ok_or(ArithmeticError::ZeroTarget)?;
  Ok(q.word())
}

/// The sum of two weights, wrapping as Chainweb's 256-bit words do.
#[must_use]
pub fn add_weight(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
  Nat::from_word(a).add(&Nat::from_word(b)).word()
}

/// Two weights compared as the little-endian numbers they are.
#[must_use]
pub fn cmp_weight(a: &[u8; 32], b: &[u8; 32]) -> Ordering {
  Nat::from_word(a).cmp(&Nat::from_word(b))
}

/// Chainweb's `adjust`: the target scaled by how long the epoch took
/// against how long it should have, `ceiling (actual / (window * delay) *
/// target)`.
///
/// # Errors
///
/// A window or block delay of zero.
pub fn adjust(block_delay: u64, window: u64, actual: i64, target: &HashTarget) -> Result<HashTarget, ArithmeticError> {
  let expected = Nat::from_u128(u128::from(window) * u128::from(block_delay));
  let scaled = Nat::from_u128(u128::from(actual.unsigned_abs())).mul(&Nat::from_word(target));
  ceiling(actual < 0, &scaled, &expected)
}

/// Chainweb's `legacyAdjust`, the adjustment before `oldDaGuard`: the
/// difficulty scaled by the inverse ratio, `maxTarget div ceiling
/// (maxTarget / target * delay * window / actual)`.
///
/// # Errors
///
/// A target or epoch duration of zero, or a scaled difficulty that rounds
/// to zero modulo 2^256.
pub fn legacy_adjust(
  block_delay: u64,
  window: u64,
  actual: i64,
  target: &HashTarget,
) -> Result<HashTarget, ArithmeticError> {
  let old = Nat::from_word(target);
  if old.is_zero() {
    return Err(ArithmeticError::ZeroTarget);
  }
  let numerator = Nat::from_word(&MAX_TARGET).mul(&Nat::from_u128(u128::from(window) * u128::from(block_delay)));
  let denominator = old.mul(&Nat::from_u128(u128::from(actual.unsigned_abs())));
  let new_difficulty = Nat::from_word(&ceiling(actual < 0, &numerator, &denominator)?);
  let (q, _) = Nat::from_word(&MAX_TARGET)
    .div_rem(&new_difficulty)
    .ok_or(ArithmeticError::ZeroDivisor)?;
  Ok(q.word())
}

/// The mean of targets, rounded down.
#[must_use]
pub fn average(targets: &[HashTarget]) -> HashTarget {
  let sum = targets.iter().fold(Nat::ZERO, |acc, t| acc.add(&Nat::from_word(t)));
  let count = u128::try_from(targets.len()).unwrap_or(u128::MAX);
  sum.div_rem(&Nat::from_u128(count)).map_or([0; 32], |(q, _)| q.word())
}

/// `ceiling (±numerator / denominator)` reduced modulo 2^256, as Chainweb
/// rounds a rational into a 256-bit word.
fn ceiling(negative: bool, numerator: &Nat, denominator: &Nat) -> Result<[u8; 32], ArithmeticError> {
  let (q, r) = numerator.div_rem(denominator).ok_or(ArithmeticError::ZeroDivisor)?;
  Ok(if negative {
    Nat::ZERO.sub_word(&q).word()
  } else if r.is_zero() {
    q.word()
  } else {
    q.add(&Nat::ONE).word()
  })
}

const LIMBS: usize = 9;

/// A natural number of up to 576 bits, little-endian limbs: wide enough for
/// a 256-bit target times a 64-bit duration times a 64-bit window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Nat([u64; LIMBS]);

impl Nat {
  const ZERO: Self = Self([0; LIMBS]);
  const ONE: Self = {
    let mut limbs = [0; LIMBS];
    limbs[0] = 1;
    Self(limbs)
  };

  fn from_word(bytes: &[u8; 32]) -> Self {
    let mut limbs = [0; LIMBS];
    for (limb, chunk) in limbs.iter_mut().zip(bytes.as_chunks::<8>().0) {
      *limb = u64::from_le_bytes(*chunk);
    }
    Self(limbs)
  }

  fn from_u128(v: u128) -> Self {
    let bytes = v.to_le_bytes();
    let mut limbs = [0; LIMBS];
    for (limb, chunk) in limbs.iter_mut().zip(bytes.as_chunks::<8>().0) {
      *limb = u64::from_le_bytes(*chunk);
    }
    Self(limbs)
  }

  /// The low 256 bits.
  fn word(&self) -> [u8; 32] {
    let mut out = [0; 32];
    for (chunk, limb) in out.as_chunks_mut::<8>().0.iter_mut().zip(self.0) {
      chunk.copy_from_slice(&limb.to_le_bytes());
    }
    out
  }

  fn is_zero(&self) -> bool {
    self.0.iter().all(|&l| l == 0)
  }

  fn add(&self, other: &Self) -> Self {
    let mut out = [0; LIMBS];
    let mut carry = false;
    for (i, o) in out.iter_mut().enumerate() {
      let (s, c1) = self.0[i].overflowing_add(other.0[i]);
      let (s, c2) = s.overflowing_add(u64::from(carry));
      *o = s;
      carry = c1 || c2;
    }
    Self(out)
  }

  /// `self - other` modulo 2^576; the low 256 bits are the difference
  /// modulo 2^256.
  fn sub_word(&self, other: &Self) -> Self {
    let mut out = [0; LIMBS];
    let mut borrow = false;
    for (i, o) in out.iter_mut().enumerate() {
      let (d, b1) = self.0[i].overflowing_sub(other.0[i]);
      let (d, b2) = d.overflowing_sub(u64::from(borrow));
      *o = d;
      borrow = b1 || b2;
    }
    Self(out)
  }

  /// The product, which the callers keep below 2^576.
  fn mul(&self, other: &Self) -> Self {
    let mut out = [0u64; LIMBS];
    for (i, &a) in self.0.iter().enumerate() {
      if a == 0 {
        continue;
      }
      let mut carry: u128 = 0;
      for (j, &b) in other.0.iter().enumerate() {
        let Some(slot) = out.get_mut(i + j) else { break };
        let t = u128::from(a) * u128::from(b) + u128::from(*slot) + carry;
        let [lo, hi] = split(t);
        *slot = lo;
        carry = u128::from(hi);
      }
    }
    Self(out)
  }

  fn bit(&self, i: usize) -> bool {
    self.0[i / 64] >> (i % 64) & 1 == 1
  }

  fn bits(&self) -> usize {
    self
      .0
      .iter()
      .rposition(|&l| l != 0)
      .map_or(0, |i| i * 64 + 64 - self.0[i].leading_zeros() as usize)
  }

  fn shl1(&mut self, low: bool) {
    let mut carry = u64::from(low);
    for limb in &mut self.0 {
      let next = *limb >> 63;
      *limb = (*limb << 1) | carry;
      carry = next;
    }
  }

  /// Quotient and remainder; `None` when dividing by zero.
  fn div_rem(&self, divisor: &Self) -> Option<(Self, Self)> {
    if divisor.is_zero() {
      return None;
    }
    let mut q = Self::ZERO;
    let mut r = Self::ZERO;
    for i in (0..self.bits()).rev() {
      r.shl1(self.bit(i));
      if r >= *divisor {
        r = r.sub_word(divisor);
        q.0[i / 64] |= 1 << (i % 64);
      }
    }
    Some((q, r))
  }
}

fn split(t: u128) -> [u64; 2] {
  let bytes = t.to_le_bytes();
  let (halves, _) = bytes.as_chunks::<8>();
  [u64::from_le_bytes(halves[0]), u64::from_le_bytes(halves[1])]
}

impl Ord for Nat {
  fn cmp(&self, other: &Self) -> Ordering {
    self.0.iter().rev().cmp(other.0.iter().rev())
  }
}

impl PartialOrd for Nat {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

#[cfg(test)]
mod tests {
  use pactbox_chainweb_version::{max_target_div, target_from_hex};

  use super::*;

  fn word(n: u128) -> [u8; 32] {
    Nat::from_u128(n).word()
  }

  #[test]
  fn difficulty_is_the_largest_target_over_the_target() {
    assert_eq!(difficulty(&MAX_TARGET), Ok(word(1)));
    assert_eq!(difficulty(&max_target_div(100_000)), Ok(word(100_000)));
    assert_eq!(difficulty(&[0; 32]), Err(ArithmeticError::ZeroTarget));
    // 2^256 - 1 over 2^255 is 1, over 2^255 - 1 is 2.
    let mut half = [0; 32];
    half[31] = 0x80;
    assert_eq!(difficulty(&half), Ok(word(1)));
    half = [0xff; 32];
    half[31] = 0x7f;
    assert_eq!(difficulty(&half), Ok(word(2)));
  }

  #[test]
  fn weights_wrap() {
    assert_eq!(add_weight(&MAX_TARGET, &word(2)), word(1));
    assert_eq!(add_weight(&word(3), &word(4)), word(7));
  }

  #[test]
  fn targets_compare_as_little_endian_numbers() {
    let target = target_from_hex("000000000000cb73de4be95ba21db5b9178dd85974c194e3ee05717dd8afa830");
    assert!(meets_target(&target, &target));
    let mut above = target;
    above[26] = 1;
    assert!(!meets_target(&target, &above));
    assert!(meets_target(&target, &word(1)));
  }

  #[test]
  fn adjust_rounds_up_and_wraps() {
    // An epoch that took twice as long doubles the target.
    assert_eq!(adjust(30, 120, 7200, &word(1000)), Ok(word(2000)));
    // 1000 * 1 / 3600 rounds up to 1.
    assert_eq!(adjust(30, 120, 1, &word(1000)), Ok(word(1)));
    assert_eq!(adjust(30, 120, 0, &word(1000)), Ok(word(0)));
    // A negative duration makes the target negative, reduced into the word.
    assert_eq!(
      adjust(30, 120, -3600, &word(1000)),
      Ok(Nat::ZERO.sub_word(&Nat::from_u128(1000)).word())
    );
    // Twice the largest target wraps to one less than it.
    let mut wrapped = MAX_TARGET;
    wrapped[0] = 0xfe;
    assert_eq!(adjust(30, 120, 7200, &MAX_TARGET), Ok(wrapped));
    assert_eq!(adjust(0, 120, 7200, &MAX_TARGET), Err(ArithmeticError::ZeroDivisor));
  }

  #[test]
  fn legacy_adjust_scales_the_difficulty() {
    let target = max_target_div(1000);
    // Twice as long halves the difficulty, 1000 and a little (the target
    // is rounded down) becoming 500 and a little, rounded up to 501.
    assert_eq!(legacy_adjust(30, 120, 7200, &target), Ok(max_target_div(501)));
    // A fast epoch: 1000 * 3600 / 7 rounds up to 514,286.
    assert_eq!(legacy_adjust(30, 120, 7, &target), Ok(max_target_div(514_286)));
    // Slower than the largest target allows rounds the difficulty to 1.
    assert_eq!(legacy_adjust(30, 120, 7200, &MAX_TARGET), Ok(MAX_TARGET));
    assert_eq!(legacy_adjust(30, 120, 0, &target), Err(ArithmeticError::ZeroDivisor));
    assert_eq!(legacy_adjust(30, 120, 10, &[0; 32]), Err(ArithmeticError::ZeroTarget));
    // A negative duration's difficulty wraps to nearly 2^256, so the
    // target is 1.
    assert_eq!(legacy_adjust(30, 120, -7200, &target), Ok(word(1)));
  }

  #[test]
  fn average_rounds_down() {
    assert_eq!(average(&[word(1), word(2)]), word(1));
    assert_eq!(average(&[MAX_TARGET, MAX_TARGET, word(1)]), {
      // (2 * (2^256 - 1) + 1) / 3
      let two_max = Nat::from_word(&MAX_TARGET).add(&Nat::from_word(&MAX_TARGET));
      let (q, _) = two_max.add(&Nat::ONE).div_rem(&Nat::from_u128(3)).expect("nonzero");
      q.word()
    });
  }

  #[test]
  fn pow_hash_is_blake2s() {
    assert_eq!(pow_hash(b"abc")[0], 0x50);
  }
}

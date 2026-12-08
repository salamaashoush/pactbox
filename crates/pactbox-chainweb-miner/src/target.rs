//! Targets as a miner handles them: 256-bit little-endian words, compared
//! as numbers; difficulty levels, a target of `2^(256 - level) - 1`, the
//! number of leading zero bits a hash under it has; and their hex forms,
//! big endian for Stratum and little endian for an external worker; and
//! the hashes a target takes.

use std::cmp::Ordering;
use std::fmt::Write;

use pactbox_chainweb_header::difficulty::{cmp_weight, difficulty};
use pactbox_chainweb_version::HashTarget;

/// The larger of two targets, the easier one.
#[must_use]
pub fn easier(a: HashTarget, b: HashTarget) -> HashTarget {
  if cmp_weight(&a, &b) == Ordering::Less { b } else { a }
}

/// `2^(256 - level) - 1`, for a level up to 256.
#[must_use]
pub fn level_target(level: u32) -> HashTarget {
  let bits = 256usize.saturating_sub(usize::try_from(level).unwrap_or(256));
  let mut t = [0u8; 32];
  for (i, byte) in t.iter_mut().enumerate() {
    let low = i * 8;
    if bits >= low + 8 {
      *byte = 0xff;
    } else if bits > low {
      *byte = (1u8 << (bits - low)) - 1;
    }
  }
  t
}

/// The level of a target: 256 less one less the position of its highest
/// set bit, 256 for zero.
#[must_use]
pub fn target_level(t: &HashTarget) -> u32 {
  t.iter()
    .enumerate()
    .rev()
    .find(|(_, b)| **b != 0)
    .map_or(256, |(i, b)| {
      let top = u32::try_from(i).unwrap_or(31) * 8 + (7 - b.leading_zeros());
      255 - top
    })
}

/// The target rounded down to the level it is at.
#[must_use]
pub fn leveled(t: &HashTarget) -> HashTarget {
  level_target(target_level(t))
}

/// Sixty-four hex digits, most significant first, as Stratum sends a
/// target.
#[must_use]
pub fn hex_be(t: &HashTarget) -> String {
  t.iter().rev().fold(String::with_capacity(64), |mut s, b| {
    let _ = write!(s, "{b:02x}");
    s
  })
}

/// Sixty-four hex digits of the word's words, least significant first,
/// each most significant digit first, as an external worker reads it.
#[must_use]
pub fn hex_le(t: &HashTarget) -> String {
  t.chunks(8).fold(String::with_capacity(64), |mut s, w| {
    for b in w.iter().rev() {
      let _ = write!(s, "{b:02x}");
    }
    s
  })
}

/// The expected number of hashes to find one under `t`, its difficulty,
/// saturating.
#[must_use]
pub fn expected_hashes(t: &HashTarget) -> u128 {
  let Ok(d) = difficulty(t) else {
    return u128::MAX;
  };
  let (low, high) = d.split_at(16);
  if high.iter().any(|b| *b != 0) {
    return u128::MAX;
  }
  let mut word = [0u8; 16];
  word.copy_from_slice(low);
  u128::from_le_bytes(word)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn levels_are_leading_zero_bits() {
    assert_eq!(level_target(0), [0xff; 32]);
    assert_eq!(level_target(256), [0; 32]);
    let l42 = level_target(42);
    assert_eq!(hex_be(&l42), format!("0000000000{}", "3f".to_owned() + &"f".repeat(52)));
    assert_eq!(target_level(&l42), 42);
    assert_eq!(target_level(&[0; 32]), 256);
    assert_eq!(target_level(&[0xff; 32]), 0);
    let mut t = l42;
    t[0] = 0;
    assert_eq!(leveled(&t), l42);
    assert_eq!(easier(l42, level_target(10)), level_target(10));
  }

  #[test]
  fn hex_forms() {
    let mut t = [0u8; 32];
    t[0] = 1;
    t[31] = 0xab;
    assert!(hex_be(&t).starts_with("ab") && hex_be(&t).ends_with("01"));
    assert!(hex_le(&t).starts_with("0000000000000001") && hex_le(&t).ends_with("ab00000000000000"));
  }
}

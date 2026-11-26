//! The reference's `Double` arithmetic for gas formulas, without a
//! platform float: every operation is correctly rounded at 53 bits, round
//! to nearest even, which is what IEEE 754 binary64 gives for the normal
//! range these formulas stay in.

use crate::float::Float;

#[derive(Clone, Debug)]
pub struct Double(Float);

impl Double {
  /// `fromIntegral`: rounded to nearest past 2^53.
  #[must_use]
  pub fn from_u64(n: u64) -> Self {
    Self(Float::from_u64(n))
  }

  /// `log`: the natural logarithm.
  #[must_use]
  pub fn ln(self) -> Self {
    Self(self.0.ln())
  }

  /// `ceiling` as a gas word: zero for anything not above zero (and NaN),
  /// saturating past `u64::MAX`.
  #[must_use]
  pub fn ceil_word(&self) -> u64 {
    match &self.0 {
      Float::Inf { neg: false } => u64::MAX,
      Float::Finite { neg: false, mant, exp } => {
        if *exp >= 0 {
          if *exp > 11 { u64::MAX } else { mant << exp }
        } else {
          let shift = exp.unsigned_abs();
          if shift >= 64 {
            1
          } else {
            let floor = mant >> shift;
            if floor << shift == *mant { floor } else { floor + 1 }
          }
        }
      },
      _ => 0,
    }
  }
}

impl std::ops::Add<&Double> for Double {
  type Output = Self;
  fn add(self, other: &Self) -> Self {
    Self(self.0.add(&other.0))
  }
}

impl std::ops::Mul<&Double> for Double {
  type Output = Self;
  fn mul(self, other: &Self) -> Self {
    Self(self.0.mul(&other.0))
  }
}

impl std::ops::Div<&Double> for Double {
  type Output = Self;
  fn div(self, other: &Self) -> Self {
    Self(self.0.div(&other.0))
  }
}

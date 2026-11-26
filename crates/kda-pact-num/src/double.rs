//! The reference's `Double` arithmetic for gas formulas, without a
//! platform float: every operation is MPFR's correctly rounded result at
//! 53 bits, round to nearest even, which is what IEEE 754 binary64 gives
//! for the normal range these formulas stay in.

use rug::Float;
use rug::float::Round;
use rug::ops::{AddAssignRound, DivAssignRound, MulAssignRound};

const PRECISION: u32 = 53;

#[derive(Clone, Debug)]
pub struct Double(Float);

impl Double {
  /// `fromIntegral`: rounded to nearest past 2^53.
  #[must_use]
  pub fn from_u64(n: u64) -> Self {
    Self(Float::with_val_round(PRECISION, n, Round::Nearest).0)
  }

  /// `log`: the natural logarithm.
  #[must_use]
  pub fn ln(mut self) -> Self {
    self.0.ln_round(Round::Nearest);
    self
  }

  /// `ceiling` as a gas word: zero for anything not above zero (and NaN),
  /// saturating past `u64::MAX`.
  #[must_use]
  pub fn ceil_word(&self) -> u64 {
    if self.0.is_nan() || self.0 <= 0 {
      return 0;
    }
    let mut c = self.0.clone();
    c.ceil_mut();
    c.to_integer().and_then(|i| i.to_u64()).unwrap_or(u64::MAX)
  }
}

impl std::ops::Add<&Double> for Double {
  type Output = Self;
  fn add(mut self, other: &Self) -> Self {
    self.0.add_assign_round(&other.0, Round::Nearest);
    self
  }
}

impl std::ops::Mul<&Double> for Double {
  type Output = Self;
  fn mul(mut self, other: &Self) -> Self {
    self.0.mul_assign_round(&other.0, Round::Nearest);
    self
  }
}

impl std::ops::Div<&Double> for Double {
  type Output = Self;
  fn div(mut self, other: &Self) -> Self {
    self.0.div_assign_round(&other.0, Round::Nearest);
    self
  }
}

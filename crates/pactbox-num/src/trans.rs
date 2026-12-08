//! `^` on decimals, `exp`, `ln`, `log` and `sqrt`, computed as the
//! reference computes them: with MPFR at its default precision.
//!
//! Each operand is the exact rational value of the decimal rounded to a
//! 53-bit binary number (round to nearest, ties to even), the operation is
//! correctly rounded at 53 bits over MPFR's exponent range (`float`), and
//! that result is read back exactly and converted as `fromRational` does:
//! rounded half to even to 255 places, then normalised.

use num_bigint::{BigInt, BigUint};

use crate::float::Float;
use crate::{Decimal, Integer};

/// With a 53-bit significand, `m * 2^-k` is below 2^-849, less than half
/// of 10^-255, from this `k` on: the result rounds to zero.
const ZERO_BELOW: u64 = 53 + 848 + 1;

impl Decimal {
  /// `exp`: e^self. `None` when the result is infinite.
  #[must_use]
  pub fn exp(&self) -> Option<Self> {
    from_float(&to_float(self).exp())
  }

  /// `ln`: the natural logarithm. `None` when the result is NaN or
  /// infinite (a negative or zero argument).
  #[must_use]
  pub fn ln(&self) -> Option<Self> {
    from_float(&to_float(self).ln())
  }

  /// `sqrt`. `None` for a negative argument.
  #[must_use]
  pub fn sqrt(&self) -> Option<Self> {
    from_float(&to_float(self).sqrt())
  }

  /// `(log base self)`: `ln self / ln base`, each logarithm rounded to 53
  /// bits before the division. `None` when that is NaN or infinite. A zero
  /// base gives zero: `ln 0` is negative infinity.
  #[must_use]
  pub fn log(&self, base: &Self) -> Option<Self> {
    from_float(&to_float(self).ln().div(&to_float(base).ln()))
  }

  /// `^` with a decimal operand: MPFR's `pow`, even for an integral
  /// exponent. `None` when the result is NaN or infinite (a negative base
  /// with a non-integral exponent, or zero to a negative power).
  #[must_use]
  pub fn pow(&self, exponent: &Self) -> Option<Self> {
    from_float(&to_float(self).pow(&to_float(exponent)))
  }
}

fn to_float(d: &Decimal) -> Float {
  let num = d.mantissa().to_big();
  let den = Integer::ten_pow_cached(u32::from(d.places())).to_big();
  Float::from_ratio(
    num.sign() == num_bigint::Sign::Minus,
    num.magnitude(),
    den.magnitude(),
    0,
  )
}

fn from_float(x: &Float) -> Option<Decimal> {
  if !x.is_finite() {
    return None;
  }
  let Some((neg, mant, exp)) = x.parts() else {
    return Some(Decimal::default());
  };
  let mantissa = BigInt::from_biguint(
    if neg {
      num_bigint::Sign::Minus
    } else {
      num_bigint::Sign::Plus
    },
    BigUint::from(mant),
  );
  if exp >= 0 {
    return Some(Decimal::from_integer(Integer::from_big(mantissa << exp.unsigned_abs())));
  }
  let shift = exp.unsigned_abs();
  if shift >= ZERO_BELOW {
    return Some(Decimal::default());
  }
  let den = Integer::from_big(BigInt::from(1) << shift);
  Some(Decimal::from_ratio(&Integer::from_big(mantissa), &den))
}

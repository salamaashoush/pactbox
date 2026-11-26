//! `^` on decimals, `exp`, `ln`, `log` and `sqrt`, computed as the
//! reference computes them: with MPFR at its default precision.
//!
//! Each operand is the exact rational value of the decimal rounded to a
//! 53-bit MPFR number (round to nearest, ties to even), the operation is
//! MPFR's correctly rounded result at 53 bits, and that result is read back
//! exactly and converted as `fromRational` does: rounded half to even to 255
//! places, then normalised. MPFR's exponent range is about 2^±2^30, so
//! nothing overflows or underflows where a binary64 would.
//!
//! A pure-Rust replacement would have to reproduce MPFR's correctly rounded
//! results over that whole exponent range, including `mpfr_pow`'s exact
//! cases, bit for bit; no maintained crate does, so MPFR is linked.

use num_bigint::{BigInt, Sign};
use rug::float::Round;
use rug::integer::Order;
use rug::ops::{AssignRound, DivAssignRound, PowAssignRound};
use rug::{Float, Rational};

use crate::{Decimal, Integer};

/// MPFR's default precision, which `mpfr_init` gives every reference
/// operand and result.
const PRECISION: u32 = 53;

/// With a 53-bit significand, `m * 2^-k` is below 2^-849, less than half
/// of 10^-255, from this `k` on: the result rounds to zero.
const ZERO_BELOW: u32 = 53 + 848 + 1;

impl Decimal {
  /// `exp`: e^self. `None` when the result is infinite.
  #[must_use]
  pub fn exp(&self) -> Option<Self> {
    let mut x = to_float(self);
    x.exp_round(Round::Nearest);
    from_float(&x)
  }

  /// `ln`: the natural logarithm. `None` when the result is NaN or
  /// infinite (a negative or zero argument).
  #[must_use]
  pub fn ln(&self) -> Option<Self> {
    let mut x = to_float(self);
    x.ln_round(Round::Nearest);
    from_float(&x)
  }

  /// `sqrt`. `None` for a negative argument.
  #[must_use]
  pub fn sqrt(&self) -> Option<Self> {
    let mut x = to_float(self);
    x.sqrt_round(Round::Nearest);
    from_float(&x)
  }

  /// `(log base self)`: `ln self / ln base`, each logarithm rounded to 53
  /// bits before the division. `None` when that is NaN or infinite. A zero
  /// base gives zero: `ln 0` is negative infinity.
  #[must_use]
  pub fn log(&self, base: &Self) -> Option<Self> {
    let mut x = to_float(self);
    x.ln_round(Round::Nearest);
    let mut b = to_float(base);
    b.ln_round(Round::Nearest);
    x.div_assign_round(&b, Round::Nearest);
    from_float(&x)
  }

  /// `^` with a decimal operand: MPFR's `pow`, even for an integral
  /// exponent. `None` when the result is NaN or infinite (a negative base
  /// with a non-integral exponent, or zero to a negative power).
  #[must_use]
  pub fn pow(&self, exponent: &Self) -> Option<Self> {
    let mut x = to_float(self);
    x.pow_assign_round(&to_float(exponent), Round::Nearest);
    from_float(&x)
  }
}

fn to_float(d: &Decimal) -> Float {
  let num = to_rug(d.mantissa());
  let den = to_rug(&Integer::ten_pow(u32::from(d.places())));
  let mut x = Float::new(PRECISION);
  x.assign_round(&Rational::from((num, den)), Round::Nearest);
  x
}

fn from_float(x: &Float) -> Option<Decimal> {
  if !x.is_finite() {
    return None;
  }
  let Some((mantissa, exp)) = x.to_integer_exp() else {
    return Some(Decimal::default());
  };
  if exp >= 0 {
    return Some(Decimal::from_integer(from_rug(&(mantissa << exp.unsigned_abs()))));
  }
  let shift = exp.unsigned_abs();
  if shift >= ZERO_BELOW {
    return Some(Decimal::default());
  }
  let den = Integer::from_big(BigInt::from(1) << shift);
  Some(Decimal::from_ratio(&from_rug(&mantissa), &den))
}

fn to_rug(i: &Integer) -> rug::Integer {
  if let Some(small) = i.to_i64() {
    return rug::Integer::from(small);
  }
  let (sign, digits) = i.to_big().to_u64_digits();
  let magnitude = rug::Integer::from_digits(&digits, Order::Lsf);
  if sign == Sign::Minus { -magnitude } else { magnitude }
}

fn from_rug(i: &rug::Integer) -> Integer {
  if let Some(small) = i.to_i64() {
    return Integer::from(small);
  }
  let sign = if i.is_negative() { Sign::Minus } else { Sign::Plus };
  Integer::from_big(BigInt::from_slice(sign, &i.to_digits::<u32>(Order::Lsf)))
}

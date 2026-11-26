//! Binary floating point as MPFR computes it at its default settings: a
//! 53-bit significand, round to nearest with ties to even, and the
//! exponent range `1 - 2^30 ..= 2^30 - 1`, so nothing overflows or
//! underflows where a binary64 would.
//!
//! Everything is integer arithmetic. The algebraic operations round their
//! exact result. `exp`, `ln` and `pow` evaluate a fixed-point approximation
//! with a proven error bound and round both ends of the interval it
//! guarantees; when the ends round differently the working precision
//! doubles (Ziv's strategy). That terminates because the only cases whose
//! exact result is representable or halfway between two representable
//! numbers (`exp 0`, `ln 1`, and the powers `pow` detects as exact) are
//! answered exactly before any approximation.

use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer as _;
use num_traits::{One, Signed, ToPrimitive, Zero};

const PRECISION: u64 = 53;

/// MPFR's default exponent bounds, for a value written `0.f * 2^E` with
/// `f` in `[1/2, 1)`.
const EMAX: i64 = (1 << 30) - 1;
const EMIN: i64 = 1 - (1 << 30);

/// The first working precision, in fractional bits; about 30 more than a
/// result needs, so a second iteration is rare.
const FIRST_PRECISION: u64 = 96;

/// Powers whose exact value has at most this many bits are computed
/// exactly; larger ones cannot be representable or halfway.
const EXACT_POWER_BITS: u64 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Float {
  Nan,
  Inf {
    neg: bool,
  },
  /// MPFR's signed zeros differ only as divisors, and no zero reaching a
  /// division here is negative.
  Zero,
  /// `mant * 2^exp` with `mant` in `[2^52, 2^53)`.
  Finite {
    neg: bool,
    mant: u64,
    exp: i64,
  },
}

fn signed(u: u64) -> i64 {
  i64::try_from(u).unwrap_or(i64::MAX)
}

impl Float {
  pub(crate) const ONE: Self = Self::Finite {
    neg: false,
    mant: 1 << 52,
    exp: -52,
  };

  /// `num / den * 2^exp`, rounded.
  pub(crate) fn from_ratio(neg: bool, num: &BigUint, den: &BigUint, exp: i64) -> Self {
    if num.is_zero() {
      return Self::Zero;
    }
    // A quotient of at least 55 bits, so the remainder is below the
    // rounding bit.
    let shift = 55 + signed(den.bits()) - signed(num.bits());
    let (n, d) = if shift >= 0 {
      (num << shift.unsigned_abs(), den.clone())
    } else {
      (num.clone(), den << shift.unsigned_abs())
    };
    let (q, r) = n.div_rem(&d);
    round(neg, &q, exp - shift, !r.is_zero())
  }

  pub(crate) fn from_u64(n: u64) -> Self {
    round(false, &BigUint::from(n), 0, false)
  }

  fn is_neg(&self) -> bool {
    matches!(self, Self::Inf { neg: true } | Self::Finite { neg: true, .. })
  }

  fn negate(self) -> Self {
    match self {
      Self::Inf { neg } => Self::Inf { neg: !neg },
      Self::Finite { neg, mant, exp } => Self::Finite { neg: !neg, mant, exp },
      other => other,
    }
  }

  pub(crate) fn mul(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Nan, _) | (_, Self::Nan) | (Self::Inf { .. }, Self::Zero) | (Self::Zero, Self::Inf { .. }) => Self::Nan,
      (Self::Inf { .. }, _) | (_, Self::Inf { .. }) => Self::Inf {
        neg: self.is_neg() != other.is_neg(),
      },
      (Self::Zero, _) | (_, Self::Zero) => Self::Zero,
      (
        Self::Finite {
          neg: n1,
          mant: m1,
          exp: e1,
        },
        Self::Finite {
          neg: n2,
          mant: m2,
          exp: e2,
        },
      ) => round(n1 != n2, &(BigUint::from(*m1) * BigUint::from(*m2)), e1 + e2, false),
    }
  }

  pub(crate) fn div(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Nan, _) | (_, Self::Nan) | (Self::Inf { .. }, Self::Inf { .. }) | (Self::Zero, Self::Zero) => Self::Nan,
      (Self::Inf { .. }, _) | (_, Self::Zero) => Self::Inf {
        neg: self.is_neg() != other.is_neg(),
      },
      (Self::Zero, _) | (_, Self::Inf { .. }) => Self::Zero,
      (
        Self::Finite {
          neg: n1,
          mant: m1,
          exp: e1,
        },
        Self::Finite {
          neg: n2,
          mant: m2,
          exp: e2,
        },
      ) => Self::from_ratio(n1 != n2, &BigUint::from(*m1), &BigUint::from(*m2), e1 - e2),
    }
  }

  pub(crate) fn add(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Nan, _) | (_, Self::Nan) => Self::Nan,
      (Self::Inf { neg: a }, Self::Inf { neg: b }) if a != b => Self::Nan,
      (Self::Inf { .. } | Self::Zero, _) => other_unless_zero(self, other),
      (_, Self::Inf { .. } | Self::Zero) => other_unless_zero(other, self),
      (
        Self::Finite {
          neg: n1,
          mant: m1,
          exp: e1,
        },
        Self::Finite {
          neg: n2,
          mant: m2,
          exp: e2,
        },
      ) => {
        let ((nb, mb, eb), (ns, ms, es)) = if e1 >= e2 {
          ((*n1, *m1, *e1), (*n2, *m2, *e2))
        } else {
          ((*n2, *m2, *e2), (*n1, *m1, *e1))
        };
        // Past 2^-110 of the larger operand the smaller one cannot move
        // it, even across a power of two.
        if eb - es > 110 {
          return Self::Finite {
            neg: nb,
            mant: mb,
            exp: eb,
          };
        }
        let big = BigInt::from_biguint(sign(nb), BigUint::from(mb) << (eb - es).unsigned_abs());
        let small = BigInt::from_biguint(sign(ns), BigUint::from(ms));
        let sum = big + small;
        if sum.is_zero() {
          return Self::Zero;
        }
        round(sum.is_negative(), sum.magnitude(), es, false)
      },
    }
  }

  pub(crate) fn sqrt(&self) -> Self {
    match self {
      Self::Nan | Self::Inf { neg: true } | Self::Finite { neg: true, .. } => Self::Nan,
      Self::Inf { neg: false } => Self::Inf { neg: false },
      Self::Zero => Self::Zero,
      Self::Finite { mant, exp, .. } => {
        // An even exponent and a radicand of over 110 bits, so the root
        // has more than 55.
        let odd = exp.rem_euclid(2);
        let radicand = BigUint::from(*mant) << (60 + odd).unsigned_abs();
        let root = radicand.sqrt();
        let exact = &root * &root == radicand;
        round(false, &root, (exp - odd - 60) / 2, !exact)
      },
    }
  }

  pub(crate) fn exp(&self) -> Self {
    match self {
      Self::Nan => Self::Nan,
      Self::Inf { neg: false } => Self::Inf { neg: false },
      Self::Inf { neg: true } => Self::Zero,
      Self::Zero => Self::ONE,
      // |x| >= 2^30 is beyond EMAX * ln 2 either way.
      Self::Finite { neg, exp, .. } if exp + 53 > 30 => {
        if *neg {
          Self::Zero
        } else {
          Self::Inf { neg: false }
        }
      },
      Self::Finite { neg, mant, exp } => ziv(|prec| {
        let (arg, arg_err) = fixed(*neg, *mant, *exp, prec);
        let (twos, sum, err) = exp_fixed(&arg, arg_err, prec);
        decide(false, sum.magnitude(), err, twos - signed(prec))
      }),
    }
  }

  pub(crate) fn ln(&self) -> Self {
    match self {
      Self::Nan | Self::Inf { neg: true } | Self::Finite { neg: true, .. } => Self::Nan,
      Self::Inf { neg: false } => Self::Inf { neg: false },
      Self::Zero => Self::Inf { neg: true },
      Self::Finite { .. } if *self == Self::ONE => Self::Zero,
      Self::Finite { mant, exp, .. } => ziv(|prec| {
        let (value, err) = ln_fixed(*mant, *exp, prec);
        decide(value.is_negative(), value.magnitude(), err, -signed(prec))
      }),
    }
  }

  /// MPFR's `pow`, exact whenever the result is representable.
  pub(crate) fn pow(&self, y: &Self) -> Self {
    if *y == Self::Zero || *self == Self::ONE {
      return Self::ONE;
    }
    match (self, y) {
      (Self::Nan, _) | (_, Self::Nan) => Self::Nan,
      (_, Self::Inf { neg }) => pow_infinite_exponent(self, *neg),
      (Self::Inf { neg }, Self::Finite { neg: yneg, mant, exp }) => {
        let odd = integer_parity(*mant, *exp) == Some(true);
        match (yneg, *neg && odd) {
          (true, _) => Self::Zero,
          (false, neg) => Self::Inf { neg },
        }
      },
      (Self::Zero, Self::Finite { neg: yneg, .. }) => {
        if *yneg {
          Self::Inf { neg: false }
        } else {
          Self::Zero
        }
      },
      (
        Self::Finite { neg, mant, exp },
        Self::Finite {
          neg: yneg,
          mant: ym,
          exp: ye,
        },
      ) => {
        match integer_parity(*ym, *ye) {
          // |y| >= 2^117 is even, and its power of anything but -1 is out
          // of range.
          Some(_) if *ye > 64 && !(*mant == 1 << 52 && *exp == -52) => {
            pow_ziv(&BigUint::from(*mant), *exp, *yneg, &BigUint::from(*ym), *ye)
          },
          Some(odd) => {
            let power = if *ye >= 0 {
              BigUint::from(*ym) << ye.unsigned_abs()
            } else {
              BigUint::from(*ym) >> ye.unsigned_abs()
            };
            power_of_dyadic(*neg && odd, &BigUint::from(*mant), *exp, *yneg, &power)
          },
          None if *neg => Self::Nan,
          None => pow_fractional(*mant, *exp, *yneg, *ym, *ye),
        }
      },
      (_, Self::Zero) => Self::ONE,
    }
  }

  /// The exact value as `(negative, mantissa, exponent)` for a finite
  /// non-zero number.
  pub(crate) fn parts(&self) -> Option<(bool, u64, i64)> {
    match self {
      Self::Finite { neg, mant, exp } => Some((*neg, *mant, *exp)),
      _ => None,
    }
  }

  pub(crate) fn is_finite(&self) -> bool {
    matches!(self, Self::Zero | Self::Finite { .. })
  }
}

fn other_unless_zero(special: &Float, other: &Float) -> Float {
  if *special == Float::Zero {
    other.clone()
  } else {
    special.clone()
  }
}

fn sign(neg: bool) -> Sign {
  if neg { Sign::Minus } else { Sign::Plus }
}

/// For `mant * 2^exp`: `Some(odd)` when it is an integer, `None` otherwise.
fn integer_parity(mant: u64, exp: i64) -> Option<bool> {
  if exp > 0 {
    return Some(false);
  }
  let shift = exp.unsigned_abs();
  if shift >= 64 || mant.trailing_zeros() < u32::try_from(shift).unwrap_or(u32::MAX) {
    return None;
  }
  Some((mant >> shift) & 1 == 1)
}

/// `mag * 2^exp` rounded to nearest even, where `sticky` adds something
/// positive below one unit of `mag` (then `mag` has at least 55 bits).
fn round(neg: bool, mag: &BigUint, exp: i64, sticky: bool) -> Float {
  let bits = mag.bits();
  if bits == 0 {
    return Float::Zero;
  }
  let (mant, exp) = if bits <= PRECISION {
    debug_assert!(!sticky, "a sticky remainder needs rounding bits");
    let shift = PRECISION - bits;
    ((mag << shift).to_u64().unwrap_or(0), exp - signed(shift))
  } else {
    let drop = bits - PRECISION;
    let mut mant = (mag >> drop).to_u64().unwrap_or(0);
    let half = mag.bit(drop - 1);
    let below = sticky || mag.trailing_zeros().is_some_and(|z| z < drop - 1);
    let mut exp = exp + signed(drop);
    if half && (below || mant & 1 == 1) {
      mant += 1;
      if mant == 1 << PRECISION {
        mant >>= 1;
        exp += 1;
      }
    }
    (mant, exp)
  };
  let mpfr_exp = exp.saturating_add(signed(PRECISION));
  if mpfr_exp > EMAX {
    Float::Inf { neg }
  } else if mpfr_exp < EMIN {
    // MPFR rounds such a value to zero or to its least positive number;
    // both are far below anything a decimal holds, so the difference is
    // never observable.
    Float::Zero
  } else {
    Float::Finite { neg, mant, exp }
  }
}

/// Repeats `step` at doubling working precision until it decides.
fn ziv(step: impl Fn(u64) -> Option<Float>) -> Float {
  let mut w = FIRST_PRECISION;
  loop {
    if let Some(r) = step(w) {
      return r;
    }
    w *= 2;
  }
}

/// The rounding of every value within `err` units of `y * 2^exp`, if they
/// all round alike.
fn decide(neg: bool, y: &BigUint, err: u64, exp: i64) -> Option<Float> {
  let err = BigUint::from(err);
  if *y <= err {
    return None;
  }
  let lo = round(neg, &(y - &err), exp, false);
  let hi = round(neg, &(y + &err), exp, false);
  (lo == hi).then_some(lo)
}

/// `(-1)^neg * mant * 2^exp` in fixed point with `w` fractional bits,
/// truncated, with its error in units of `2^-w`.
fn fixed(neg: bool, mant: u64, exp: i64, w: u64) -> (BigInt, u64) {
  let m = BigUint::from(mant);
  let shift = exp + signed(w);
  let (mag, err) = if shift >= 0 {
    (m << shift.unsigned_abs(), 0)
  } else {
    (m >> shift.unsigned_abs(), 1)
  };
  (BigInt::from_biguint(sign(neg), mag), err)
}

/// `x * 2^-s` truncated toward zero, so repeated products reach zero.
fn shr(x: BigInt, s: u64) -> BigInt {
  let (sign, mag) = x.into_parts();
  BigInt::from_biguint(sign, mag >> s)
}

/// ln 2 in fixed point with `w` fractional bits, within 2 units.
///
/// `ln 2 = 2 atanh(1/3) = sum 2 / ((2k+1) 3^(2k+1))`. Each term is
/// truncated twice, so the sum is within `2.2` units per term at `w + g`
/// bits; `g` exceeds the bit length of the term count by three.
fn ln2(w: u64) -> BigInt {
  let guard = 64 - w.leading_zeros() + 4;
  let mut p = (BigUint::from(2u32) << (w + u64::from(guard))) / 3u32;
  let mut sum = p.clone();
  let mut k = 1u32;
  loop {
    p /= 9u32;
    if p.is_zero() {
      break;
    }
    sum += &p / (2 * k + 1);
    k += 1;
  }
  BigInt::from(sum >> guard)
}

/// `e^(t * 2^-w)` for `|t| < 2^(w+31)` known within `t_err` units, as
/// `(k, s, err)`: the value is `2^k * s * 2^-w` within `err` units of `s`.
///
/// With `k` the nearest integer to `t / ln 2`, `r = t - k ln 2` is within
/// `t_err + 2` units and `|r| < 0.35`. The Taylor terms of `e^r` are each
/// truncated twice, within `3.1` units since `|r| < 0.35` damps earlier
/// errors, and the terms after the first zero one sum to under 5 units;
/// `e^r < 1.42` scales the error in `r`.
fn exp_fixed(arg: &BigInt, arg_err: u64, prec: u64) -> (i64, BigInt, u64) {
  let ln_2 = ln2(prec + 32);
  let twos = ((arg << 32u32) + (&ln_2 >> 1u32)).div_floor(&ln_2);
  let reduced = arg - ((&twos * &ln_2) >> 32u32);
  let one = BigInt::one() << prec;
  let mut sum = one.clone();
  let mut term = one;
  let mut terms = 1u32;
  loop {
    term = shr(&term * &reduced, prec);
    term /= terms;
    if term.is_zero() {
      break;
    }
    sum += &term;
    terms += 1;
  }
  let err = 2 * (arg_err + 2) + 4 * u64::from(terms) + 16;
  (twos.to_i64().unwrap_or(0), sum, err)
}

/// `ln(mant * 2^exp)` in fixed point with `prec` fractional bits, with its
/// error in units.
///
/// The argument is `f * 2^e` with `f` in `[0.75, 1.5]`, and
/// `ln f = 2 atanh z` for `z = (f - 1) / (f + 1)`, `|z| <= 0.2`. Each
/// series term is truncated twice and earlier errors shrink by `z^2`, so
/// a term is within 2 units; the truncated `z` costs at most `2.1` units,
/// the tail after the first zero power under 3, and `e ln 2` under 2
/// (`|e| < 2^31`).
fn ln_fixed(mant: u64, exp: i64, prec: u64) -> (BigInt, u64) {
  let one = 1i128 << 52;
  let (twos, num, den) = if mant > 3 << 51 {
    (exp + 53, i128::from(mant) - 2 * one, i128::from(mant) + 2 * one)
  } else {
    (exp + 52, i128::from(mant) - one, i128::from(mant) + one)
  };
  let ratio = (BigInt::from(num) << prec) / BigInt::from(den);
  let square = shr(&ratio * &ratio, prec);
  let mut power = ratio.clone();
  let mut sum = ratio;
  let mut terms = 1u32;
  loop {
    power = shr(&power * &square, prec);
    if power.is_zero() {
      break;
    }
    sum += &power / (2 * terms + 1);
    terms += 1;
  }
  let value = (sum << 1u32) + ((BigInt::from(twos) * ln2(prec + 32)) >> 32u32);
  (value, 8 * u64::from(terms) + 32)
}

/// `(-1)^neg * (mant * 2^exp)^n` for an integer `n`, `-power` when
/// `negative_power`.
fn power_of_dyadic(neg: bool, mant: &BigUint, exp: i64, negative_power: bool, power: &BigUint) -> Float {
  let odd_shift = mant.trailing_zeros().unwrap_or(0);
  let odd = mant >> odd_shift;
  let twos = BigInt::from(exp) + BigInt::from(odd_shift);
  if odd.is_one() {
    // An exact power of two: 2^(twos * power), unless out of range.
    let exponent = twos * BigInt::from_biguint(sign(negative_power), power.clone());
    return match exponent.to_i64() {
      Some(x) if x.unsigned_abs() < 1 << 40 => round(neg, &BigUint::one(), x, false),
      _ if exponent.is_negative() => Float::Zero,
      _ => Float::Inf { neg },
    };
  }
  let twos = twos.to_i64().unwrap_or(0);
  let exact = power
    .to_u64()
    .filter(|p| odd.bits().saturating_mul(*p) <= EXACT_POWER_BITS);
  if let Some(p) = exact {
    let value = odd.pow(u32::try_from(p).unwrap_or(u32::MAX));
    let scale = twos * signed(p);
    return if negative_power {
      Float::from_ratio(neg, &BigUint::one(), &value, -scale)
    } else {
      round(neg, &value, scale, false)
    };
  }
  let r = pow_ziv(&odd, twos, negative_power, power, 0);
  if neg { r.negate() } else { r }
}

/// `(mant * 2^exp)^y` for a positive base and `y = (-1)^yneg * ym * 2^ye`
/// not an integer.
fn pow_fractional(mant: u64, exp: i64, yneg: bool, ym: u64, ye: i64) -> Float {
  // y = n / 2^k with n odd and k >= 1. The power is a dyadic rational only
  // when the base is a 2^k-th power of one, b, and then it is b^n.
  let tz = ym.trailing_zeros();
  let numerator = ym >> tz;
  let halvings = ye.unsigned_abs() - u64::from(tz);
  let odd_shift = mant.trailing_zeros();
  let odd = mant >> odd_shift;
  let twos = exp + i64::from(odd_shift);
  if halvings < 64 {
    let mut root = BigUint::from(odd);
    let mut is_power = twos == 0 || u64::from(twos.trailing_zeros()) >= halvings;
    for _ in 0..halvings {
      if !is_power {
        break;
      }
      let next = root.sqrt();
      is_power = &next * &next == root;
      root = next;
    }
    if is_power {
      return power_of_dyadic(false, &root, twos >> halvings, yneg, &BigUint::from(numerator));
    }
  }
  pow_ziv(&BigUint::from(odd), twos, yneg, &BigUint::from(ym), ye)
}

/// `(odd * 2^twos)^((-1)^yneg * ym * 2^ye)` as `e^(y ln x)` for a positive
/// base other than 1, when the result is neither representable nor
/// halfway.
fn pow_ziv(odd: &BigUint, twos: i64, yneg: bool, ym: &BigUint, ye: i64) -> Float {
  // Exact: `odd` is part of a 53-bit significand.
  let base = round(false, odd, twos, false);
  let Some((_, bm, be)) = base.parts() else {
    return base;
  };
  let above_one = be + 52 >= 0;
  // |ln x| >= 2^-54 for a 53-bit x other than 1 and |ln x| < 2^31, so
  // y ln x is beyond +-2^30 once y reaches 2^85.
  let y_exp = signed(ym.bits()) + ye;
  if y_exp > 85 {
    return if above_one == yneg {
      Float::Zero
    } else {
      Float::Inf { neg: false }
    };
  }
  let y_scale = y_exp.max(0).unsigned_abs();
  ziv(|prec| {
    let ln_prec = prec + y_scale + 2;
    let (ln_x, ln_err) = ln_fixed(bm, be, ln_prec);
    // y ln x at `prec` bits; the shift exceeds the bit length of `ym`
    // since `ln_prec - prec > y_exp`.
    let shift = (signed(ln_prec) - signed(prec) - ye).unsigned_abs();
    let product = (ln_x * BigInt::from_biguint(sign(yneg), ym.clone())) >> shift;
    let product_err = ((BigUint::from(ln_err) * ym) >> shift)
      .to_u64()
      .unwrap_or(u64::MAX)
      .saturating_add(2);
    let limit = BigInt::one() << (prec + 30);
    let margin = BigInt::from(product_err);
    if &product - &margin >= limit {
      return Some(Float::Inf { neg: false });
    }
    if &product + &margin <= -limit {
      return Some(Float::Zero);
    }
    let (twos, sum, err) = exp_fixed(&product, product_err, prec);
    decide(false, sum.magnitude(), err, twos - signed(prec))
  })
}

/// `x^±inf` as C99 and MPFR define it.
fn pow_infinite_exponent(x: &Float, neg_exponent: bool) -> Float {
  let magnitude = match x {
    Float::Inf { .. } => std::cmp::Ordering::Greater,
    Float::Zero => std::cmp::Ordering::Less,
    Float::Finite { mant, exp, .. } => (exp + 52).cmp(&0).then(mant.cmp(&(1 << 52))),
    Float::Nan => return Float::Nan,
  };
  match (magnitude, neg_exponent) {
    (std::cmp::Ordering::Equal, _) => Float::ONE,
    (std::cmp::Ordering::Greater, false) | (std::cmp::Ordering::Less, true) => Float::Inf { neg: false },
    _ => Float::Zero,
  }
}

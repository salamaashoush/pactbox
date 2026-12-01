use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;
use std::sync::OnceLock;

use kda_pact_syntax::chars::is_space;
use num_bigint::{BigInt, Sign};
use num_integer::Integer as _;
use num_traits::{Signed, ToPrimitive, Zero};

/// An arbitrary-precision integer that stays inline while it fits in an
/// `i64`. The representation is canonical: `Big` never holds a value that
/// fits in `Small`, so derived equality and hashing are value equality.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Integer(Repr);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Repr {
  Small(i64),
  Big(Box<BigInt>),
}

impl Integer {
  pub const ZERO: Self = Self(Repr::Small(0));
  pub const ONE: Self = Self(Repr::Small(1));

  #[must_use]
  pub fn from_big(b: BigInt) -> Self {
    match b.to_i64() {
      Some(i) => Self(Repr::Small(i)),
      None => Self(Repr::Big(Box::new(b))),
    }
  }

  #[must_use]
  pub fn to_big(&self) -> BigInt {
    self.big().into_owned()
  }

  fn big(&self) -> Cow<'_, BigInt> {
    match &self.0 {
      Repr::Small(i) => Cow::Owned(BigInt::from(*i)),
      Repr::Big(b) => Cow::Borrowed(b),
    }
  }

  #[must_use]
  pub fn to_i64(&self) -> Option<i64> {
    match self.0 {
      Repr::Small(i) => Some(i),
      Repr::Big(_) => None,
    }
  }

  /// Haskell's `read :: String -> Integer`, the reference's `Read` instance,
  /// whose grammar is not a Pact literal's: surrounding whitespace,
  /// parentheses and a `-` followed by whitespace are allowed, as are `0x`
  /// and `0o` literals.
  #[must_use]
  pub fn read_haskell(s: &str) -> Option<Self> {
    let mut s = s.trim_matches(is_space);
    while let Some(inner) = s.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
      s = inner.trim_matches(is_space);
    }
    let (negative, digits) = match s.strip_prefix('-') {
      Some(rest) => (true, rest.trim_start_matches(is_space)),
      None => (false, s),
    };
    let radix_digits = |prefix: [&str; 2], radix: u32| {
      let rest = digits
        .strip_prefix(prefix[0])
        .or_else(|| digits.strip_prefix(prefix[1]))?;
      Self::parse_radix(rest, radix)
    };
    let n = radix_digits(["0x", "0X"], 16)
      .or_else(|| radix_digits(["0o", "0O"], 8))
      .or_else(|| (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| Self::parse(digits))?)?;
    Some(if negative { -&n } else { n })
  }

  /// Parses one or more digits in `radix`, with no sign or prefix.
  #[must_use]
  pub fn parse_radix(digits: &str, radix: u32) -> Option<Self> {
    (!digits.is_empty() && digits.chars().all(|c| c.is_digit(radix)))
      .then(|| BigInt::parse_bytes(digits.as_bytes(), radix))
      .flatten()
      .map(Self::from_big)
  }

  /// Parses ASCII decimal digits with an optional leading `-`.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let (digits, negative) = match text.strip_prefix('-') {
      Some(rest) => (rest, true),
      None => (text, false),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
      return None;
    }
    let magnitude = match digits.parse::<i64>() {
      Ok(i) => Self(Repr::Small(i)),
      Err(_) => Self::from_big(digits.parse::<BigInt>().ok()?),
    };
    Some(if negative { -&magnitude } else { magnitude })
  }

  #[must_use]
  pub fn is_zero(&self) -> bool {
    matches!(self.0, Repr::Small(0))
  }

  #[must_use]
  pub fn signum(&self) -> i32 {
    match &self.0 {
      Repr::Small(i) => i32::try_from(i.signum()).unwrap_or(0),
      Repr::Big(b) => match b.sign() {
        Sign::Minus => -1,
        Sign::NoSign => 0,
        Sign::Plus => 1,
      },
    }
  }

  #[must_use]
  pub fn is_even(&self) -> bool {
    match &self.0 {
      Repr::Small(i) => i % 2 == 0,
      Repr::Big(b) => b.is_even(),
    }
  }

  /// Bits in the magnitude, the size measure gas is charged by.
  #[must_use]
  pub fn bits(&self) -> u64 {
    match &self.0 {
      Repr::Small(i) => u64::from(64 - i.unsigned_abs().leading_zeros()),
      Repr::Big(b) => b.bits(),
    }
  }

  #[must_use]
  pub fn abs(&self) -> Self {
    match &self.0 {
      Repr::Small(i) => i
        .checked_abs()
        .map_or_else(|| Self::from_big(BigInt::from(*i).abs()), |a| Self(Repr::Small(a))),
      Repr::Big(b) => Self::from_big(b.abs()),
    }
  }

  fn binop(&self, other: &Self, small: fn(i64, i64) -> Option<i64>, big: fn(&BigInt, &BigInt) -> BigInt) -> Self {
    if let (Repr::Small(a), Repr::Small(b)) = (&self.0, &other.0)
      && let Some(r) = small(*a, *b)
    {
      return Self(Repr::Small(r));
    }
    Self::from_big(big(&self.big(), &other.big()))
  }

  /// Floor division, Haskell's `div`. `None` when dividing by zero.
  #[must_use]
  pub fn div_floor(&self, other: &Self) -> Option<Self> {
    (!other.is_zero()).then(|| {
      self.binop(
        other,
        |a, b| {
          let (q, r) = (a.checked_div(b)?, a.checked_rem(b)?);
          Some(if r != 0 && (r < 0) != (b < 0) { q - 1 } else { q })
        },
        num_integer::Integer::div_floor,
      )
    })
  }

  /// Floor modulus, Haskell's `mod`: the result takes the divisor's sign.
  #[must_use]
  pub fn mod_floor(&self, other: &Self) -> Option<Self> {
    (!other.is_zero()).then(|| {
      self.binop(
        other,
        |a, b| {
          let r = a.checked_rem(b)?;
          Some(if r != 0 && (r < 0) != (b < 0) { r + b } else { r })
        },
        num_integer::Integer::mod_floor,
      )
    })
  }

  /// Truncating division and remainder, Haskell's `quotRem`.
  #[must_use]
  pub fn quot_rem(&self, other: &Self) -> Option<(Self, Self)> {
    if other.is_zero() {
      return None;
    }
    match (&self.0, &other.0) {
      (Repr::Small(a), Repr::Small(b)) => {
        if let (Some(q), Some(r)) = (a.checked_div(*b), a.checked_rem(*b)) {
          return Some((Self(Repr::Small(q)), Self(Repr::Small(r))));
        }
      },
      (Repr::Big(a), Repr::Small(b)) => {
        // Fast single-word division without heap-allocating `b` as a `BigInt`.
        let abs_b = b.unsigned_abs();
        let (q_mag, r_u64) = if let Ok(d) = u32::try_from(abs_b) {
          div_rem_u32(a.magnitude(), d)
        } else {
          let (qm, rm) = num_integer::Integer::div_rem(a.magnitude(), &num_bigint::BigUint::from(abs_b));
          let rem = rm.iter_u64_digits().next().unwrap_or(0);
          (qm, rem)
        };
        let q_sign = if q_mag.is_zero() {
          Sign::NoSign
        } else if a.is_negative() == (*b < 0) {
          Sign::Plus
        } else {
          Sign::Minus
        };
        let q = Self::from_big(BigInt::from_biguint(q_sign, q_mag));
        let r = if r_u64 == 0 {
          Self::ZERO
        } else if a.is_negative() {
          if let Some(neg) = i64::try_from(r_u64).ok().and_then(i64::checked_neg) {
            Self(Repr::Small(neg))
          } else {
            Self::from_big(BigInt::from_biguint(Sign::Minus, num_bigint::BigUint::from(r_u64)))
          }
        } else if let Ok(pos) = i64::try_from(r_u64) {
          Self(Repr::Small(pos))
        } else {
          Self::from_big(BigInt::from_biguint(Sign::Plus, num_bigint::BigUint::from(r_u64)))
        };
        return Some((q, r));
      },
      _ => {},
    }
    let (q, r) = self.big().div_rem(&other.big());
    Some((Self::from_big(q), Self::from_big(r)))
  }

  /// Compares `2 * |self|` against positive `other` without cloning `self`.
  pub(crate) fn cmp_double_abs(&self, other: &Self) -> Ordering {
    match (&self.0, &other.0) {
      (Repr::Small(r), Repr::Small(d)) => {
        let two_r = u128::from(r.unsigned_abs()) * 2;
        let d_u = u128::from(d.unsigned_abs());
        two_r.cmp(&d_u)
      },
      (Repr::Small(_), Repr::Big(_)) => {
        // `2 * |i64| <= 2^64`; `Big` positive is `>= 2^63`.
        let two_r = u128::from(self.wrapping_to_i64().unsigned_abs()) * 2;
        match &other.0 {
          Repr::Big(d) => match d.to_u128() {
            Some(d_u) => two_r.cmp(&d_u),
            None => Ordering::Less,
          },
          Repr::Small(_) => unreachable!(),
        }
      },
      (Repr::Big(r), Repr::Small(_)) => {
        // `|Big| >= 2^63`, so `2 * |Big| >= 2^64 > i64::MAX`.
        let _ = r;
        Ordering::Greater
      },
      (Repr::Big(r), Repr::Big(d)) => {
        let r_bits = r.bits();
        let d_bits = d.bits();
        if r_bits + 1 != d_bits {
          return (r_bits + 1).cmp(&d_bits);
        }
        (r.magnitude() << 1usize).cmp(d.magnitude())
      },
    }
  }

  /// `self / 10^k` and `k`, for the largest `k <= max` with `10^k`
  /// dividing `self`.
  pub(crate) fn strip_ten_powers(&self, max: u8) -> (Self, u8) {
    match &self.0 {
      Repr::Small(i) => {
        let (mut i, mut k) = (*i, 0);
        while k < max && i % 10 == 0 {
          i /= 10;
          k += 1;
        }
        (Self(Repr::Small(i)), k)
      },
      Repr::Big(b) => {
        // 2^k divides anything 10^k does, so the binary trailing zeros
        // bound `k` without dividing.
        let twos = b.trailing_zeros().unwrap_or(0);
        let mut limit = u64::from(max).min(twos);
        let mut stripped = 0u8;
        let mut cur: Cow<'_, BigInt> = Cow::Borrowed(b);
        let mut try_strip = |cur: &mut Cow<'_, BigInt>, step: u8, limit: &mut u64| {
          if u64::from(step) > *limit {
            return false;
          }
          let (q, r) = cur.div_rem(Self::ten_pow_cached(u32::from(step)).big().as_ref());
          if r.sign() == Sign::NoSign {
            *cur = Cow::Owned(q);
            *limit -= u64::from(step);
            stripped += step;
            true
          } else {
            false
          }
        };
        if try_strip(&mut cur, 1, &mut limit) {
          while try_strip(&mut cur, 19, &mut limit) {}
          // Fewer than 19 zeros remain: one try per binary digit.
          for step in [16, 8, 4, 2, 1] {
            try_strip(&mut cur, step, &mut limit);
          }
        }
        let rest = match cur {
          Cow::Borrowed(_) => self.clone(),
          Cow::Owned(q) => Self::from_big(q),
        };
        (rest, stripped)
      },
    }
  }

  #[must_use]
  pub fn pow(&self, exp: u32) -> Self {
    if let Repr::Small(a) = self.0
      && let Some(r) = a.checked_pow(exp)
    {
      return Self(Repr::Small(r));
    }
    Self::from_big(num_traits::pow(self.to_big(), exp as usize))
  }

  /// `10^exp`.
  #[must_use]
  pub fn ten_pow(exp: u32) -> Self {
    Self::ten_pow_cached(exp).into_owned()
  }

  /// `10^exp`, shared for the exponents decimal arithmetic uses: up to
  /// twice 255 places.
  pub(crate) fn ten_pow_cached(exp: u32) -> Cow<'static, Self> {
    const CACHED: u32 = 2 * 255;
    static POWERS: OnceLock<Vec<Integer>> = OnceLock::new();
    if exp > CACHED {
      return Cow::Owned(Self(Repr::Small(10)).pow(exp));
    }
    let powers = POWERS.get_or_init(|| {
      let ten = Self(Repr::Small(10));
      let mut v = Vec::with_capacity(CACHED as usize + 1);
      let mut p = Self::ONE;
      for _ in 0..=CACHED {
        let next = &p * &ten;
        v.push(p);
        p = next;
      }
      v
    });
    Cow::Borrowed(&powers[exp as usize])
  }

  /// `&`: bitwise and over the infinite two's-complement representation.
  #[must_use]
  pub fn bit_and(&self, other: &Self) -> Self {
    self.binop(other, |a, b| Some(a & b), |a, b| a & b)
  }

  /// `|`: bitwise or over the infinite two's-complement representation.
  #[must_use]
  pub fn bit_or(&self, other: &Self) -> Self {
    self.binop(other, |a, b| Some(a | b), |a, b| a | b)
  }

  /// `xor` over the infinite two's-complement representation.
  #[must_use]
  pub fn bit_xor(&self, other: &Self) -> Self {
    self.binop(other, |a, b| Some(a ^ b), |a, b| a ^ b)
  }

  /// `~`: the complement, `-x - 1`.
  #[must_use]
  pub fn bit_not(&self) -> Self {
    match &self.0 {
      Repr::Small(i) => Self(Repr::Small(!i)),
      Repr::Big(b) => Self::from_big(!&**b),
    }
  }

  /// `shift`: `x * 2^n` for a positive count, a right shift rounding
  /// toward negative infinity for a negative one.
  ///
  /// The reference narrows the count to a 64-bit `Int` first, wrapping
  /// modulo 2^64, so `(shift 1 18446744073709551617)` shifts by 1. A count
  /// of `i64::MIN` leaves an integer in the `i64` range unchanged (GHC
  /// shifts its small integers by the negated count, which is still
  /// negative, and the machine shift masks it to 0) and shifts any other
  /// integer right by 2^63.
  #[must_use]
  pub fn shift(&self, count: &Self) -> Self {
    let count = count.wrapping_to_i64();
    if count == i64::MIN && matches!(self.0, Repr::Small(_)) {
      return self.clone();
    }
    let amount = count.unsigned_abs();
    if count >= 0 {
      if let Repr::Small(i) = self.0
        && amount < 64
        && let Ok(r) = i64::try_from(i128::from(i) << amount)
      {
        return Self(Repr::Small(r));
      }
      Self::from_big(self.to_big() << amount)
    } else {
      match &self.0 {
        Repr::Small(i) => Self(Repr::Small(i >> amount.min(63))),
        Repr::Big(b) => Self::from_big(&**b >> amount),
      }
    }
  }

  /// Haskell's `fromIntegral :: Integer -> Int`: the low 64 bits as a
  /// two's-complement `i64`.
  #[must_use]
  pub fn wrapping_to_i64(&self) -> i64 {
    match &self.0 {
      Repr::Small(i) => *i,
      Repr::Big(b) => {
        let low = b.iter_u64_digits().next().unwrap_or(0);
        let low = if b.is_negative() { low.wrapping_neg() } else { low };
        low.cast_signed()
      },
    }
  }
}

/// Single-pass `BigUint / u32` returning `(quotient, remainder)` without
/// heap-allocating a divisor `BigUint`.
fn div_rem_u32(mag: &num_bigint::BigUint, d: u32) -> (num_bigint::BigUint, u64) {
  let d64 = u64::from(d);
  let mut limbs = mag.to_u32_digits();
  let mut rem = 0u64;
  for limb in limbs.iter_mut().rev() {
    let cur = (rem << 32) | u64::from(*limb);
    let q = cur / d64;
    rem = cur % d64;
    *limb = u32::try_from(q).unwrap_or(u32::MAX);
  }
  while limbs.last() == Some(&0) {
    limbs.pop();
  }
  (num_bigint::BigUint::new(limbs), rem)
}

impl From<i64> for Integer {
  fn from(i: i64) -> Self {
    Self(Repr::Small(i))
  }
}

impl From<BigInt> for Integer {
  fn from(b: BigInt) -> Self {
    Self::from_big(b)
  }
}

impl Default for Integer {
  fn default() -> Self {
    Self::ZERO
  }
}

impl Ord for Integer {
  fn cmp(&self, other: &Self) -> Ordering {
    match (&self.0, &other.0) {
      (Repr::Small(a), Repr::Small(b)) => a.cmp(b),
      // A canonical big value lies outside the i64 range, so its sign
      // decides the comparison with any small value.
      (Repr::Big(a), Repr::Small(_)) => {
        if a.is_negative() {
          Ordering::Less
        } else {
          Ordering::Greater
        }
      },
      (Repr::Small(_), Repr::Big(b)) => {
        if b.is_negative() {
          Ordering::Greater
        } else {
          Ordering::Less
        }
      },
      (Repr::Big(a), Repr::Big(b)) => a.cmp(b),
    }
  }
}

impl PartialOrd for Integer {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

impl std::ops::Add for &Integer {
  type Output = Integer;
  fn add(self, other: Self) -> Integer {
    match (&self.0, &other.0) {
      (Repr::Small(a), Repr::Small(b)) => match a.checked_add(*b) {
        Some(r) => Integer(Repr::Small(r)),
        None => Integer::from_big(BigInt::from(i128::from(*a) + i128::from(*b))),
      },
      (Repr::Big(a), Repr::Small(b)) => Integer::from_big(&**a + *b),
      (Repr::Small(a), Repr::Big(b)) => Integer::from_big(*a + &**b),
      (Repr::Big(a), Repr::Big(b)) => Integer::from_big(&**a + &**b),
    }
  }
}

impl std::ops::Sub for &Integer {
  type Output = Integer;
  fn sub(self, other: Self) -> Integer {
    match (&self.0, &other.0) {
      (Repr::Small(a), Repr::Small(b)) => match a.checked_sub(*b) {
        Some(r) => Integer(Repr::Small(r)),
        None => Integer::from_big(BigInt::from(i128::from(*a) - i128::from(*b))),
      },
      (Repr::Big(a), Repr::Small(b)) => Integer::from_big(&**a - *b),
      (Repr::Small(a), Repr::Big(b)) => Integer::from_big(*a - &**b),
      (Repr::Big(a), Repr::Big(b)) => Integer::from_big(&**a - &**b),
    }
  }
}

impl std::ops::Mul for &Integer {
  type Output = Integer;
  fn mul(self, other: Self) -> Integer {
    match (&self.0, &other.0) {
      (Repr::Small(a), Repr::Small(b)) => match a.checked_mul(*b) {
        Some(r) => Integer(Repr::Small(r)),
        None => Integer::from_big(BigInt::from(i128::from(*a) * i128::from(*b))),
      },
      (Repr::Big(a), Repr::Small(b)) => Integer::from_big(&**a * *b),
      (Repr::Small(a), Repr::Big(b)) => Integer::from_big(*a * &**b),
      (Repr::Big(a), Repr::Big(b)) => Integer::from_big(&**a * &**b),
    }
  }
}

impl std::ops::Neg for &Integer {
  type Output = Integer;
  fn neg(self) -> Integer {
    match &self.0 {
      Repr::Small(i) => i
        .checked_neg()
        .map_or_else(|| Integer::from_big(-BigInt::from(*i)), Integer::from),
      Repr::Big(b) => Integer::from_big(-(**b).clone()),
    }
  }
}

impl fmt::Display for Integer {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.0 {
      Repr::Small(i) => i.fmt(f),
      Repr::Big(b) => b.fmt(f),
    }
  }
}

impl fmt::Debug for Integer {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, f)
  }
}

#[cfg(test)]
mod tests {
  use super::Integer;

  fn int(s: &str) -> Integer {
    Integer::parse(s).expect(s)
  }

  #[test]
  fn floor_division_matches_haskell() {
    for (a, b, d, m) in [
      (7, 2, 3, 1),
      (-7, 2, -4, 1),
      (7, -2, -4, -1),
      (-7, -2, 3, -1),
      (6, 3, 2, 0),
      (-6, 3, -2, 0),
    ] {
      let (a, b) = (Integer::from(a), Integer::from(b));
      assert_eq!(a.div_floor(&b), Some(Integer::from(d)), "{a:?} div {b:?}");
      assert_eq!(a.mod_floor(&b), Some(Integer::from(m)), "{a:?} mod {b:?}");
    }
    let min = Integer::from(i64::MIN);
    assert_eq!(min.div_floor(&Integer::from(-1)), Some(int("9223372036854775808")));
    assert_eq!(min.mod_floor(&Integer::from(-1)), Some(Integer::ZERO));
  }

  #[test]
  fn overflow_promotes_and_shrinking_demotes() {
    let max = Integer::from(i64::MAX);
    let big = &max + &Integer::ONE;
    assert_eq!(big.to_i64(), None);
    assert_eq!((&big - &Integer::ONE).to_i64(), Some(i64::MAX));
    assert_eq!(Integer::from(2).pow(100).to_string(), "1267650600228229401496703205376");
    assert!(int("-99999999999999999999") < Integer::from(i64::MIN));
  }

  // Checked against pact 5.4.1.
  #[test]
  fn shift_counts_wrap_and_min_leaves_small_integers_alone() {
    let shift = |x: &str, n: &str| int(x).shift(&int(n)).to_string();
    assert_eq!(shift("1", "18446744073709551617"), "2");
    assert_eq!(shift("3", "-18446744073709551615"), "6");
    assert_eq!(shift("-1", "-1"), "-1");
    assert_eq!(shift("1", "63"), "9223372036854775808");
    assert_eq!(shift("5", "-9223372036854775808"), "5");
    assert_eq!(
      shift("-9223372036854775808", "-9223372036854775808"),
      "-9223372036854775808"
    );
    assert_eq!(shift("9223372036854775808", "-9223372036854775808"), "0");
    assert_eq!(shift("-100000000000000000000000", "-9223372036854775808"), "-1");
  }
}

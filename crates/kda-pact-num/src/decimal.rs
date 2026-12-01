use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;

use kda_pact_syntax::chars::is_space;

use crate::Integer;

/// The places `*` and `/` round to before normalising, `Data.Decimal`'s
/// `maxBound :: Word8`.
const MAX_PLACES: u8 = 255;

/// A decimal `mantissa / 10^places` with `Data.Decimal`'s semantics.
///
/// Values are not normalised: `1.50` keeps two places, and addition keeps
/// the larger scale. Equality and ordering compare values, so `1.0 == 1.00`.
/// Multiplication and division are exact up to 255 places, round half to
/// even beyond that, and then drop trailing zeros.
#[derive(Clone, Default)]
pub struct Decimal {
  places: u8,
  mantissa: Integer,
}

/// How a decimal is brought to fewer places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
  /// Half to even, Haskell's `round`.
  HalfEven,
  Floor,
  Ceiling,
  Truncate,
}

impl Decimal {
  #[must_use]
  pub fn new(places: u8, mantissa: Integer) -> Self {
    Self { places, mantissa }
  }

  #[must_use]
  pub fn from_integer(i: Integer) -> Self {
    Self { places: 0, mantissa: i }
  }

  #[must_use]
  pub fn places(&self) -> u8 {
    self.places
  }

  #[must_use]
  pub fn mantissa(&self) -> &Integer {
    &self.mantissa
  }

  #[must_use]
  pub fn is_zero(&self) -> bool {
    self.mantissa.is_zero()
  }

  /// Haskell's `read :: String -> Decimal`, the reference's `Read`
  /// instance, whose grammar is not a Pact literal's or [`parse`](Self::parse)'s:
  /// surrounding whitespace, a sign, digits, an optional fraction and
  /// exponent, at most 255 places.
  #[must_use]
  pub fn read_haskell(s: &str) -> Option<Self> {
    /// Exponents past this are refused instead of computing a power of ten
    /// with billions of digits.
    const MAX_EXPONENT: i64 = 100_000;
    let s = s.trim_matches(is_space);
    let (negative, s) = match s.as_bytes().first() {
      Some(b'-') => (true, &s[1..]),
      Some(b'+') => (false, &s[1..]),
      _ => (false, s),
    };
    let int_len = s.bytes().take_while(u8::is_ascii_digit).count();
    if int_len == 0 {
      return None;
    }
    let (int, rest) = s.split_at(int_len);
    let (frac, rest) = match rest.strip_prefix('.') {
      Some(r) => {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        if n == 0 { ("", rest) } else { r.split_at(n) }
      },
      None => ("", rest),
    };
    let exp: i64 = match rest.strip_prefix(['e', 'E']) {
      Some(r) => {
        let (neg, r) = match r.as_bytes().first() {
          Some(b'-') => (true, &r[1..]),
          Some(b'+') => (false, &r[1..]),
          _ => (false, r),
        };
        if r.is_empty() || !r.bytes().all(|b| b.is_ascii_digit()) {
          return None;
        }
        let e: i64 = r.parse().ok()?;
        if neg { -e } else { e }
      },
      None if rest.is_empty() => 0,
      None => return None,
    };
    let mut n = Integer::parse(&format!("{int}{frac}"))?;
    if negative {
      n = -&n;
    }
    let e = i64::try_from(frac.len()).ok()? - exp;
    if e < 0 {
      if -e > MAX_EXPONENT {
        return None;
      }
      Some(Self::new(0, &n * &Integer::ten_pow(u32::try_from(-e).ok()?)))
    } else {
      u8::try_from(e).ok().map(|places| Self::new(places, n))
    }
  }

  /// Parses `[-]digits[.digits]`, keeping every written place.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    match text.split_once('.') {
      None => Some(Self::from_integer(Integer::parse(text)?)),
      Some((whole, frac)) => {
        if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
          return None;
        }
        let places = u8::try_from(frac.len()).ok()?;
        Some(Self {
          places,
          mantissa: Integer::parse(&format!("{whole}{frac}"))?,
        })
      },
    }
  }

  /// The mantissa at `places`, borrowed when already at `places`.
  fn scaled_cow(&self, places: u8) -> Cow<'_, Integer> {
    debug_assert!(places >= self.places);
    if places == self.places {
      Cow::Borrowed(&self.mantissa)
    } else {
      Cow::Owned(&self.mantissa * &Integer::ten_pow_cached(u32::from(places - self.places)))
    }
  }

  /// `roundMax`: both mantissas at the larger scale, borrowing whichever
  /// side is already at that scale.
  fn align_cow<'a>(&'a self, other: &'a Self) -> (u8, Cow<'a, Integer>, Cow<'a, Integer>) {
    match (self.is_zero(), other.is_zero()) {
      (true, true) => (0, Cow::Owned(Integer::ZERO), Cow::Owned(Integer::ZERO)),
      (false, true) => (self.places, Cow::Borrowed(&self.mantissa), Cow::Owned(Integer::ZERO)),
      (true, false) => (other.places, Cow::Owned(Integer::ZERO), Cow::Borrowed(&other.mantissa)),
      (false, false) => {
        let places = self.places.max(other.places);
        (places, self.scaled_cow(places), other.scaled_cow(places))
      },
    }
  }

  #[must_use]
  pub fn add(&self, other: &Self) -> Self {
    if self.is_zero() {
      return other.clone();
    }
    if other.is_zero() {
      return self.clone();
    }
    let (places, a, b) = self.align_cow(other);
    Self {
      places,
      mantissa: a.as_ref() + b.as_ref(),
    }
  }

  #[must_use]
  pub fn sub(&self, other: &Self) -> Self {
    if self.is_zero() {
      return other.neg();
    }
    if other.is_zero() {
      return self.clone();
    }
    let (places, a, b) = self.align_cow(other);
    Self {
      places,
      mantissa: a.as_ref() - b.as_ref(),
    }
  }

  #[must_use]
  pub fn neg(&self) -> Self {
    Self {
      places: self.places,
      mantissa: -&self.mantissa,
    }
  }

  #[must_use]
  pub fn abs(&self) -> Self {
    Self {
      places: self.places,
      mantissa: self.mantissa.abs(),
    }
  }

  #[must_use]
  pub fn mul(&self, other: &Self) -> Self {
    if self.is_zero() || other.is_zero() {
      return Self::default();
    }
    let product = &self.mantissa * &other.mantissa;
    let places = u32::from(self.places) + u32::from(other.places);
    if let Ok(places) = u8::try_from(places) {
      return Self {
        places,
        mantissa: product,
      }
      .normalize();
    }
    let divisor = Integer::ten_pow_cached(places - u32::from(MAX_PLACES));
    Self {
      places: MAX_PLACES,
      mantissa: round_div(&product, &divisor, Rounding::HalfEven),
    }
    .normalize()
  }

  /// `None` when dividing by zero.
  #[must_use]
  pub fn div(&self, other: &Self) -> Option<Self> {
    if other.is_zero() {
      return None;
    }
    if self.is_zero() {
      return Some(Self::default());
    }
    // self / other = (n1 * 10^(e2 - e1)) / n2, cancelling common powers of 10.
    let (mut num, mut den) = if other.places >= self.places {
      (
        self.scaled_by(other.places - self.places),
        Cow::Borrowed(&other.mantissa),
      )
    } else {
      (
        Cow::Borrowed(&self.mantissa),
        other.scaled_by(self.places - other.places),
      )
    };
    if den.signum() < 0 {
      num = Cow::Owned(-num.as_ref());
      den = Cow::Owned(-den.as_ref());
    }
    Some(Self::from_ratio(num.as_ref(), den.as_ref()))
  }

  /// `fromRational (num % den)` for positive `den`: rounded half to even
  /// to 255 places, then normalised.
  pub(crate) fn from_ratio(num: &Integer, den: &Integer) -> Self {
    if let Some((q, r)) = num.quot_rem(den)
      && r.is_zero()
    {
      return Self { places: 0, mantissa: q };
    }
    let num = num * &Integer::ten_pow_cached(u32::from(MAX_PLACES));
    Self {
      places: MAX_PLACES,
      mantissa: round_div(&num, den, Rounding::HalfEven),
    }
    .normalize()
  }

  fn scaled_by(&self, exp: u8) -> Cow<'_, Integer> {
    if exp == 0 {
      Cow::Borrowed(&self.mantissa)
    } else {
      Cow::Owned(&self.mantissa * &Integer::ten_pow_cached(u32::from(exp)))
    }
  }

  /// The same value with the fewest places.
  #[must_use]
  pub fn normalize(&self) -> Self {
    if self.is_zero() {
      return Self::default();
    }
    let (mantissa, stripped) = self.mantissa.strip_ten_powers(self.places);
    Self {
      places: self.places - stripped,
      mantissa,
    }
  }

  /// `roundTo`: rescale to `places`, rounding half to even when dropping
  /// places.
  #[must_use]
  pub fn round_to(&self, places: u8) -> Self {
    self.round_with(Rounding::HalfEven, places)
  }

  /// `roundTo'` with the given rounding.
  #[must_use]
  pub fn round_with(&self, mode: Rounding, places: u8) -> Self {
    if self.is_zero() {
      return Self {
        places,
        mantissa: Integer::ZERO,
      };
    }
    let mantissa = match places.cmp(&self.places) {
      Ordering::Equal => self.mantissa.clone(),
      Ordering::Greater => self.scaled_cow(places).into_owned(),
      Ordering::Less => round_div(
        &self.mantissa,
        &Integer::ten_pow_cached(u32::from(self.places - places)),
        mode,
      ),
    };
    Self { places, mantissa }
  }

  /// Pact's rendering: a whole value prints with `.0`.
  #[must_use]
  pub fn to_pact_string(&self) -> String {
    let whole = self.round_to(0);
    if whole == *self {
      format!("{whole}.0")
    } else {
      self.to_string()
    }
  }
}

/// `num / den` for positive `den`, rounded as asked.
fn round_div(num: &Integer, den: &Integer, mode: Rounding) -> Integer {
  let Some((q, r)) = num.quot_rem(den) else {
    return Integer::ZERO;
  };
  if r.is_zero() {
    return q;
  }
  let away = || &q + &Integer::from(i64::from(num.signum()));
  match mode {
    Rounding::Truncate => q,
    Rounding::Floor => {
      if num.signum() < 0 {
        away()
      } else {
        q
      }
    },
    Rounding::Ceiling => {
      if num.signum() > 0 {
        away()
      } else {
        q
      }
    },
    Rounding::HalfEven => match r.cmp_double_abs(den) {
      Ordering::Less => q,
      Ordering::Greater => away(),
      Ordering::Equal => {
        if q.is_even() {
          q
        } else {
          away()
        }
      },
    },
  }
}

impl PartialEq for Decimal {
  fn eq(&self, other: &Self) -> bool {
    self.cmp(other) == Ordering::Equal
  }
}

impl Eq for Decimal {}

impl Ord for Decimal {
  fn cmp(&self, other: &Self) -> Ordering {
    let (_, a, b) = self.align_cow(other);
    a.as_ref().cmp(b.as_ref())
  }
}

impl PartialOrd for Decimal {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

/// `Data.Decimal`'s `show`.
impl fmt::Display for Decimal {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let digits = self.mantissa.abs().to_string();
    let sign = if self.mantissa.signum() < 0 { "-" } else { "" };
    if self.places == 0 {
      return write!(f, "{sign}{digits}");
    }
    let places = usize::from(self.places);
    let padded = format!("{}{digits}", "0".repeat((places + 1).saturating_sub(digits.len())));
    let split = digits.len().saturating_sub(places).max(1);
    let (whole, frac) = padded.split_at(split);
    write!(f, "{sign}{whole}.{frac}")
  }
}

impl fmt::Debug for Decimal {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{self} ({} places)", self.places)
  }
}

#[cfg(test)]
mod tests {
  use super::{Decimal, Rounding};

  fn dec(s: &str) -> Decimal {
    Decimal::parse(s).expect(s)
  }

  /// Expected values come from the reference REPL.
  #[test]
  fn arithmetic_matches_the_reference() {
    assert_eq!(dec("1.5").add(&dec("2.25")).to_pact_string(), "3.75");
    assert_eq!(dec("0.000").add(&dec("1.5")).places(), 1);
    assert_eq!(dec("0.000").sub(&dec("1.5")).to_pact_string(), "-1.5");
    assert_eq!(dec("0.1").mul(&dec("0.2")).to_pact_string(), "0.02");
    assert_eq!(dec("2.50").mul(&dec("2.0")).to_pact_string(), "5.0");
    let third = dec("1.0").div(&dec("3.0")).expect("nonzero");
    assert_eq!(third.to_pact_string(), format!("0.{}", "3".repeat(255)));
    let two_thirds = dec("2.0").div(&dec("3.0")).expect("nonzero");
    assert_eq!(two_thirds.to_pact_string(), format!("0.{}7", "6".repeat(254)));
    let tiny = format!("0.{}1", "0".repeat(35));
    assert_eq!(
      dec(&tiny).mul(&dec(&tiny)).to_pact_string(),
      format!("0.{}1", "0".repeat(71))
    );
    assert_eq!(dec("1.0").mul(&dec("0")).to_pact_string(), "0.0");
  }

  #[test]
  fn rounding_matches_the_reference() {
    let int = |d: Decimal, mode| d.round_with(mode, 0).to_string();
    assert_eq!(int(dec("2.5"), Rounding::HalfEven), "2");
    assert_eq!(int(dec("3.5"), Rounding::HalfEven), "4");
    assert_eq!(int(dec("-2.5"), Rounding::HalfEven), "-2");
    assert_eq!(int(dec("-1.5"), Rounding::Floor), "-2");
    assert_eq!(
      dec("1.23456").round_with(Rounding::HalfEven, 2).to_pact_string(),
      "1.23"
    );
    assert_eq!(dec("1.2").round_with(Rounding::Ceiling, 0).to_pact_string(), "2.0");
  }

  #[test]
  fn equality_compares_values() {
    assert_eq!(dec("1.0"), dec("1.00"));
    assert!(dec("-0.5") < dec("0.25"));
    assert_eq!(dec("0.05").to_string(), "0.05");
    assert_eq!(dec("-12.340").to_string(), "-12.340");
  }
}

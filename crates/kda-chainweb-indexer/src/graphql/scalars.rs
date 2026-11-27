//! The reference's custom scalars. Its `BigInt` and `Decimal` have no
//! serializer, so each field writes whatever its builder produced: a JSON
//! number for some fields, a string for others. Each value here carries
//! the form its field has in the reference. `DateTime` is ISO 8601 in UTC
//! with milliseconds, as JavaScript's `toISOString` writes it.
//!
//! A number past 64 bits, which JSON readers take as a double anyway, is
//! written as the double nearest its exact decimal text; nothing here is
//! computed in floating point.

use async_graphql::{InputValueError, InputValueResult, Number, Scalar, ScalarType, Value};
use kda_pact_value::Time;

/// A whole number as a JSON number.
pub(crate) fn number(n: impl Into<i128>) -> Value {
  let n: i128 = n.into();
  if let Ok(i) = i64::try_from(n) {
    return Value::Number(Number::from(i));
  }
  if let Ok(u) = u64::try_from(n) {
    return Value::Number(Number::from(u));
  }
  nearest(&n.to_string())
}

/// Exact decimal text as the JSON number nearest it.
pub(crate) fn nearest(text: &str) -> Value {
  text
    .parse::<f64>()
    .ok()
    .and_then(Number::from_f64)
    .map_or(Value::Null, Value::Number)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BigInt(pub(crate) Value);

#[Scalar(name = "BigInt")]
impl ScalarType for BigInt {
  fn parse(value: Value) -> InputValueResult<Self> {
    match value {
      Value::Number(_) | Value::String(_) => Ok(Self(value)),
      other => Err(InputValueError::expected_type(other)),
    }
  }

  fn to_value(&self) -> Value {
    self.0.clone()
  }
}

impl BigInt {
  pub(crate) fn number(n: impl Into<i128>) -> Self {
    Self(number(n))
  }

  pub(crate) fn text(s: impl Into<String>) -> Self {
    Self(Value::String(s.into()))
  }
}

/// The reference's description: floats of 0 or more.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Decimal(pub(crate) Value);

#[Scalar(name = "Decimal")]
impl ScalarType for Decimal {
  fn parse(value: Value) -> InputValueResult<Self> {
    match value {
      Value::Number(_) | Value::String(_) => Ok(Self(value)),
      other => Err(InputValueError::expected_type(other)),
    }
  }

  fn to_value(&self) -> Value {
    self.0.clone()
  }
}

impl Decimal {
  pub(crate) fn text(s: impl Into<String>) -> Self {
    Self(Value::String(s.into()))
  }

  pub(crate) fn nearest(s: &str) -> Self {
    Self(nearest(s))
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DateTime(pub(crate) String);

#[Scalar(name = "DateTime")]
impl ScalarType for DateTime {
  fn parse(value: Value) -> InputValueResult<Self> {
    match value {
      Value::String(s) => Ok(Self(s)),
      other => Err(InputValueError::expected_type(other)),
    }
  }

  fn to_value(&self) -> Value {
    Value::String(self.0.clone())
  }
}

impl DateTime {
  /// From microseconds since the POSIX epoch, truncated to milliseconds.
  pub(crate) fn micros(micros: i64) -> Self {
    let millis = micros.div_euclid(1000).rem_euclid(1000);
    let whole = Time::from_posix_micros(micros - micros.rem_euclid(1_000_000));
    Self(format!("{}.{millis:03}Z", whole.format("%Y-%m-%dT%H:%M:%S")))
  }

  pub(crate) fn seconds(seconds: i64) -> Self {
    Self::micros(seconds.saturating_mul(1_000_000))
  }
}

/// Pact decimal text with exactly `places` digits after the point, as
/// Postgres writes a `NUMERIC(20, 10)`.
pub(crate) fn fixed(text: &str, places: u8) -> String {
  let Some(d) = kda_pact_num::Decimal::parse(text) else {
    return text.to_owned();
  };
  let d = d.round_to(places);
  let digits = d.mantissa().abs().to_string();
  let sign = if d.mantissa().signum() < 0 { "-" } else { "" };
  let scale = usize::from(d.places());
  let pad = usize::from(places) - scale.min(usize::from(places));
  let digits = format!("{digits}{}", "0".repeat(pad));
  let at = digits.len().saturating_sub(usize::from(places));
  let (whole, frac) = if at == 0 {
    (
      "0".to_owned(),
      format!("{}{digits}", "0".repeat(usize::from(places) - digits.len())),
    )
  } else {
    (digits[..at].to_owned(), digits[at..].to_owned())
  };
  if places == 0 {
    format!("{sign}{whole}")
  } else {
    format!("{sign}{whole}.{frac}")
  }
}

/// Pact decimal text without an exponent, as decimal.js's `toFixed()`
/// writes it.
pub(crate) fn plain(text: &str) -> String {
  kda_pact_num::Decimal::parse(text).map_or_else(|| text.to_owned(), |d| d.normalize().to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn forms() {
    assert_eq!(DateTime::micros(1_700_000_000_123_456).0, "2023-11-14T22:13:20.123Z");
    assert_eq!(DateTime::seconds(0).0, "1970-01-01T00:00:00.000Z");
    assert_eq!(fixed("0.00001234", 10), "0.0000123400");
    assert_eq!(fixed("12.34", 10), "12.3400000000");
    assert_eq!(fixed("0.0", 10), "0.0000000000");
    assert_eq!(plain("0.00000001"), "0.00000001");
    assert_eq!(plain("1.0"), "1");
    assert_eq!(number(5u64), Value::Number(Number::from(5)));
  }
}

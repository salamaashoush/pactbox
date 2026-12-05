//! JavaScript values as plain data, and the errors the bindings throw.

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_num::Integer;
use kda_pact_value::json::Json;

/// A JavaScript value. `Number` is for host quantities (milliseconds,
/// steps, gas limits, statuses), never for a Pact value; Pact integers are
/// `BigInt`s.
#[derive(Clone, Debug, PartialEq)]
pub enum Js {
  Undefined,
  Null,
  Bool(bool),
  Number(f64),
  BigInt(Integer),
  String(String),
  Array(Vec<Js>),
  /// Own enumerable properties, in insertion order.
  Object(Vec<(String, Js)>),
}

/// Which kind of failure an error is; the TypeScript layer maps each to
/// its error class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorTag {
  /// The node refused the command before running it.
  CommandRefused,
  /// Any other status from a node.
  HttpError,
  /// Still refused for rate after every attempt.
  Throttled,
  /// The request could not be sent or answered.
  NetworkError,
  /// No result before the deadline.
  Timeout,
  /// A signature that does not verify.
  SignatureError,
  /// A wallet's refusal or failure.
  WalletError,
  /// An argument that is not what the binding takes.
  ValueError,
  /// A command ran and failed, in a helper that returns its value.
  PactFailure,
  /// A toolchain operation (project, deploy, local network, codegen) failed.
  ToolchainError,
}

impl ErrorTag {
  #[must_use]
  pub fn as_str(self) -> &'static str {
    match self {
      Self::CommandRefused => "CommandRefused",
      Self::HttpError => "HttpError",
      Self::Throttled => "Throttled",
      Self::NetworkError => "NetworkError",
      Self::Timeout => "Timeout",
      Self::SignatureError => "SignatureError",
      Self::WalletError => "WalletError",
      Self::ValueError => "ValueError",
      Self::PactFailure => "PactFailure",
      Self::ToolchainError => "ToolchainError",
    }
  }
}

/// A thrown `Error` with a `tag` and the fields beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct BindingError {
  pub tag: ErrorTag,
  pub message: String,
  pub fields: Vec<(String, Js)>,
}

impl BindingError {
  #[must_use]
  pub fn new(tag: ErrorTag, message: impl Into<String>) -> Self {
    Self {
      tag,
      message: message.into(),
      fields: Vec::new(),
    }
  }

  #[must_use]
  pub fn value(message: impl Into<String>) -> Self {
    Self::new(ErrorTag::ValueError, message)
  }

  #[must_use]
  pub fn toolchain(message: impl Into<String>) -> Self {
    Self::new(ErrorTag::ToolchainError, message)
  }

  #[must_use]
  pub fn with(mut self, key: &str, value: Js) -> Self {
    self.fields.push((key.to_owned(), value));
    self
  }
}

impl fmt::Display for BindingError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}: {}", self.tag.as_str(), self.message)
  }
}

impl std::error::Error for BindingError {}

pub(crate) type Result<T> = std::result::Result<T, BindingError>;

/// Bridges infallible (`T`) and fallible (`Result<T, BindingError>`) binding
/// implementations into one `Result` for the wasm and napi adapter macros.
pub trait IntoBindingResult<T> {
  /// # Errors
  ///
  /// The binding's error, when the implementation is fallible.
  fn into_binding_result(self) -> std::result::Result<T, BindingError>;
}

impl<T> IntoBindingResult<T> for T {
  fn into_binding_result(self) -> std::result::Result<T, BindingError> {
    Ok(self)
  }
}

impl<T> IntoBindingResult<T> for std::result::Result<T, BindingError> {
  fn into_binding_result(self) -> std::result::Result<T, BindingError> {
    self
  }
}

impl Js {
  #[must_use]
  pub fn object<K: Into<String>>(fields: impl IntoIterator<Item = (K, Js)>) -> Self {
    Self::Object(fields.into_iter().map(|(k, v)| (k.into(), v)).collect())
  }

  #[must_use]
  pub fn string(s: impl Into<String>) -> Self {
    Self::String(s.into())
  }

  #[must_use]
  pub fn optional_string(s: Option<impl Into<String>>) -> Self {
    s.map_or(Self::Null, |s| Self::String(s.into()))
  }

  /// A whole count as a JavaScript number; counts here stay far below
  /// 2^53.
  #[must_use]
  pub fn count(n: u64) -> Self {
    Self::Number(double(n))
  }

  #[must_use]
  pub fn get(&self, key: &str) -> &Js {
    match self {
      Self::Object(fields) => fields.iter().find(|(k, _)| k == key).map_or(&Js::Undefined, |(_, v)| v),
      _ => &Js::Undefined,
    }
  }

  #[must_use]
  pub fn is_nullish(&self) -> bool {
    matches!(self, Self::Undefined | Self::Null)
  }

  #[must_use]
  pub fn as_str(&self) -> Option<&str> {
    match self {
      Self::String(s) => Some(s),
      _ => None,
    }
  }

  /// A string argument.
  pub(crate) fn text(&self, path: &str) -> Result<&str> {
    self
      .as_str()
      .ok_or_else(|| BindingError::value(format!("{path}: expected a string")))
  }

  /// A boolean argument.
  pub(crate) fn boolean(&self, path: &str) -> Result<bool> {
    match self {
      Self::Bool(b) => Ok(*b),
      _ => Err(BindingError::value(format!("{path}: expected a boolean"))),
    }
  }

  /// A string field, absent as `None`.
  pub(crate) fn optional_text(&self, key: &str, path: &str) -> Result<Option<&str>> {
    match self.get(key) {
      v if v.is_nullish() => Ok(None),
      v => v.text(&format!("{path}.{key}")).map(Some),
    }
  }

  /// An array argument; absent is empty.
  pub(crate) fn items(&self, path: &str) -> Result<&[Js]> {
    match self {
      Self::Array(items) => Ok(items),
      v if v.is_nullish() => Ok(&[]),
      _ => Err(BindingError::value(format!("{path}: expected an array"))),
    }
  }

  /// A whole, non-negative count: a safe-integer number or a bigint.
  pub(crate) fn whole(&self, path: &str) -> Result<Option<u64>> {
    let bad = || BindingError::value(format!("{path}: expected a whole number"));
    match self {
      v if v.is_nullish() => Ok(None),
      Self::BigInt(i) => u64::try_from(&i.to_big()).map(Some).map_err(|_| bad()),
      Self::Number(n) => whole_number(*n).filter(|v| *v <= MAX_SAFE).map(Some).ok_or_else(bad),
      _ => Err(bad()),
    }
  }

  /// A record of strings, such as a network's namespace bindings.
  pub(crate) fn strings(&self, path: &str) -> Result<BTreeMap<String, String>> {
    match self {
      v if v.is_nullish() => Ok(BTreeMap::new()),
      Self::Object(fields) => fields
        .iter()
        .map(|(k, v)| Ok((k.clone(), v.text(&format!("{path}.{k}"))?.to_owned())))
        .collect(),
      _ => Err(BindingError::value(format!("{path}: expected an object of strings"))),
    }
  }

  /// JSON that is not a Pact value (a node's cut, a block's metadata), as
  /// JavaScript reads it: numbers as numbers.
  #[must_use]
  pub fn from_plain_json(json: &Json) -> Self {
    match json {
      Json::Null => Self::Null,
      Json::Bool(b) => Self::Bool(*b),
      Json::Number(n) => parse_plain_number(n).map_or_else(|| Self::String(n.clone()), Self::Number),
      Json::String(s) => Self::String(s.clone()),
      Json::Array(items) => Self::Array(items.iter().map(Self::from_plain_json).collect()),
      Json::Object(members) => Self::Object(
        members
          .iter()
          .map(|(k, v)| (k.clone(), Self::from_plain_json(v)))
          .collect(),
      ),
    }
  }
}

mod plain_number {
  #![expect(
    clippy::float_arithmetic,
    reason = "plain JSON metadata becomes a JS double here, off every consensus path; `str::parse::<f64>` would link dec2flt, 14 KB of the runtime wasm's gzip budget"
  )]

  use super::double;

  /// Parses a JSON number (signed integer or decimal float with optional
  /// exponent) into an `f64` without pulling `core::num::dec2flt` into the
  /// WASM bundle.
  pub(super) fn parse_plain_number(text: &str) -> Option<f64> {
    if let Ok(u) = text.parse::<u64>() {
      return Some(double(u));
    }
    if let Ok(i) = text.parse::<i64>() {
      return Some(-double(i.unsigned_abs()));
    }
    let bytes = text.as_bytes();
    let mut idx = 0usize;
    let neg = if bytes.first() == Some(&b'-') {
      idx += 1;
      true
    } else {
      false
    };
    let mut significand = 0.0_f64;
    let mut digits = 0usize;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
      significand = significand * 10.0 + f64::from(bytes[idx] - b'0');
      digits += 1;
      idx += 1;
    }
    let mut frac_exp = 0_i32;
    if bytes.get(idx) == Some(&b'.') {
      idx += 1;
      let frac_start = idx;
      while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        significand = significand * 10.0 + f64::from(bytes[idx] - b'0');
        digits += 1;
        frac_exp -= 1;
        idx += 1;
      }
      if idx == frac_start {
        return None;
      }
    }
    if digits == 0 {
      return None;
    }
    let mut exp = frac_exp;
    if matches!(bytes.get(idx), Some(b'e' | b'E')) {
      idx += 1;
      let exp_neg = match bytes.get(idx) {
        Some(b'-') => {
          idx += 1;
          true
        },
        Some(b'+') => {
          idx += 1;
          false
        },
        _ => false,
      };
      let exp_start = idx;
      let mut exp_val = 0_i32;
      while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        exp_val = exp_val.saturating_mul(10).saturating_add(i32::from(bytes[idx] - b'0'));
        idx += 1;
      }
      if idx == exp_start {
        return None;
      }
      exp = exp.saturating_add(if exp_neg { -exp_val } else { exp_val });
    }
    if idx != bytes.len() {
      return None;
    }
    let scaled = apply_pow10(significand, exp);
    if !scaled.is_finite() {
      return None;
    }
    Some(if neg { -scaled } else { scaled })
  }

  fn apply_pow10(mut value: f64, exp: i32) -> f64 {
    if value == 0.0 || exp == 0 {
      return value;
    }
    let mut power = exp.unsigned_abs();
    let mut factor = 10.0_f64;
    let mut acc = 1.0_f64;
    while power > 0 {
      if power & 1 == 1 {
        acc *= factor;
      }
      power >>= 1;
      if power > 0 {
        factor *= factor;
      }
    }
    if exp > 0 {
      value *= acc;
    } else {
      value /= acc;
    }
    value
  }
}

use plain_number::parse_plain_number;

/// `n` rounded once to the nearest double, as JavaScript reads an integer.
fn double(n: u64) -> f64 {
  let (high, low) = (n >> 32, n & 0xffff_ffff);
  let part = |p: u64| f64::from(u32::try_from(p).unwrap_or(u32::MAX));
  part(high).mul_add(4_294_967_296.0, part(low))
}

/// The value of `n` when it is a whole, non-negative number, read from its
/// bits: formatting or parsing a float would link both of the standard
/// library's float algorithms into the client's wasm.
pub(crate) fn whole_number(n: f64) -> Option<u64> {
  let bits = n.to_bits();
  let biased = (bits >> 52) & 0x7ff;
  let exponent = i64::try_from(biased).ok()? - 1075;
  let mantissa = bits & ((1 << 52) - 1);
  if bits >> 63 == 1 {
    return (bits << 1 == 0).then_some(0);
  }
  if biased == 0 {
    return (mantissa == 0).then_some(0);
  }
  let significand = mantissa | (1 << 52);
  if exponent >= 0 {
    significand
      .checked_shl(u32::try_from(exponent).ok()?)
      .filter(|v| v >> exponent == significand)
  } else {
    let shift = u32::try_from(-exponent).ok()?;
    if shift >= 64 || significand & ((1 << shift) - 1) != 0 {
      return None;
    }
    Some(significand >> shift)
  }
}

/// The largest integer a JavaScript number holds exactly.
const MAX_SAFE: u64 = (1 << 53) - 1;

#[cfg(test)]
mod tests {
  use kda_pact_value::json::Json;

  use super::{Js, whole_number};

  #[test]
  fn plain_json_parses_signed_and_decimal_numbers() {
    assert_eq!(Js::from_plain_json(&Json::Number("-42".to_owned())), Js::Number(-42.0));
    assert_eq!(Js::from_plain_json(&Json::Number("3.5".to_owned())), Js::Number(3.5));
    assert_eq!(
      Js::from_plain_json(&Json::Number("-0.25".to_owned())),
      Js::Number(-0.25)
    );
    assert_eq!(
      Js::from_plain_json(&Json::Number("1.5e2".to_owned())),
      Js::Number(150.0)
    );
  }

  #[test]
  fn whole_numbers_are_read_from_their_bits() {
    assert_eq!(whole_number(0.0), Some(0));
    assert_eq!(whole_number(-0.0), Some(0));
    assert_eq!(whole_number(1.0), Some(1));
    assert_eq!(whole_number(1_700_000_000_000.0), Some(1_700_000_000_000));
    assert_eq!(whole_number(9_007_199_254_740_991.0), Some(9_007_199_254_740_991));
    assert_eq!(whole_number(1.5), None);
    assert_eq!(whole_number(-1.0), None);
    assert_eq!(whole_number(f64::NAN), None);
    assert_eq!(whole_number(f64::INFINITY), None);
    assert_eq!(whole_number(1e300), None);
    for n in [0, 1, 255, 4_294_967_296, 9_007_199_254_740_991] {
      let Js::Number(f) = Js::count(n) else { panic!() };
      assert_eq!(whole_number(f), Some(n));
    }
  }
}

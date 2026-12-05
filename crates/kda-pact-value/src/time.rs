//! Pact's `time` values, with pact-time's arithmetic, formatting and parsing.

mod calendar;
mod format;
mod parse;

use kda_pact_num::{Decimal, Integer, Rounding};

/// A UTC instant with microsecond precision, the reference's `UTCTime`.
///
/// Stored as microseconds since the reference's own epoch so that
/// arithmetic overflows exactly where the reference's does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time {
  micros: i64,
}

/// `time`'s and the REPL's format: whole seconds, no fraction.
pub const ISO_FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SECOND;
/// 1970-01-01 as a Modified Julian Day.
const POSIX_EPOCH_DAY: i64 = 40_587;
const POSIX_EPOCH_MICROS: i64 = POSIX_EPOCH_DAY * MICROS_PER_DAY;
/// `succ (minBound `div` 2)` and `pred (maxBound `div` 2)` of pact-time's
/// microsecond `NominalDiffTime`.
const SAFE_MIN_MICROS: i64 = i64::MIN / 2 + 1;
const SAFE_MAX_MICROS: i64 = i64::MAX / 2 - 1;

impl Time {
  /// From microseconds since 1858-11-17T00:00:00Z (the Modified Julian Day
  /// epoch), the stored representation.
  #[must_use]
  pub fn from_micros(micros: i64) -> Self {
    Self { micros }
  }

  /// Microseconds since 1858-11-17T00:00:00Z.
  #[must_use]
  pub fn micros(self) -> i64 {
    self.micros
  }

  #[must_use]
  pub fn from_posix_micros(micros: i64) -> Self {
    Self {
      micros: micros.wrapping_add(POSIX_EPOCH_MICROS),
    }
  }

  #[must_use]
  pub fn posix_micros(self) -> i64 {
    self.micros.wrapping_sub(POSIX_EPOCH_MICROS)
  }

  /// Whether this time lies strictly inside the range pact-5 #12 checks
  /// times against (unless `DisableSafeTime`): half of the 64-bit
  /// microsecond range either side of the MJD epoch, short of its ends.
  #[must_use]
  pub fn is_safe(self) -> bool {
    self.micros > SAFE_MIN_MICROS && self.micros < SAFE_MAX_MICROS
  }

  /// Whether `seconds` is a duration pact-5 #12 lets `add-time` add: within
  /// the same bounds as [`Time::is_safe`].
  #[must_use]
  pub fn is_safe_delta(seconds: &Decimal) -> bool {
    let micros = seconds.mul(&Decimal::from_integer(Integer::from(MICROS_PER_SECOND)));
    micros > Decimal::from_integer(Integer::from(SAFE_MIN_MICROS))
      && micros < Decimal::from_integer(Integer::from(SAFE_MAX_MICROS))
  }

  /// `add-time`: the seconds are scaled to microseconds, rounded half to
  /// even, and added; both steps wrap at 64 bits as the reference's `Int64`
  /// does, so this never fails.
  #[must_use]
  pub fn add_seconds(self, seconds: &Decimal) -> Self {
    let micros = seconds
      .mul(&Decimal::from_integer(Integer::from(MICROS_PER_SECOND)))
      .round_with(Rounding::HalfEven, 0);
    Self {
      micros: self.micros.wrapping_add(micros.mantissa().wrapping_to_i64()),
    }
  }

  /// `diff-time`: `self - other` in seconds, as an exact, normalised decimal.
  #[must_use]
  pub fn diff_seconds(self, other: Time) -> Decimal {
    let micros = Decimal::from_integer(Integer::from(self.micros.wrapping_sub(other.micros)));
    micros
      .div(&Decimal::from_integer(Integer::from(MICROS_PER_SECOND)))
      .unwrap_or_default()
  }

  /// pact-time's `parseTime`: `None` where the reference fails.
  #[must_use]
  pub fn parse(format: &str, input: &str) -> Option<Self> {
    parse::parse(format, input)
  }

  /// pact-time's `formatTime`. Unknown codes are copied through.
  #[must_use]
  pub fn format(self, format: &str) -> String {
    format::format(self, format)
  }

  /// [`ISO_FORMAT`], the rendering of times in values.
  #[must_use]
  pub fn to_iso_string(self) -> String {
    self.format(ISO_FORMAT)
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_num::Decimal;

  use super::Time;

  fn t(s: &str) -> Time {
    Time::parse(super::ISO_FORMAT, s).unwrap()
  }

  fn d(s: &str) -> Decimal {
    Decimal::parse(s).unwrap()
  }

  #[test]
  fn epoch_matches_stored_bytes() {
    assert_eq!(t("2020-01-01T00:00:00Z").micros(), 5_084_553_600_000_000);
    assert_eq!(t("1970-01-01T00:00:00Z").posix_micros(), 0);
  }

  // Checked against pact 5.4.1.
  #[test]
  fn arithmetic() {
    let base = t("2020-01-01T00:00:00Z");
    assert_eq!(
      base.add_seconds(&d("9223372036854.775807")).to_iso_string(),
      "-290258-12-22T19:59:05Z"
    );
    assert_eq!(base.add_seconds(&d("0.0000005")).micros(), base.micros());
    assert_eq!(base.add_seconds(&d("0.0000015")).micros(), base.micros() + 2);
    assert_eq!(
      base.add_seconds(&d("-1.5")).format("%Y-%m-%dT%H:%M:%S%Q"),
      "2019-12-31T23:59:58.5"
    );
    assert_eq!(base.add_seconds(&d("1.5")).diff_seconds(base).to_string(), "1.5");
    assert_eq!(
      base.diff_seconds(base.add_seconds(&d("3600"))).to_pact_string(),
      "-3600.0"
    );
  }
}

//! pact-time's `parseTime`.
//!
//! The reference parser runs the rest of the format inside each
//! alternative, so a choice (`%Y` reading a signed number or four digits,
//! `%k` reading two characters or one) backtracks over everything after it.
//! `go` reproduces that by parsing the remaining format recursively from
//! each alternative. The input is matched as UTF-8 bytes.

use super::calendar::{
  day_of_year, from_monday_week, from_ordinal_date, from_sunday_week, from_week_date, is_leap_year,
};
use super::format::{DATE_FMT, DATE_TIME_FMT, MONTHS, TIME_FMT, TIME12_FMT, WEEK_DAYS};
use super::{MICROS_PER_DAY, MICROS_PER_SECOND, Time};

#[derive(Clone, Copy)]
struct State {
  century: i64,
  century_year: i64,
  month: i64,
  week: i64,
  day_of_month: i64,
  day_of_year: i64,
  day_of_week: i64,
  hour: i64,
  minute: i64,
  second: i64,
  frac_micros: i64,
  posix_micros: i64,
  zone_minutes: i64,
  flags: u16,
}

/// The reference's `TimeFlag` bit set.
const POST_MERIDIEM: u16 = 1;
const TWELVE_HOUR: u16 = 1 << 1;
const HAS_CENTURY: u16 = 1 << 2;
const POSIX: u16 = 1 << 3;
const ORDINAL_DATE: u16 = 1 << 4;
const GREGORIAN: u16 = 1 << 5;
const WEEK_DATE: u16 = 1 << 6;
const SUNDAY_WEEK: u16 = 1 << 7;
const MONDAY_WEEK: u16 = 1 << 8;

impl State {
  fn has(&self, flag: u16) -> bool {
    self.flags & flag != 0
  }

  fn with(mut self, flag: u16, on: bool) -> Self {
    if on {
      self.flags |= flag;
    } else {
      self.flags &= !flag;
    }
    self
  }
}

const UNIX_EPOCH: State = State {
  century: 19,
  century_year: 70,
  month: 1,
  week: 1,
  day_of_month: 1,
  day_of_year: 1,
  day_of_week: 4,
  hour: 0,
  minute: 0,
  second: 0,
  frac_micros: 0,
  posix_micros: 0,
  zone_minutes: 0,
  flags: 0,
};

/// attoparsec's `Char8.isSpace`, used for the format and the input.
fn is_space_byte(b: u8) -> bool {
  b == b' ' || (b'\t'..=b'\r').contains(&b)
}

/// `Data.Char.isSpace` on a byte read as Latin-1.
fn is_latin1_space(b: u8) -> bool {
  is_space_byte(b) || b == 0xa0
}

/// `decimal`: one or more ASCII digits, wrapping like `Int`.
fn decimal(input: &[u8], pos: usize) -> Option<(usize, i64)> {
  let digits = input.get(pos..)?.iter().take_while(|b| b.is_ascii_digit()).count();
  if digits == 0 {
    return None;
  }
  let n = input[pos..pos + digits]
    .iter()
    .fold(0i64, |n, d| n.wrapping_mul(10).wrapping_add(i64::from(d - b'0')));
  Some((pos + digits, n))
}

fn negative_decimal(input: &[u8], pos: usize) -> Option<(usize, i64)> {
  if input.get(pos) == Some(&b'-') {
    decimal(input, pos + 1).map(|(p, n)| (p, n.wrapping_neg()))
  } else {
    decimal(input, pos)
  }
}

/// `dec0 n`: exactly `n` bytes, of which a leading run of digits is the
/// value; whatever follows the digits inside the `n` bytes is ignored.
fn dec0(input: &[u8], pos: usize, n: usize) -> Option<(usize, i64)> {
  let field = input.get(pos..pos + n)?;
  decimal(field, 0).map(|(_, v)| (pos + n, v))
}

/// `dec_ n`: like `dec0` after dropping leading spaces inside the field.
fn dec_(input: &[u8], pos: usize, n: usize) -> Option<(usize, i64)> {
  let field = input.get(pos..pos + n)?;
  let skip = field.iter().take_while(|b| is_latin1_space(**b)).count();
  decimal(field, skip).map(|(_, v)| (pos + n, v))
}

/// Fractional seconds: every digit is consumed, the first seven are read
/// (padded with zeros) and rounded half up to microseconds.
fn micro(input: &[u8], pos: usize) -> Option<(usize, i64)> {
  let digits = input.get(pos..)?.iter().take_while(|b| b.is_ascii_digit()).count();
  if digits == 0 {
    return None;
  }
  let first7: i64 = input[pos..pos + digits]
    .iter()
    .chain(std::iter::repeat(&b'0'))
    .take(7)
    .fold(0, |n, d| n * 10 + i64::from(d - b'0'));
  Some((pos + digits, (first7 + 5).div_euclid(10)))
}

fn literal(input: &[u8], pos: usize, bytes: &[u8]) -> Option<usize> {
  input.get(pos..)?.starts_with(bytes).then_some(pos + bytes.len())
}

/// `stringCI`: each character matches its lower or upper case form.
fn string_ci(input: &[u8], mut pos: usize, s: &str) -> Option<usize> {
  let mut buf = [0u8; 4];
  for c in s.chars() {
    let lower = c.to_ascii_lowercase();
    let upper = c.to_ascii_uppercase();
    pos = literal(input, pos, lower.encode_utf8(&mut buf).as_bytes())
      .or_else(|| literal(input, pos, upper.encode_utf8(&mut buf).as_bytes()))?;
  }
  Some(pos)
}

/// `indexOfCI`: the first name that matches.
fn index_of_ci<'a>(input: &[u8], pos: usize, names: impl Iterator<Item = &'a str>) -> Option<(usize, i64)> {
  names
    .zip(0..)
    .find_map(|(name, i)| string_ci(input, pos, name).map(|p| (p, i)))
}

fn tz_offset(input: &[u8], pos: usize) -> Option<(usize, i64)> {
  let negative = match input.get(pos)? {
    b'+' => false,
    b'-' => true,
    _ => return None,
  };
  let (pos, h) = dec0(input, pos + 1, 2)?;
  let pos = literal(input, pos, b":").unwrap_or(pos);
  let (pos, m) = dec0(input, pos, 2)?;
  let minutes = h.wrapping_mul(60).wrapping_add(m);
  Some((pos, if negative { minutes.wrapping_neg() } else { minutes }))
}

/// Zone names in the reference's order; the first match wins, so `ZULU`
/// precedes `Z` and `UT1` precedes `UTC`.
const ZONES: &[(&str, i64)] = &[
  ("TAI", 0),
  ("UT1", 0),
  ("ZULU", 0),
  ("Z", 0),
  ("YST", -9 * 60),
  ("YDT", -8 * 60),
  ("WST", 8 * 60),
  ("WETDST", 60),
  ("WET", 0),
  ("WDT", 9 * 60),
  ("WAT", -60),
  ("WAST", 7 * 60),
  ("WADT", 8 * 60),
  ("UTC", 0),
  ("UT", 0),
  ("TFT", 5 * 60),
  ("SWT", 60),
  ("SST", 2 * 60),
  ("SET", 60),
  ("SCT", 4 * 60),
  ("SAST", 9 * 60 + 30),
  ("SADT", 10 * 60 + 30),
  ("RET", 4 * 60),
  ("PST", -8 * 60),
  ("PDT", -7 * 60),
  ("NZT", 12 * 60),
  ("NZST", 12 * 60),
  ("NZDT", 13 * 60),
  ("NT", -11 * 60),
  ("NST", -(3 * 60 + 30)),
  ("NOR", 60),
  ("NFT", -(3 * 60 + 30)),
  ("NDT", -(2 * 60 + 30)),
  ("MVT", 5 * 60),
  ("MUT", 4 * 60),
  ("MT", 8 * 60 + 30),
  ("MST", -7 * 60),
  ("MMT", 6 * 60 + 30),
  ("MHT", 9 * 60),
  ("MEZ", 60),
  ("MEWT", 60),
  ("METDST", 2 * 60),
  ("MET", 60),
  ("MEST", 2 * 60),
  ("MDT", -6 * 60),
  ("MAWT", 6 * 60),
  ("MART", -(9 * 60 + 30)),
  ("LIGT", 10 * 60),
  ("KST", 9 * 60),
  ("JT", 7 * 60 + 30),
  ("JST", 9 * 60),
  ("IT", 3 * 60 + 30),
  ("IST", 2 * 60),
  ("IRT", 3 * 60 + 30),
  ("IOT", 5 * 60),
  ("IDLW", -12 * 60),
  ("IDLE", 12 * 60),
  ("HST", -10 * 60),
  ("HMT", 3 * 60),
  ("HDT", -9 * 60),
  ("GST", 10 * 60),
  ("GMT", 0),
  ("FWT", 2 * 60),
  ("FST", 60),
  ("FNT", -2 * 60),
  ("FNST", -60),
  ("EST", -5 * 60),
  ("EETDST", 3 * 60),
  ("EET", 2 * 60),
  ("EDT", -4 * 60),
  ("EAT", 3 * 60),
  ("EAST", 10 * 60),
  ("DNT", 60),
  ("CXT", 7 * 60),
  ("CST", -6 * 60),
  ("CETDST", 2 * 60),
  ("CET", 60),
  ("CEST", 2 * 60),
  ("CDT", -5 * 60),
  ("CCT", 8 * 60),
  ("CAT", -10 * 60),
  ("CAST", 9 * 60 + 30),
  ("CADT", 10 * 60 + 30),
  ("BT", 3 * 60),
  ("BST", 60),
  ("BRT", -3 * 60),
  ("BRST", -2 * 60),
  ("BDST", 2 * 60),
  ("AWT", -3 * 60),
  ("AWST", 8 * 60),
  ("AWSST", 9 * 60),
  ("AST", -4 * 60),
  ("ALMT", 6 * 60),
  ("ALMST", 7 * 60),
  ("AKST", -9 * 60),
  ("AKDT", -8 * 60),
  ("AHST", -10 * 60),
  ("AFT", 4 * 60 + 30),
  ("AEST", 10 * 60),
  ("AESST", 11 * 60),
  ("ADT", -3 * 60),
  ("ACT", -5 * 60),
  ("ACST", -4 * 60),
  ("ACSST", 10 * 60 + 30),
];

fn zone_name(input: &[u8], pos: usize) -> Option<(usize, i64)> {
  ZONES
    .iter()
    .find_map(|(name, minutes)| literal(input, pos, name.as_bytes()).map(|p| (p, *minutes)))
}

fn go(spec: &[char], input: &[u8], pos: usize, st: State) -> Option<(usize, State)> {
  let Some((&c, rest)) = spec.split_first() else {
    return Some((pos, st));
  };
  if c == '%'
    && let Some((&code, rest)) = rest.split_first()
  {
    return directive(code, rest, input, pos, st);
  }
  if u8::try_from(c).is_ok_and(is_space_byte) {
    let pos = pos + input[pos..].iter().take_while(|b| is_space_byte(**b)).count();
    let rest_start = spec.iter().position(|c| !u8::try_from(*c).is_ok_and(is_space_byte));
    return go(rest_start.map_or(&[], |i| &spec[i..]), input, pos, st);
  }
  let mut buf = [0u8; 4];
  let pos = literal(input, pos, c.encode_utf8(&mut buf).as_bytes())?;
  go(rest, input, pos, st)
}

fn expand(prefix: &str, rest: &[char]) -> Vec<char> {
  prefix.chars().chain(rest.iter().copied()).collect()
}

fn directive(code: char, rest: &[char], input: &[u8], pos: usize, mut st: State) -> Option<(usize, State)> {
  let then = |pos: usize, st: State| go(rest, input, pos, st);
  match code {
    'c' => go(&expand(DATE_TIME_FMT, rest), input, pos, st),
    'r' => go(&expand(TIME12_FMT, rest), input, pos, st),
    'X' => go(&expand(TIME_FMT, rest), input, pos, st),
    'x' => go(&expand(DATE_FMT, rest), input, pos, st),
    'R' => go(&expand("%H:%M", rest), input, pos, st),
    'T' => go(&expand("%H:%M:%S", rest), input, pos, st),
    'D' => go(&expand("%m/%d/%y", rest), input, pos, st),
    'F' => go(&expand("%Y-%m-%d", rest), input, pos, st),
    'P' | 'p' => {
      let (pos, pm) = string_ci(input, pos, "AM")
        .map(|p| (p, false))
        .or_else(|| string_ci(input, pos, "PM").map(|p| (p, true)))?;
      st = st.with(POST_MERIDIEM, pm);
      st = st.with(TWELVE_HOUR, true);
      then(pos, st)
    },
    'H' | 'I' => {
      let (pos, h) = dec0(input, pos, 2)?;
      st = st.with(TWELVE_HOUR, code == 'I');
      st.hour = h;
      then(pos, st)
    },
    'k' | 'l' => {
      let twelve = code == 'l';
      [2, 1].into_iter().find_map(|width| {
        let (pos, h) = dec_(input, pos, width)?;
        then(pos, State { hour: h, ..st }.with(TWELVE_HOUR, twelve))
      })
    },
    'M' => {
      let (pos, m) = dec0(input, pos, 2)?;
      st.minute = m;
      then(pos, st)
    },
    'S' => {
      let (pos, s) = dec0(input, pos, 2)?;
      st.second = s;
      then(pos, st)
    },
    'q' | 'v' => {
      let (pos, us) = micro(input, pos)?;
      st.frac_micros = us;
      then(pos, st)
    },
    'Q' => {
      let (pos, us) = literal(input, pos, b".")
        .and_then(|p| micro(input, p))
        .unwrap_or((pos, 0));
      st.frac_micros = us;
      then(pos, st)
    },
    'z' | 'N' => {
      let (pos, m) = tz_offset(input, pos)?;
      st.zone_minutes = m;
      then(pos, st)
    },
    'Z' => {
      let (pos, m) = tz_offset(input, pos).or_else(|| zone_name(input, pos))?;
      st.zone_minutes = m;
      then(pos, st)
    },
    's' => {
      let (pos, s) = negative_decimal(input, pos)?;
      st.posix_micros = s.wrapping_mul(MICROS_PER_SECOND);
      st = st.with(POSIX, true);
      then(pos, st)
    },
    '-' | '_' | '0' => go(&expand("%", rest), input, pos, st),
    '%' => then(literal(input, pos, b"%")?, st),
    _ => date_directive(code, rest, input, pos, st),
  }
}

/// The directives that read a date: year, month, day, week or weekday.
fn date_directive(code: char, rest: &[char], input: &[u8], pos: usize, mut st: State) -> Option<(usize, State)> {
  let then = |pos: usize, st: State| go(rest, input, pos, st);
  match code {
    'Y' => full_year(rest, input, pos, st),
    'G' => {
      st = st.with(WEEK_DATE, true);
      full_year(rest, input, pos, st)
    },
    'y' | 'g' => {
      let (pos, y) = dec0(input, pos, 2)?;
      st = st.with(WEEK_DATE, st.has(WEEK_DATE) || code == 'g');
      st.century_year = y;
      then(pos, st)
    },
    'C' | 'f' => {
      let (pos, c) = dec0(input, pos, 2)?;
      st = st.with(WEEK_DATE, st.has(WEEK_DATE) || code == 'f');
      st.century = c;
      st = st.with(HAS_CENTURY, true);
      then(pos, st)
    },
    'B' | 'b' | 'h' => {
      let (pos, i) = if code == 'B' {
        index_of_ci(input, pos, MONTHS.iter().map(|m| m.0))?
      } else {
        index_of_ci(input, pos, MONTHS.iter().map(|m| m.1))?
      };
      st = st.with(GREGORIAN, true);
      st.month = i + 1;
      then(pos, st)
    },
    'm' => {
      let (pos, m) = dec0(input, pos, 2)?;
      st = st.with(GREGORIAN, true);
      st.month = m;
      then(pos, st)
    },
    'd' => {
      let (pos, d) = dec0(input, pos, 2)?;
      st = st.with(GREGORIAN, true);
      st.day_of_month = d;
      then(pos, st)
    },
    'e' => [2, 1].into_iter().find_map(|width| {
      let (pos, d) = dec_(input, pos, width)?;
      then(pos, State { day_of_month: d, ..st }.with(GREGORIAN, true))
    }),
    'j' => {
      let (pos, d) = dec0(input, pos, 3)?;
      st.day_of_year = d;
      st = st.with(ORDINAL_DATE, true);
      then(pos, st)
    },
    'V' | 'U' | 'W' => {
      let flag = match code {
        'V' => WEEK_DATE,
        'U' => SUNDAY_WEEK,
        _ => MONDAY_WEEK,
      };
      st = st.with(flag, true);
      let (pos, w) = dec0(input, pos, 2)?;
      st.week = w;
      then(pos, st)
    },
    'w' | 'u' => {
      let (pos, d) = dec0(input, pos, 1)?;
      st.day_of_week = d;
      then(pos, st)
    },
    'A' | 'a' => {
      let (pos, d) = if code == 'A' {
        index_of_ci(input, pos, WEEK_DAYS.iter().map(|d| d.0))?
      } else {
        index_of_ci(input, pos, WEEK_DAYS.iter().map(|d| d.1))?
      };
      st.day_of_week = d;
      then(pos, st)
    },
    _ => None,
  }
}

/// `%Y`: a signed number of any length, or failing that (here or anywhere
/// later in the format) exactly four digits.
fn full_year(rest: &[char], input: &[u8], pos: usize, st: State) -> Option<(usize, State)> {
  let with_year = |(pos, y): (usize, i64)| {
    go(
      rest,
      input,
      pos,
      State {
        century: y.div_euclid(100),
        century_year: y.rem_euclid(100),
        ..st
      }
      .with(HAS_CENTURY, true),
    )
  };
  negative_decimal(input, pos)
    .and_then(with_year)
    .or_else(|| dec0(input, pos, 4).and_then(with_year))
}

pub(super) fn parse(spec: &str, input: &str) -> Option<Time> {
  let input = input.as_bytes();
  let start = input.iter().take_while(|b| is_space_byte(**b)).count();
  let (pos, st) = go(&spec.chars().collect::<Vec<_>>(), input, start, UNIX_EPOCH)?;
  input[pos..].iter().all(|b| is_space_byte(*b)).then(|| build(&st))
}

fn build(st: &State) -> Time {
  if st.has(POSIX) {
    return Time::from_posix_micros(st.posix_micros);
  }
  let year = st
    .century_year
    .wrapping_add(100i64.wrapping_mul(if st.has(HAS_CENTURY) {
      st.century
    } else if st.century_year < 69 {
      20
    } else {
      19
    }));
  let day = if st.has(ORDINAL_DATE) {
    from_ordinal_date(year, st.day_of_year)
  } else if st.has(GREGORIAN) {
    from_ordinal_date(year, day_of_year(is_leap_year(year), st.month, st.day_of_month))
  } else if st.has(WEEK_DATE) {
    from_week_date(year, st.week, if st.day_of_week == 0 { 7 } else { st.day_of_week })
  } else if st.has(SUNDAY_WEEK) {
    from_sunday_week(year, st.week, if st.day_of_week == 7 { 0 } else { st.day_of_week })
  } else if st.has(MONDAY_WEEK) {
    from_monday_week(year, st.week, if st.day_of_week == 0 { 7 } else { st.day_of_week })
  } else {
    from_ordinal_date(year, st.day_of_year)
  };
  let hour = match (st.has(TWELVE_HOUR), st.has(POST_MERIDIEM)) {
    (true, true) if st.hour < 12 => st.hour.wrapping_add(12),
    (true, true) | (false, _) => st.hour,
    (true, false) => st.hour.rem_euclid(12),
  };
  let in_day = MICROS_PER_SECOND
    .wrapping_mul(st.second)
    .wrapping_add(st.frac_micros)
    .wrapping_add(st.minute.wrapping_mul(60_000_000))
    .wrapping_add(hour.wrapping_mul(3_600_000_000));
  let local = day.wrapping_mul(MICROS_PER_DAY).wrapping_add(in_day);
  Time::from_micros(local.wrapping_add(st.zone_minutes.wrapping_neg().wrapping_mul(60_000_000)))
}

#[cfg(test)]
mod tests {
  use super::super::Time;

  // Checked against pact 5.4.1: `(format-time "%Y-%m-%dT%H:%M:%S%QZ" (parse-time spec input))`.
  #[test]
  fn parses() {
    let cases: &[(&str, &str, Option<&str>)] = &[
      (
        "%Y-%m-%dT%H:%M:%SZ",
        "2016-07-22T12:00:00Z",
        Some("2016-07-22T12:00:00Z"),
      ),
      (
        "%Y-%m-%dT%H:%M:%SZ",
        " 2016-07-22T12:00:00Z  ",
        Some("2016-07-22T12:00:00Z"),
      ),
      (
        "%Y-%m-%dT%H:%M:%S.%vZ",
        "2016-07-22T12:00:00.5Z",
        Some("2016-07-22T12:00:00.5Z"),
      ),
      (
        "%Y-%m-%dT%H:%M:%S%QZ",
        "2016-07-22T12:00:00.12345678Z",
        Some("2016-07-22T12:00:00.123457Z"),
      ),
      ("%F %T %z", "2016-07-22 12:00:00 +0130", Some("2016-07-22T10:30:00Z")),
      ("%F %T %Z", "2016-07-22 12:00:00 PST", Some("2016-07-22T20:00:00Z")),
      ("%F %T %N", "2016-07-22 12:00:00 -01:00", Some("2016-07-22T13:00:00Z")),
      ("%Y%m%d", "20160722", Some("2016-07-22T00:00:00Z")),
      ("%Y%m%d", "2016722", None),
      ("%y %j", "16 204", Some("2016-07-22T00:00:00Z")),
      ("%G-W%V-%u", "2016-W29-5", Some("2016-07-22T00:00:00Z")),
      ("%Y %U %w", "2016 29 5", Some("2016-07-22T00:00:00Z")),
      ("%Y %W %u", "2016 29 5", Some("2016-07-22T00:00:00Z")),
      ("%s", "1469188800", Some("2016-07-22T12:00:00Z")),
      (
        "%d %B %Y %I:%M %p",
        "22 july 2016 01:05 pm",
        Some("2016-07-22T13:05:00Z"),
      ),
      ("%d %b %Y %l%P", "22 JUL 2016  1am", Some("2016-07-22T01:00:00Z")),
      ("%e/%m/%Y", " 2/07/2016", Some("2016-07-02T00:00:00Z")),
      ("%m/%d", "13/40", Some("1970-12-31T00:00:00Z")),
      ("%H:%M", "1x:30", Some("1970-01-01T01:30:00Z")),
      ("%Y", "-44", Some("-0044-01-01T00:00:00Z")),
      ("%3q", "1", None),
      ("%%%Y", "%2016", Some("2016-01-01T00:00:00Z")),
      ("%-m/%_d/%0Y", "07/22/2016", Some("2016-07-22T00:00:00Z")),
      ("%k:%M", "9:30", Some("1970-01-01T09:30:00Z")),
      ("%Y-%m-%d", "99999-01-01", Some("99999-01-01T00:00:00Z")),
      ("%y", "68", Some("2068-01-01T00:00:00Z")),
      ("%y", "69", Some("1969-01-01T00:00:00Z")),
      ("%F %Z", "2016-07-22 ZULU", Some("2016-07-22T00:00:00Z")),
      ("%F %Z", "2016-07-22 UTC", Some("2016-07-22T00:00:00Z")),
      ("%F %Z", "2016-07-22 X", None),
      ("%a %e", "fri 9", Some("1970-01-09T00:00:00Z")),
      ("%F", "2016-02-30", Some("2016-02-29T00:00:00Z")),
      ("%c", "Fri Jul 22 12:00:00 UTC 2016", Some("2016-07-22T12:00:00Z")),
      ("%s", "-1", Some("1969-12-31T23:59:59Z")),
      ("%s", "99999999999999999999", Some("-78449-06-15T02:58:03.596224Z")),
      ("%Y %j", "2016 400", Some("2016-12-31T00:00:00Z")),
      ("%G %V %u", "2015 53 7", Some("2016-01-03T00:00:00Z")),
      ("%G %V %u", "2016 53 0", Some("2017-01-01T00:00:00Z")),
      ("%^Y", "2016", None),
      ("%F é", "2016-07-22 é", Some("2016-07-22T00:00:00Z")),
      ("%Y  %m", "2016\t07", Some("2016-07-01T00:00:00Z")),
    ];
    for (spec, input, want) in cases {
      let got = Time::parse(spec, input).map(|t| t.format("%Y-%m-%dT%H:%M:%S%QZ"));
      assert_eq!(got.as_deref(), *want, "{spec} {input}");
    }
  }
}

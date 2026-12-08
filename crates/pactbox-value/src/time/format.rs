//! pact-time's `formatTime`.

use std::fmt::Write as _;

use super::calendar::{
  MonthDay, OrdinalDate, WeekDate, month_day, to_monday_week, to_ordinal_date, to_sunday_week, to_week_date,
};
use super::{MICROS_PER_DAY, MICROS_PER_SECOND, Time};

pub(super) const WEEK_DAYS: [(&str, &str); 7] = [
  ("Sunday", "Sun"),
  ("Monday", "Mon"),
  ("Tuesday", "Tue"),
  ("Wednesday", "Wed"),
  ("Thursday", "Thu"),
  ("Friday", "Fri"),
  ("Saturday", "Sat"),
];

pub(super) const MONTHS: [(&str, &str); 12] = [
  ("January", "Jan"),
  ("February", "Feb"),
  ("March", "Mar"),
  ("April", "Apr"),
  ("May", "May"),
  ("June", "Jun"),
  ("July", "Jul"),
  ("August", "Aug"),
  ("September", "Sep"),
  ("October", "Oct"),
  ("November", "Nov"),
  ("December", "Dec"),
];

pub(super) const DATE_TIME_FMT: &str = "%a %b %e %H:%M:%S %Z %Y";
pub(super) const DATE_FMT: &str = "%m/%d/%y";
pub(super) const TIME_FMT: &str = "%H:%M:%S";
pub(super) const TIME12_FMT: &str = "%I:%M:%S %p";

/// Every field a format code can ask for, computed once.
struct Fields {
  posix_seconds: i64,
  ordinal: OrdinalDate,
  ymd: MonthDay,
  week: WeekDate,
  sunday_week: i64,
  monday_week: i64,
  hour: i64,
  minute: i64,
  second: i64,
  micros: i64,
}

impl Fields {
  fn new(t: Time) -> Self {
    let day = t.micros.div_euclid(MICROS_PER_DAY);
    let in_day = t.micros.rem_euclid(MICROS_PER_DAY);
    let ordinal = to_ordinal_date(day);
    let ymd = month_day(&ordinal);
    let week = to_week_date(&ordinal, day);
    let (sunday_week, _) = to_sunday_week(&ordinal, day);
    let (monday_week, _) = to_monday_week(&ordinal, day);
    let seconds = in_day % 60_000_000;
    Self {
      posix_seconds: t.posix_micros() / MICROS_PER_SECOND,
      ordinal,
      ymd,
      week,
      sunday_week,
      monday_week,
      hour: in_day / 3_600_000_000,
      minute: in_day % 3_600_000_000 / 60_000_000,
      second: seconds / MICROS_PER_SECOND,
      micros: seconds % MICROS_PER_SECOND,
    }
  }

  /// Writes the expansion of `%c`; `false` if the code is unknown.
  fn code(&self, out: &mut String, c: char) -> bool {
    let year = self.ordinal.year;
    let week_day = self.week.day;
    match c {
      's' => push_int(out, self.posix_seconds),
      'Y' => push_year(out, year),
      'y' => push_02(out, year.rem_euclid(100)),
      'C' => push_02(out, year.div_euclid(100)),
      'j' => push_03(out, self.ordinal.day),
      'D' => {
        push_02(out, self.ymd.month);
        out.push('/');
        push_02(out, self.ymd.day);
        out.push('/');
        push_02(out, year.rem_euclid(100));
      },
      'F' => {
        push_year(out, year);
        out.push('-');
        push_02(out, self.ymd.month);
        out.push('-');
        push_02(out, self.ymd.day);
      },
      'B' => out.push_str(month_name(self.ymd.month).0),
      'b' | 'h' => out.push_str(month_name(self.ymd.month).1),
      'm' => push_02(out, self.ymd.month),
      'd' => push_02(out, self.ymd.day),
      'e' => push_space_2(out, self.ymd.day),
      'G' => push_year(out, self.week.year),
      'g' => push_02(out, self.week.year.rem_euclid(100)),
      'f' => push_02(out, self.week.year.div_euclid(100)),
      'V' => push_02(out, self.week.week),
      'u' => push_int(out, if week_day == 0 { 7 } else { week_day }),
      'w' => push_int(out, if week_day == 7 { 0 } else { week_day }),
      'A' => out.push_str(day_name(week_day).0),
      'a' => out.push_str(day_name(week_day).1),
      'U' => push_02(out, self.sunday_week),
      'W' => push_02(out, self.monday_week),
      'R' => {
        push_02(out, self.hour);
        out.push(':');
        push_02(out, self.minute);
      },
      'T' => {
        push_02(out, self.hour);
        out.push(':');
        push_02(out, self.minute);
        out.push(':');
        push_02(out, self.second);
      },
      'P' => out.push_str(if self.hour < 12 { "am" } else { "pm" }),
      'p' => out.push_str(if self.hour < 12 { "AM" } else { "PM" }),
      'H' => push_02(out, self.hour),
      'I' => push_02(out, 1 + (self.hour - 1).rem_euclid(12)),
      'k' => push_space_2(out, self.hour),
      'l' => push_space_2(out, 1 + (self.hour - 1).rem_euclid(12)),
      'M' => push_02(out, self.minute),
      'S' => push_02(out, self.second),
      'q' => {
        push_06(out, self.micros);
        out.push_str("000000");
      },
      'v' => push_06(out, self.micros),
      'Q' => {
        if self.micros != 0 {
          out.push('.');
          let digits = format!("{:06}", self.micros);
          out.push_str(digits.trim_end_matches('0'));
        }
      },
      'z' => out.push_str("+0000"),
      'N' => out.push_str("+00:00"),
      'Z' => out.push_str("UTC"),
      _ => return false,
    }
    true
  }
}

fn month_name(month: i64) -> (&'static str, &'static str) {
  usize::try_from(month - 1)
    .ok()
    .and_then(|i| MONTHS.get(i))
    .copied()
    .unwrap_or(("", ""))
}

fn day_name(day: i64) -> (&'static str, &'static str) {
  WEEK_DAYS[usize::try_from(day.rem_euclid(7)).unwrap_or(0)]
}

fn push_int(out: &mut String, n: i64) {
  let _ = write!(out, "{n}");
}

/// `shows02`: a zero in front of anything below ten, negative numbers
/// included (`0-3`).
fn push_02(out: &mut String, n: i64) {
  if n < 10 {
    out.push('0');
  }
  push_int(out, n);
}

fn push_space_2(out: &mut String, n: i64) {
  if n < 10 {
    out.push(' ');
  }
  push_int(out, n);
}

fn push_03(out: &mut String, n: i64) {
  if n < 10 {
    out.push_str("00");
  } else if n < 100 {
    out.push('0');
  }
  push_int(out, n);
}

fn push_06(out: &mut String, n: i64) {
  let _ = write!(out, "{n:06}");
}

/// `showsYear`: at least four digits, sign in front of the padding.
fn push_year(out: &mut String, y: i64) {
  if y < 0 {
    out.push('-');
  }
  let _ = write!(out, "{:04}", y.unsigned_abs());
}

pub(super) fn format(t: Time, spec: &str) -> String {
  let fields = Fields::new(t);
  let mut out = String::new();
  format_into(&fields, &spec.chars().collect::<Vec<_>>(), &mut out);
  out
}

fn format_into(fields: &Fields, spec: &[char], out: &mut String) {
  let mut i = 0;
  while i < spec.len() {
    if spec[i] != '%' || i + 1 == spec.len() {
      out.push(spec[i]);
      i += 1;
      continue;
    }
    // Modifiers are dropped: `%-d` is `%d`, and a trailing `%-` is `%`.
    let mut j = i + 1;
    while j < spec.len() && matches!(spec[j], '-' | '_' | '0' | '^' | '#') {
      j += 1;
    }
    let Some(&c) = spec.get(j) else {
      out.push('%');
      break;
    };
    let aggregate = match c {
      'c' => Some(DATE_TIME_FMT),
      'r' => Some(TIME12_FMT),
      'X' => Some(TIME_FMT),
      'x' => Some(DATE_FMT),
      _ => None,
    };
    if let Some(agg) = aggregate {
      format_into(fields, &agg.chars().collect::<Vec<_>>(), out);
    } else if c == '%' {
      out.push('%');
    } else if !fields.code(out, c) {
      out.push('%');
      out.push(c);
    }
    i = j + 1;
  }
}

#[cfg(test)]
mod tests {
  use super::super::{ISO_FORMAT, Time};

  fn t(s: &str) -> Time {
    Time::parse("%Y-%m-%dT%H:%M:%S%QZ", s).unwrap()
  }

  // Checked against pact 5.4.1 (`format-time`).
  #[test]
  fn codes() {
    let x = t("2016-07-23T13:30:45.012340Z");
    let cases = [
      ("%Y-%m-%dT%H:%M:%S.%vZ", "2016-07-23T13:30:45.012340Z"),
      ("%Q|%q|%v", ".01234|012340000000|012340"),
      ("%y %C %j %D %F", "16 20 205 07/23/16 2016-07-23"),
      ("%B %b %h %d %e", "July Jul Jul 23 23"),
      ("%G %g %f %V %u %w %A %a", "2016 16 20 29 6 6 Saturday Sat"),
      ("%U %W", "29 29"),
      (
        "%R %T %P %p %H %I %k %l %M %S",
        "13:30 13:30:45 pm PM 13 01 13  1 30 45",
      ),
      ("%z %N %Z %s", "+0000 +00:00 UTC 1469280645"),
      ("%c", "Sat Jul 23 13:30:45 UTC 2016"),
      ("%r|%X|%x", "01:30:45 PM|13:30:45|07/23/16"),
      ("%-d %_m %0H %^a %#b %%", "23 07 13 Sat Jul %"),
      ("%3q %E %", "%3q %E %"),
    ];
    for (spec, want) in cases {
      assert_eq!(x.format(spec), want, "{spec}");
    }
    assert_eq!(t("2020-01-01T00:00:00Z").format("%Q"), "");
    assert_eq!(Time::from_micros(0).format(ISO_FORMAT), "1858-11-17T00:00:00Z");
    let min = Time::from_micros(i64::MIN);
    assert_eq!(min.format(ISO_FORMAT), "-290419-11-07T19:59:05Z");
    assert_eq!(
      min.format("%Y %G %V %u %U %W %j %s %C %y"),
      "-290419 -290419 45 6 44 44 311 9219865320054 0-2905 81"
    );
    assert_eq!(Time::from_micros(i64::MAX).format(ISO_FORMAT), "294135-11-26T04:00:54Z");
    assert_eq!(t("-0044-03-15T00:00:00Z").format("%C %y %D"), "0-1 56 03/15/56");
    let cases = [
      (
        "2021-01-03T09:00:00Z",
        "%Y-%m-%d %k %l %j %U %W %G %V",
        "2021-01-03  9  9 003 01 00 2020 53",
      ),
      (
        "2020-12-31T09:00:00Z",
        "%Y-%m-%d %U %W %G %V %u %w",
        "2020-12-31 52 52 2020 53 4 4",
      ),
      (
        "2027-01-01T09:00:00Z",
        "%Y-%m-%d %U %W %G %V %u %w",
        "2027-01-01 00 00 2026 53 5 5",
      ),
    ];
    for (time, spec, want) in cases {
      assert_eq!(t(time).format(spec), want, "{time} {spec}");
    }
  }
}

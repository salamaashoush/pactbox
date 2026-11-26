//! pact-time's calendar conversions (derived from thyme). Days are Modified
//! Julian Days. Every operation wraps at 64 bits, as Haskell's `Int` does,
//! because parsed years and weeks are unbounded and reach these functions
//! unchecked.

pub(super) struct OrdinalDate {
  pub(super) year: i64,
  pub(super) day: i64,
}

pub(super) struct MonthDay {
  pub(super) month: i64,
  pub(super) day: i64,
}

/// An ISO week date; `day` is 1 (Monday) to 7 (Sunday).
pub(super) struct WeekDate {
  pub(super) year: i64,
  pub(super) week: i64,
  pub(super) day: i64,
}

const MONTH_LENGTHS: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
const MONTH_LENGTHS_LEAP: [i64; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

pub(super) fn is_leap_year(y: i64) -> bool {
  let (q100, r100) = (y / 100, y % 100);
  y.trailing_zeros() >= 2 && (r100 != 0 || q100.trailing_zeros() >= 2)
}

pub(super) fn to_ordinal_date(mjd: i64) -> OrdinalDate {
  let day_b0 = mjd.wrapping_add(678_575);
  if day_b0 <= 0 {
    let quad_cent = day_b0.div_euclid(146_097);
    let o = to_ordinal_b0(day_b0.rem_euclid(146_097));
    OrdinalDate {
      year: o.year.wrapping_add(quad_cent.wrapping_mul(400)),
      day: o.day,
    }
  } else {
    to_ordinal_b0(day_b0)
  }
}

fn to_ordinal_b0(d_b0: i64) -> OrdinalDate {
  let scaled = d_b0.wrapping_mul(400);
  let (y0, r) = (scaled / 146_097, scaled % 146_097);
  let d0 = day_in_year(y0, d_b0);
  let d1 = day_in_year(y0.wrapping_add(1), d_b0);
  if r > 146_097 - 600 && d1 > 0 {
    OrdinalDate {
      year: y0.wrapping_add(2),
      day: d1,
    }
  } else {
    OrdinalDate {
      year: y0.wrapping_add(1),
      day: d0,
    }
  }
}

fn day_in_year(y0: i64, d_b0: i64) -> i64 {
  let centuries = y0 / 100;
  let leaps = (y0 >> 2).wrapping_sub(centuries).wrapping_add(centuries >> 2);
  d_b0
    .wrapping_sub(y0.wrapping_mul(365))
    .wrapping_sub(leaps)
    .wrapping_add(1)
}

pub(super) fn from_ordinal_date(year: i64, day: i64) -> i64 {
  let years = year.wrapping_sub(1);
  let centuries = years.div_euclid(100);
  let leaps = (years >> 2).wrapping_sub(centuries).wrapping_add(centuries >> 2);
  let last = if is_leap_year(year) { 366 } else { 365 };
  years
    .wrapping_mul(365)
    .wrapping_add(leaps)
    .wrapping_sub(678_576)
    .wrapping_add(day.clamp(1, last))
}

pub(super) fn month_day(o: &OrdinalDate) -> MonthDay {
  let (lengths, last) = if is_leap_year(o.year) {
    (&MONTH_LENGTHS_LEAP, 365)
  } else {
    (&MONTH_LENGTHS, 364)
  };
  let mut rest = (o.day - 1).clamp(0, last);
  let mut month = 1;
  for len in lengths {
    if rest < *len {
      break;
    }
    rest -= len;
    month += 1;
  }
  MonthDay { month, day: rest + 1 }
}

/// `monthDaysToDayOfYear`, clamping the month and day into range.
pub(super) fn day_of_year(leap: bool, month: i64, day: i64) -> i64 {
  let m = month.clamp(1, 12);
  let lengths = if leap { &MONTH_LENGTHS_LEAP } else { &MONTH_LENGTHS };
  let d = day.clamp(1, lengths[usize::try_from(m - 1).unwrap_or(0)]);
  let k = match (m <= 2, leap) {
    (true, _) => 0,
    (false, true) => -1,
    (false, false) => -2,
  };
  (367 * m - 362).div_euclid(12) + k + d
}

pub(super) fn to_week_date(o: &OrdinalDate, mjd: i64) -> WeekDate {
  let d = mjd.wrapping_add(2);
  let (d7div, d7mod) = (d.div_euclid(7), d.rem_euclid(7));
  let weeks_after = |k: i64| d7div.wrapping_sub(k.div_euclid(7));
  let week_in = |y: i64| weeks_after(from_ordinal_date(y, 6));
  let w0 = weeks_after(d.wrapping_sub(o.day).wrapping_add(4));
  let (year, w1) = if w0 == -1 {
    let y = o.year.wrapping_sub(1);
    (y, week_in(y))
  } else if w0 == 52 && week_in(o.year.wrapping_add(1)) == 0 {
    (o.year.wrapping_add(1), 0)
  } else {
    (o.year, w0)
  };
  WeekDate {
    year,
    week: w1.wrapping_add(1),
    day: d7mod + 1,
  }
}

pub(super) fn from_week_date(year: i64, week: i64, day: i64) -> i64 {
  let last_day = from_ordinal_date(year, 365);
  let last_week = if to_week_date(&to_ordinal_date(last_day), last_day).week == 53 {
    53
  } else {
    52
  };
  let k = from_ordinal_date(year, 6);
  k.wrapping_sub(k.rem_euclid(7))
    .wrapping_sub(10)
    .wrapping_add(day.clamp(1, 7))
    .wrapping_add(week.clamp(1, last_week) * 7)
}

/// `(week, day)` with weeks starting on Sunday and day 0 being Sunday.
pub(super) fn to_sunday_week(o: &OrdinalDate, mjd: i64) -> (i64, i64) {
  let d = mjd.wrapping_add(3);
  let k = d.wrapping_sub(o.day);
  (d.div_euclid(7).wrapping_sub(k.div_euclid(7)), d.rem_euclid(7))
}

/// `(week, day)` with weeks starting on Monday and day 1 being Monday.
pub(super) fn to_monday_week(o: &OrdinalDate, mjd: i64) -> (i64, i64) {
  let d = mjd.wrapping_add(2);
  let k = d.wrapping_sub(o.day);
  (d.div_euclid(7).wrapping_sub(k.div_euclid(7)), d.rem_euclid(7) + 1)
}

pub(super) fn from_sunday_week(year: i64, week: i64, day: i64) -> i64 {
  let first = from_ordinal_date(year, 1);
  let first_sunday = 4i64.wrapping_sub(first).rem_euclid(7);
  first.wrapping_add(
    first_sunday
      .wrapping_add(week.wrapping_sub(1).wrapping_mul(7))
      .wrapping_add(day),
  )
}

pub(super) fn from_monday_week(year: i64, week: i64, day: i64) -> i64 {
  let first = from_ordinal_date(year, 1);
  let first_monday = 5i64.wrapping_sub(first).rem_euclid(7);
  first.wrapping_add(
    first_monday
      .wrapping_add(week.wrapping_sub(1).wrapping_mul(7))
      .wrapping_add(day)
      .wrapping_sub(1),
  )
}

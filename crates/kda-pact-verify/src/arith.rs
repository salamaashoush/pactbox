//! Pact arithmetic over terms: floor division, decimals as integers scaled
//! by 10^255 with half-to-even rounding, and the rounding natives. Shared by
//! code and properties, so both mean the same thing by `*` on decimals.

use kda_pact_num::Integer;

use crate::prop::Rounding;
use crate::smt::{Sort, TermId, Terms};
use crate::sym::value::{DEC_PLACES, dec_scale};

/// `n / d` rounded half to even, for `d > 0`.
fn round_half_even_pos(terms: &mut Terms, n: TermId, d: TermId) -> TermId {
  let q = terms.div(n, d);
  let qd = terms.mul(q, d);
  let r = terms.sub(n, qd);
  let two = terms.small(2);
  let twice = terms.mul(two, r);
  let one = terms.small(1);
  let up = terms.add(q, one);
  let above = terms.gt(twice, d);
  let below = terms.lt(twice, d);
  let parity = terms.rem(q, two);
  let zero = terms.small(0);
  let even = terms.eq(parity, zero);
  let tie = terms.ite(even, q, up);
  let lower = terms.ite(below, q, tie);
  terms.ite(above, up, lower)
}

/// `n / d` rounded half to even, for any non-zero `d`.
pub(crate) fn round_half_even(terms: &mut Terms, n: TermId, d: TermId) -> TermId {
  if terms.as_int(d).is_some_and(|d| d.signum() > 0) {
    return round_half_even_pos(terms, n, d);
  }
  let zero = terms.small(0);
  let neg = terms.lt(d, zero);
  let nn = terms.neg(n);
  let nd = terms.neg(d);
  let n2 = terms.ite(neg, nn, n);
  let d2 = terms.ite(neg, nd, d);
  round_half_even_pos(terms, n2, d2)
}

pub(crate) fn scale(terms: &mut Terms) -> TermId {
  terms.int(dec_scale())
}

pub(crate) fn int_to_dec(terms: &mut Terms, i: TermId) -> TermId {
  let s = scale(terms);
  terms.mul(i, s)
}

pub(crate) fn dec_mul(terms: &mut Terms, a: TermId, b: TermId) -> TermId {
  let p = terms.mul(a, b);
  let s = scale(terms);
  round_half_even(terms, p, s)
}

/// The quotient, for a non-zero divisor.
pub(crate) fn dec_div(terms: &mut Terms, a: TermId, b: TermId) -> TermId {
  let s = scale(terms);
  let n = terms.mul(a, s);
  round_half_even(terms, n, b)
}

/// Decimal to integer.
pub(crate) fn dec_to_int(terms: &mut Terms, x: TermId, mode: Rounding) -> TermId {
  let s = scale(terms);
  round_by(terms, x, s, mode)
}

fn round_by(terms: &mut Terms, x: TermId, f: TermId, mode: Rounding) -> TermId {
  match mode {
    Rounding::Floor => terms.floor_div(x, f),
    Rounding::Ceiling => {
      let nx = terms.neg(x);
      let q = terms.floor_div(nx, f);
      terms.neg(q)
    },
    Rounding::Round => round_half_even(terms, x, f),
  }
}

/// Decimal to decimal at `places` places, which must be known; `None` for
/// a negative or unknown count.
pub(crate) fn dec_round_to(terms: &mut Terms, x: TermId, places: TermId, mode: Rounding) -> Option<TermId> {
  let p = terms.as_int(places)?.to_i64()?;
  if p < 0 {
    return None;
  }
  if p >= i64::from(DEC_PLACES) {
    return Some(x);
  }
  let factor = Integer::ten_pow(DEC_PLACES - u32::try_from(p).ok()?);
  let f = terms.int(factor);
  let q = round_by(terms, x, f, mode);
  Some(terms.mul(q, f))
}

/// Rounding to a number of places not known statically, `places` being in
/// `0..256`: one case per number of places below Pact's precision.
pub(crate) fn dec_round_to_any(terms: &mut Terms, x: TermId, places: TermId, mode: Rounding) -> TermId {
  let mut out = x;
  for p in (0..DEC_PLACES).rev() {
    let factor = Integer::ten_pow(DEC_PLACES - p);
    let f = terms.int(factor);
    let q = round_by(terms, x, f, mode);
    let r = terms.mul(q, f);
    let at = terms.small(i64::from(p));
    let is = terms.eq(places, at);
    out = terms.ite(is, r, out);
  }
  out
}

/// Pact's `take` on a string: a prefix for a non-negative count, a suffix
/// otherwise, clamped to the string.
pub(crate) fn str_take(terms: &mut Terms, n: TermId, s: TermId) -> TermId {
  let len = terms.str_len(s);
  let zero = terms.small(0);
  let nonneg = terms.ge(n, zero);
  let k = terms.min(n, len);
  let prefix = terms.str_substr(s, zero, k);
  let neg = terms.neg(n);
  let m = terms.min(neg, len);
  let off = terms.sub(len, m);
  let suffix = terms.str_substr(s, off, m);
  terms.ite(nonneg, prefix, suffix)
}

/// Pact's `drop` on a string.
pub(crate) fn str_drop(terms: &mut Terms, n: TermId, s: TermId) -> TermId {
  let len = terms.str_len(s);
  let zero = terms.small(0);
  let nonneg = terms.ge(n, zero);
  let k = terms.min(n, len);
  let rest = terms.sub(len, k);
  let after = terms.str_substr(s, k, rest);
  let neg = terms.neg(n);
  let m = terms.min(neg, len);
  let keep = terms.sub(len, m);
  let before = terms.str_substr(s, zero, keep);
  terms.ite(nonneg, after, before)
}

pub(crate) fn seq_take(terms: &mut Terms, n: TermId, s: TermId) -> TermId {
  let len = terms.seq_len(s);
  let zero = terms.small(0);
  let nonneg = terms.ge(n, zero);
  let k = terms.min(n, len);
  let prefix = terms.seq_extract(s, zero, k);
  let neg = terms.neg(n);
  let m = terms.min(neg, len);
  let off = terms.sub(len, m);
  let suffix = terms.seq_extract(s, off, m);
  terms.ite(nonneg, prefix, suffix)
}

pub(crate) fn seq_drop(terms: &mut Terms, n: TermId, s: TermId) -> TermId {
  let len = terms.seq_len(s);
  let zero = terms.small(0);
  let nonneg = terms.ge(n, zero);
  let k = terms.min(n, len);
  let rest = terms.sub(len, k);
  let after = terms.seq_extract(s, k, rest);
  let neg = terms.neg(n);
  let m = terms.min(neg, len);
  let keep = terms.sub(len, m);
  let before = terms.seq_extract(s, zero, keep);
  terms.ite(nonneg, after, before)
}

/// An integer as `show` writes it.
pub(crate) fn int_to_string(terms: &mut Terms, i: TermId) -> TermId {
  let zero = terms.small(0);
  let neg = terms.lt(i, zero);
  let abs = terms.abs(i);
  let digits = terms.int_to_str(abs);
  let minus = terms.str("-");
  let signed = terms.str_concat(minus, digits);
  terms.ite(neg, signed, digits)
}

/// The elements in ascending order: a sorting network of compare-and-swap
/// steps, exact for a list whose length is known.
pub(crate) fn sort_terms(terms: &mut Terms, mut items: Vec<TermId>, strings: bool) -> Vec<TermId> {
  let n = items.len();
  for i in 0..n {
    for j in 0..n.saturating_sub(i + 1) {
      let (a, b) = (items[j], items[j + 1]);
      let swap = if strings { terms.str_lt(b, a) } else { terms.lt(b, a) };
      items[j] = terms.ite(swap, b, a);
      items[j + 1] = terms.ite(swap, a, b);
    }
  }
  items
}

/// The elements without later repeats, in order: exact for a list whose
/// length is known.
pub(crate) fn distinct_seq(terms: &mut Terms, elem: Sort, items: &[TermId]) -> TermId {
  let mut acc = terms.empty_seq(elem.clone());
  let empty = terms.empty_seq(elem);
  for (i, &x) in items.iter().enumerate() {
    let seen: Vec<TermId> = items[..i].iter().map(|&y| terms.eq(x, y)).collect();
    let repeat = terms.or_all(&seen);
    let unit = terms.seq_unit(x);
    let part = terms.ite(repeat, empty, unit);
    acc = terms.seq_concat(acc, part);
  }
  acc
}

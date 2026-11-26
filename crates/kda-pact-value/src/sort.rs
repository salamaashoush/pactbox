//! `sort`'s element order.
//!
//! `sort`'s comparison is not a total order (non-literal values compare
//! equal to everything, `1.0` and `1.00` compare equal but print
//! differently), so which permutation comes out depends on the algorithm.
//! The reference uses vector-algorithms' introsort (`Data.Vector.Algorithms.Intro`,
//! 0.9): median-of-three quicksort down to slices of 18, a 4-ary heap sort
//! past the depth limit, then one insertion sort pass, with fixed sorting
//! networks for slices of up to four. This is that algorithm.

use std::cmp::Ordering;

use crate::names::Field;
use crate::value::{Object, PactValue};

/// `(sort list)`.
pub fn sort_values(values: &mut [PactValue]) {
  sort_by(values, PactValue::sort_cmp);
}

/// `(sort fields list)`: the last field decides first, because the
/// reference folds the field list from the right.
pub fn sort_objects(objects: &mut [&Object], fields: &[Field]) {
  sort_by(objects, |a, b| {
    fields.iter().rev().fold(Ordering::Equal, |acc, f| {
      if acc != Ordering::Equal {
        return acc;
      }
      match (a.get(&f.0), b.get(&f.0)) {
        (Some(x), Some(y)) => x.field_sort_cmp(y),
        _ => Ordering::Equal,
      }
    })
  });
}

const THRESHOLD: usize = 18;

fn sort_by<T: Clone>(xs: &mut [T], mut cmp: impl FnMut(&T, &T) -> Ordering) {
  let len = xs.len();
  match len {
    0 | 1 => {},
    2 => sort2(xs, &mut cmp, 0, 1),
    3 => sort3(xs, &mut cmp, 0, 1, 2),
    4 => sort4(xs, &mut cmp, 0),
    _ => {
      introsort(xs, &mut cmp, ilg(len), 0, len);
      insertion_sort(xs, &mut cmp, 0, len);
    },
  }
}

/// Twice the floor of the base-2 logarithm.
fn ilg(m: usize) -> usize {
  2 * (usize::BITS - 1 - m.leading_zeros()) as usize
}

fn gt<T>(cmp: &mut impl FnMut(&T, &T) -> Ordering, x: &T, y: &T) -> bool {
  cmp(x, y) == Ordering::Greater
}

fn lt<T>(cmp: &mut impl FnMut(&T, &T) -> Ordering, x: &T, y: &T) -> bool {
  cmp(x, y) == Ordering::Less
}

fn introsort<T: Clone>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, depth: usize, lo: usize, hi: usize) {
  if depth == 0 {
    heap_sort(xs, cmp, lo, hi);
    return;
  }
  if hi - lo < THRESHOLD {
    return;
  }
  let centre = usize::midpoint(hi, lo);
  sort3(xs, cmp, centre, lo, hi - 1);
  let pivot = xs[lo].clone();
  let mid = partition(xs, cmp, &pivot, lo + 1, hi);
  xs.swap(lo, mid - 1);
  introsort(xs, cmp, depth - 1, mid, hi);
  introsort(xs, cmp, depth - 1, lo, mid - 1);
}

fn partition<T>(
  xs: &mut [T],
  cmp: &mut impl FnMut(&T, &T) -> Ordering,
  pivot: &T,
  mut lo: usize,
  mut hi: usize,
) -> usize {
  loop {
    // partUp: skip elements below the pivot.
    while lo < hi && lt(cmp, &xs[lo], pivot) {
      lo += 1;
    }
    if lo >= hi {
      return lo;
    }
    // partDown: skip elements above the pivot, from the top.
    hi -= 1;
    while lo < hi && lt(cmp, pivot, &xs[hi]) {
      hi -= 1;
    }
    if lo >= hi {
      return lo;
    }
    xs.swap(lo, hi);
    lo += 1;
  }
}

fn insertion_sort<T: Clone>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, lo: usize, hi: usize) {
  match hi - lo {
    0 | 1 => return,
    2 => return sort2(xs, cmp, lo, lo + 1),
    3 => return sort3(xs, cmp, lo, lo + 1, lo + 2),
    _ => sort4(xs, cmp, lo),
  }
  for i in lo + 4..hi {
    let v = xs[i].clone();
    let mut j = i;
    while j > lo && lt(cmp, &v, &xs[j - 1]) {
      xs[j] = xs[j - 1].clone();
      j -= 1;
    }
    xs[j] = v;
  }
}

fn sort2<T>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, i: usize, j: usize) {
  if gt(cmp, &xs[i], &xs[j]) {
    xs.swap(i, j);
  }
}

/// `sort3ByIndex`, which writes positions `i`, `j`, `k` in place.
fn sort3<T: Clone>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, i: usize, j: usize, k: usize) {
  let (a0, a1, a2) = (xs[i].clone(), xs[j].clone(), xs[k].clone());
  let order: [&T; 3] = if gt(cmp, &a0, &a1) {
    if gt(cmp, &a0, &a2) {
      if lt(cmp, &a2, &a1) {
        [&a2, &a1, &a0]
      } else {
        [&a1, &a2, &a0]
      }
    } else {
      [&a1, &a0, &a2]
    }
  } else if gt(cmp, &a1, &a2) {
    if gt(cmp, &a0, &a2) {
      [&a2, &a0, &a1]
    } else {
      [&a0, &a2, &a1]
    }
  } else {
    return;
  };
  let [first, second, third] = order.map(Clone::clone);
  xs[i] = first;
  xs[j] = second;
  xs[k] = third;
}

/// `sort4ByIndex` on four consecutive positions: the reference's decision
/// tree, each leaf naming which input lands in each position.
fn sort4<T: Clone>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, off: usize) {
  let v: [T; 4] = std::array::from_fn(|n| xs[off + n].clone());
  let mut g = |x: usize, y: usize| gt(cmp, &v[x], &v[y]);
  let perm: [usize; 4] = if g(0, 1) {
    if g(0, 2) {
      if g(1, 2) {
        if g(1, 3) {
          if g(2, 3) { [3, 2, 1, 0] } else { [2, 3, 1, 0] }
        } else if g(0, 3) {
          [2, 1, 3, 0]
        } else {
          [2, 1, 0, 3]
        }
      } else if g(2, 3) {
        if g(1, 3) { [3, 1, 2, 0] } else { [1, 3, 2, 0] }
      } else if g(0, 3) {
        [1, 2, 3, 0]
      } else {
        [1, 2, 0, 3]
      }
    } else if g(0, 3) {
      if g(1, 3) { [3, 1, 0, 2] } else { [1, 3, 0, 2] }
    } else if g(2, 3) {
      [1, 0, 3, 2]
    } else {
      [1, 0, 2, 3]
    }
  } else if g(1, 2) {
    if g(0, 2) {
      if g(0, 3) {
        if g(2, 3) { [3, 2, 0, 1] } else { [2, 3, 0, 1] }
      } else if g(1, 3) {
        [2, 0, 3, 1]
      } else {
        [2, 0, 1, 3]
      }
    } else if g(2, 3) {
      if g(0, 3) { [3, 0, 2, 1] } else { [0, 3, 2, 1] }
    } else if g(1, 3) {
      [0, 2, 3, 1]
    } else {
      [0, 2, 1, 3]
    }
  } else if g(1, 3) {
    if g(0, 3) { [3, 0, 1, 2] } else { [0, 3, 1, 2] }
  } else if g(2, 3) {
    [0, 1, 3, 2]
  } else {
    [0, 1, 2, 3]
  };
  for (n, p) in perm.into_iter().enumerate() {
    xs[off + n] = v[p].clone();
  }
}

fn heap_sort<T: Clone>(xs: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering, lo: usize, hi: usize) {
  let len = hi - lo;
  match len {
    0 | 1 => return,
    2 => return sort2(xs, cmp, lo, lo + 1),
    3 => return sort3(xs, cmp, lo, lo + 1, lo + 2),
    4 => return sort4(xs, cmp, lo),
    _ => {},
  }
  for node in (0..=(len - 1) >> 2).rev() {
    let e = xs[lo + node].clone();
    sift(xs, cmp, e, lo, node, len);
  }
  let sorted_from = lo + 4;
  let mut end = hi - 1;
  while sorted_from < end {
    let top = xs[lo].clone();
    let last = xs[end].clone();
    xs[end] = top;
    sift(xs, cmp, last, lo, 0, end - lo);
    end -= 1;
  }
  xs.swap(lo, sorted_from);
  sort4(xs, cmp, lo);
}

fn sift<T: Clone>(
  xs: &mut [T],
  cmp: &mut impl FnMut(&T, &T) -> Ordering,
  val: T,
  off: usize,
  mut root: usize,
  len: usize,
) {
  loop {
    let first = root * 4 + 1;
    if first >= len {
      break;
    }
    let mut best = first;
    for c in first + 1..(first + 4).min(len) {
      if lt(cmp, &xs[best + off], &xs[c + off]) {
        best = c;
      }
    }
    if !lt(cmp, &val, &xs[best + off]) {
      break;
    }
    xs[root + off] = xs[best + off].clone();
    root = best;
  }
  xs[root + off] = val;
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_num::{Decimal, Integer};

  use super::*;

  fn int(i: i64) -> PactValue {
    PactValue::Integer(Integer::from(i))
  }

  fn dec(s: &str) -> PactValue {
    PactValue::Decimal(Decimal::parse(s).unwrap())
  }

  fn obj(fields: &[(&str, PactValue)]) -> Object {
    Object::from_fields(fields.iter().map(|(k, v)| (Field((*k).into()), v.clone())))
  }

  fn shown(values: &[PactValue]) -> Vec<String> {
    values.iter().map(PactValue::render_show).collect()
  }

  // Checked against pact 5.4.1.
  #[test]
  fn mixed_values_keep_the_reference_permutation() {
    let o = |i| PactValue::Object(Arc::new(obj(&[("a", int(i))])));
    let time = PactValue::Time(crate::Time::parse(crate::time::ISO_FORMAT, "2020-01-01T00:00:00Z").unwrap());
    let mut v = vec![
      o(1),
      o(2),
      int(3),
      o(0),
      time,
      PactValue::String("x".into()),
      PactValue::Bool(true),
      dec("2.0"),
    ];
    sort_values(&mut v);
    assert_eq!(
      v.iter().map(ToString::to_string).collect::<Vec<_>>(),
      [
        "{\"a\": 1}",
        "{\"a\": 2}",
        "3",
        "{\"a\": 0}",
        "\"x\"",
        "2.0",
        "true",
        "\"2020-01-01T00:00:00Z\""
      ]
    );
  }

  #[test]
  fn sorts_long_lists() {
    let mut v: Vec<PactValue> = (0..200).map(|i| int((i * 7919) % 211)).collect();
    sort_values(&mut v);
    assert!(v.windows(2).all(|w| w[0].pact_cmp(&w[1]) != Some(Ordering::Greater)));
  }

  // Checked against pact 5.4.1: `(map (show) (sort [...]))`; equal decimals
  // of different scales come out in the reference's permutation.
  #[test]
  fn equal_decimals_keep_the_reference_permutation() {
    let cases = [
      ("1.00 1.0 1.000 1.0000", "1.00 1.0 1.000 1.0000"),
      ("2.0 1.00 1.0 1.000", "1.00 1.0 1.000 2.0"),
      ("1.000 0.0 1.0 1.00 0.00 1.0000", "0.0 0.00 1.000 1.0 1.00 1.0000"),
      (
        "2.00 3.0 0.0 2.0 1.0 0.0000 3.0 1.0 3.0 0.00 0.0000 0.00 0.00 2.0000 1.0 2.00 0.00 2.0 0.0 1.0000",
        "0.00 0.0 0.0 0.00 0.0000 0.00 0.00 0.0000 1.0 1.0000 1.0 1.0 2.0000 2.00 2.0 2.0 2.00 3.0 3.0 3.0",
      ),
      (
        "3.000 3.0000 2.000 1.00 1.0 2.0000 2.0000 2.0 0.0000 1.000 1.0000 3.0 0.000 2.000 3.0000 0.0 2.0000 0.0 2.0000 2.0000 2.0 3.000 1.0 3.0 1.000 1.00 3.0000 3.0 1.0000 3.000 1.0000 2.0000 2.0000 1.00 0.00 1.00 1.0 3.00 2.000 0.00",
        "0.000 0.0 0.00 0.0 0.0000 0.00 1.0 1.000 1.00 1.0000 1.0000 1.0000 1.000 1.00 1.00 1.0 1.00 1.0 2.0000 2.0000 2.000 2.0 2.0 2.0000 2.0000 2.0000 2.000 2.0000 2.000 2.0000 3.000 3.0000 3.00 3.000 3.0 3.0000 3.000 3.0 3.0000 3.0",
      ),
      (
        "3.000 2.00 0.0000 3.0000 3.0000 0.0000 3.0 1.0 1.0000 1.0 2.0 0.0 1.0 2.0 0.00 3.00 2.000 2.0000 0.0 3.0000 3.0000 2.0 1.0 2.000 3.00 0.00 2.00 0.000 0.000 2.00 2.00 2.00 1.00 3.00 1.0000 2.0 0.000 3.000 1.000 3.000 2.0 1.0 1.0000 1.000 1.0000 0.0000 2.0 0.0000 1.0000 1.0000 2.0 3.0000 3.0 1.00 1.0 1.0000 1.0000 2.00 1.0 0.0 1.0000 1.00 0.000 1.000 1.000 2.0000 1.0 2.0000 3.00 1.0 3.00 0.00 1.00 3.0 0.000 3.0 0.00 1.000 0.0 3.0 0.0000 2.00 2.0000 3.00 2.00 3.00 3.0 3.0000 2.0 1.0000 0.00 2.0 1.000 1.000 1.0000 1.0 3.0000 1.00 1.0000 3.000",
        "0.00 0.00 0.000 0.000 0.000 0.00 0.00 0.0000 0.0000 0.0 0.000 0.00 0.000 0.0000 0.0 0.0 0.0 0.0000 0.0000 1.000 1.000 1.0000 1.0 1.0000 1.0000 1.0000 1.000 1.0 1.0000 1.00 1.00 1.0000 1.0000 1.0000 1.0 1.0000 1.0000 1.00 1.0 1.0000 1.0 1.0 1.000 1.0 1.000 1.00 1.0 1.000 1.0 1.0 1.00 1.000 1.0000 2.00 2.0000 2.0000 2.00 2.0000 2.00 2.0 2.0 2.000 2.0000 2.0 2.000 2.00 2.00 2.00 2.00 2.00 2.0 2.0 2.0 2.0 2.0 2.0 3.0000 3.00 3.0000 3.00 3.000 3.0 3.000 3.0 3.0 3.0 3.00 3.00 3.0 3.0000 3.000 3.000 3.00 3.00 3.0000 3.0000 3.00 3.0 3.0000 3.0000",
      ),
    ];
    for (input, want) in cases {
      let mut v: Vec<PactValue> = input.split(' ').map(dec).collect();
      sort_values(&mut v);
      assert_eq!(shown(&v).join(" "), want, "{input}");
    }
  }

  // Checked against pact 5.4.1: `(sort ["a" "b"] ...)` orders by "b" first.
  #[test]
  fn object_sort_folds_fields_from_the_right() {
    let a = obj(&[("a", int(1)), ("b", int(2))]);
    let b = obj(&[("a", int(2)), ("b", int(1))]);
    let c = obj(&[("a", int(0)), ("b", int(2))]);
    let mut v = vec![&a, &b, &c];
    sort_objects(&mut v, &[Field("a".into()), Field("b".into())]);
    let firsts: Vec<String> = v.iter().map(|o| o.get("a").unwrap().to_string()).collect();
    assert_eq!(firsts, ["2", "0", "1"]);
  }
}

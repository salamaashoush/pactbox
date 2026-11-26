//! `Decimal::normalize` strips trailing zeros in steps; it must leave the
//! same places and mantissa as removing one zero at a time.

use kda_pact_num::{Decimal, Integer};
use proptest::prelude::*;

fn one_zero_at_a_time(d: &Decimal) -> (u8, Integer) {
  if d.is_zero() {
    return (0, Integer::ZERO);
  }
  let ten = Integer::from(10);
  let (mut places, mut mantissa) = (d.places(), d.mantissa().clone());
  while places > 0 {
    match mantissa.quot_rem(&ten) {
      Some((q, r)) if r.is_zero() => {
        mantissa = q;
        places -= 1;
      },
      _ => break,
    }
  }
  (places, mantissa)
}

fn mantissa() -> impl Strategy<Value = Integer> {
  (
    "-?[1-9][0-9]{0,90}",
    0u32..300,
    prop_oneof![Just(1i64), Just(2), Just(4), Just(5), Just(8), Just(25), Just(125)],
  )
    .prop_filter_map("digits", |(digits, zeros, factor)| {
      let base = Integer::parse(&digits)?;
      Some(&(&base * &Integer::from(factor)) * &Integer::ten_pow(zeros))
    })
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(20_000))]

  #[test]
  fn matches_stripping_one_zero_at_a_time(m in mantissa(), places in any::<u8>()) {
    let d = Decimal::new(places, m);
    let n = d.normalize();
    prop_assert_eq!((n.places(), n.mantissa().clone()), one_zero_at_a_time(&d));
  }

  #[test]
  fn quotients_match(a in mantissa(), b in mantissa(), pa in any::<u8>(), pb in any::<u8>()) {
    let (x, y) = (Decimal::new(pa, a), Decimal::new(pb, b));
    for d in [x.div(&y).expect("nonzero"), x.mul(&y)] {
      prop_assert_eq!((d.places(), d.mantissa().clone()), one_zero_at_a_time(&d));
    }
  }
}

#[test]
fn zero_normalises_to_no_places() {
  let d = Decimal::new(40, Integer::ZERO).normalize();
  assert_eq!((d.places(), d.mantissa().clone()), (0, Integer::ZERO));
}

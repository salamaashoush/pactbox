//! The coin contract and the fungible interfaces it implements.

mod common;

use kda_pact_verify::Verdict;

const FUNGIBLE: &str = include_str!("fixtures/fungible-v2.pact");
const XCHAIN: &str = include_str!("fixtures/fungible-xchain-v1.pact");
const COIN: &str = include_str!("fixtures/coin-v5.pact");

#[test]
fn coin_v5() {
  let loaded = common::load(&[
    ("fungible-v2.pact", FUNGIBLE),
    ("fungible-xchain-v1.pact", XCHAIN),
    ("coin-v5.pact", COIN),
  ])
  .unwrap_or_else(|e| panic!("{e}"));
  let report = common::verify(&loaded, "coin");
  println!("{}", report.render());
  for c in &report.checks {
    println!(
      "{} {:?} {}:{} {:?}",
      c.function,
      c.kind,
      c.span.start.line + 1,
      c.span.start.col,
      c.verdict
    );
  }
  assert!(
    report
      .checks
      .iter()
      .all(|c| !matches!(c.verdict, Verdict::Unsupported(_)))
  );
}

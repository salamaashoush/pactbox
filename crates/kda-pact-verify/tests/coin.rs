//! The coin contract and the fungible interfaces it implements.

mod common;

use kda_pact_verify::{Replay, Verdict};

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
  // Pact 4's three counterexamples, each replayed; everything else holds.
  let mut falsified: Vec<&str> = report
    .checks
    .iter()
    .filter(|c| {
      matches!(
        c.verdict,
        Verdict::Falsified {
          replay: Replay::Confirmed
        }
      )
    })
    .map(|c| &*c.function)
    .collect();
  falsified.sort_unstable();
  assert_eq!(falsified, ["fund-tx", "redeem-gas", "transfer-crosschain"]);
  assert_eq!(
    report.checks.iter().filter(|c| c.verdict == Verdict::Verified).count(),
    report.checks.len() - 3
  );
}

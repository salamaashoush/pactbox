//! `exp`, `ln`, `sqrt`, `log` and decimal `^` against the results in
//! `data/transcendental.tsv`, recorded from the pact 5.4.1 REPL.

mod support {
  pub(crate) mod transcendental;
}

#[test]
fn matches_the_reference() {
  let (cases, mismatches) = support::transcendental::check(include_str!("data/transcendental.tsv"));
  assert!(cases > 10_000, "only {cases} cases");
  assert!(
    mismatches.is_empty(),
    "{} of {cases} differ:\n{}",
    mismatches.len(),
    mismatches.join("\n")
  );
}

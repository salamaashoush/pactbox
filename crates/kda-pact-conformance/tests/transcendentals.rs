//! `kda-pact-num`'s transcendentals against 100,083 results recorded from
//! the pact 5.4.1 REPL (`oracle/gen_trans.py`), in
//! `data/transcendentals-100k.tsv.zst`, checked as `kda-pact-num`'s own
//! recorded cases are.

use std::io::Read;

#[path = "../../kda-pact-num/tests/support/transcendental.rs"]
mod transcendental;

#[test]
fn hundred_thousand_recorded_cases_match_the_reference() {
  let path = concat!(env!("CARGO_MANIFEST_DIR"), "/data/transcendentals-100k.tsv.zst");
  let compressed = std::fs::read(path).unwrap();
  let mut data = String::new();
  ruzstd::decoding::StreamingDecoder::new(compressed.as_slice())
    .unwrap()
    .read_to_string(&mut data)
    .unwrap();
  let (cases, mismatches) = transcendental::check(&data);
  assert_eq!(cases, 100_083);
  assert!(
    mismatches.is_empty(),
    "{} of {cases} differ:\n{}",
    mismatches.len(),
    mismatches.join("\n")
  );
}

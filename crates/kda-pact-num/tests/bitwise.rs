//! `&`, `|`, `xor`, `~` and `shift` against results recorded from the
//! pact 5.4.1 REPL. Each line of `data/bitwise.tsv` is an operator, its
//! integer arguments and the reference's result.

use kda_pact_num::Integer;

fn int(text: &str) -> Integer {
  Integer::parse(text).unwrap_or_else(|| panic!("bad integer {text}"))
}

#[test]
fn matches_the_reference() {
  let data = include_str!("data/bitwise.tsv");
  let mut mismatches = Vec::new();
  let mut cases = 0;
  for line in data.lines() {
    let fields: Vec<&str> = line.split('\t').collect();
    let ours = match fields.as_slice() {
      ["&", a, b, _] => int(a).bit_and(&int(b)),
      ["|", a, b, _] => int(a).bit_or(&int(b)),
      ["xor", a, b, _] => int(a).bit_xor(&int(b)),
      ["~", a, _] => int(a).bit_not(),
      ["shift", a, n, _] => int(a).shift(&int(n)),
      _ => panic!("malformed line {line}"),
    };
    let expected = fields.last().copied().unwrap_or_default();
    cases += 1;
    if ours.to_string() != expected {
      mismatches.push(format!("{line}\n  ours: {ours}"));
    }
  }
  assert!(cases > 6_000, "only {cases} cases");
  assert!(
    mismatches.is_empty(),
    "{} of {cases} differ:\n{}",
    mismatches.len(),
    mismatches.join("\n")
  );
}

//! Checks `exp`, `ln`, `sqrt`, `log` and decimal `^` results recorded from
//! the pact 5.4.1 REPL (`oracle/gen_trans.py`). Each line is a function,
//! its arguments as Pact literals, and the REPL's rendering of the result,
//! or `error` where the reference reports an infinite or NaN result.

use kda_pact_num::Decimal;

fn literal(text: &str) -> Decimal {
  Decimal::parse(text).unwrap_or_else(|| panic!("bad literal {text}"))
}

fn is_integer_literal(text: &str) -> bool {
  !text.contains('.')
}

/// The number of cases in `data` and a description of each that differs.
pub(crate) fn check(data: &str) -> (usize, Vec<String>) {
  let mut mismatches = Vec::new();
  let mut cases = 0;
  for line in data.lines() {
    let fields: Vec<&str> = line.split('\t').collect();
    let (name, args, expected) = match fields.as_slice() {
      [name, args @ .., expected] => (*name, args, *expected),
      _ => panic!("malformed line {line}"),
    };
    let ours = match (name, args) {
      ("exp", [x]) => literal(x).exp().map(|d| d.to_pact_string()),
      ("ln", [x]) => literal(x).ln().map(|d| d.to_pact_string()),
      ("sqrt", [x]) => literal(x).sqrt().map(|d| d.to_pact_string()),
      ("pow", [base, exponent]) => literal(base).pow(&literal(exponent)).map(|d| d.to_pact_string()),
      // The integer overload rounds the decimal result half to even.
      ("log", [base, x]) if is_integer_literal(base) && is_integer_literal(x) => {
        literal(x).log(&literal(base)).map(|d| d.round_to(0).to_string())
      },
      ("log", [base, x]) => literal(x).log(&literal(base)).map(|d| d.to_pact_string()),
      _ => panic!("unknown case {line}"),
    };
    let ours = ours.unwrap_or_else(|| "error".to_owned());
    cases += 1;
    if ours != expected {
      mismatches.push(format!("{name} {args:?}\n  reference: {expected}\n  ours:      {ours}"));
    }
  }
  (cases, mismatches)
}

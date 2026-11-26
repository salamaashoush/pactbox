use crate::{Decimal, Integer};

/// A number read by [`parse_num_literal`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NumLiteral {
  Integer(Integer),
  Decimal(Decimal),
}

/// The reference's `parseNumLiteral`: `-?[0-9]+(\.[0-9]+)?` in ASCII
/// digits, at most 255 places.
#[must_use]
pub fn parse_num_literal(s: &str) -> Option<NumLiteral> {
  let digits = s.strip_prefix('-').unwrap_or(s);
  let (whole, frac) = match digits.split_once('.') {
    Some((w, f)) => (w, Some(f)),
    None => (digits, None),
  };
  let ok = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
  if !ok(whole) || frac.is_some_and(|f| !ok(f) || f.len() > 255) {
    return None;
  }
  match frac {
    None => Integer::parse(s).map(NumLiteral::Integer),
    Some(_) => Decimal::parse(s).map(NumLiteral::Decimal),
  }
}

#[cfg(test)]
mod tests {
  use super::{NumLiteral, parse_num_literal};
  use crate::{Decimal, Integer};

  #[test]
  fn integers_and_decimals() {
    assert_eq!(parse_num_literal("-12"), Some(NumLiteral::Integer(Integer::from(-12))));
    assert_eq!(
      parse_num_literal("1.50"),
      Some(NumLiteral::Decimal(Decimal::new(2, Integer::from(150))))
    );
    assert_eq!(
      parse_num_literal(&format!("0.{}", "1".repeat(255))).map(|_| ()),
      Some(())
    );
  }

  #[test]
  fn rejects_what_the_grammar_does_not_match() {
    for s in [
      "",
      "-",
      "+1",
      "1.",
      ".5",
      "1e3",
      " 1",
      "1_000",
      "\u{661}",
      &format!("0.{}", "1".repeat(256)),
    ] {
      assert_eq!(parse_num_literal(s), None, "{s:?}");
    }
  }
}

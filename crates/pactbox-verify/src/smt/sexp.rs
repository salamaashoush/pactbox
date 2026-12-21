//! S-expressions from solver output, and reading model values out of them.

use pactbox_num::Integer;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sexp {
  Atom(String),
  /// A string literal, unescaped.
  Str(String),
  List(Vec<Sexp>),
}

pub(crate) fn parse_sexp(text: &str) -> Option<Sexp> {
  let chars: Vec<char> = text.chars().collect();
  let mut pos = 0;
  let r = parse_at(&chars, &mut pos)?;
  Some(r)
}

fn skip_ws(chars: &[char], pos: &mut usize) {
  while *pos < chars.len() && chars[*pos].is_whitespace() {
    *pos += 1;
  }
}

/// The longest string read out of a repetition.
const MAX_STRING: usize = 1 << 20;

/// The string a value built from literals stands for: Z3 5.5 abbreviates
/// long ones as `(str.++ "b" (str.power "a" 5))`.
fn string_value(items: &[Sexp]) -> Option<String> {
  match items {
    [Sexp::Atom(op), Sexp::Str(s), Sexp::Atom(n)] if op == "str.power" => {
      let n: usize = n.parse().ok()?;
      (s.len().checked_mul(n)? <= MAX_STRING).then(|| s.repeat(n))
    },
    [Sexp::Atom(op), parts @ ..] if op == "str.++" => parts
      .iter()
      .map(Sexp::as_str)
      .collect::<Option<Vec<_>>>()
      .map(|p| p.concat()),
    _ => None,
  }
}

fn parse_at(chars: &[char], pos: &mut usize) -> Option<Sexp> {
  skip_ws(chars, pos);
  match chars.get(*pos)? {
    '(' => {
      *pos += 1;
      let mut items = Vec::new();
      loop {
        skip_ws(chars, pos);
        if chars.get(*pos)? == &')' {
          *pos += 1;
          return Some(string_value(&items).map_or(Sexp::List(items), Sexp::Str));
        }
        items.push(parse_at(chars, pos)?);
      }
    },
    '"' => {
      *pos += 1;
      let mut raw = String::new();
      loop {
        let c = *chars.get(*pos)?;
        *pos += 1;
        if c == '"' {
          if chars.get(*pos) == Some(&'"') {
            raw.push('"');
            *pos += 1;
            continue;
          }
          return Some(Sexp::Str(unescape(&raw)));
        }
        raw.push(c);
      }
    },
    '|' => {
      *pos += 1;
      let mut s = String::new();
      loop {
        let c = *chars.get(*pos)?;
        *pos += 1;
        if c == '|' {
          return Some(Sexp::Atom(s));
        }
        s.push(c);
      }
    },
    _ => {
      let mut s = String::new();
      while let Some(&c) = chars.get(*pos) {
        if c.is_whitespace() || c == '(' || c == ')' {
          break;
        }
        s.push(c);
        *pos += 1;
      }
      Some(Sexp::Atom(s))
    },
  }
}

/// SMT-LIB 2.6 string escapes: `\u{h..}` and `\udddd`.
fn unescape(raw: &str) -> String {
  let chars: Vec<char> = raw.chars().collect();
  let mut out = String::new();
  let mut i = 0;
  while i < chars.len() {
    if chars[i] == '\\' && chars.get(i + 1) == Some(&'u') {
      if chars.get(i + 2) == Some(&'{')
        && let Some(close) = chars[i + 3..].iter().position(|c| *c == '}')
      {
        let hex: String = chars[i + 3..i + 3 + close].iter().collect();
        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
          out.push(c);
          i += 4 + close;
          continue;
        }
      }
      if i + 6 <= chars.len() {
        let hex: String = chars[i + 2..i + 6].iter().collect();
        if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
          out.push(c);
          i += 6;
          continue;
        }
      }
    }
    out.push(chars[i]);
    i += 1;
  }
  out
}

/// Parses a finite-field literal `#f<val>m<p>` (including negative values such
/// as `#f-1m17`), returning `(normalized_value, modulus)` with
/// `0 <= normalized_value < modulus`.
pub(crate) fn parse_ff_literal(atom: &str) -> Option<(Integer, Integer)> {
  let rest = atom.strip_prefix("#f")?;
  let (val_str, mod_str) = rest.split_once('m')?;
  let val = Integer::parse(val_str)?;
  let modulus = Integer::parse(mod_str)?;
  if modulus.signum() <= 0 {
    return None;
  }
  let normalized = val.mod_floor(&modulus)?;
  Some((normalized, modulus))
}

impl Sexp {
  pub(crate) fn as_bool(&self) -> Option<bool> {
    match self {
      Self::Atom(a) if a == "true" => Some(true),
      Self::Atom(a) if a == "false" => Some(false),
      _ => None,
    }
  }

  pub(crate) fn as_int(&self) -> Option<Integer> {
    match self {
      Self::Atom(a) => Integer::parse(a),
      Self::List(items) => match items.as_slice() {
        [Self::Atom(m), x] if m == "-" => x.as_int().map(|i| -&i),
        _ => None,
      },
      Self::Str(_) => None,
    }
  }

  /// Parses a native finite-field literal (`#f<val>m<p>` or legacy
  /// `(as ff<val> (_ FiniteField <p>))`), returning `(value_mod_p, p)`.
  pub(crate) fn as_ff(&self) -> Option<(Integer, Integer)> {
    match self {
      Self::Atom(a) => parse_ff_literal(a),
      Self::List(items) => match items.as_slice() {
        [Self::Atom(as_kw), Self::Atom(ff_val), Self::List(sort_items)] if as_kw == "as" => {
          let val_str = ff_val.strip_prefix("ff")?;
          let val = Integer::parse(val_str)?;
          let [Self::Atom(us), Self::Atom(ff_kw), Self::Atom(p_str)] = sort_items.as_slice() else {
            return None;
          };
          if us != "_" || ff_kw != "FiniteField" {
            return None;
          }
          let modulus = Integer::parse(p_str)?;
          if modulus.signum() <= 0 {
            return None;
          }
          Some((val.mod_floor(&modulus)?, modulus))
        },
        _ => None,
      },
      Self::Str(_) => None,
    }
  }

  /// Reads a field element normalized modulo `modulus`, accepting either a
  /// native finite-field literal (`#f<val>m<p>`) or an integer literal from
  /// a `QF_NIA` fallback model.
  #[cfg(any(test, not(target_arch = "wasm32")))]
  pub(crate) fn as_field_elem(&self, modulus: &Integer) -> Option<Integer> {
    if modulus.signum() <= 0 {
      return None;
    }
    if let Some((val, p)) = self.as_ff() {
      return (&p == modulus).then_some(val);
    }
    self.as_int()?.mod_floor(modulus)
  }

  pub(crate) fn as_str(&self) -> Option<&str> {
    match self {
      Self::Str(s) => Some(s),
      _ => None,
    }
  }

  /// The elements of a sequence value: `(as seq.empty ...)`, `(seq.unit x)`
  /// and `(seq.++ ...)` of those.
  pub(crate) fn seq_items(&self) -> Option<Vec<Sexp>> {
    match self {
      Self::List(items) => match items.first() {
        Some(Self::Atom(a)) if a == "as" => Some(Vec::new()),
        Some(Self::Atom(a)) if a == "seq.unit" => Some(vec![items.get(1)?.clone()]),
        Some(Self::Atom(a)) if a == "seq.++" => {
          let mut out = Vec::new();
          for i in &items[1..] {
            out.extend(i.seq_items()?);
          }
          Some(out)
        },
        _ => None,
      },
      _ => None,
    }
  }

  /// A rendering for an opaque value (a guard element).
  pub(crate) fn text(&self) -> String {
    match self {
      Self::Atom(a) => a.clone(),
      Self::Str(s) => format!("{s:?}"),
      Self::List(items) => {
        let inner: Vec<String> = items.iter().map(Self::text).collect();
        format!("({})", inner.join(" "))
      },
    }
  }
}

#[cfg(test)]
mod tests {
  use super::{Sexp, parse_sexp};

  #[test]
  fn abbreviated_strings_read_as_the_string() {
    let read = |text| parse_sexp(text).expect("an s-expression");
    assert_eq!(
      read(r#"(str.++ "\u{41}" (str.power "ab" 3))"#),
      Sexp::Str("Aababab".to_owned())
    );
    assert_eq!(read(r#"(str.power "a" 0)"#), Sexp::Str(String::new()));
    assert!(matches!(read(r#"(str.power "a" 99999999999)"#), Sexp::List(_)));
    assert!(matches!(read(r#"(str.++ "a" x)"#), Sexp::List(_)));
  }
}

//! `parametersFilter`: Prisma's JSON filter over an event's parameters,
//! as kadena.js's GraphQL server passed it to Prisma on Postgres and as
//! rwa-demo and `SpireKey` send it. A filter is a JSON object:
//!
//! - `path`: keys or indices into the parameters (`["1", "account"]`);
//!   the other operators apply to what it names, or to the whole list.
//! - `equals`: the value is the given one.
//! - `string_contains`, `string_starts_with`, `string_ends_with`: the
//!   value is a string with the given text in it, before it or after it.
//! - `array_contains`: the value is a list containing the given one as
//!   Postgres's `jsonb @>` contains: a list contains a list whose every
//!   element it contains, and a scalar it holds.
//! - `array_starts_with`, `array_ends_with`: the value is a list whose
//!   first or last element is the given one.
//!
//! Every operator given must hold. Numbers compare as decimals, so `1.0`
//! equals `1`. The filter runs inside SQLite as the function
//! `params_match(params, filter)`, after an index narrows the rows, so
//! pagination and counting see only matching events.

use std::fmt;

use kda_pact_value::json::{Json, decimal_from_number};
use rusqlite::Connection;
use rusqlite::functions::FunctionFlags;

/// A filter that is not one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterError(pub String);

impl fmt::Display for FilterError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "invalid parametersFilter: {}", self.0)
  }
}

impl std::error::Error for FilterError {}

/// A parsed `parametersFilter`.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamsFilter {
  path: Vec<String>,
  ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq)]
enum Op {
  Equals(Json),
  Contains(String),
  StartsWith(String),
  EndsWith(String),
  ArrayContains(Json),
  ArrayStartsWith(Json),
  ArrayEndsWith(Json),
}

impl ParamsFilter {
  /// # Errors
  ///
  /// Text that is not a JSON object of the operators above.
  pub fn parse(text: &str) -> Result<Self, FilterError> {
    let json = Json::parse(text).ok_or_else(|| FilterError("not JSON".to_owned()))?;
    let Json::Object(members) = &json else {
      return Err(FilterError("not an object".to_owned()));
    };
    let mut path = Vec::new();
    let mut ops = Vec::new();
    for (key, value) in members {
      let text = |v: &Json| match v {
        Json::String(s) => Ok(s.clone()),
        _ => Err(FilterError(format!("{key} takes a string"))),
      };
      match key.as_str() {
        "path" => {
          path = match value {
            Json::Array(items) => items
              .iter()
              .map(|i| match i {
                Json::String(s) | Json::Number(s) => Ok(s.clone()),
                _ => Err(FilterError("path takes strings".to_owned())),
              })
              .collect::<Result<_, _>>()?,
            Json::String(s) => s.split('.').map(str::to_owned).collect(),
            _ => return Err(FilterError("path takes a list".to_owned())),
          };
        },
        "equals" => ops.push(Op::Equals(value.clone())),
        "string_contains" => ops.push(Op::Contains(text(value)?)),
        "string_starts_with" => ops.push(Op::StartsWith(text(value)?)),
        "string_ends_with" => ops.push(Op::EndsWith(text(value)?)),
        "array_contains" => ops.push(Op::ArrayContains(value.clone())),
        "array_starts_with" => ops.push(Op::ArrayStartsWith(value.clone())),
        "array_ends_with" => ops.push(Op::ArrayEndsWith(value.clone())),
        other => return Err(FilterError(format!("unknown operator {other}"))),
      }
    }
    if ops.is_empty() {
      return Err(FilterError("no operator".to_owned()));
    }
    Ok(Self { path, ops })
  }

  /// Whether the parameters `params` (a JSON list) pass the filter.
  #[must_use]
  pub fn matches(&self, params: &Json) -> bool {
    let mut at = params;
    for step in &self.path {
      let next = match at {
        Json::Object(m) => m.get(step),
        Json::Array(items) => step.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
      };
      match next {
        Some(v) => at = v,
        None => return false,
      }
    }
    self.ops.iter().all(|op| op.holds(at))
  }
}

impl Op {
  fn holds(&self, v: &Json) -> bool {
    match self {
      Self::Equals(e) => equal(v, e),
      Self::Contains(s) => matches!(v, Json::String(t) if t.contains(s.as_str())),
      Self::StartsWith(s) => matches!(v, Json::String(t) if t.starts_with(s.as_str())),
      Self::EndsWith(s) => matches!(v, Json::String(t) if t.ends_with(s.as_str())),
      Self::ArrayContains(e) => matches!(v, Json::Array(_)) && contains(v, e, true),
      Self::ArrayStartsWith(e) => matches!(v, Json::Array(items) if items.first().is_some_and(|f| equal(f, e))),
      Self::ArrayEndsWith(e) => matches!(v, Json::Array(items) if items.last().is_some_and(|l| equal(l, e))),
    }
  }
}

fn equal(a: &Json, b: &Json) -> bool {
  match (a, b) {
    (Json::Number(x), Json::Number(y)) => match (decimal_from_number(x), decimal_from_number(y)) {
      (Some(x), Some(y)) => x.normalize() == y.normalize(),
      _ => x == y,
    },
    (Json::Array(x), Json::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| equal(x, y)),
    (Json::Object(x), Json::Object(y)) => {
      x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| equal(v, w)))
    },
    _ => a == b,
  }
}

/// Postgres's `jsonb @>`: whether `v` contains `e`. At the top level a
/// list also contains a scalar it holds.
fn contains(v: &Json, e: &Json, top: bool) -> bool {
  match (v, e) {
    (Json::Array(items), Json::Array(wanted)) => wanted.iter().all(|w| items.iter().any(|i| contains(i, w, false))),
    (Json::Array(items), scalar) if top && !matches!(scalar, Json::Object(_)) => items.iter().any(|i| equal(i, scalar)),
    (Json::Object(m), Json::Object(wanted)) => wanted
      .iter()
      .all(|(k, w)| m.get(k).is_some_and(|i| contains(i, w, false))),
    _ => equal(v, e),
  }
}

/// Postgres's `LIKE`, which chainweb-data's searches are: `%` matches any
/// run of characters, `_` any one, `\` makes the next literal, and case
/// counts.
#[must_use]
pub(crate) fn like(text: &str, pattern: &str) -> bool {
  let text: Vec<char> = text.chars().collect();
  let mut tokens: Vec<Like> = Vec::new();
  let mut chars = pattern.chars();
  while let Some(c) = chars.next() {
    tokens.push(match c {
      '%' => Like::Any,
      '_' => Like::One,
      '\\' => Like::Char(chars.next().unwrap_or('\\')),
      c => Like::Char(c),
    });
  }
  // Positions in the text each prefix of the pattern can end at.
  let mut at = vec![false; text.len() + 1];
  at[0] = true;
  for t in &tokens {
    let mut next = vec![false; text.len() + 1];
    match t {
      Like::Any => {
        let mut reached = false;
        for (i, slot) in next.iter_mut().enumerate() {
          reached |= at[i];
          *slot = reached;
        }
      },
      Like::One => next[1..].copy_from_slice(&at[..text.len()]),
      Like::Char(c) => {
        for (i, ch) in text.iter().enumerate() {
          next[i + 1] = at[i] && ch == c;
        }
      },
    }
    at = next;
  }
  at[text.len()]
}

enum Like {
  Any,
  One,
  Char(char),
}

/// Registers `params_match(params, filter)` and `pg_like(text, pattern)`
/// on `conn`; a filter's text is parsed once per statement.
pub(crate) fn register(conn: &Connection) -> rusqlite::Result<()> {
  conn.create_scalar_function(
    "pg_like",
    2,
    FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
    |ctx| {
      let text: String = ctx.get(0)?;
      let pattern: String = ctx.get(1)?;
      Ok(like(&text, &pattern))
    },
  )?;
  conn.create_scalar_function(
    "params_match",
    2,
    FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
    |ctx| {
      let filter = ctx.get_or_create_aux(1, |v| -> Result<ParamsFilter, FilterError> {
        ParamsFilter::parse(v.as_str().map_err(|e| FilterError(e.to_string()))?)
      })?;
      let params: String = ctx.get(0)?;
      Ok(Json::parse(&params).is_some_and(|p| filter.matches(&p)))
    },
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn holds(filter: &str, params: &str) -> bool {
    ParamsFilter::parse(filter)
      .expect("a filter")
      .matches(&Json::parse(params).expect("JSON"))
  }

  #[test]
  fn operators() {
    let params = r#"["k:abc","k:def",{"decimal":"1.5"},{"account":"k:abc","n":1}]"#;
    assert!(holds(r#"{"array_contains":"k:abc"}"#, params));
    assert!(holds(r#"{"array_contains":["k:def","k:abc"]}"#, params));
    assert!(!holds(r#"{"array_contains":["k:def","k:xyz"]}"#, params));
    assert!(holds(r#"{"array_contains":[{"account":"k:abc"}]}"#, params));
    assert!(holds(r#"{"path":["3","account"],"string_contains":"abc"}"#, params));
    assert!(holds(r#"{"path":["3","account"],"string_starts_with":"k:"}"#, params));
    assert!(!holds(r#"{"path":["3","account"],"string_ends_with":"k:"}"#, params));
    assert!(holds(r#"{"path":["3","n"],"equals":1.0}"#, params));
    assert!(!holds(r#"{"path":["9"],"equals":1}"#, params));
    assert!(holds(r#"{"array_starts_with":"k:abc"}"#, params));
    assert!(holds(r#"{"array_ends_with":{"n":1,"account":"k:abc"}}"#, params));
    assert!(holds(r#"{"equals":["a"]}"#, r#"["a"]"#));
    assert!(ParamsFilter::parse(r#"{"array_has":"x"}"#).is_err());
    assert!(ParamsFilter::parse("[]").is_err());
  }

  #[test]
  fn like_is_postgress() {
    assert!(like("coin.TRANSFER", "%TRANSFER%"));
    assert!(like("coin.TRANSFER_XCHAIN", "%TRANSFER%"));
    assert!(!like("coin.transfer", "%TRANSFER%"));
    assert!(like("REGISTERxDEVICE", "%REGISTER_DEVICE%"));
    assert!(!like("REGISTERxDEVICE", "%REGISTER\\_DEVICE%"));
    assert!(like("a%b", "a\\%b"));
    assert!(like("", "%"));
    assert!(!like("ab", "a"));
  }
}

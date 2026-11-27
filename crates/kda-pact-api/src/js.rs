//! Payload text that survives JavaScript: `JSON.stringify(JSON.parse(cmd))
//! === cmd` (`docs/plans/js-layer.md` section 4.2). A command's hash and
//! signatures cover its text, and some wallets parse the text and write it
//! again before signing, so the text a JavaScript application builds must
//! be the text such a wallet writes back.
//!
//! The reference encoding breaks that in three places, each rewritten
//! here without changing what the payload means:
//!
//! - A bare number in message data or a capability argument is a decimal
//!   to Pact and a float to JavaScript; it becomes `{"decimal": "..."}`.
//! - The gas price is a decimal written in scientific notation; it becomes
//!   a string, which Pact reads as the same decimal.
//! - aeson escapes backspace and form feed as `\u0008` and `\u000c`,
//!   `JSON.stringify` as `\b` and `\f`.
//!
//! JavaScript also moves object keys that look like array indices to the
//! front, which no rewriting can undo, so such keys are refused.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as _;

use kda_pact_value::json::{Json, decimal_from_number};

/// Why a payload has no text that survives JavaScript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientEncodingError {
  /// An object key JavaScript would reorder, at this path.
  IndexKey(String),
  /// A whole number past 2^53 outside message data, at this path.
  UnsafeNumber(String),
}

impl fmt::Display for ClientEncodingError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::IndexKey(path) => write!(
        f,
        "{path}: JavaScript moves object keys that look like array indices, which would change the signed text"
      ),
      Self::UnsafeNumber(path) => write!(f, "{path}: a number JavaScript cannot hold exactly"),
    }
  }
}

impl std::error::Error for ClientEncodingError {}

/// The largest integer a JavaScript number holds exactly.
const MAX_SAFE: u64 = (1 << 53) - 1;

/// `payload`, the reference encoding's text of a payload, rewritten.
pub(crate) fn client_payload(payload: &str) -> Result<String, ClientEncodingError> {
  let json = Json::parse(payload).ok_or_else(|| ClientEncodingError::UnsafeNumber("payload".to_owned()))?;
  let json = rewrite(&json, "", Place::Payload)?;
  let mut out = String::new();
  write(&mut out, &json);
  Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
  Payload,
  /// Inside a Pact value: message data, a capability's arguments, a
  /// verifier's proof.
  Value,
  GasPrice,
}

/// Where a member of an object at `path` is, by its key.
fn place_of(path: &str, key: &str) -> Place {
  let value_paths = [
    "payload.exec.data",
    "payload.cont.data",
    "verifiers.*.proof",
    "signers.*.clist.*.args",
    "verifiers.*.clist.*.args",
  ];
  let full = if path.is_empty() {
    key.to_owned()
  } else {
    format!("{path}.{key}")
  };
  let pattern: String = full
    .split('.')
    .map(|p| if p.bytes().all(|b| b.is_ascii_digit()) { "*" } else { p })
    .collect::<Vec<_>>()
    .join(".");
  if value_paths.contains(&pattern.as_str()) {
    Place::Value
  } else if pattern == "meta.gasPrice" {
    Place::GasPrice
  } else {
    Place::Payload
  }
}

fn rewrite(json: &Json, path: &str, place: Place) -> Result<Json, ClientEncodingError> {
  let at = |key: &str| {
    if path.is_empty() {
      key.to_owned()
    } else {
      format!("{path}.{key}")
    }
  };
  Ok(match json {
    Json::Number(n) => match place {
      Place::Value => Json::object([("decimal", Json::String(decimal_text(n, path)?))]),
      Place::GasPrice => Json::String(decimal_text(n, path)?),
      Place::Payload => safe(n, path)?,
    },
    Json::Array(items) => Json::Array(
      items
        .iter()
        .enumerate()
        .map(|(i, item)| {
          let inner = if place == Place::Value {
            Place::Value
          } else {
            place_of(path, &i.to_string())
          };
          rewrite(item, &at(&i.to_string()), inner)
        })
        .collect::<Result<_, _>>()?,
    ),
    Json::Object(members) => {
      let mut out = BTreeMap::new();
      for (key, value) in members {
        if is_index(key) {
          return Err(ClientEncodingError::IndexKey(at(key)));
        }
        let inner = if place == Place::Value {
          Place::Value
        } else {
          place_of(path, key)
        };
        let value = match (inner, value) {
          // Pact's integer codec, `{"int": n}`, written as a number only
          // when JavaScript holds it exactly.
          (Place::Value, Json::Number(n)) if key == "int" && members.len() == 1 => safe(n, &at(key))?,
          _ => rewrite(value, &at(key), inner)?,
        };
        out.insert(key.clone(), value);
      }
      Json::Object(out)
    },
    other => other.clone(),
  })
}

fn decimal_text(n: &str, path: &str) -> Result<String, ClientEncodingError> {
  decimal_from_number(n)
    .map(|d| d.to_string())
    .ok_or_else(|| ClientEncodingError::UnsafeNumber(path.to_owned()))
}

/// A whole number JavaScript holds exactly, as it writes it.
fn safe(n: &str, path: &str) -> Result<Json, ClientEncodingError> {
  let (sign, digits) = n.strip_prefix('-').map_or(("", n), |d| ("-", d));
  let whole =
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && (digits == "0" || !digits.starts_with('0'));
  match digits.parse::<u64>() {
    Ok(v) if whole && v <= MAX_SAFE => Ok(Json::Number(format!("{sign}{v}"))),
    _ => Err(ClientEncodingError::UnsafeNumber(path.to_owned())),
  }
}

/// A canonical array index, `0` to `2^32 - 2`, which JavaScript orders
/// before every other key.
fn is_index(key: &str) -> bool {
  (key == "0" || (!key.starts_with('0') && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())))
    && key.parse::<u64>().is_ok_and(|v| v < u64::from(u32::MAX))
}

/// JSON as `JSON.stringify` writes it.
fn write(out: &mut String, json: &Json) {
  match json {
    Json::Null => out.push_str("null"),
    Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    Json::Number(n) => out.push_str(n),
    Json::String(s) => string(out, s),
    Json::Array(items) => {
      out.push('[');
      for (i, item) in items.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        write(out, item);
      }
      out.push(']');
    },
    Json::Object(members) => {
      out.push('{');
      for (i, (k, v)) in members.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(out, k);
        out.push(':');
        write(out, v);
      }
      out.push('}');
    },
  }
}

fn string(out: &mut String, s: &str) {
  out.push('"');
  for c in s.chars() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
      '\u{8}' => out.push_str("\\b"),
      '\u{c}' => out.push_str("\\f"),
      '\n' => out.push_str("\\n"),
      '\r' => out.push_str("\\r"),
      '\t' => out.push_str("\\t"),
      c if u32::from(c) < 0x20 => {
        let _ = write!(out, "\\u{:04x}", u32::from(c));
      },
      c => out.push(c),
    }
  }
  out.push('"');
}

#[cfg(test)]
mod tests {
  use super::{ClientEncodingError, client_payload, is_index};

  #[test]
  fn numbers_become_what_javascript_keeps() {
    let reference = r#"{"networkId":null,"payload":{"exec":{"data":{"a":1.5,"b":{"int":12},"c":[0.1,{"int":"9007199254740993"}],"d":"x\u0008y"},"code":"(f)"}},"signers":[{"pubKey":"k","clist":[{"args":[1.0e-2,"s"],"name":"coin.GAS"}]}],"meta":{"creationTime":1700000000,"ttl":600,"gasLimit":2500,"chainId":"0","gasPrice":1.0e-8,"sender":"s"},"nonce":"n"}"#;
    assert_eq!(
      client_payload(reference).unwrap(),
      r#"{"meta":{"chainId":"0","creationTime":1700000000,"gasLimit":2500,"gasPrice":"0.00000001","sender":"s","ttl":600},"networkId":null,"nonce":"n","payload":{"exec":{"code":"(f)","data":{"a":{"decimal":"1.5"},"b":{"int":12},"c":[{"decimal":"0.1"},{"int":"9007199254740993"}],"d":"x\by"}}},"signers":[{"clist":[{"args":[{"decimal":"0.01"},"s"],"name":"coin.GAS"}],"pubKey":"k"}]}"#
    );
  }

  #[test]
  fn index_keys_and_unsafe_numbers_are_refused() {
    let data = r#"{"payload":{"exec":{"data":{"1":true},"code":""}},"meta":{"ttl":600}}"#;
    assert_eq!(
      client_payload(data),
      Err(ClientEncodingError::IndexKey("payload.exec.data.1".to_owned()))
    );
    let ttl = r#"{"meta":{"ttl":9007199254740993}}"#;
    assert_eq!(
      client_payload(ttl),
      Err(ClientEncodingError::UnsafeNumber("meta.ttl".to_owned()))
    );
    assert!(is_index("0") && is_index("4294967294"));
    assert!(!is_index("4294967295") && !is_index("01") && !is_index("-1") && !is_index("a"));
  }
}

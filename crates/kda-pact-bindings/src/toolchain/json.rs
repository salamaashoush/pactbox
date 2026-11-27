//! Converting between `serde_json::Value` and [`Js`] for toolchain types
//! whose codecs already produce or consume JSON (`kda-pact-lsp`,
//! `kda-pact-project` reports, `kda-pact-api` command results).

use serde_json::{Map, Number, Value};

use crate::js::{Js, whole_number};

/// A `serde_json::Value` as a [`Js`] value.
pub(crate) fn from_value(value: &Value) -> Js {
  match value {
    Value::Null => Js::Null,
    Value::Bool(b) => Js::Bool(*b),
    Value::Number(n) => {
      if let Some(u) = n.as_u64() {
        Js::count(u)
      } else if let Some(f) = n.as_f64() {
        Js::Number(f)
      } else {
        Js::String(n.to_string())
      }
    },
    Value::String(s) => Js::String(s.clone()),
    Value::Array(items) => Js::Array(items.iter().map(from_value).collect()),
    Value::Object(fields) => Js::Object(fields.iter().map(|(k, v)| (k.clone(), from_value(v))).collect()),
  }
}

/// A [`Js`] value as a `serde_json::Value`.
pub(crate) fn to_value(value: &Js) -> Value {
  match value {
    Js::Undefined | Js::Null => Value::Null,
    Js::Bool(b) => Value::Bool(*b),
    Js::Number(n) => {
      if let Some(u) = whole_number(*n) {
        Value::Number(Number::from(u))
      } else if n.is_sign_negative()
        && let Some(u) = whole_number(n.abs())
        && let Ok(i) = i64::try_from(u)
      {
        Value::Number(Number::from(-i))
      } else {
        Number::from_f64(*n).map_or(Value::Null, Value::Number)
      }
    },
    Js::BigInt(i) => Value::String(i.to_string()),
    Js::String(s) => Value::String(s.clone()),
    Js::Array(items) => Value::Array(items.iter().map(to_value).collect()),
    Js::Object(fields) => {
      let mut map = Map::with_capacity(fields.len());
      for (k, v) in fields {
        if !matches!(v, Js::Undefined) {
          map.insert(k.clone(), to_value(v));
        }
      }
      Value::Object(map)
    },
  }
}

//! Pact values across the boundary (`docs/plans/js-layer.md` section 4.7).
//! Integers are `BigInt`s everywhere and a JavaScript number is never a
//! Pact value, since it cannot say whether it is an integer or a decimal.
//! Where the Pact type is known (a generated call's arguments and result,
//! a capability's arguments) a decimal or a time is a string in Pact's own
//! text; where it is not, values take Pact's JSON forms
//! (`{decimal: "1.5"}`, `{time: "..."}`, guards and module references as
//! their JSON objects), read and written by `kda-pact-value`'s codec.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_api::ModuleDescriptor;
use kda_pact_num::{Decimal, Integer, NumLiteral, parse_num_literal};
use kda_pact_value::json::{Json, decimal_from_number};
use kda_pact_value::time::ISO_FORMAT;
use kda_pact_value::{Field, Object, PactValue, PrimType, Text, Time, Type};

use crate::js::{BindingError, Js, Result};

/// Times with a fraction: microseconds, as Pact keeps them.
const MICROS_FORMAT: &str = "%Y-%m-%dT%H:%M:%S.%vZ";

/// A value from JavaScript, read as `ty` where it is known, resolving any
/// bound module references with `bindings`.
pub(crate) fn from_js(
  value: &Js,
  ty: Option<&Type>,
  path: &str,
  bindings: &BTreeMap<String, String>,
) -> Result<PactValue> {
  let wrong = |what: &str| Err(BindingError::value(format!("{path}: expected {what}")));
  match (ty, value) {
    (Some(Type::Prim(PrimType::Integer)), Js::BigInt(i)) => Ok(PactValue::Integer(i.clone())),
    (Some(Type::Prim(PrimType::Integer)), _) => wrong("an integer as a bigint"),
    (Some(Type::Prim(PrimType::Decimal)), Js::String(s)) => decimal(s, path).map(PactValue::Decimal),
    (Some(Type::Prim(PrimType::Decimal)), _) => wrong("a decimal, as decimal(\"1.5\") makes it"),
    (Some(Type::Prim(PrimType::Time)), Js::String(s)) => time(s, path).map(PactValue::Time),
    (Some(Type::Prim(PrimType::Time)), _) => wrong("a time, as time(...) makes it"),
    (Some(Type::Prim(PrimType::String)), Js::String(s)) => Ok(PactValue::String(Text::from(s.as_str()))),
    (Some(Type::Prim(PrimType::String)), _) => wrong("a string"),
    (Some(Type::Prim(PrimType::Bool)), Js::Bool(b)) => Ok(PactValue::Bool(*b)),
    (Some(Type::Prim(PrimType::Bool)), _) => wrong("a boolean"),
    (Some(Type::Prim(PrimType::Unit)), Js::Null) => Ok(PactValue::Unit),
    (Some(Type::Prim(PrimType::Unit)), _) => wrong("null"),
    (Some(Type::List(t)), Js::Array(items)) => Ok(PactValue::List(
      items
        .iter()
        .enumerate()
        .map(|(i, v)| from_js(v, Some(t), &format!("{path}.{i}"), bindings))
        .collect::<Result<Arc<[_]>>>()?,
    )),
    (Some(Type::List(_)), _) => wrong("an array"),
    (Some(Type::Object(schema)), Js::Object(given)) if !schema.fields.is_empty() => {
      if let Some((k, _)) = given
        .iter()
        .find(|(k, _)| !schema.fields.contains_key(&Field(Text::from(k.as_str()))))
      {
        return Err(BindingError::value(format!("{path}: no field {k} in the schema")));
      }
      let fields = schema
        .fields
        .iter()
        .map(|(field, t)| match value.get(&field.0) {
          Js::Undefined => Err(BindingError::value(format!("{path}: no field {}", field.0))),
          v => Ok((
            field.clone(),
            from_js(v, Some(t), &format!("{path}.{}", field.0), bindings)?,
          )),
        })
        .collect::<Result<Vec<_>>>()?;
      Ok(PactValue::Object(Arc::new(Object::from_fields(fields))))
    },
    (Some(Type::Object(schema)), _) if !schema.fields.is_empty() => wrong("an object"),
    _ => untyped(value, path, bindings),
  }
}

/// A value from JavaScript in Pact's JSON forms, resolving any bound module
/// references with `bindings`.
pub(crate) fn untyped(value: &Js, path: &str, bindings: &BTreeMap<String, String>) -> Result<PactValue> {
  let json = to_json(value, path, bindings)?;
  PactValue::from_json(&json).ok_or_else(|| BindingError::value(format!("{path}: not a Pact value")))
}

fn to_json(value: &Js, path: &str, bindings: &BTreeMap<String, String>) -> Result<Json> {
  Ok(match value {
    Js::Null => Json::Null,
    Js::Bool(b) => Json::Bool(*b),
    Js::String(s) => Json::String(s.clone()),
    Js::BigInt(i) => Json::object([("int", Json::String(i.to_string()))]),
    Js::Number(_) => {
      return Err(BindingError::value(format!(
        "{path}: a JavaScript number is neither an integer nor a decimal; use a bigint or decimal(...)"
      )));
    },
    Js::Undefined => return Err(BindingError::value(format!("{path}: undefined is not a Pact value"))),
    Js::Array(items) => Json::Array(
      items
        .iter()
        .enumerate()
        .map(|(i, v)| to_json(v, &format!("{path}.{i}"), bindings))
        .collect::<Result<_>>()?,
    ),
    Js::Object(fields) => {
      // A bound module reference `{ boundRef: "<descriptor>" }` resolves against the network's bindings.
      if let [(key, Js::String(desc))] = fields.as_slice()
        && key == "boundRef"
      {
        let descriptor = ModuleDescriptor::parse(desc).map_err(|e| BindingError::value(format!("{path}: {e}")))?;
        let reference = descriptor
          .module_ref(bindings)
          .map_err(|e| BindingError::value(format!("{path}: {e}")))?;
        let text = PactValue::ModRef(Arc::new(reference)).to_stable_json();
        return Json::parse(&text).ok_or_else(|| BindingError::value(format!("{path}: not a module reference")));
      }
      // A time with a fraction is Pact's `timep`.
      if let [(key, Js::String(t))] = fields.as_slice()
        && key == "time"
        && t.contains('.')
      {
        return Ok(Json::object([("timep", Json::String(t.clone()))]));
      }
      Json::object(
        fields
          .iter()
          .map(|(k, v)| Ok((k.clone(), to_json(v, &format!("{path}.{k}"), bindings)?)))
          .collect::<Result<Vec<_>>>()?,
      )
    },
  })
}

/// A value for JavaScript, written as `ty` where it is known.
pub(crate) fn to_js(value: &PactValue, ty: Option<&Type>) -> Js {
  match (value, ty) {
    (PactValue::Integer(i), _) => Js::BigInt(i.clone()),
    (PactValue::Decimal(d), Some(Type::Prim(PrimType::Decimal))) => Js::String(d.to_pact_string()),
    (PactValue::Time(t), Some(Type::Prim(PrimType::Time))) => Js::String(time_text(*t)),
    (PactValue::List(items), Some(Type::List(t))) => Js::Array(items.iter().map(|v| to_js(v, Some(t))).collect()),
    (PactValue::Object(o), Some(Type::Object(schema) | Type::Table(schema))) if !schema.fields.is_empty() => {
      Js::Object(
        o.iter()
          .map(|(k, v)| (k.0.to_string(), to_js(v, schema.fields.get(k))))
          .collect(),
      )
    },
    _ => from_stable(&Json::parse(&value.to_stable_json()).unwrap_or(Json::Null)),
  }
}

/// Pact's stable JSON as JavaScript: `{"int": n}` a bigint, any other
/// number a `{decimal}`, `{"time"}` and `{"timep"}` a `{time}`.
fn from_stable(json: &Json) -> Js {
  match json {
    Json::Null => Js::Null,
    Json::Bool(b) => Js::Bool(*b),
    Json::String(s) => Js::String(s.clone()),
    Json::Number(n) => tagged(
      "decimal",
      decimal_from_number(n).map_or_else(|| n.clone(), |d| d.to_pact_string()),
    ),
    Json::Array(items) => Js::Array(items.iter().map(from_stable).collect()),
    Json::Object(members) => {
      if let [(key, v)] = members.iter().collect::<Vec<_>>().as_slice() {
        match (key.as_str(), v) {
          ("int", Json::Number(n) | Json::String(n)) => {
            if let Some(i) = Integer::parse(n) {
              return Js::BigInt(i);
            }
          },
          ("time" | "timep", Json::String(t)) => return tagged("time", t.clone()),
          ("decimal", Json::String(t)) => {
            if let Some(d) = Decimal::read_haskell(t) {
              return tagged("decimal", d.to_pact_string());
            }
          },
          _ => {},
        }
      }
      Js::Object(members.iter().map(|(k, v)| (k.clone(), from_stable(v))).collect())
    },
  }
}

fn tagged(key: &str, text: String) -> Js {
  Js::object([(key, Js::String(text))])
}

/// Pact's decimal text, `1.5` or `100` or `100.0`.
pub(crate) fn decimal(text: &str, path: &str) -> Result<Decimal> {
  match parse_num_literal(text.trim()) {
    Some(NumLiteral::Decimal(d)) => Ok(d),
    Some(NumLiteral::Integer(i)) => Ok(Decimal::from_integer(i)),
    None => Err(BindingError::value(format!("{path}: {text:?} is not a decimal"))),
  }
}

/// A time in Pact's format, with microseconds or whole seconds.
pub(crate) fn time(text: &str, path: &str) -> Result<Time> {
  Time::parse(ISO_FORMAT, text)
    .or_else(|| Time::parse(MICROS_FORMAT, text))
    .ok_or_else(|| {
      BindingError::value(format!(
        "{path}: {text:?} is not a time such as 2024-01-01T00:00:00.123456Z"
      ))
    })
}

/// A time from Pact's text or JavaScript's `Date#toISOString`, as Pact
/// writes it: whole seconds, or microseconds.
pub(crate) fn time_from_iso(text: &str, path: &str) -> Result<String> {
  Time::parse("%Y-%m-%dT%H:%M:%S%QZ", text).map(time_text).ok_or_else(|| {
    BindingError::value(format!(
      "{path}: {text:?} is not a time such as 2024-01-01T00:00:00.123456Z"
    ))
  })
}

pub(crate) fn time_text(t: Time) -> String {
  if t.posix_micros() % 1_000_000 == 0 {
    t.format(ISO_FORMAT)
  } else {
    t.format(MICROS_FORMAT)
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_value::{PactValue, PrimType, Type};

  use super::{from_js, to_js, untyped};
  use crate::js::Js;

  fn stable(v: &PactValue) -> String {
    v.to_stable_json()
  }

  #[test]
  fn typed_positions_take_bigints_and_pact_text() {
    let none = std::collections::BTreeMap::new();
    let decimal = Type::Prim(PrimType::Decimal);
    let integer = Type::Prim(PrimType::Integer);
    let time = Type::Prim(PrimType::Time);
    let v = from_js(&Js::string("100.0"), Some(&decimal), "a0", &none).unwrap();
    assert!(matches!(v, PactValue::Decimal(_)));
    assert_eq!(to_js(&v, Some(&decimal)), Js::string("100.0"));
    let big = kda_pact_num::Integer::parse("170141183460469231731687303715884105727").unwrap();
    let v = from_js(&Js::BigInt(big.clone()), Some(&integer), "a0", &none).unwrap();
    assert_eq!(to_js(&v, Some(&integer)), Js::BigInt(big));
    assert!(from_js(&Js::Number(1.0), Some(&integer), "a0", &none).is_err());
    assert!(from_js(&Js::Number(1.5), Some(&decimal), "a0", &none).is_err());
    let t = from_js(&Js::string("2024-01-01T00:00:00.123456Z"), Some(&time), "a0", &none).unwrap();
    assert_eq!(to_js(&t, Some(&time)), Js::string("2024-01-01T00:00:00.123456Z"));
  }

  #[test]
  fn untyped_positions_take_pact_json_forms() {
    let none = std::collections::BTreeMap::new();
    let v = untyped(
      &Js::object([
        ("d", Js::object([("decimal", Js::string("1.5"))])),
        ("t", Js::object([("time", Js::string("2024-01-01T00:00:00.5Z"))])),
        ("i", Js::BigInt(7.into())),
        (
          "k",
          Js::object([
            ("keys", Js::Array(vec![Js::string("k")])),
            ("pred", Js::string("keys-all")),
          ]),
        ),
      ]),
      "data",
      &none,
    )
    .unwrap();
    let PactValue::Object(o) = &v else {
      panic!("{}", stable(&v))
    };
    let kinds: Vec<&str> = o
      .iter()
      .map(|(_, v)| match v {
        PactValue::Decimal(_) => "decimal",
        PactValue::Time(_) => "time",
        PactValue::Integer(_) => "integer",
        PactValue::Guard(_) => "guard",
        _ => "other",
      })
      .collect();
    assert_eq!(kinds, ["decimal", "integer", "guard", "time"]);
    let back = to_js(&v, None);
    assert_eq!(back.get("d"), &Js::object([("decimal", Js::string("1.5"))]));
    assert_eq!(back.get("i"), &Js::BigInt(7.into()));
    assert!(matches!(back.get("t").get("time"), Js::String(_)));
    assert!(untyped(&Js::Number(1.0), "x", &none).is_err());
  }
}

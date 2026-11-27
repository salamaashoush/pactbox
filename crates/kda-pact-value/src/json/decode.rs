//! Reading values from JSON as the reference's stable decoder does:
//! transaction data, `env-data`, and rows written by Pact 4.
//!
//! The decoder tries each reading in the reference's order (literal, list,
//! guard, module reference, time, capability token, table, object), so an
//! object that has an `int` key is an integer whatever else it holds, and a
//! JSON number is always a decimal.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_crypto::PactHash;
use kda_pact_num::{Decimal, Integer, Rounding};

use crate::names::{
  DefPactId, Field, FullyQualifiedName, Hash, KeySetName, ModuleHash, ModuleName, NamespaceName, QualifiedName,
  TableName, Text,
};
use crate::time::{ISO_FORMAT, Time};
use crate::types::{PrimType, Schema, Type};
use crate::value::{
  CapToken, CapabilityGuard, DefPactGuard, Guard, KeySet, KeySetPredicate, ModRef, ModuleGuard, Object, PactValue,
  TableValue, UserGuard,
};

/// A parsed JSON document. Numbers keep their text; of duplicate object
/// keys the first is kept, as the reference's decoder does.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
  Null,
  Bool(bool),
  Number(String),
  String(String),
  Array(Vec<Json>),
  Object(BTreeMap<String, Json>),
}

/// Documents nest as deep as their text does, so they are taken apart
/// iteratively rather than by the recursive default drop.
impl Drop for Json {
  fn drop(&mut self) {
    if !self.nests() {
      return;
    }
    let mut pending = Vec::new();
    self.take_children(&mut pending);
    while let Some(mut json) = pending.pop() {
      json.take_children(&mut pending);
    }
  }
}

impl Json {
  fn is_container(&self) -> bool {
    matches!(self, Json::Array(_) | Json::Object(_))
  }

  /// Whether a child is itself a container: only then can the default
  /// drop recurse more than one level.
  fn nests(&self) -> bool {
    match self {
      Json::Array(items) => items.iter().any(Json::is_container),
      Json::Object(members) => members.values().any(Json::is_container),
      Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => false,
    }
  }

  fn take_children(&mut self, into: &mut Vec<Json>) {
    match self {
      Json::Array(items) => into.append(items),
      Json::Object(members) => into.extend(std::mem::take(members).into_values()),
      Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => {},
    }
  }

  #[must_use]
  pub fn get(&self, key: &str) -> Option<&Json> {
    match self {
      Json::Object(m) => m.get(key),
      _ => None,
    }
  }

  /// aeson's `.:?`: absent and `null` are both `Nothing`.
  #[must_use]
  pub fn get_opt(&self, key: &str) -> Option<&Json> {
    self.get(key).filter(|v| **v != Json::Null)
  }

  #[must_use]
  pub fn as_str(&self) -> Option<&str> {
    match self {
      Json::String(s) => Some(s),
      _ => None,
    }
  }

  #[must_use]
  pub fn as_array(&self) -> Option<&[Json]> {
    match self {
      Json::Array(a) => Some(a),
      _ => None,
    }
  }

  /// An object of these members; a later duplicate key replaces an
  /// earlier one.
  #[must_use]
  pub fn object<K: Into<String>>(members: impl IntoIterator<Item = (K, Json)>) -> Self {
    Json::Object(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
  }

  /// The document as text: numbers as they were read, strings escaped as
  /// aeson escapes them, object members in key order.
  #[must_use]
  pub fn encode(&self) -> String {
    let mut out = String::new();
    self.write(&mut out);
    out
  }

  fn write(&self, out: &mut String) {
    match self {
      Json::Null => out.push_str("null"),
      Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
      Json::Number(n) => out.push_str(n),
      Json::String(s) => crate::json::string(out, s),
      Json::Array(items) => crate::json::array(out, items, |out, j| j.write(out)),
      Json::Object(members) => {
        out.push('{');
        for (i, (k, v)) in members.iter().enumerate() {
          if i > 0 {
            out.push(',');
          }
          crate::json::string(out, k);
          out.push(':');
          v.write(out);
        }
        out.push('}');
      },
    }
  }
}

/// A JSON number as an exact rational `coefficient * 10^exponent`.
fn number_parts(text: &str) -> Option<(Integer, i64)> {
  let (mantissa, exp) = match text.find(['e', 'E']) {
    Some(i) => (&text[..i], text[i + 1..].parse::<i64>().ok()?),
    None => (text, 0),
  };
  let (int, frac) = mantissa.split_once('.').unwrap_or((mantissa, ""));
  let coefficient = Integer::parse(&format!("{int}{frac}"))?;
  Some((coefficient, exp.checked_sub(i64::try_from(frac.len()).ok()?)?))
}

/// Exponents past this are refused instead of computing a power of ten
/// with billions of digits.
const MAX_EXPONENT: i64 = 100_000;

/// The number as a decimal of at most 255 places: exact, or rounded half
/// to even at 255 places (`realFracToDecimal 255`).
fn at_most_255_places(text: &str) -> Option<Decimal> {
  let (c, e) = number_parts(text)?;
  if e.abs() > MAX_EXPONENT {
    return None;
  }
  let pow = |n: u64| u32::try_from(n).ok().map(Integer::ten_pow);
  if e >= 0 {
    return Some(Decimal::from_integer(&c * &pow(e.unsigned_abs())?));
  }
  let places = e.unsigned_abs();
  match u8::try_from(places) {
    Ok(p) => Some(Decimal::new(p, c)),
    Err(_) => Decimal::new(255, c).div(&Decimal::from_integer(pow(places - 255)?)),
  }
}

/// aeson's `Number` as a `Decimal`: `fromRational . toRational`,
/// normalised.
#[must_use]
pub fn decimal_from_number(text: &str) -> Option<Decimal> {
  at_most_255_places(text).map(|d| d.normalize())
}

/// aeson's `Number` as an `Integer`: Scientific's `round`, half to even.
/// Beyond 255 fractional digits the value is first rounded at 255 places.
#[must_use]
pub fn integer_from_number(text: &str) -> Option<Integer> {
  at_most_255_places(text).map(|d| d.round_with(Rounding::HalfEven, 0).mantissa().clone())
}

impl PactValue {
  /// Decodes a value from its stable JSON text.
  #[must_use]
  pub fn from_stable_json(text: &str) -> Option<Self> {
    pact_value(&Json::parse(text)?)
  }

  /// Decodes a value from parsed JSON.
  #[must_use]
  pub fn from_json(json: &Json) -> Option<Self> {
    pact_value(json)
  }
}

fn text(j: &Json) -> Option<Text> {
  j.as_str().map(Text::from)
}

fn pact_value(j: &Json) -> Option<PactValue> {
  kda_pact_syntax::stack::grow(|| pact_value_inner(j))
}

fn pact_value_inner(j: &Json) -> Option<PactValue> {
  literal(j)
    .or_else(|| list(j))
    .or_else(|| guard(j).map(|g| PactValue::Guard(Arc::new(g))))
    .or_else(|| mod_ref(j).map(|m| PactValue::ModRef(Arc::new(m))))
    .or_else(|| time(j).map(PactValue::Time))
    .or_else(|| cap_token(j))
    .or_else(|| table(j))
    .or_else(|| object(j, pact_value))
}

fn literal(j: &Json) -> Option<PactValue> {
  match j {
    Json::Number(n) => decimal_from_number(n).map(PactValue::Decimal),
    Json::String(s) => Some(PactValue::String(s.as_str().into())),
    Json::Bool(b) => Some(PactValue::Bool(*b)),
    Json::Null => Some(PactValue::Unit),
    Json::Object(_) => integer_codec(j)
      .map(PactValue::Integer)
      .or_else(|| decimal_codec(j).map(PactValue::Decimal)),
    Json::Array(_) => None,
  }
}

fn integer_codec(j: &Json) -> Option<Integer> {
  match j.get("int")? {
    Json::Number(n) => integer_from_number(n),
    Json::String(s) => Integer::read_haskell(s),
    _ => None,
  }
}

fn decimal_codec(j: &Json) -> Option<Decimal> {
  Decimal::read_haskell(j.get("decimal")?.as_str()?)
}

fn list(j: &Json) -> Option<PactValue> {
  let items: Option<Vec<PactValue>> = j.as_array()?.iter().map(pact_value).collect();
  Some(PactValue::List(items?.into()))
}

fn object(j: &Json, value: fn(&Json) -> Option<PactValue>) -> Option<PactValue> {
  let Json::Object(m) = j else { return None };
  let fields: Option<Vec<(Field, PactValue)>> = m
    .iter()
    .map(|(k, v)| Some((Field(k.as_str().into()), value(v)?)))
    .collect();
  Some(PactValue::Object(Arc::new(Object::from_fields(fields?))))
}

fn values(j: &Json, value: fn(&Json) -> Option<PactValue>) -> Option<Vec<PactValue>> {
  j.as_array()?.iter().map(value).collect()
}

fn predicate(s: &str) -> Option<KeySetPredicate> {
  KeySetPredicate::parse(s)
}

impl KeySet {
  /// A keyset's stable JSON: `{"keys": [...], "pred": ...}` (the predicate
  /// optional), or a bare list of keys under `keys-all`.
  #[must_use]
  pub fn from_stable_json(json: &str) -> Option<Self> {
    let j = Json::parse(json)?;
    keyset(&j).or_else(|| {
      let keys: Option<BTreeSet<Text>> = j.as_array()?.iter().map(text).collect();
      Some(KeySet {
        keys: keys?,
        predicate: KeySetPredicate::KeysAll,
      })
    })
  }
}

fn keyset(j: &Json) -> Option<KeySet> {
  let keys: Option<BTreeSet<Text>> = j.get("keys")?.as_array()?.iter().map(text).collect();
  let predicate = match j.get_opt("pred") {
    None => KeySetPredicate::KeysAll,
    Some(p) => predicate(p.as_str()?)?,
  };
  Some(KeySet { keys: keys?, predicate })
}

fn keyset_name(j: &Json) -> Option<KeySetName> {
  match j {
    Json::String(s) => Some(KeySetName {
      name: s.as_str().into(),
      namespace: None,
    }),
    Json::Object(_) => Some(KeySetName {
      name: text(j.get("ksn")?)?,
      namespace: match j.get_opt("ns") {
        Some(ns) => Some(NamespaceName(text(ns)?)),
        None => None,
      },
    }),
    _ => None,
  }
}

fn qualified_name(j: &Json) -> Option<QualifiedName> {
  QualifiedName::parse(j.as_str()?)
}

fn module_name(j: &Json) -> Option<ModuleName> {
  let name = j.get("name")?.as_str()?;
  ModuleName::parse(name)?;
  let namespace = match j.get_opt("namespace") {
    Some(ns) => Some(NamespaceName(text(ns)?)),
    None => None,
  };
  Some(ModuleName::new(name, namespace))
}

fn guard_with(j: &Json, value: fn(&Json) -> Option<PactValue>) -> Option<Guard> {
  if let Some(ks) = keyset(j) {
    return Some(Guard::KeySet(ks));
  }
  if let Some(k) = j.get("keysetref").and_then(keyset_name) {
    return Some(Guard::KeySetRef(k));
  }
  if let (Some(f), Some(args)) = (j.get("fun"), j.get("args"))
    && let (Some(function), Some(args)) = (qualified_name(f), values(args, value))
  {
    return Some(Guard::User(UserGuard { function, args }));
  }
  if let (Some(n), Some(args)) = (j.get("cgName"), j.get("cgArgs"))
    && let (Some(name), Some(args)) = (qualified_name(n), values(args, value))
  {
    let pact_id = match j.get_opt("cgPactId") {
      Some(p) => Some(DefPactId(text(p)?)),
      None => None,
    };
    return Some(Guard::Capability(CapabilityGuard { name, args, pact_id }));
  }
  if let (Some(m), Some(n)) = (j.get("moduleName"), j.get("name"))
    && let (Some(module), Some(name)) = (module_name(m), text(n))
  {
    return Some(Guard::Module(ModuleGuard { module, name }));
  }
  let pact_id = DefPactId(text(j.get("pactId")?)?);
  let name = text(j.get("name")?)?;
  Some(Guard::DefPact(DefPactGuard { pact_id, name }))
}

fn guard(j: &Json) -> Option<Guard> {
  guard_with(j, pact_value)
}

impl Guard {
  /// A guard in the stable JSON encoding, as Pact 4 rows store it.
  #[must_use]
  pub fn from_json(j: &Json) -> Option<Self> {
    guard(j)
  }
}

fn mod_ref(j: &Json) -> Option<ModRef> {
  let module = module_name(j.get("refName")?)?;
  let implements = match j.get_opt("refSpec") {
    None => BTreeSet::new(),
    Some(spec) => spec.as_array()?.iter().map(module_name).collect::<Option<_>>()?,
  };
  Some(ModRef { module, implements })
}

fn time(j: &Json) -> Option<Time> {
  j.get("time")
    .and_then(Json::as_str)
    .and_then(|t| Time::parse(ISO_FORMAT, t))
    .or_else(|| Time::parse("%Y-%m-%dT%H:%M:%S.%vZ", j.get("timep")?.as_str()?))
}

fn cap_token_with(j: &Json, value: fn(&Json) -> Option<PactValue>) -> Option<CapToken> {
  let name = FullyQualifiedName::parse(j.get("#ctName")?.as_str()?)?;
  let args = values(j.get("#ctArgs")?, value)?;
  Some(CapToken { name, args })
}

fn cap_token(j: &Json) -> Option<PactValue> {
  cap_token_with(j, pact_value).map(|c| PactValue::CapToken(Arc::new(c)))
}

fn schema(j: &Json) -> Option<Schema> {
  let name = qualified_name(j.get("sc_name")?)?;
  let Json::Object(m) = j.get("sc_fields")? else {
    return None;
  };
  let fields = m
    .iter()
    .map(|(k, t)| Some((Field(k.as_str().into()), ty(t)?)))
    .collect::<Option<_>>()?;
  Some(Schema { name, fields })
}

fn ty(j: &Json) -> Option<Type> {
  kda_pact_syntax::stack::grow(|| ty_inner(j))
}

fn ty_inner(j: &Json) -> Option<Type> {
  if let Some(s) = j.as_str() {
    return Some(match s {
      "integer" => Type::Prim(PrimType::Integer),
      "decimal" => Type::Prim(PrimType::Decimal),
      "string" => Type::Prim(PrimType::String),
      "bool" => Type::Prim(PrimType::Bool),
      "time" => Type::Prim(PrimType::Time),
      "guard" => Type::Prim(PrimType::Guard),
      "unit" => Type::Prim(PrimType::Unit),
      "list" => Type::AnyList,
      "object" => Type::AnyObject,
      "*" => Type::Any,
      "cap-token" => Type::CapToken,
      _ => return None,
    });
  }
  j.get("tylist")
    .and_then(ty)
    .map(|t| Type::List(Box::new(t)))
    .or_else(|| j.get("tyobject").and_then(schema).map(Type::Object))
    .or_else(|| {
      let ms = j.get("tymodref")?.as_array()?;
      ms.iter().map(module_name).collect::<Option<_>>().map(Type::ModRef)
    })
    .or_else(|| j.get("tytable").and_then(schema).map(Type::Table))
}

fn table(j: &Json) -> Option<PactValue> {
  let name = TableName::parse_json_safe(j.get(":tableName")?.as_str()?)?;
  let hash = PactHash::parse(j.get(":moduleHash")?.as_str()?)?;
  let schema = schema(j.get(":schema")?)?;
  Some(PactValue::Table(Arc::new(TableValue {
    name,
    hash: ModuleHash(Hash(hash.as_bytes().as_slice().into())),
    schema,
  })))
}

/// A Pact 4 row (`{"$d": {...}}`, or a bare object of values) as the
/// reference still reads it: non-scalar values are tagged
/// `{"$t": "o"|"g"|"ct"|"tv"|"m", "$v": ...}`.
#[must_use]
pub fn decode_legacy_row(text: &str) -> Option<Object> {
  let j = Json::parse(text)?;
  let row = j
    .get("$d")
    .and_then(|d| object(d, row_value))
    .or_else(|| object(&j, pact_value));
  row?.into_object().map(Arc::unwrap_or_clone)
}

fn row_value(j: &Json) -> Option<PactValue> {
  if let Some(v) = literal(j) {
    return Some(v);
  }
  if let Some(t) = time(j) {
    return Some(PactValue::Time(t));
  }
  if let Some(items) = j.as_array() {
    let items: Option<Vec<PactValue>> = items.iter().map(row_value).collect();
    return Some(PactValue::List(items?.into()));
  }
  let v = j.get("$v")?;
  match j.get("$t")?.as_str()? {
    "o" => object(v, row_value),
    "g" => guard_with(v, row_value).map(|g| PactValue::Guard(Arc::new(g))),
    "ct" => cap_token_with(v, row_value).map(|c| PactValue::CapToken(Arc::new(c))),
    "tv" => table(v),
    "m" => {
      let module = module_name(v.get("refName")?)?;
      let implements = v.get("refSpec")?;
      let implements = match implements {
        Json::Null => BTreeSet::new(),
        spec => spec.as_array()?.iter().map(module_name).collect::<Option<_>>()?,
      };
      Some(PactValue::ModRef(Arc::new(ModRef { module, implements })))
    },
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::{Json, PactValue, decode_legacy_row};

  #[test]
  fn documents_encode_as_read() {
    let text = r#"{"b":[1,2.50,null,true],"a":"x\"y\n","c":{}}"#;
    let json = Json::parse(text).expect("json");
    assert_eq!(json.encode(), r#"{"a":"x\"y\n","b":[1,2.50,null,true],"c":{}}"#);
  }

  fn round(json: &str) -> Option<(String, String)> {
    PactValue::from_stable_json(json).map(|v| (v.type_name().to_string(), v.to_stable_json()))
  }

  // Checked against pact 5.4.1: `[(typeof (read-msg "x")) (read-msg "x")]`
  // through `/local`, with `x` set to each JSON text.
  #[test]
  fn decodes_numbers_like_the_reference() {
    let cases: Vec<(&str, &str, String)> = vec![
      ("1", "decimal", "1".into()),
      ("1.50", "decimal", "1.5".into()),
      ("1e3", "decimal", "1000".into()),
      ("1.5e-3", "decimal", "1.5e-3".into()),
      ("-0", "decimal", "0".into()),
      (
        "12345678901234567890123",
        "decimal",
        r#"{"decimal":"12345678901234567890123"}"#.into(),
      ),
      ("1e-400", "decimal", "0".into()),
      ("1.5e-255", "decimal", "2.0e-255".into()),
      ("0.5e-255", "decimal", "0".into()),
      ("2.5e-256", "decimal", "0".into()),
      (r#"{"int":1.5}"#, "integer", r#"{"int":2}"#.into()),
      (r#"{"int":2.5}"#, "integer", r#"{"int":2}"#.into()),
      (r#"{"int":" ( -12 ) "}"#, "integer", r#"{"int":-12}"#.into()),
      (r#"{"int":"- 12"}"#, "integer", r#"{"int":-12}"#.into()),
      (r#"{"int":"0x1F"}"#, "integer", r#"{"int":31}"#.into()),
      (r#"{"int":"0o17"}"#, "integer", r#"{"int":15}"#.into()),
      (r#"{"int":"+12"}"#, "object", r#"{"int":"+12"}"#.into()),
      (r#"{"int":"1e3"}"#, "object", r#"{"int":"1e3"}"#.into()),
      (r#"{"int":1,"keys":[]}"#, "integer", r#"{"int":1}"#.into()),
    ];
    for (json, ty, out) in cases {
      assert_eq!(round(json), Some((ty.to_owned(), out)), "{json}");
    }
  }

  // Checked against pact 5.4.1, as above.
  #[test]
  fn decodes_guards_and_objects_like_the_reference() {
    let cap_token = format!(
      r##"{{"#ctName":"m.C.{{{h}}}","#ctArgs":[1]}}"##,
      h = "DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g"
    );
    let cases: Vec<(&str, &str, String)> = vec![
      (r#"{"decimal":"1.50"}"#, "decimal", "1.5".into()),
      (r#"{"decimal":" -1.5e2 "}"#, "decimal", "-150".into()),
      (r#"{"decimal":"+1.5"}"#, "decimal", "1.5".into()),
      (r#"{"decimal":"1."}"#, "object", r#"{"decimal":"1."}"#.into()),
      (r#"{"decimal":"1e-300"}"#, "object", r#"{"decimal":"1e-300"}"#.into()),
      (
        r#"{"keys":["b","a"],"pred":null}"#,
        "guard",
        r#"{"pred":"keys-all","keys":["a","b"]}"#.into(),
      ),
      (
        r#"{"keys":["a"],"pred":"m.p"}"#,
        "guard",
        r#"{"pred":"m.p","keys":["a"]}"#.into(),
      ),
      (
        r#"{"keys":["a"],"pred":"keys-any","extra":1}"#,
        "guard",
        r#"{"pred":"keys-any","keys":["a"]}"#.into(),
      ),
      (
        r#"{"keys":["a"],"pred":"a b"}"#,
        "object",
        r#"{"pred":"a b","keys":["a"]}"#.into(),
      ),
      (
        r#"{"keysetref":{"ns":"n","ksn":"k"}}"#,
        "guard",
        r#"{"keysetref":{"ns":"n","ksn":"k"}}"#.into(),
      ),
      (r#"{"keysetref":"a b"}"#, "guard", r#"{"keysetref":"a b"}"#.into()),
      (
        r#"{"fun":"m.f","args":[1]}"#,
        "guard",
        r#"{"args":[1],"fun":"m.f"}"#.into(),
      ),
      (
        r#"{"fun":"f","args":[1]}"#,
        "object",
        r#"{"args":[1],"fun":"f"}"#.into(),
      ),
      (
        r#"{"cgName":"m.C","cgArgs":[],"cgPactId":"p"}"#,
        "guard",
        r#"{"cgPactId":"p","cgArgs":[],"cgName":"m.C"}"#.into(),
      ),
      (
        r#"{"moduleName":{"name":"m","namespace":null},"name":"g"}"#,
        "guard",
        r#"{"moduleName":{"namespace":null,"name":"m"},"name":"g"}"#.into(),
      ),
      (
        r#"{"pactId":"p","name":"n"}"#,
        "guard",
        r#"{"pactId":"p","name":"n"}"#.into(),
      ),
      (
        r#"{"refName":{"name":"m"},"refSpec":[{"name":"i","namespace":"ns"}]}"#,
        "module{ns.i}",
        r#"{"refSpec":[{"namespace":"ns","name":"i"}],"refName":{"namespace":null,"name":"m"}}"#.into(),
      ),
      (
        r#"{"refName":{"name":"m.x"}}"#,
        "module{}",
        r#"{"refSpec":[],"refName":{"namespace":null,"name":"m.x"}}"#.into(),
      ),
      (
        r#"{"refName":{"name":"m x"}}"#,
        "object",
        r#"{"refName":{"name":"m x"}}"#.into(),
      ),
      (
        r#"{"timep":"2020-01-01T00:00:00.5Z"}"#,
        "time",
        r#"{"time":"2020-01-01T00:00:00Z"}"#.into(),
      ),
      (
        r#"{"time":"bad","timep":"2020-01-01T00:00:00.000001Z"}"#,
        "time",
        r#"{"timep":"2020-01-01T00:00:00.000001Z"}"#.into(),
      ),
      (&cap_token, "CAPTOKEN", cap_token.clone()),
      (r#"{"a":1,"a":2}"#, "object", r#"{"a":1}"#.into()),
      (r#"[1,"a",null,true]"#, "list", r#"[1,"a",null,true]"#.into()),
      (r#""\u00e9\ud83d\ude00""#, "string", "\"\u{e9}\u{1f600}\"".into()),
    ];
    for (json, ty, out) in cases {
      assert_eq!(round(json), Some((ty.to_owned(), out)), "{json}");
    }
    assert!(PactValue::from_stable_json("01").is_none());
    assert!(PactValue::from_stable_json("[1,]").is_none());
  }

  #[test]
  fn legacy_rows() {
    let row =
      r#"{"$d":{"a":{"int":1},"g":{"$t":"g","$v":{"keys":["k"],"pred":"keys-all"}},"o":{"$t":"o","$v":{"x":[1.5]}}}}"#;
    let o = decode_legacy_row(row).unwrap();
    assert_eq!(o.get("a").map(ToString::to_string), Some("1".into()));
    assert_eq!(
      o.get("g").map(ToString::to_string),
      Some("KeySet {keys: [k],pred: keys-all}".into())
    );
    assert_eq!(o.get("o").map(ToString::to_string), Some("{\"x\": [1.5]}".into()));
    assert!(decode_legacy_row(r#"{"a":{"int":1}}"#).is_some());
  }
}

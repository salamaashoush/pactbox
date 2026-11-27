//! The reference's stable JSON encoding of values (`Pact.Core.StableEncoding`
//! over pact-json), used for transaction results, `hash` of non-strings and
//! principal hashes.
//!
//! Byte-exact: objects keep the reference's legacy hash-map key order,
//! numbers follow `Data.Scientific`'s rendering, and times with whole
//! milliseconds lose them.

mod decode;
mod parse;

use std::fmt::Write as _;

use kda_pact_crypto::encode_base64url;
use kda_pact_num::{Decimal, Integer};

use crate::names::{FullyQualifiedName, KeySetName, ModuleName, QualifiedName, TableName};
use crate::show;
use crate::time::{ISO_FORMAT, Time};
use crate::type_name::prim_name;
use crate::types::{Schema, Type};
use crate::value::{Guard, KeySet, ModRef, PactValue};

pub use decode::{Json, decimal_from_number, decode_legacy_row, integer_from_number};
pub use parse::{Leading, SyntaxError};

/// A field name and the writer of its value.
type Member<'a> = (&'a str, &'a dyn Fn(&mut String));

impl PactValue {
  /// The stable JSON encoding.
  #[must_use]
  pub fn to_stable_json(&self) -> String {
    let mut out = String::new();
    value(&mut out, self);
    out
  }
}

impl Json {
  /// Compact JSON text: object members in key order, numbers as they were
  /// read.
  #[must_use]
  pub fn to_text(&self) -> String {
    let mut out = String::new();
    json_text(&mut out, self);
    out
  }
}

fn json_text(out: &mut String, j: &Json) {
  kda_pact_syntax::stack::grow(|| match j {
    Json::Null => out.push_str("null"),
    Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    Json::Number(n) => out.push_str(n),
    Json::String(s) => string(out, s),
    Json::Array(items) => array(out, items, json_text),
    Json::Object(members) => {
      out.push('{');
      for (i, (k, v)) in members.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(out, k);
        out.push(':');
        json_text(out, v);
      }
      out.push('}');
    },
  });
}

impl ModuleName {
  /// The stable JSON encoding: `{"namespace":...,"name":...}`.
  #[must_use]
  pub fn to_stable_json(&self) -> String {
    let mut out = String::new();
    module_name(&mut out, self);
    out
  }
}

/// The transaction-log value of `create-table`, the reference's
/// `UserTableInfo`: `{"utModule":<module name>}`. It enters the hash of the
/// transaction logs a result reports.
#[must_use]
pub fn user_table_info_json(module: &ModuleName) -> String {
  let mut out = String::new();
  object(&mut out, &[("utModule", &|out: &mut String| module_name(out, module))]);
  out
}

impl Type {
  /// The stable JSON encoding of a type annotation, as table schemas carry
  /// them.
  #[must_use]
  pub fn to_stable_json(&self) -> String {
    let mut out = String::new();
    ty(&mut out, self);
    out
  }
}

/// `2^53 - 1`: integers and decimal mantissas beyond it are written as
/// strings, as JavaScript cannot hold them.
const MAX_SAFE: i64 = 9_007_199_254_740_991;

fn is_safe(n: &Integer) -> bool {
  n.to_i64().is_some_and(|i| (-MAX_SAFE..=MAX_SAFE).contains(&i))
}

/// A JSON string, escaped as aeson does: `"`, `\`, `\n`, `\r`, `\t`, other
/// controls as `\u00xx`, everything else raw.
pub fn string(out: &mut String, s: &str) {
  out.push('"');
  for c in s.chars() {
    match c {
      '"' => out.push_str("\\\""),
      '\\' => out.push_str("\\\\"),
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

/// A JSON object written in the given field order.
fn object(out: &mut String, fields: &[Member<'_>]) {
  out.push('{');
  for (i, (k, v)) in fields.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    string(out, k);
    out.push(':');
    v(out);
  }
  out.push('}');
}

pub fn array<T>(out: &mut String, items: impl IntoIterator<Item = T>, mut item: impl FnMut(&mut String, T)) {
  out.push('[');
  for (i, x) in items.into_iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    item(out, x);
  }
  out.push(']');
}

/// The order unordered-containers 0.2.15 iterated a `HashMap Text v` in,
/// with hashable 1.3.0's FNV-1 over UTF-16LE: keys sorted by the hash's
/// 4-bit groups from the least significant up, full collisions in
/// ascending text order.
pub fn legacy_key_order<K: AsRef<str>, T>(entries: impl IntoIterator<Item = (K, T)>) -> Vec<(K, T)> {
  let mut keyed: Vec<(u64, (K, T))> = entries
    .into_iter()
    .map(|kv| (trie_path(legacy_hash(kv.0.as_ref())), kv))
    .collect();
  keyed.sort_by(|(a, (ka, _)), (b, (kb, _))| (a, ka.as_ref()).cmp(&(b, kb.as_ref())));
  keyed.into_iter().map(|(_, kv)| kv).collect()
}

fn legacy_hash(key: &str) -> u64 {
  let mut h: u64 = (-2_578_643_520_546_668_380i64).cast_unsigned();
  for unit in key.encode_utf16() {
    for b in unit.to_le_bytes() {
      h = h.wrapping_mul(16_777_619) ^ u64::from(b);
    }
  }
  h
}

/// The hash with its nibbles reversed, so that integer order is the trie's
/// order.
fn trie_path(h: u64) -> u64 {
  let b = h.swap_bytes();
  ((b & 0x0f0f_0f0f_0f0f_0f0f) << 4) | ((b >> 4) & 0x0f0f_0f0f_0f0f_0f0f)
}

fn integer(out: &mut String, n: &Integer) {
  if is_safe(n) {
    let _ = write!(out, "{{\"int\":{n}}}");
  } else {
    let _ = write!(out, "{{\"int\":\"{n}\"}}");
  }
}

fn decimal(out: &mut String, d: &Decimal) {
  if is_safe(d.mantissa()) {
    number(out, d);
  } else {
    let _ = write!(out, "{{\"decimal\":\"{d}\"}}");
  }
}

/// aeson's encoding of a `Scientific`: whole values as integers, others
/// as `Data.Scientific`'s `show` writes them.
pub fn number(out: &mut String, d: &Decimal) {
  let n = d.normalize();
  if n.places() == 0 {
    let _ = write!(out, "{}", n.mantissa());
  } else {
    show::write_scientific(out, &n);
  }
}

/// aeson's encoding of a `UTCTime` (without the quotes):
/// `YYYY-MM-DDTHH:MM:SS`, a fraction only when there is one, written in
/// groups of three digits with the last group's trailing zeros dropped,
/// and `Z`.
#[must_use]
pub fn utc_time(t: Time) -> String {
  let micros = t.posix_micros().rem_euclid(1_000_000);
  let mut out = t.format("%Y-%m-%dT%H:%M:%S");
  if micros != 0 {
    let digits = if micros % 1000 == 0 {
      format!("{:03}", micros / 1000)
    } else {
      format!("{micros:06}")
    };
    out.push('.');
    out.push_str(digits.trim_end_matches('0'));
  }
  out.push('Z');
  out
}

/// `timeCodec`: whole seconds as `{"time": ...}`, anything else as
/// `{"timep": ...}` with microseconds. The reference tests for a multiple
/// of 1000 microseconds rather than 1000000, a bug kept for replay, so a
/// time with whole milliseconds is written without them.
pub(crate) fn time(out: &mut String, t: Time) {
  if t.posix_micros() % 1000 == 0 {
    out.push_str("{\"time\":");
    string(out, &t.format(ISO_FORMAT));
  } else {
    out.push_str("{\"timep\":");
    string(out, &t.format("%Y-%m-%dT%H:%M:%S.%vZ"));
  }
  out.push('}');
}

fn module_name(out: &mut String, m: &ModuleName) {
  object(
    out,
    &[
      ("namespace", &|out: &mut String| match &m.namespace {
        Some(ns) => string(out, &ns.0),
        None => out.push_str("null"),
      }),
      ("name", &|out: &mut String| string(out, &m.name)),
    ],
  );
}

fn qualified_name(out: &mut String, q: &QualifiedName) {
  string(out, &q.to_string());
}

fn fully_qualified_name(out: &mut String, f: &FullyQualifiedName) {
  string(out, &format!("{f}.{{{}}}", encode_base64url(&f.hash.0.0)));
}

fn keyset(out: &mut String, ks: &KeySet) {
  object(
    out,
    &[
      ("pred", &|out: &mut String| string(out, &ks.predicate.render())),
      ("keys", &|out: &mut String| {
        array(out, &ks.keys, |out, k| string(out, k));
      }),
    ],
  );
}

fn keyset_name(out: &mut String, k: &KeySetName) {
  match &k.namespace {
    None => string(out, &k.name),
    Some(ns) => object(
      out,
      &[
        ("ns", &|out: &mut String| string(out, &ns.0)),
        ("ksn", &|out: &mut String| string(out, &k.name)),
      ],
    ),
  }
}

fn values(out: &mut String, vs: &[PactValue]) {
  array(out, vs, value);
}

fn guard(out: &mut String, g: &Guard) {
  match g {
    Guard::KeySet(ks) => keyset(out, ks),
    Guard::KeySetRef(k) => object(out, &[("keysetref", &|out: &mut String| keyset_name(out, k))]),
    Guard::User(u) => object(
      out,
      &[
        ("args", &|out: &mut String| values(out, &u.args)),
        ("fun", &|out: &mut String| qualified_name(out, &u.function)),
      ],
    ),
    Guard::Capability(c) => object(
      out,
      &[
        ("cgPactId", &|out: &mut String| match &c.pact_id {
          Some(p) => string(out, &p.0),
          None => out.push_str("null"),
        }),
        ("cgArgs", &|out: &mut String| values(out, &c.args)),
        ("cgName", &|out: &mut String| qualified_name(out, &c.name)),
      ],
    ),
    Guard::Module(m) => object(
      out,
      &[
        ("moduleName", &|out: &mut String| module_name(out, &m.module)),
        ("name", &|out: &mut String| string(out, &m.name)),
      ],
    ),
    Guard::DefPact(d) => object(
      out,
      &[
        ("pactId", &|out: &mut String| string(out, &d.pact_id.0)),
        ("name", &|out: &mut String| string(out, &d.name)),
      ],
    ),
  }
}

fn mod_ref(out: &mut String, m: &ModRef) {
  object(
    out,
    &[
      ("refSpec", &|out: &mut String| array(out, &m.implements, module_name)),
      ("refName", &|out: &mut String| module_name(out, &m.module)),
    ],
  );
}

fn table_name(out: &mut String, t: &TableName) {
  string(out, &t.render_json_safe());
}

fn schema(out: &mut String, s: &Schema) {
  object(
    out,
    &[
      ("sc_name", &|out: &mut String| qualified_name(out, &s.name)),
      ("sc_fields", &|out: &mut String| {
        let fields = legacy_key_order(s.fields.iter().map(|(k, t)| (&*k.0, t)));
        out.push('{');
        for (i, (k, t)) in fields.into_iter().enumerate() {
          if i > 0 {
            out.push(',');
          }
          string(out, k);
          out.push(':');
          ty(out, t);
        }
        out.push('}');
      }),
    ],
  );
}

fn ty(out: &mut String, t: &Type) {
  kda_pact_syntax::stack::grow(|| ty_inner(out, t));
}

fn ty_inner(out: &mut String, t: &Type) {
  match t {
    Type::Prim(p) => string(out, prim_name(*p)),
    Type::AnyList => string(out, "list"),
    Type::AnyObject => string(out, "object"),
    Type::Any => string(out, "*"),
    Type::CapToken => string(out, "cap-token"),
    Type::List(t) => object(out, &[("tylist", &|out: &mut String| ty(out, t))]),
    Type::Object(s) => object(out, &[("tyobject", &|out: &mut String| schema(out, s))]),
    Type::ModRef(ms) => object(out, &[("tymodref", &|out: &mut String| array(out, ms, module_name))]),
    Type::Table(s) => object(out, &[("tytable", &|out: &mut String| schema(out, s))]),
  }
}

fn value(out: &mut String, v: &PactValue) {
  kda_pact_syntax::stack::grow(|| value_inner(out, v));
}

fn value_inner(out: &mut String, v: &PactValue) {
  match v {
    PactValue::String(s) => string(out, s),
    PactValue::Integer(i) => integer(out, i),
    PactValue::Decimal(d) => decimal(out, d),
    PactValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
    PactValue::Unit => out.push_str("null"),
    PactValue::Time(t) => time(out, *t),
    PactValue::List(items) => values(out, items),
    PactValue::Object(o) => {
      out.push('{');
      for (i, (k, v)) in legacy_key_order(o.iter().map(|(k, v)| (&*k.0, v)))
        .into_iter()
        .enumerate()
      {
        if i > 0 {
          out.push(',');
        }
        string(out, k);
        out.push(':');
        value(out, v);
      }
      out.push('}');
    },
    PactValue::Guard(g) => guard(out, g),
    PactValue::ModRef(m) => mod_ref(out, m),
    PactValue::CapToken(c) => object(
      out,
      &[
        ("#ctName", &|out: &mut String| fully_qualified_name(out, &c.name)),
        ("#ctArgs", &|out: &mut String| values(out, &c.args)),
      ],
    ),
    PactValue::Table(t) => object(
      out,
      &[
        (":tableName", &|out: &mut String| table_name(out, &t.name)),
        (":moduleHash", &|out: &mut String| {
          string(out, &encode_base64url(&t.hash.0.0));
        }),
        (":schema", &|out: &mut String| schema(out, &t.schema)),
      ],
    ),
  }
}

#[cfg(test)]
mod tests {
  /// The create-table log value, as pact 5.4.1's server hashes it.
  #[test]
  fn utc_times_as_aeson_writes_them() {
    let at = |micros: i64| super::utc_time(super::Time::from_posix_micros(micros));
    assert_eq!(at(1_709_296_496_000_000), "2024-03-01T12:34:56Z");
    assert_eq!(at(1_709_296_496_500_000), "2024-03-01T12:34:56.5Z");
    assert_eq!(at(1_709_296_496_120_000), "2024-03-01T12:34:56.12Z");
    assert_eq!(at(1_709_296_496_123_400), "2024-03-01T12:34:56.1234Z");
    assert_eq!(at(1_709_296_496_123_456), "2024-03-01T12:34:56.123456Z");
  }

  #[test]
  fn user_table_info() {
    let m = crate::names::ModuleName::new("m", Some(crate::names::NamespaceName("free".into())));
    assert_eq!(
      super::user_table_info_json(&m),
      r#"{"utModule":{"namespace":"free","name":"m"}}"#
    );
  }

  #[test]
  fn json_text_round_trips() {
    let text = r#"{"a":[1.50,null,true,{"z":"q\"\n"}],"b":-2e3}"#;
    assert_eq!(super::Json::parse(text).map(|j| j.to_text()).as_deref(), Some(text));
  }

  use std::collections::{BTreeMap, BTreeSet};
  use std::sync::Arc;

  use kda_pact_crypto::PactHash;

  use crate::names::{Field, Hash, ModuleHash, ModuleName, TableName};
  use crate::render::tests::{cap_guard, dec, int, keyset, list, obj, qn, string, user_guard};
  use crate::types::{PrimType, Schema, Type};
  use crate::value::{Guard, KeySetPredicate, ModRef, ModuleGuard, PactValue, TableValue};

  fn hash(v: &PactValue) -> String {
    PactHash::of(v.to_stable_json().as_bytes()).to_text()
  }

  fn time(s: &str, plus: &str) -> PactValue {
    let t = crate::Time::parse(crate::time::ISO_FORMAT, s).unwrap();
    PactValue::Time(t.add_seconds(&kda_pact_num::Decimal::parse(plus).unwrap()))
  }

  fn schema(name: &str, fields: Vec<(&str, Type)>) -> Schema {
    Schema {
      name: qn(name),
      fields: fields
        .into_iter()
        .map(|(k, t)| (Field(k.into()), t))
        .collect::<BTreeMap<_, _>>(),
    }
  }

  // Checked against pact 5.4.1: `(hash v)` is the Blake2b of this encoding.
  #[test]
  fn literals() {
    let cases = [
      (int(1), "{\"int\":1}", "A_fIcwIweiXXYXnKU59CNCAUoIXHXwQtB_D8xhEflLY"),
      (dec("1.5"), "1.5", "kqD48VLRIG31tJTNvOxN5jAmm9oN9_Wampak_FzG6VU"),
      (dec("1.0"), "1", "ks31eMRwhaWZIlbw3Pl9Cxnx8cneTV_jDDrOYZG25ds"),
      (dec("100.0"), "100", "L2XUEXR5NHuTA6QLIDZR9guu4CeOpJxaWCKAGfQMXkg"),
      (dec("0.00001"), "1.0e-5", "Q6vpjf-GhMoto6f8nk2ahDLM9De7xUa6m43y6QQEnXA"),
      (
        dec("12345678.5"),
        "1.23456785e7",
        "C0QShWQz1Wc3U_p7_ev5zlh6v_t6FMj6Ry4r3-0xGf8",
      ),
      (
        dec("1234567.5"),
        "1234567.5",
        "6bnH-Dcf1gQJP9nBgTUevDMI61CDcyypAWBQmDcH8qE",
      ),
      (dec("0.1"), "0.1", "oxcTtcMILkzqP0x7C9u1JB1ghpkpbejuMJTt-Ji6y4U"),
      (dec("0.05"), "5.0e-2", "Ob5WwhFQS6uV5ykxce4z2N7S5CQpgqFlKCTKIxc2uh0"),
      (dec("-0.5"), "-0.5", "6_2qI4QG0vK1Y-6NB8ix--YC9oj2I1KcMcti-ToJx10"),
      (dec("0.0"), "0", "D9kjyl5yGMS6PDgBwmphfs2_2uu5x2zi7KFm54Ve-7g"),
      (
        dec("-12345678.5"),
        "-1.23456785e7",
        "h6W2OYQ29pGbQdLTDDi_GaklQsvLWF06fZUR2QbpjZE",
      ),
      (
        int(9_007_199_254_740_992),
        "{\"int\":\"9007199254740992\"}",
        "HtZ83GwNPWiDYBvcxkHWeW2mL8sxWKWZrhC1TyvoEkY",
      ),
      (
        int(-9_007_199_254_740_991),
        "{\"int\":-9007199254740991}",
        "xmFV2jKTUJ5kbPDwHeSA4rJ5tQWUta20y09I1iJE0sw",
      ),
      (
        dec("90071992547409.92"),
        "{\"decimal\":\"90071992547409.92\"}",
        "gVLTSIBhBlkPCOpJrF4ukUaNVIgS6ESERHlNcAtKEg8",
      ),
      (
        PactValue::Bool(true),
        "true",
        "LCgKNFtF9rwWL0OuXGJUvt0vjzlTR1uOu-1mlTRsmag",
      ),
      (PactValue::Unit, "null", "a_uaieeRdDjdsX-3PXQkPfVl6ucJaLWikM9fNWPXa-8"),
      (
        list(vec![string("a\"b\\c")]),
        "[\"a\\\"b\\\\c\"]",
        "ito8gZLzE3sUPG-mTSDK7kgSeg6-aag2JCfd7yFXtb0",
      ),
      (
        obj(vec![
          ("zz", int(1)),
          ("a", int(2)),
          ("b", int(3)),
          ("aa", int(4)),
          ("c", int(5)),
        ]),
        "{\"zz\":{\"int\":1},\"a\":{\"int\":2},\"b\":{\"int\":3},\"aa\":{\"int\":4},\"c\":{\"int\":5}}",
        "OkdKy3oQn08oC1tmF6LtRr5Yux9s-BORAg6H_390nDw",
      ),
      (
        time("2020-01-01T00:00:00Z", "0"),
        "{\"time\":\"2020-01-01T00:00:00Z\"}",
        "fxbv4b_v4juK99qN8pTzcPXIvR3GucQPDsmLV3CDstA",
      ),
      (
        time("2020-01-01T00:00:00Z", "0.001"),
        "{\"time\":\"2020-01-01T00:00:00Z\"}",
        "fxbv4b_v4juK99qN8pTzcPXIvR3GucQPDsmLV3CDstA",
      ),
      (
        time("2020-01-01T00:00:00Z", "0.0001"),
        "{\"timep\":\"2020-01-01T00:00:00.000100Z\"}",
        "o76P_VD7cD7U6_nZOlDiKr2fVyZv8Fz_zPuiksiVav0",
      ),
    ];
    for (v, json, h) in cases {
      assert_eq!(v.to_stable_json(), json);
      assert_eq!(hash(&v), h, "{json}");
    }
  }

  // Checked against pact 5.4.1 (`hash` of each guard, module reference and
  // table, the module `m` implementing interface `i`).
  #[test]
  fn guards_modrefs_and_tables() {
    assert_eq!(
      keyset(&["b", "a"], KeySetPredicate::KeysAll).to_stable_json(),
      "{\"pred\":\"keys-all\",\"keys\":[\"a\",\"b\"]}"
    );
    assert_eq!(
      hash(&keyset(&["b", "a"], KeySetPredicate::KeysAll)),
      "ZL_e8cZosWfIf3zzKUVMVy4oRmTiUxLwTP1BUVeIqf0"
    );
    assert_eq!(
      hash(&keyset(&["a"], KeySetPredicate::Custom(qn("ns.m.p")))),
      "rh93WKdJmCeCRaS4VBXsquKJT_0wYosJzKLlFyaCYw8"
    );
    let ug = user_guard("m.ug", vec![int(1)]);
    assert_eq!(ug.to_stable_json(), "{\"args\":[{\"int\":1}],\"fun\":\"m.ug\"}");
    assert_eq!(hash(&ug), "K8N4QNbZc1WVJR7Bqu_b_OM9ng8KS0qL07XM0lLaFic");
    let cg = cap_guard("m.C", vec![int(1), string("x")], None);
    assert_eq!(
      cg.to_stable_json(),
      "{\"cgPactId\":null,\"cgArgs\":[{\"int\":1},\"x\"],\"cgName\":\"m.C\"}"
    );
    assert_eq!(hash(&cg), "_iOfBwOl9YW4O9ZwRlFcWkxImGJixli3mJLJnanxnic");
    let m = ModuleName::new("m", None);
    let i = ModuleName::new("i", None);
    let modref = PactValue::ModRef(Arc::new(ModRef {
      module: m.clone(),
      implements: BTreeSet::from([i.clone()]),
    }));
    assert_eq!(hash(&modref), "z94yOtjsRBZc52TUJ7HssWyWwzhc5KW5YjzmN8u2YVY");
    let mg = PactValue::Guard(Arc::new(Guard::Module(ModuleGuard {
      module: m.clone(),
      name: "mg".into(),
    })));
    assert_eq!(hash(&mg), "r8JnQBR4IX4F_lPgFhNnE4qdlX5JeOmAc_feWAsGMfo");
    let s2 = schema("m.s2", vec![("x", Type::Prim(PrimType::Decimal))]);
    let s = schema(
      "m.s",
      vec![
        ("a", Type::Prim(PrimType::Integer)),
        ("b", Type::List(Box::new(Type::Prim(PrimType::String)))),
        ("c", Type::Object(s2)),
        ("zz", Type::Prim(PrimType::Guard)),
        ("aa", Type::AnyList),
        ("bb", Type::AnyObject),
        ("cc", Type::ModRef(BTreeSet::from([i]))),
        ("dd", Type::Prim(PrimType::Time)),
      ],
    );
    let module_hash = kda_pact_crypto::decode_base64url(b"tIx7muMMhyU8Eqflzn3ELus48Vzne3d6QFS8xtMXOss").unwrap();
    let table = PactValue::Table(Arc::new(TableValue {
      name: TableName {
        name: "t".into(),
        module: m,
      },
      hash: ModuleHash(Hash(module_hash.into())),
      schema: s,
    }));
    assert_eq!(hash(&table), "Ji_t3s4262qFo3jiTHuwIxYLHNSXKcUoLCgE1zoDBzk");
  }
}

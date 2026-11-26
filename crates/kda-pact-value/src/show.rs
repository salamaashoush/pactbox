//! Haskell's `show` of the reference's types, which the reference splices
//! into error text: strings and characters with Haskell's escapes,
//! `Scientific`, aeson's `Value`, `PactValue` and the names, guards and
//! types inside it, and the record, `Maybe` and list builders a derived
//! `show` of any other reference type is made of.
//!
//! Builders write into `out` at a precedence `prec`: `0` at the top level
//! and in a record field, [`ARG`] as a constructor argument, where a
//! compound value is parenthesised.

use std::fmt::Write as _;

use kda_pact_num::Decimal;

use crate::json::{Json, decimal_from_number};
use crate::names::{FullyQualifiedName, ModuleHash, ModuleName, NamespaceName, QualifiedName};
use crate::types::{PrimType, Schema, Type};
use crate::value::{Guard, KeySetPredicate};
use crate::{PactValue, Time};

/// Precedence of a constructor argument, at which a compound value is
/// parenthesised.
pub const ARG: u8 = 11;

const ASCII_NAMES: [&str; 32] = [
  "NUL", "SOH", "STX", "ETX", "EOT", "ENQ", "ACK", "a", "b", "t", "n", "v", "f", "r", "SO", "SI", "DLE", "DC1", "DC2",
  "DC3", "DC4", "NAK", "SYN", "ETB", "CAN", "EM", "SUB", "ESC", "FS", "GS", "RS", "US",
];

/// `show` of a `String` or `Text`.
#[must_use]
pub fn string(s: &str) -> String {
  chars(s.chars())
}

/// `show` of a `ByteString`, each byte read as a Latin-1 character.
#[must_use]
pub fn bytes(b: &[u8]) -> String {
  chars(b.iter().map(|&b| char::from(b)))
}

/// `show` of a `Char`.
#[must_use]
pub fn char(c: char) -> String {
  if c == '\'' {
    return "'\\''".to_owned();
  }
  let mut out = String::from("'");
  lit_char(&mut out, c);
  out.push('\'');
  out
}

/// An escape that a following character would extend.
enum Open {
  Closed,
  Numeric,
  So,
}

fn chars(chars: impl Iterator<Item = char>) -> String {
  let mut out = String::from("\"");
  // An open escape followed by a character that would extend it (`\1` then
  // `2`, or `\SO` then `H`) is closed with `\&`.
  let mut open = Open::Closed;
  for c in chars {
    let extends = match open {
      Open::Closed => false,
      Open::Numeric => c.is_ascii_digit(),
      Open::So => c == 'H',
    };
    if extends {
      out.push_str("\\&");
    }
    open = if c == '"' {
      out.push_str("\\\"");
      Open::Closed
    } else {
      lit_char(&mut out, c)
    };
  }
  out.push('"');
  out
}

/// `showLitChar`: the character as it appears inside a literal.
fn lit_char(out: &mut String, c: char) -> Open {
  match c {
    '\\' => out.push_str("\\\\"),
    '\u{7f}' => out.push_str("\\DEL"),
    c if u32::from(c) > 0x7f => {
      let _ = write!(out, "\\{}", u32::from(c));
      return Open::Numeric;
    },
    c if c >= ' ' => out.push(c),
    c => {
      let name = ASCII_NAMES[usize::try_from(u32::from(c)).unwrap_or_default()];
      out.push('\\');
      out.push_str(name);
      if name == "SO" {
        return Open::So;
      }
    },
  }
  Open::Closed
}

/// `Data.Scientific`'s `show` of a decimal value.
#[must_use]
pub fn scientific(d: &Decimal) -> String {
  let mut out = String::new();
  write_scientific(&mut out, d);
  out
}

pub(crate) fn write_scientific(out: &mut String, d: &Decimal) {
  let n = d.normalize();
  let negative = n.mantissa().signum() < 0;
  let magnitude = n.mantissa().abs().to_string();
  let digits = magnitude.trim_end_matches('0');
  let digits = if digits.is_empty() { "0" } else { digits };
  let exponent = if n.mantissa().is_zero() {
    0
  } else {
    i64::try_from(magnitude.len()).unwrap_or(i64::MAX) - i64::from(n.places())
  };
  if negative {
    out.push('-');
  }
  if !(0..=7).contains(&exponent) {
    let (first, rest) = digits.split_at(1);
    let rest = if rest.is_empty() { "0" } else { rest };
    let _ = write!(out, "{first}.{rest}e{}", exponent - 1);
  } else if exponent == 0 {
    let _ = write!(out, "0.{digits}");
  } else {
    let e = usize::try_from(exponent).unwrap_or_default();
    if digits.len() <= e {
      let _ = write!(out, "{digits}{}.0", "0".repeat(e - digits.len()));
    } else {
      let (whole, frac) = digits.split_at(e);
      let _ = write!(out, "{whole}.{frac}");
    }
  }
}

/// pact-time's `show` of a time, the `time` package's format whatever the
/// precedence.
#[must_use]
pub fn time(t: Time) -> String {
  t.format("%Y-%m-%d %H:%M:%S%Q %Z")
}

fn paren(out: &mut String, prec: u8, at: u8, body: impl FnOnce(&mut String)) {
  if prec >= at {
    out.push('(');
    body(out);
    out.push(')');
  } else {
    body(out);
  }
}

/// A record field's name and the writer of its value.
pub type RecordField<'a> = (&'a str, &'a dyn Fn(&mut String));

/// A record: `Name {f1 = v1, f2 = v2}`, parenthesised as an argument.
pub fn record(out: &mut String, prec: u8, name: &str, fields: &[RecordField<'_>]) {
  paren(out, prec, ARG, |out| {
    out.push_str(name);
    out.push_str(" {");
    for (i, (field, value)) in fields.iter().enumerate() {
      if i > 0 {
        out.push_str(", ");
      }
      out.push_str(field);
      out.push_str(" = ");
      value(out);
    }
    out.push('}');
  });
}

pub fn list<T>(out: &mut String, items: impl IntoIterator<Item = T>, mut item: impl FnMut(&mut String, T)) {
  out.push('[');
  for (i, x) in items.into_iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    item(out, x);
  }
  out.push(']');
}

/// `fromList [...]`, the `Show` of a `Map` or `Set`.
fn from_list<T>(out: &mut String, prec: u8, items: impl IntoIterator<Item = T>, item: impl FnMut(&mut String, T)) {
  paren(out, prec, ARG, |out| {
    out.push_str("fromList ");
    list(out, items, item);
  });
}

pub fn maybe<T>(out: &mut String, prec: u8, x: Option<T>, item: impl FnOnce(&mut String, T)) {
  match x {
    None => out.push_str("Nothing"),
    Some(x) => paren(out, prec, ARG, |out| {
      out.push_str("Just ");
      item(out, x);
    }),
  }
}

pub fn text(out: &mut String, s: &str) {
  out.push_str(&string(s));
}

/// aeson's `show` of a `Value`.
#[must_use]
pub fn json(j: &Json) -> String {
  let mut out = String::new();
  json_prec(&mut out, 0, j);
  out
}

fn json_prec(out: &mut String, prec: u8, j: &Json) {
  match j {
    Json::Null => out.push_str("Null"),
    Json::Bool(b) => paren(out, prec, ARG, |out| {
      out.push_str(if *b { "Bool True" } else { "Bool False" });
    }),
    Json::Number(n) => paren(out, prec, ARG, |out| {
      out.push_str("Number ");
      let shown = decimal_from_number(n).map_or_else(|| n.clone(), |d| scientific(&d));
      if shown.starts_with('-') {
        let _ = write!(out, "({shown})");
      } else {
        out.push_str(&shown);
      }
    }),
    Json::String(s) => paren(out, prec, ARG, |out| {
      out.push_str("String ");
      text(out, s);
    }),
    Json::Array(items) => paren(out, prec, ARG, |out| {
      out.push_str("Array ");
      list(out, items, |out, j| json_prec(out, 0, j));
    }),
    Json::Object(members) => paren(out, prec, ARG, |out| {
      out.push_str("Object ");
      from_list(out, ARG, members, |out, (k, v)| {
        out.push('(');
        text(out, k);
        out.push(',');
        json_prec(out, 0, v);
        out.push(')');
      });
    }),
  }
}

/// The derived `show` of a `PactValue`.
#[must_use]
pub fn pact_value(v: &PactValue) -> String {
  let mut out = String::new();
  value(&mut out, 0, v);
  out
}

fn literal(out: &mut String, prec: u8, body: impl FnOnce(&mut String)) {
  paren(out, prec, ARG, |out| {
    out.push_str("PLiteral ");
    paren(out, ARG, ARG, body);
  });
}

fn value(out: &mut String, prec: u8, v: &PactValue) {
  match v {
    PactValue::String(s) => literal(out, prec, |out| {
      out.push_str("LString ");
      text(out, s);
    }),
    PactValue::Integer(i) => literal(out, prec, |out| {
      out.push_str("LInteger ");
      if i.signum() < 0 {
        let _ = write!(out, "({i})");
      } else {
        let _ = write!(out, "{i}");
      }
    }),
    PactValue::Decimal(d) => literal(out, prec, |out| {
      let _ = write!(out, "LDecimal {d}");
    }),
    PactValue::Bool(b) => literal(out, prec, |out| {
      out.push_str(if *b { "LBool True" } else { "LBool False" });
    }),
    PactValue::Unit => paren(out, prec, ARG, |out| out.push_str("PLiteral LUnit")),
    PactValue::Time(t) => paren(out, prec, ARG, |out| {
      out.push_str("PTime ");
      out.push_str(&time(*t));
    }),
    PactValue::List(items) => paren(out, prec, ARG, |out| {
      out.push_str("PList ");
      list(out, items.iter(), |out, v| value(out, 0, v));
    }),
    PactValue::Object(o) => paren(out, prec, ARG, |out| {
      out.push_str("PObject ");
      from_list(out, ARG, o.iter(), |out, (k, v)| {
        out.push('(');
        record(out, 0, "Field", &[("_field", &|out| text(out, &k.0))]);
        out.push(',');
        value(out, 0, v);
        out.push(')');
      });
    }),
    PactValue::Guard(g) => paren(out, prec, ARG, |out| {
      out.push_str("PGuard ");
      guard(out, ARG, g);
    }),
    PactValue::ModRef(m) => paren(out, prec, ARG, |out| {
      out.push_str("PModRef ");
      record(
        out,
        ARG,
        "ModRef",
        &[
          ("_mrModule", &|out| module_name(out, 0, &m.module)),
          ("_mrImplemented", &|out| {
            from_list(out, 0, &m.implements, |out, m| module_name(out, 0, m));
          }),
        ],
      );
    }),
    PactValue::CapToken(c) => paren(out, prec, ARG, |out| {
      out.push_str("PCapToken ");
      record(
        out,
        ARG,
        "CapToken",
        &[
          ("_ctName", &|out| fully_qualified_name(out, 0, &c.name)),
          ("_ctArgs", &|out| list(out, &c.args, |out, v| value(out, 0, v))),
        ],
      );
    }),
    PactValue::Table(t) => paren(out, prec, ARG, |out| {
      out.push_str("PTable ");
      record(
        out,
        ARG,
        "TableValue",
        &[
          ("_tvName", &|out| {
            record(
              out,
              0,
              "TableName",
              &[
                ("_tableName", &|out| text(out, &t.name.name)),
                ("_tableModuleName", &|out| module_name(out, 0, &t.name.module)),
              ],
            );
          }),
          ("_tvHash", &|out| module_hash(out, 0, &t.hash)),
          ("_tvSchema", &|out| schema(out, 0, &t.schema)),
        ],
      );
    }),
  }
}

fn guard(out: &mut String, prec: u8, g: &Guard) {
  paren(out, prec, ARG, |out| match g {
    Guard::KeySet(ks) => {
      out.push_str("GKeyset ");
      record(
        out,
        ARG,
        "KeySet",
        &[
          ("_ksKeys", &|out| {
            from_list(out, 0, &ks.keys, |out, k| {
              record(out, 0, "PublicKeyText", &[("_pubKey", &|out| text(out, k))]);
            });
          }),
          ("_ksPredFun", &|out| predicate(out, &ks.predicate)),
        ],
      );
    },
    Guard::KeySetRef(name) => {
      out.push_str("GKeySetRef ");
      record(
        out,
        ARG,
        "KeySetName",
        &[
          ("_keysetName", &|out| text(out, &name.name)),
          ("_keysetNs", &|out| {
            maybe(out, 0, name.namespace.as_ref(), |out, ns| text(out, &ns.0));
          }),
        ],
      );
    },
    Guard::User(u) => {
      out.push_str("GUserGuard ");
      record(
        out,
        ARG,
        "UserGuard",
        &[
          ("_ugFunction", &|out| qualified_name(out, 0, &u.function)),
          ("_ugArgs", &|out| list(out, &u.args, |out, v| value(out, 0, v))),
        ],
      );
    },
    Guard::Capability(c) => {
      out.push_str("GCapabilityGuard ");
      record(
        out,
        ARG,
        "CapabilityGuard",
        &[
          ("_cgName", &|out| qualified_name(out, 0, &c.name)),
          ("_cgArgs", &|out| list(out, &c.args, |out, v| value(out, 0, v))),
          ("_cgPactId", &|out| {
            maybe(out, 0, c.pact_id.as_ref(), |out, id| text(out, &id.0));
          }),
        ],
      );
    },
    Guard::Module(m) => {
      out.push_str("GModuleGuard ");
      record(
        out,
        ARG,
        "ModuleGuard",
        &[
          ("_mgModule", &|out| module_name(out, 0, &m.module)),
          ("_mgName", &|out| text(out, &m.name)),
        ],
      );
    },
    Guard::DefPact(d) => {
      out.push_str("GDefPactGuard ");
      record(
        out,
        ARG,
        "DefPactGuard",
        &[
          ("_dpgDefPactId", &|out| text(out, &d.pact_id.0)),
          ("_dpgName", &|out| text(out, &d.name)),
        ],
      );
    },
  });
}

fn predicate(out: &mut String, p: &KeySetPredicate) {
  match p {
    KeySetPredicate::KeysAll => out.push_str("KeysAll"),
    KeySetPredicate::Keys2 => out.push_str("Keys2"),
    KeySetPredicate::KeysAny => out.push_str("KeysAny"),
    KeySetPredicate::Custom(q) => {
      out.push_str("CustomPredicate (TQN ");
      qualified_name(out, ARG, q);
      out.push(')');
    },
    KeySetPredicate::CustomBare(name) => {
      out.push_str("CustomPredicate (TBN ");
      text(out, name);
      out.push(')');
    },
  }
}

pub fn module_name(out: &mut String, prec: u8, m: &ModuleName) {
  record(
    out,
    prec,
    "ModuleName",
    &[
      ("_mnName", &|out| text(out, &m.name)),
      ("_mnNamespace", &|out| {
        maybe(out, 0, m.namespace.as_ref(), |out, ns| text(out, &ns.0));
      }),
    ],
  );
}

pub fn qualified_name(out: &mut String, prec: u8, q: &QualifiedName) {
  record(
    out,
    prec,
    "QualifiedName",
    &[
      ("_qnName", &|out| text(out, &q.name)),
      ("_qnModName", &|out| module_name(out, 0, &q.module)),
    ],
  );
}

pub fn fully_qualified_name(out: &mut String, prec: u8, f: &FullyQualifiedName) {
  record(
    out,
    prec,
    "FullyQualifiedName",
    &[
      ("_fqModule", &|out| module_name(out, 0, &f.module)),
      ("_fqName", &|out| text(out, &f.name)),
      ("_fqHash", &|out| module_hash(out, 0, &f.hash)),
    ],
  );
}

/// A hash shows as the `ByteString` of its base64url text.
fn module_hash(out: &mut String, prec: u8, h: &ModuleHash) {
  record(
    out,
    prec,
    "ModuleHash",
    &[("_mhHash", &|out| text(out, &h.0.to_string()))],
  );
}

fn schema(out: &mut String, prec: u8, s: &Schema) {
  record(
    out,
    prec,
    "Schema",
    &[
      ("_scName", &|out| qualified_name(out, 0, &s.name)),
      ("_scFields", &|out| {
        from_list(out, 0, &s.fields, |out, (k, t)| {
          out.push('(');
          record(out, 0, "Field", &[("_field", &|out| text(out, &k.0))]);
          out.push(',');
          ty(out, 0, t);
          out.push(')');
        });
      }),
    ],
  );
}

fn ty(out: &mut String, prec: u8, t: &Type) {
  match t {
    Type::Prim(p) => paren(out, prec, ARG, |out| {
      out.push_str("TyPrim ");
      out.push_str(match p {
        PrimType::Integer => "PrimInt",
        PrimType::Decimal => "PrimDecimal",
        PrimType::Bool => "PrimBool",
        PrimType::String => "PrimString",
        PrimType::Guard => "PrimGuard",
        PrimType::Time => "PrimTime",
        PrimType::Unit => "PrimUnit",
      });
    }),
    Type::List(t) => paren(out, prec, ARG, |out| {
      out.push_str("TyList ");
      ty(out, ARG, t);
    }),
    Type::AnyList => out.push_str("TyAnyList"),
    Type::ModRef(ms) => paren(out, prec, ARG, |out| {
      out.push_str("TyModRef ");
      from_list(out, ARG, ms, |out, m| module_name(out, 0, m));
    }),
    Type::Object(s) => paren(out, prec, ARG, |out| {
      out.push_str("TyObject ");
      schema(out, ARG, s);
    }),
    Type::AnyObject => out.push_str("TyAnyObject"),
    Type::Table(s) => paren(out, prec, ARG, |out| {
      out.push_str("TyTable ");
      schema(out, ARG, s);
    }),
    Type::CapToken => out.push_str("TyCapToken"),
    Type::Any => out.push_str("TyAny"),
  }
}

/// A list of values, shown as a record field shows them.
pub fn values(out: &mut String, vs: &[PactValue]) {
  list(out, vs, |out, v| value(out, 0, v));
}

/// Pact 4's derived `show` of the value its decoder reads from this
/// value's JSON, which Chainweb quotes where it reads Pact 5's outputs
/// with Pact 4's types (events proofs). Pact 4 reads a keyset predicate or
/// a function name as a `Name`, every module reference as naming its
/// interfaces, and shows a missing source location as nothing.
#[must_use]
pub fn legacy_pact_value(v: &PactValue) -> String {
  let mut out = String::new();
  legacy_value(&mut out, 0, v);
  out
}

fn legacy_literal(out: &mut String, prec: u8, name: &str, field: &str, body: &dyn Fn(&mut String)) {
  paren(out, prec, ARG, |out| {
    out.push_str("PLiteral ");
    record(out, ARG, name, &[(field, body)]);
  });
}

fn legacy_value(out: &mut String, prec: u8, v: &PactValue) {
  match v {
    PactValue::String(s) => legacy_literal(out, prec, "LString", "_lString", &|out| text(out, s)),
    PactValue::Integer(i) => legacy_literal(out, prec, "LInteger", "_lInteger", &|out| {
      let _ = write!(out, "{i}");
    }),
    PactValue::Decimal(d) => legacy_literal(out, prec, "LDecimal", "_lDecimal", &|out| {
      let _ = write!(out, "{d}");
    }),
    PactValue::Bool(b) => legacy_literal(out, prec, "LBool", "_lBool", &|out| {
      out.push_str(if *b { "True" } else { "False" });
    }),
    PactValue::Time(t) => legacy_literal(out, prec, "LTime", "_lTime", &|out| out.push_str(&time(*t))),
    PactValue::List(items) => paren(out, prec, ARG, |out| {
      out.push_str("PList ");
      list(out, items.iter(), |out, v| legacy_value(out, 0, v));
    }),
    PactValue::Object(o) => paren(out, prec, ARG, |out| {
      out.push_str("PObject ");
      record(
        out,
        ARG,
        "ObjectMap",
        &[("_objectMap", &|out| {
          from_list(out, 0, o.iter(), |out, (k, v)| {
            out.push_str("(FieldKey ");
            text(out, &k.0);
            out.push(',');
            legacy_value(out, 0, v);
            out.push(')');
          });
        })],
      );
    }),
    PactValue::Guard(g) => paren(out, prec, ARG, |out| {
      out.push_str("PGuard ");
      legacy_guard(out, ARG, g);
    }),
    PactValue::ModRef(m) => paren(out, prec, ARG, |out| {
      out.push_str("PModRef ");
      record(
        out,
        ARG,
        "ModRef",
        &[
          ("_modRefName", &|out| legacy_module_name(out, 0, &m.module)),
          ("_modRefSpec", &|out| {
            maybe(out, 0, Some(&m.implements), |out, ms| {
              list(out, ms, |out, m| legacy_module_name(out, 0, m));
            });
          }),
          ("_modRefInfo", &|_| {}),
        ],
      );
    }),
    // No Pact 4 counterpart, and never in a command's output.
    PactValue::Unit | PactValue::CapToken(_) | PactValue::Table(_) => value(out, prec, v),
  }
}

fn legacy_module_name(out: &mut String, prec: u8, m: &ModuleName) {
  record(
    out,
    prec,
    "ModuleName",
    &[
      ("_mnName", &|out| text(out, &m.name)),
      ("_mnNamespace", &|out| legacy_namespace(out, m.namespace.as_ref())),
    ],
  );
}

fn legacy_namespace(out: &mut String, ns: Option<&NamespaceName>) {
  maybe(out, 0, ns, |out, ns| {
    record(
      out,
      ARG,
      "NamespaceName",
      &[("_namespaceName", &|out| text(out, &ns.0))],
    );
  });
}

fn legacy_pact_id(out: &mut String, id: &str) {
  out.push_str("PactId ");
  text(out, id);
}

fn legacy_qualified_name(out: &mut String, prec: u8, q: &QualifiedName) {
  record(
    out,
    prec,
    "QualifiedName",
    &[
      ("_qnQual", &|out| legacy_module_name(out, 0, &q.module)),
      ("_qnName", &|out| text(out, &q.name)),
      ("_qnInfo", &|_| {}),
    ],
  );
}

/// A `Name` as Pact 4 parses one from text, as an argument.
fn legacy_name(out: &mut String, bare: Option<&str>, qualified: Option<&QualifiedName>) {
  if let Some(q) = qualified {
    out.push_str("QName ");
    legacy_qualified_name(out, ARG, q);
  } else {
    out.push_str("Name ");
    record(
      out,
      ARG,
      "BareName",
      &[
        ("_bnName", &|out| text(out, bare.unwrap_or_default())),
        ("_bnInfo", &|_| {}),
      ],
    );
  }
}

fn legacy_guard(out: &mut String, prec: u8, g: &Guard) {
  paren(out, prec, ARG, |out| match g {
    Guard::KeySet(ks) => {
      out.push_str("GKeySet ");
      record(
        out,
        ARG,
        "KeySet",
        &[
          ("_ksKeys", &|out| {
            from_list(out, 0, &ks.keys, |out, k| {
              record(out, 0, "PublicKeyText", &[("_pubKey", &|out| text(out, k))]);
            });
          }),
          ("_ksPredFun", &|out| match &ks.predicate {
            KeySetPredicate::KeysAll => legacy_name(out, Some("keys-all"), None),
            KeySetPredicate::Keys2 => legacy_name(out, Some("keys-2"), None),
            KeySetPredicate::KeysAny => legacy_name(out, Some("keys-any"), None),
            KeySetPredicate::CustomBare(name) => legacy_name(out, Some(name), None),
            KeySetPredicate::Custom(q) => legacy_name(out, None, Some(q)),
          }),
        ],
      );
    },
    Guard::KeySetRef(name) => {
      out.push_str("GKeySetRef ");
      record(
        out,
        ARG,
        "KeySetName",
        &[
          ("_ksnName", &|out| text(out, &name.name)),
          ("_ksnNamespace", &|out| legacy_namespace(out, name.namespace.as_ref())),
        ],
      );
    },
    Guard::User(u) => {
      out.push_str("GUser ");
      record(
        out,
        ARG,
        "UserGuard",
        &[
          ("_ugFun", &|out| legacy_name(out, None, Some(&u.function))),
          ("_ugArgs", &|out| list(out, &u.args, |out, v| legacy_value(out, 0, v))),
        ],
      );
    },
    Guard::Capability(c) => {
      out.push_str("GCapability ");
      record(
        out,
        ARG,
        "CapabilityGuard",
        &[
          ("_cgName", &|out| legacy_qualified_name(out, 0, &c.name)),
          ("_cgArgs", &|out| list(out, &c.args, |out, v| legacy_value(out, 0, v))),
          ("_cgPactId", &|out| {
            maybe(out, 0, c.pact_id.as_ref(), |out, id| legacy_pact_id(out, &id.0));
          }),
        ],
      );
    },
    Guard::Module(m) => {
      out.push_str("GModule ");
      record(
        out,
        ARG,
        "ModuleGuard",
        &[
          ("_mgModuleName", &|out| legacy_module_name(out, 0, &m.module)),
          ("_mgName", &|out| text(out, &m.name)),
        ],
      );
    },
    Guard::DefPact(d) => {
      out.push_str("GPact ");
      record(
        out,
        ARG,
        "PactGuard",
        &[
          ("_pgPactId", &|out| legacy_pact_id(out, &d.pact_id.0)),
          ("_pgName", &|out| text(out, &d.name)),
        ],
      );
    },
  });
}

#[cfg(test)]
mod tests {
  use crate::PactValue;
  use crate::json::Json;

  /// Chainweb 3.2.1's texts for event parameters it cannot encode, from a
  /// cross-chain transfer's `X_YIELD` and a boolean.
  #[test]
  fn pact_4_values_show_as_chainweb_quotes_them() {
    let show =
      |text: &str| super::legacy_pact_value(&PactValue::from_json(&Json::parse(text).expect("JSON")).expect("a value"));
    assert_eq!(show("true"), "PLiteral (LBool {_lBool = True})");
    assert_eq!(
      show(r#"["sender00",{"pred":"keys-all","keys":["3688"]},"1",1]"#),
      "PList [PLiteral (LString {_lString = \"sender00\"}),PGuard (GKeySet (KeySet {_ksKeys = fromList \
       [PublicKeyText {_pubKey = \"3688\"}], _ksPredFun = Name (BareName {_bnName = \"keys-all\", _bnInfo = \
       })})),PLiteral (LString {_lString = \"1\"}),PLiteral (LDecimal {_lDecimal = 1})]"
    );
  }

  #[test]
  fn char_escapes_as_haskell_shows_them() {
    let cases = [
      ('a', "'a'"),
      ('\'', r"'\''"),
      ('"', "'\"'"),
      ('\\', r"'\\'"),
      ('\n', r"'\n'"),
      ('\u{e}', r"'\SO'"),
      ('\u{7f}', r"'\DEL'"),
      ('\u{661}', r"'\1633'"),
    ];
    for (c, shown) in cases {
      assert_eq!(super::char(c), shown);
    }
  }
}

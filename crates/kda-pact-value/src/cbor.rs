//! The reference's CBOR encoding of values, names and types
//! (`Pact.Core.Serialise.CBOR_V1`), as written by `cborg` and `serialise`.
//!
//! Integers and lengths are always minimal. Text and byte strings are
//! definite. A Haskell list is `[]` when empty and indefinite otherwise,
//! while vectors, sets and maps are definite and in ascending key order.

use kda_pact_num::{Decimal, Integer};

use crate::names::{FullyQualifiedName, KeySetName, ModuleHash, ModuleName, QualifiedName};
use crate::types::{PrimType, Schema, Type};
use crate::value::{Guard, KeySet, KeySetPredicate, Object, PactValue};
use crate::{RED_ZONE, STACK_SEGMENT};

pub mod decode;

#[derive(Debug, Default)]
pub struct Encoder {
  buf: Vec<u8>,
}

impl Encoder {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  #[must_use]
  pub fn into_bytes(self) -> Vec<u8> {
    self.buf
  }

  #[must_use]
  pub fn bytes_written(&self) -> &[u8] {
    &self.buf
  }

  fn header(&mut self, major: u8, n: u64) {
    let m = major << 5;
    match n {
      0..=23 => self.buf.push(m | u8::try_from(n).unwrap_or(0)),
      24..=0xff => self.buf.extend_from_slice(&[m | 0x18, u8::try_from(n).unwrap_or(0)]),
      0x100..=0xffff => {
        self.buf.push(m | 0x19);
        self.buf.extend_from_slice(&u16::try_from(n).unwrap_or(0).to_be_bytes());
      },
      0x1_0000..=0xffff_ffff => {
        self.buf.push(m | 0x1a);
        self.buf.extend_from_slice(&u32::try_from(n).unwrap_or(0).to_be_bytes());
      },
      _ => {
        self.buf.push(m | 0x1b);
        self.buf.extend_from_slice(&n.to_be_bytes());
      },
    }
  }

  pub fn uint(&mut self, n: u64) {
    self.header(0, n);
  }

  pub fn int(&mut self, i: i64) {
    match u64::try_from(i) {
      Ok(n) => self.header(0, n),
      Err(_) => self.header(1, (-1 - i).unsigned_abs()),
    }
  }

  /// `encodeInteger`: a plain integer within 64 bits of magnitude, a tagged
  /// big-endian bignum beyond.
  pub fn integer(&mut self, n: &Integer) {
    if let Some(i) = n.to_i64() {
      return self.int(i);
    }
    let negative = n.signum() < 0;
    let magnitude = if negative { &(-n) - &Integer::ONE } else { n.clone() };
    let (_, bytes) = magnitude.to_big().to_bytes_be();
    if bytes.len() <= 8 {
      let mut word = [0u8; 8];
      word[8 - bytes.len()..].copy_from_slice(&bytes);
      self.header(u8::from(negative), u64::from_be_bytes(word));
    } else {
      self.header(6, if negative { 3 } else { 2 });
      self.bytes(&bytes);
    }
  }

  pub fn text(&mut self, s: &str) {
    self.header(3, s.len() as u64);
    self.buf.extend_from_slice(s.as_bytes());
  }

  pub fn bytes(&mut self, b: &[u8]) {
    self.header(2, b.len() as u64);
    self.buf.extend_from_slice(b);
  }

  pub fn bool(&mut self, b: bool) {
    self.buf.push(if b { 0xf5 } else { 0xf4 });
  }

  /// Also the encoding of `()`, which every info field becomes in a hash.
  pub fn null(&mut self) {
    self.buf.push(0xf6);
  }

  /// A definite array header; the caller writes `len` items.
  pub fn array(&mut self, len: usize) {
    self.header(4, len as u64);
  }

  /// A definite map header; the caller writes `len` key-value pairs.
  pub fn map(&mut self, len: usize) {
    self.header(5, len as u64);
  }

  /// A Haskell list: `[]` when empty, otherwise indefinite.
  pub fn list<T>(&mut self, items: impl IntoIterator<Item = T>, mut item: impl FnMut(&mut Self, T)) {
    let mut items = items.into_iter().peekable();
    if items.peek().is_none() {
      self.array(0);
      return;
    }
    self.buf.push(0x9f);
    for x in items {
      item(self, x);
    }
    self.buf.push(0xff);
  }

  /// A `Maybe`: an array of zero or one items.
  pub fn maybe<T>(&mut self, x: Option<T>, item: impl FnOnce(&mut Self, T)) {
    match x {
      None => self.array(0),
      Some(x) => {
        self.array(1);
        item(self, x);
      },
    }
  }

  /// A definite array with every item written by `item`.
  pub fn vector<T>(&mut self, items: impl ExactSizeIterator<Item = T>, mut item: impl FnMut(&mut Self, T)) {
    self.array(items.len());
    for x in items {
      item(self, x);
    }
  }

  /// A constructor: `[tag]` followed by its fields, `fields` of them.
  pub fn tagged(&mut self, tag: u64, fields: usize) {
    self.array(fields + 1);
    self.uint(tag);
  }
}

pub fn encode_module_name(e: &mut Encoder, m: &ModuleName) {
  e.array(2);
  e.text(&m.name);
  e.maybe(m.namespace.as_ref(), |e, ns| e.text(&ns.0));
}

pub fn encode_qualified_name(e: &mut Encoder, q: &QualifiedName) {
  e.array(2);
  e.text(&q.name);
  encode_module_name(e, &q.module);
}

pub fn encode_module_hash(e: &mut Encoder, h: &ModuleHash) {
  e.bytes(&h.0.0);
}

pub fn encode_fully_qualified_name(e: &mut Encoder, f: &FullyQualifiedName) {
  e.array(3);
  encode_module_name(e, &f.module);
  e.text(&f.name);
  encode_module_hash(e, &f.hash);
}

pub fn encode_keyset_name(e: &mut Encoder, k: &KeySetName) {
  e.array(2);
  e.text(&k.name);
  e.maybe(k.namespace.as_ref(), |e, ns| e.text(&ns.0));
}

pub fn encode_decimal(e: &mut Encoder, d: &Decimal) {
  e.array(2);
  e.uint(u64::from(d.places()));
  e.integer(d.mantissa());
}

/// Constructor tags of the format, shared by the encoder and the decoder.
pub mod tag {
  pub mod literal {
    pub const STRING: u64 = 0;
    pub const INTEGER: u64 = 1;
    pub const DECIMAL: u64 = 2;
    pub const UNIT: u64 = 3;
    pub const BOOL: u64 = 4;
  }

  pub mod value {
    pub const LITERAL: u64 = 0;
    pub const LIST: u64 = 1;
    pub const GUARD: u64 = 2;
    pub const OBJECT: u64 = 3;
    pub const MOD_REF: u64 = 4;
    pub const CAP_TOKEN: u64 = 5;
    pub const TIME: u64 = 6;
    pub const TABLE: u64 = 7;
  }

  pub mod guard {
    pub const KEYSET: u64 = 0;
    pub const KEYSET_REF: u64 = 1;
    pub const USER: u64 = 2;
    pub const CAPABILITY: u64 = 3;
    pub const MODULE: u64 = 4;
    pub const DEFPACT: u64 = 5;
  }

  pub mod predicate {
    pub const KEYS_ALL: u64 = 0;
    pub const KEYS_2: u64 = 1;
    pub const KEYS_ANY: u64 = 2;
    pub const CUSTOM: u64 = 3;
  }

  /// A custom predicate's name: `ParsedTyName`.
  pub mod parsed_name {
    pub const QUALIFIED: u64 = 0;
    pub const BARE: u64 = 1;
  }

  pub mod ty {
    pub const PRIM: u64 = 0;
    pub const LIST: u64 = 1;
    pub const ANY_LIST: u64 = 2;
    pub const MOD_REF: u64 = 3;
    pub const OBJECT: u64 = 4;
    pub const ANY_OBJECT: u64 = 5;
    pub const TABLE: u64 = 6;
    pub const CAP_TOKEN: u64 = 7;
    pub const ANY: u64 = 8;
  }

  /// Primitive types, encoded bare rather than as constructors.
  pub mod prim {
    pub const INTEGER: u64 = 0;
    pub const DECIMAL: u64 = 1;
    pub const BOOL: u64 = 2;
    pub const STRING: u64 = 3;
    pub const GUARD: u64 = 4;
    pub const TIME: u64 = 5;
    pub const UNIT: u64 = 6;
  }
}

fn prim_ordinal(p: PrimType) -> u64 {
  use tag::prim;
  match p {
    PrimType::Integer => prim::INTEGER,
    PrimType::Decimal => prim::DECIMAL,
    PrimType::Bool => prim::BOOL,
    PrimType::String => prim::STRING,
    PrimType::Guard => prim::GUARD,
    PrimType::Time => prim::TIME,
    PrimType::Unit => prim::UNIT,
  }
}

pub fn encode_schema(e: &mut Encoder, s: &Schema) {
  e.array(2);
  encode_qualified_name(e, &s.name);
  e.map(s.fields.len());
  for (field, ty) in &s.fields {
    e.text(&field.0);
    encode_type(e, ty);
  }
}

pub fn encode_type(e: &mut Encoder, t: &Type) {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || encode_type_inner(e, t));
}

fn encode_type_inner(e: &mut Encoder, t: &Type) {
  use tag::ty;
  match t {
    Type::Prim(p) => {
      e.tagged(ty::PRIM, 1);
      e.uint(prim_ordinal(*p));
    },
    Type::List(t) => {
      e.tagged(ty::LIST, 1);
      encode_type(e, t);
    },
    Type::AnyList => e.tagged(ty::ANY_LIST, 0),
    Type::ModRef(ms) => {
      e.tagged(ty::MOD_REF, 1);
      e.vector(ms.iter(), encode_module_name);
    },
    Type::Object(s) => {
      e.tagged(ty::OBJECT, 1);
      encode_schema(e, s);
    },
    Type::AnyObject => e.tagged(ty::ANY_OBJECT, 0),
    Type::Table(s) => {
      e.tagged(ty::TABLE, 1);
      encode_schema(e, s);
    },
    Type::CapToken => e.tagged(ty::CAP_TOKEN, 0),
    Type::Any => e.tagged(ty::ANY, 0),
  }
}

/// A keyset as the keysets table stores it: the bare `[keys, predicate]`.
pub fn encode_keyset(e: &mut Encoder, ks: &KeySet) {
  use tag::{parsed_name, predicate};
  e.array(2);
  e.vector(ks.keys.iter(), |e, k| e.text(k));
  match &ks.predicate {
    KeySetPredicate::KeysAll => e.tagged(predicate::KEYS_ALL, 0),
    KeySetPredicate::Keys2 => e.tagged(predicate::KEYS_2, 0),
    KeySetPredicate::KeysAny => e.tagged(predicate::KEYS_ANY, 0),
    KeySetPredicate::Custom(q) => {
      e.tagged(predicate::CUSTOM, 1);
      e.tagged(parsed_name::QUALIFIED, 1);
      encode_qualified_name(e, q);
    },
    KeySetPredicate::CustomBare(n) => {
      e.tagged(predicate::CUSTOM, 1);
      e.tagged(parsed_name::BARE, 1);
      e.text(n);
    },
  }
}

pub fn encode_guard(e: &mut Encoder, g: &Guard) {
  use tag::guard;
  match g {
    Guard::KeySet(ks) => {
      e.tagged(guard::KEYSET, 1);
      encode_keyset(e, ks);
    },
    Guard::KeySetRef(k) => {
      e.tagged(guard::KEYSET_REF, 1);
      encode_keyset_name(e, k);
    },
    Guard::User(u) => {
      e.tagged(guard::USER, 1);
      e.array(2);
      encode_qualified_name(e, &u.function);
      e.list(&u.args, encode_pact_value);
    },
    Guard::Capability(c) => {
      e.tagged(guard::CAPABILITY, 1);
      e.array(3);
      encode_qualified_name(e, &c.name);
      e.list(&c.args, encode_pact_value);
      e.maybe(c.pact_id.as_ref(), |e, id| e.text(&id.0));
    },
    Guard::Module(m) => {
      e.tagged(guard::MODULE, 1);
      e.array(2);
      encode_module_name(e, &m.module);
      e.text(&m.name);
    },
    Guard::DefPact(d) => {
      e.tagged(guard::DEFPACT, 1);
      e.array(2);
      e.text(&d.pact_id.0);
      e.text(&d.name);
    },
  }
}

/// `PactValue`, `C:1032` onward.
pub fn encode_pact_value(e: &mut Encoder, v: &PactValue) {
  stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || encode_pact_value_inner(e, v));
}

fn encode_pact_value_inner(e: &mut Encoder, v: &PactValue) {
  use tag::{literal, value};
  match v {
    PactValue::String(s) => {
      e.tagged(value::LITERAL, 1);
      e.tagged(literal::STRING, 1);
      e.text(s);
    },
    PactValue::Integer(i) => {
      e.tagged(value::LITERAL, 1);
      e.tagged(literal::INTEGER, 1);
      e.integer(i);
    },
    PactValue::Decimal(d) => {
      e.tagged(value::LITERAL, 1);
      e.tagged(literal::DECIMAL, 1);
      encode_decimal(e, d);
    },
    PactValue::Unit => {
      e.tagged(value::LITERAL, 1);
      e.tagged(literal::UNIT, 0);
    },
    PactValue::Bool(b) => {
      e.tagged(value::LITERAL, 1);
      e.tagged(literal::BOOL, 1);
      e.bool(*b);
    },
    PactValue::List(items) => {
      e.tagged(value::LIST, 1);
      e.vector(items.iter(), encode_pact_value);
    },
    PactValue::Guard(g) => {
      e.tagged(value::GUARD, 1);
      encode_guard(e, g);
    },
    PactValue::Object(o) => {
      e.tagged(value::OBJECT, 1);
      encode_object(e, o);
    },
    PactValue::ModRef(m) => {
      e.tagged(value::MOD_REF, 1);
      e.array(2);
      encode_module_name(e, &m.module);
      e.vector(m.implements.iter(), encode_module_name);
    },
    PactValue::CapToken(c) => {
      e.tagged(value::CAP_TOKEN, 1);
      e.array(2);
      encode_fully_qualified_name(e, &c.name);
      e.list(&c.args, encode_pact_value);
    },
    PactValue::Time(t) => {
      e.tagged(value::TIME, 1);
      e.int(t.micros());
    },
    PactValue::Table(t) => {
      e.tagged(value::TABLE, 1);
      e.array(3);
      e.array(2);
      e.text(&t.name.name);
      encode_module_name(e, &t.name.module);
      encode_module_hash(e, &t.hash);
      encode_schema(e, &t.schema);
    },
  }
}

/// An object's fields as a map, in field order.
pub fn encode_object(e: &mut Encoder, o: &Object) {
  e.map(o.len());
  for (k, v) in o.iter() {
    e.text(&k.0);
    encode_pact_value(e, v);
  }
}

/// A user table row; [`decode::decode_row`] reads it back.
#[must_use]
pub fn encode_row(row: &Object) -> Vec<u8> {
  let mut e = Encoder::new();
  encode_object(&mut e, row);
  encode_document(&e.into_bytes())
}

/// A `SYS:KeySets` row; [`decode::decode_stored_keyset`] reads it back.
#[must_use]
pub fn encode_stored_keyset(ks: &KeySet) -> Vec<u8> {
  let mut e = Encoder::new();
  encode_keyset(&mut e, ks);
  encode_document(&e.into_bytes())
}

/// A stored document: format version 0, then the encoding as a byte string.
/// [`decode::document`] reads it back.
#[must_use]
pub fn encode_document(inner: &[u8]) -> Vec<u8> {
  let mut e = Encoder::new();
  e.uint(0);
  e.bytes(inner);
  e.into_bytes()
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_num::Integer;

  use super::{Encoder, encode_pact_value};
  use crate::value::PactValue;

  fn hex(v: &PactValue) -> String {
    let mut e = Encoder::new();
    encode_pact_value(&mut e, v);
    kda_pact_crypto::encode_base16(&e.into_bytes())
  }

  fn int(s: &str) -> PactValue {
    PactValue::Integer(Integer::parse(s).unwrap_or_default())
  }

  #[test]
  fn integers_are_minimal_then_bignums() {
    assert_eq!(hex(&int("23")), "8200820117");
    assert_eq!(hex(&int("24")), "820082011818");
    assert_eq!(hex(&int("-1")), "8200820120");
    assert_eq!(hex(&int("18446744073709551615")), "820082011bffffffffffffffff");
    assert_eq!(hex(&int("18446744073709551616")), "82008201c249010000000000000000");
    assert_eq!(hex(&int("-18446744073709551616")), "820082013bffffffffffffffff");
    assert_eq!(hex(&int("-18446744073709551617")), "82008201c349010000000000000000");
  }

  #[test]
  fn lists_are_definite_vectors() {
    let empty = PactValue::List(Arc::from([]));
    assert_eq!(hex(&empty), "820180");
    let one = PactValue::List(Arc::from([PactValue::Bool(true)]));
    assert_eq!(hex(&one), "82018182008204f5");
  }
}

//! Decoding of stored values, rows and keysets, as `cborg` and `serialise`
//! read them back.
//!
//! The reference decoder is lenient where cborg is: integers and lengths
//! need not be minimal, a Haskell list may be definite or indefinite, sets
//! and maps are re-sorted (a later duplicate map key wins), several sum
//! types ignore their array length, and bytes after a complete value are
//! ignored. Every failure is `None`, as the reference's decoders give
//! `Nothing`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use num_bigint::{BigInt, Sign};
use pactbox_num::{Decimal, Integer};

use super::tag;
use crate::names::{
  DefPactId, Field, FullyQualifiedName, Hash, KeySetName, ModuleHash, ModuleName, NamespaceName, QualifiedName,
  TableName, Text,
};
use crate::time::Time;
use crate::types::{PrimType, Schema, Type};
use crate::value::{
  CapToken, CapabilityGuard, DefPactGuard, Guard, KeySet, KeySetPredicate, ModRef, ModuleGuard, Object, PactValue,
  TableValue, UserGuard,
};

/// A read position in CBOR input.
#[derive(Clone, Debug)]
pub struct Decoder<'a> {
  input: &'a [u8],
  pos: usize,
}

/// How many items a Haskell list holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListLen {
  Definite(u64),
  /// The items run until [`Decoder::end_of_list`].
  Indefinite,
}

/// A data item's head: its major type and argument, `None` for an
/// indefinite length.
struct Head {
  major: u8,
  arg: Option<u64>,
}

impl<'a> Decoder<'a> {
  #[must_use]
  pub fn new(input: &'a [u8]) -> Self {
    Self { input, pos: 0 }
  }

  /// The bytes not yet read.
  #[must_use]
  pub fn rest(&self) -> &'a [u8] {
    &self.input[self.pos..]
  }

  fn take(&mut self, n: usize) -> Option<&'a [u8]> {
    let end = self.pos.checked_add(n)?;
    let bytes = self.input.get(self.pos..end)?;
    self.pos = end;
    Some(bytes)
  }

  fn byte(&mut self) -> Option<u8> {
    self.take(1).map(|b| b[0])
  }

  fn peek(&self) -> Option<u8> {
    self.input.get(self.pos).copied()
  }

  fn head(&mut self) -> Option<Head> {
    let initial = self.byte()?;
    let major = initial >> 5;
    let arg = match initial & 0x1f {
      n @ 0..=23 => Some(u64::from(n)),
      24 => Some(u64::from(self.byte()?)),
      25 => Some(u64::from(u16::from_be_bytes(self.take(2)?.try_into().ok()?))),
      26 => Some(u64::from(u32::from_be_bytes(self.take(4)?.try_into().ok()?))),
      27 => Some(u64::from_be_bytes(self.take(8)?.try_into().ok()?)),
      31 => None,
      _ => return None,
    };
    Some(Head { major, arg })
  }

  fn definite(&mut self, major: u8) -> Option<u64> {
    match self.head()? {
      Head { major: m, arg: Some(n) } if m == major => Some(n),
      _ => None,
    }
  }

  /// `decodeWord`.
  pub fn uint(&mut self) -> Option<u64> {
    self.definite(0)
  }

  /// `decodeInt64`.
  pub fn int64(&mut self) -> Option<i64> {
    match self.head()? {
      Head { major: 0, arg: Some(n) } => i64::try_from(n).ok(),
      Head { major: 1, arg: Some(n) } => i64::try_from(n).ok().map(|n| -1 - n),
      _ => None,
    }
  }

  /// `decodeInteger`: a plain integer or a tagged big-endian bignum.
  pub fn integer(&mut self) -> Option<Integer> {
    match self.head()? {
      Head { major: 0, arg: Some(n) } => Some(Integer::from_big(BigInt::from(n))),
      Head { major: 1, arg: Some(n) } => Some(Integer::from_big(-1 - BigInt::from(n))),
      Head {
        major: 6,
        arg: Some(t @ (2 | 3)),
      } => {
        let magnitude = BigInt::from_bytes_be(Sign::Plus, self.bytes()?);
        Some(Integer::from_big(if t == 2 { magnitude } else { -1 - magnitude }))
      },
      _ => None,
    }
  }

  /// A definite byte string.
  pub fn bytes(&mut self) -> Option<&'a [u8]> {
    let n = usize::try_from(self.definite(2)?).ok()?;
    self.take(n)
  }

  /// A definite UTF-8 text string.
  pub fn text(&mut self) -> Option<&'a str> {
    let n = usize::try_from(self.definite(3)?).ok()?;
    std::str::from_utf8(self.take(n)?).ok()
  }

  pub fn shared_text(&mut self) -> Option<Text> {
    self.text().map(Text::from)
  }

  pub fn bool(&mut self) -> Option<bool> {
    match self.byte()? {
      0xf4 => Some(false),
      0xf5 => Some(true),
      _ => None,
    }
  }

  /// A definite array's length.
  pub fn array_len(&mut self) -> Option<usize> {
    usize::try_from(self.definite(4)?).ok()
  }

  /// An array of exactly `n` items.
  pub fn array_of(&mut self, n: usize) -> Option<()> {
    (self.array_len()? == n).then_some(())
  }

  /// A definite map's length.
  pub fn map_len(&mut self) -> Option<usize> {
    usize::try_from(self.definite(5)?).ok()
  }

  /// A constructor: its array (length ignored, as the reference ignores
  /// it for these types) and its tag.
  pub fn constructor(&mut self) -> Option<u64> {
    self.array_len()?;
    self.uint()
  }

  /// A constructor whose array must hold exactly `n` items, tag included.
  pub fn constructor_of(&mut self, n: usize) -> Option<u64> {
    self.array_of(n)?;
    self.uint()
  }

  /// A vector: a definite array.
  pub fn vector<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
    let n = self.array_len()?;
    (0..n).map(|_| item(self)).collect()
  }

  /// A Haskell list: a definite or an indefinite array.
  pub fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
    match self.list_header()? {
      ListLen::Definite(n) => (0..n).map(|_| item(self)).collect(),
      ListLen::Indefinite => {
        let mut items = Vec::new();
        while !self.end_of_list()? {
          items.push(item(self)?);
        }
        Some(items)
      },
    }
  }

  /// A Haskell list's header.
  pub fn list_header(&mut self) -> Option<ListLen> {
    match self.head()? {
      Head { major: 4, arg: Some(n) } => Some(ListLen::Definite(n)),
      Head { major: 4, arg: None } => Some(ListLen::Indefinite),
      _ => None,
    }
  }

  /// Whether an indefinite list ends here, reading its break if so.
  pub fn end_of_list(&mut self) -> Option<bool> {
    let end = self.peek()? == 0xff;
    if end {
      self.pos += 1;
    }
    Some(end)
  }

  /// A `Maybe`'s array header: whether one item follows.
  pub fn maybe_present(&mut self) -> Option<bool> {
    match self.array_len()? {
      0 => Some(false),
      1 => Some(true),
      _ => None,
    }
  }

  pub fn set<T: Ord>(&mut self, item: impl FnMut(&mut Self) -> Option<T>) -> Option<BTreeSet<T>> {
    Some(self.vector(item)?.into_iter().collect())
  }
}

pub fn decode_module_name(d: &mut Decoder<'_>) -> Option<ModuleName> {
  d.array_of(2)?;
  let name = d.shared_text()?;
  let namespace = if d.maybe_present()? {
    Some(NamespaceName(d.shared_text()?))
  } else {
    None
  };
  Some(ModuleName { name, namespace })
}

pub fn decode_qualified_name(d: &mut Decoder<'_>) -> Option<QualifiedName> {
  d.array_of(2)?;
  let name = d.shared_text()?;
  let module = decode_module_name(d)?;
  Some(QualifiedName { name, module })
}

pub fn decode_module_hash(d: &mut Decoder<'_>) -> Option<ModuleHash> {
  Some(ModuleHash(Hash(d.bytes()?.into())))
}

pub fn decode_fully_qualified_name(d: &mut Decoder<'_>) -> Option<FullyQualifiedName> {
  d.array_of(3)?;
  let module = decode_module_name(d)?;
  let name = d.shared_text()?;
  let hash = decode_module_hash(d)?;
  Some(FullyQualifiedName { module, name, hash })
}

pub fn decode_keyset_name(d: &mut Decoder<'_>) -> Option<KeySetName> {
  d.array_of(2)?;
  let name = d.shared_text()?;
  let namespace = if d.maybe_present()? {
    Some(NamespaceName(d.shared_text()?))
  } else {
    None
  };
  Some(KeySetName { name, namespace })
}

pub fn decode_decimal(d: &mut Decoder<'_>) -> Option<Decimal> {
  d.array_of(2)?;
  let places = u8::try_from(d.uint()?).ok()?;
  let mantissa = d.integer()?;
  Some(Decimal::new(places, mantissa))
}

fn decode_prim(d: &mut Decoder<'_>) -> Option<PrimType> {
  use tag::prim;
  Some(match d.uint()? {
    prim::INTEGER => PrimType::Integer,
    prim::DECIMAL => PrimType::Decimal,
    prim::BOOL => PrimType::Bool,
    prim::STRING => PrimType::String,
    prim::GUARD => PrimType::Guard,
    prim::TIME => PrimType::Time,
    prim::UNIT => PrimType::Unit,
    _ => return None,
  })
}

pub fn decode_schema(d: &mut Decoder<'_>) -> Option<Schema> {
  d.array_of(2)?;
  let name = decode_qualified_name(d)?;
  let n = d.map_len()?;
  let mut fields = BTreeMap::new();
  for _ in 0..n {
    let field = Field(d.shared_text()?);
    fields.insert(field, decode_type(d)?);
  }
  Some(Schema { name, fields })
}

pub fn decode_type(d: &mut Decoder<'_>) -> Option<Type> {
  pactbox_syntax::stack::grow(|| decode_type_inner(d))
}

fn decode_type_inner(d: &mut Decoder<'_>) -> Option<Type> {
  use tag::ty;
  Some(match d.constructor()? {
    ty::PRIM => Type::Prim(decode_prim(d)?),
    ty::LIST => Type::List(Box::new(decode_type(d)?)),
    ty::ANY_LIST => Type::AnyList,
    ty::MOD_REF => Type::ModRef(d.set(decode_module_name)?),
    ty::OBJECT => Type::Object(decode_schema(d)?),
    ty::ANY_OBJECT => Type::AnyObject,
    ty::TABLE => Type::Table(decode_schema(d)?),
    ty::CAP_TOKEN => Type::CapToken,
    ty::ANY => Type::Any,
    _ => return None,
  })
}

fn decode_predicate(d: &mut Decoder<'_>) -> Option<KeySetPredicate> {
  use tag::{parsed_name, predicate};
  Some(match d.constructor()? {
    predicate::KEYS_ALL => KeySetPredicate::KeysAll,
    predicate::KEYS_2 => KeySetPredicate::Keys2,
    predicate::KEYS_ANY => KeySetPredicate::KeysAny,
    predicate::CUSTOM => match d.constructor_of(2)? {
      parsed_name::QUALIFIED => KeySetPredicate::Custom(decode_qualified_name(d)?),
      parsed_name::BARE => KeySetPredicate::CustomBare(d.shared_text()?),
      _ => return None,
    },
    _ => return None,
  })
}

pub fn decode_keyset(d: &mut Decoder<'_>) -> Option<KeySet> {
  d.array_of(2)?;
  let keys = d.set(Decoder::shared_text)?;
  let predicate = decode_predicate(d)?;
  Some(KeySet { keys, predicate })
}

pub fn decode_guard(d: &mut Decoder<'_>) -> Option<Guard> {
  use tag::guard;
  Some(match d.constructor_of(2)? {
    guard::KEYSET => Guard::KeySet(decode_keyset(d)?),
    guard::KEYSET_REF => Guard::KeySetRef(decode_keyset_name(d)?),
    guard::USER => {
      d.array_of(2)?;
      let function = decode_qualified_name(d)?;
      let args = d.list(decode_pact_value)?;
      Guard::User(UserGuard { function, args })
    },
    guard::CAPABILITY => {
      d.array_of(3)?;
      let name = decode_qualified_name(d)?;
      let args = d.list(decode_pact_value)?;
      let pact_id = if d.maybe_present()? {
        Some(DefPactId(d.shared_text()?))
      } else {
        None
      };
      Guard::Capability(CapabilityGuard { name, args, pact_id })
    },
    guard::MODULE => {
      d.array_of(2)?;
      let module = decode_module_name(d)?;
      let name = d.shared_text()?;
      Guard::Module(ModuleGuard { module, name })
    },
    guard::DEFPACT => {
      d.array_of(2)?;
      let pact_id = DefPactId(d.shared_text()?);
      let name = d.shared_text()?;
      Guard::DefPact(DefPactGuard { pact_id, name })
    },
    _ => return None,
  })
}

/// An object's field map, the counterpart of [`crate::cbor::encode_object`].
#[must_use]
pub fn decode_object(d: &mut Decoder<'_>) -> Option<Object> {
  let n = d.map_len()?;
  // The count is the row's own claim: each field takes at least a byte.
  let mut fields = Vec::with_capacity(n.min(d.rest().len()));
  for _ in 0..n {
    let field = Field(d.shared_text()?);
    fields.push((field, decode_pact_value(d)?));
  }
  Some(Object::from_fields(fields))
}

pub fn decode_pact_value(d: &mut Decoder<'_>) -> Option<PactValue> {
  pactbox_syntax::stack::grow(|| decode_pact_value_inner(d))
}

fn decode_pact_value_inner(d: &mut Decoder<'_>) -> Option<PactValue> {
  use tag::{literal, value};
  Some(match d.constructor_of(2)? {
    value::LITERAL => match d.constructor()? {
      literal::STRING => PactValue::String(d.shared_text()?),
      literal::INTEGER => PactValue::Integer(d.integer()?),
      literal::DECIMAL => PactValue::Decimal(decode_decimal(d)?),
      literal::UNIT => PactValue::Unit,
      literal::BOOL => PactValue::Bool(d.bool()?),
      _ => return None,
    },
    value::LIST => PactValue::List(d.vector(decode_pact_value)?.into()),
    value::GUARD => PactValue::Guard(Arc::new(decode_guard(d)?)),
    value::OBJECT => PactValue::Object(Arc::new(decode_object(d)?)),
    value::MOD_REF => {
      d.array_of(2)?;
      let module = decode_module_name(d)?;
      let implements = d.set(decode_module_name)?;
      PactValue::ModRef(Arc::new(ModRef { module, implements }))
    },
    value::CAP_TOKEN => {
      d.array_of(2)?;
      let name = decode_fully_qualified_name(d)?;
      let args = d.list(decode_pact_value)?;
      PactValue::CapToken(Arc::new(CapToken { name, args }))
    },
    value::TIME => PactValue::Time(Time::from_micros(d.int64()?)),
    value::TABLE => {
      d.array_of(3)?;
      d.array_of(2)?;
      let name = d.shared_text()?;
      let module = decode_module_name(d)?;
      let hash = decode_module_hash(d)?;
      let schema = decode_schema(d)?;
      PactValue::Table(Arc::new(TableValue {
        name: TableName { name, module },
        hash,
        schema,
      }))
    },
    _ => return None,
  })
}

/// The inner bytes of a stored document: the version (only `0`, CBOR V1)
/// and a byte string holding the encoding.
#[must_use]
pub fn document(stored: &[u8]) -> Option<&[u8]> {
  let mut d = Decoder::new(stored);
  if d.uint()? != 0 {
    return None;
  }
  d.bytes()
}

/// A user table row: Pact 4's JSON if it parses as that, otherwise a
/// document holding a map from field to value.
#[must_use]
pub fn decode_row(stored: &[u8]) -> Option<Object> {
  std::str::from_utf8(stored)
    .ok()
    .and_then(crate::json::decode_legacy_row)
    .or_else(|| decode_object(&mut Decoder::new(document(stored)?)))
}

/// A `SYS:KeySets` row: Pact 4's JSON keyset, or a document.
#[must_use]
pub fn decode_stored_keyset(stored: &[u8]) -> Option<KeySet> {
  std::str::from_utf8(stored)
    .ok()
    .and_then(KeySet::from_stable_json)
    .or_else(|| decode_keyset(&mut Decoder::new(document(stored)?)))
}

#[cfg(test)]
mod tests {
  use super::{Decoder, decode_object, decode_pact_value, decode_row};
  use crate::cbor::{Encoder, encode_pact_value};
  use crate::render::tests::{K1, cap_guard, dec, int, keyset, list, obj, string, user_guard};
  use crate::value::{KeySetPredicate, PactValue};

  fn hex(s: &str) -> Vec<u8> {
    let s: String = s.split_whitespace().collect();
    pactbox_crypto::decode_base16(s.as_bytes()).unwrap()
  }

  fn round_trip(v: &PactValue) -> PactValue {
    let mut e = Encoder::new();
    encode_pact_value(&mut e, v);
    let bytes = e.into_bytes();
    let back = decode_pact_value(&mut Decoder::new(&bytes)).unwrap();
    let mut again = Encoder::new();
    encode_pact_value(&mut again, &back);
    assert_eq!(again.into_bytes(), bytes);
    back
  }

  #[test]
  fn round_trips_through_the_encoder() {
    let values = [
      int(1),
      int(-5),
      PactValue::Integer(pactbox_num::Integer::parse("100000000000000000000").unwrap()),
      PactValue::Integer(pactbox_num::Integer::parse("-100000000000000000000").unwrap()),
      dec("1.5"),
      string("héllo"),
      PactValue::Bool(true),
      PactValue::Unit,
      list(vec![int(1), list(vec![])]),
      obj(vec![("b", int(2)), ("a", string("x"))]),
      keyset(&[K1, "b"], KeySetPredicate::KeysAny),
      keyset(&["a"], KeySetPredicate::CustomBare("p".into())),
      user_guard("ns.m.f", vec![int(1), string("x")]),
      user_guard("m.f", vec![]),
      cap_guard("m.C", vec![int(1)], Some("pid")),
    ];
    for v in &values {
      assert!(round_trip(v).pact_eq(v), "{v}");
    }
  }

  // Bytes of row `k1` written by pact 5.4.1's server (spec, C.6).
  #[test]
  fn decodes_reference_bytes() {
    let mut d = Decoder::new(&[0x82, 0x01, 0x0f]);
    assert_eq!(super::decode_decimal(&mut d).map(|x| x.to_string()), Some("1.5".into()));
    let big = hex("82 00 82 01 C2 49 05 6B C7 5E 2D 63 10 00 00");
    let v = decode_pact_value(&mut Decoder::new(&big)).unwrap();
    assert_eq!(v.to_string(), "100000000000000000000");
    let time = hex("82 06 1B 00 12 10 5F E3 2B 60 00");
    let v = decode_pact_value(&mut Decoder::new(&time)).unwrap();
    assert_eq!(v.to_string(), "\"2020-01-01T00:00:00Z\"");
    let ks = hex("82 02 82 00 82 81 62 61 62 81 02");
    let v = decode_pact_value(&mut Decoder::new(&ks)).unwrap();
    assert_eq!(v.to_string(), "KeySet {keys: [ab],pred: keys-any}");
    let indefinite_args = hex("82 02 82 03 83 82 61 43 82 61 6D 80 9F 82 00 82 01 01 FF 80");
    let v = decode_pact_value(&mut Decoder::new(&indefinite_args)).unwrap();
    assert_eq!(v.to_string(), "CapabilityGuard {name: m.C,args: [1],pactId: }");
    let row = hex("00 51 A2 61 61 82 00 82 01 01 61 62 82 00 82 02 82 01 0F");
    let o = decode_row(&row).unwrap();
    assert_eq!(o.get("b").map(ToString::to_string), Some("1.5".into()));
  }

  // A row written by pact 5.4.1's server (`pact -s`, SQLite `m_t`), and the
  // `data` of the same transaction's result, which reads the row back.
  #[test]
  fn decodes_a_reference_row() {
    let row = [
      "0058F8AC6161820082010161628200820282010F6163820082006668C3A96C6C6F616482008204F5616582061B001210",
      "5FE32B600061668202820082827840333638383230663830633332346262633763326230363130363838613764613433",
      "653339663931643131383733323637316364396337353030666634336363616261628102616782018382008201018200",
      "820102820082010361688203A2617882018061798203A1617A82008103616982028202828262756782616D809F820082",
      "0101FF616A820282038382614382616D809F8200820101FF80616B82008201C249056BC75E2D63100000616C82008202",
      "82021B0020000000000000",
    ]
    .concat();
    let o = decode_row(&hex(&row)).unwrap();
    let mut e = Encoder::new();
    e.map(o.len());
    for (k, v) in o.iter() {
      e.text(&k.0);
      encode_pact_value(&mut e, v);
    }
    assert_eq!(e.into_bytes(), super::document(&hex(&row)).unwrap());
    let json = concat!(
      r#"{"l":{"decimal":"90071992547409.92"},"g":[{"int":1},{"int":2},{"int":3}],"#,
      r#""j":{"cgPactId":null,"cgArgs":[{"int":1}],"cgName":"m.C"},"k":{"int":"100000000000000000000"},"#,
      r#""a":{"int":1},"d":true,"b":1.5,"e":{"time":"2020-01-01T00:00:00Z"},"h":{"x":[],"y":{"z":null}},"#,
      r#""c":"héllo","f":{"pred":"keys-any","keys":["368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca","ab"]},"#,
      r#""i":{"args":[{"int":1}],"fun":"m.ug"}}"#
    );
    assert_eq!(PactValue::Object(std::sync::Arc::new(o)).to_stable_json(), json);
  }

  #[test]
  fn stored_rows_and_keysets_round_trip() {
    let row = obj(vec![("a", int(1)), ("b", list(vec![string("x")]))])
      .into_object()
      .unwrap();
    let decoded = decode_row(&crate::cbor::encode_row(&row)).unwrap();
    assert!(PactValue::Object(row).pact_eq(&PactValue::Object(decoded.into())));
    let ks = keyset(&[K1], KeySetPredicate::KeysAll);
    let PactValue::Guard(g) = &ks else { unreachable!() };
    let crate::value::Guard::KeySet(ks) = &**g else {
      unreachable!()
    };
    assert_eq!(
      super::decode_stored_keyset(&crate::cbor::encode_stored_keyset(ks)).as_ref(),
      Some(ks)
    );
  }

  #[test]
  fn an_object_claiming_more_fields_than_bytes_is_refused() {
    let claimed = [0xBB, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x61, b'a'];
    assert!(decode_object(&mut Decoder::new(&claimed)).is_none());
  }
}

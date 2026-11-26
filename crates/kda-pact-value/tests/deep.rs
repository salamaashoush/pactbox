//! Values nest as deep as a transaction builds them; every walk over a value
//! has to survive nesting far beyond what fits on the native stack.

use std::cmp::Ordering;
use std::sync::Arc;

use kda_pact_value::cbor::Encoder;
use kda_pact_value::cbor::decode::{Decoder, decode_pact_value};
use kda_pact_value::cbor::encode_pact_value;
use kda_pact_value::json::Json;
use kda_pact_value::{Field, Object, PactValue};

/// Every walk below, and dropping the values, overflows a stack of `STACK`
/// bytes at this depth unless it grows the stack or works iteratively.
const DEPTH: usize = 5_000;
const STACK: usize = 4 << 20;

/// `{"a": [{"a": [...[leaf]...]}]}`, alternating lists and objects so both
/// nest.
fn nested(depth: usize, leaf: i64) -> PactValue {
  let mut v = PactValue::List(Arc::from(vec![PactValue::Integer(leaf.into())]));
  for i in 0..depth {
    v = if i % 2 == 0 {
      PactValue::List(Arc::from(vec![v]))
    } else {
      PactValue::Object(Arc::new(Object::from_fields([(Field("a".into()), v)])))
    };
  }
  v
}

#[test]
fn deeply_nested_values_do_not_overflow_the_stack() {
  let walks = || {
    let v = nested(DEPTH, 1);

    assert!(v.to_string().len() > DEPTH);
    assert!(v.render_show().len() > DEPTH);
    assert_eq!(v.render_abbrev(), "{\"a\": [{\"a\": ...}");

    let json = v.to_stable_json();
    let decoded = PactValue::from_stable_json(&json).expect("decodes");
    assert!(decoded.pact_eq(&v));
    assert_eq!(decoded.total_cmp(&v), Ordering::Equal);

    let mut e = Encoder::new();
    encode_pact_value(&mut e, &v);
    let bytes = e.into_bytes();
    let decoded = decode_pact_value(&mut Decoder::new(&bytes)).expect("decodes");
    assert!(decoded.pact_eq(&v));
    assert_eq!(decoded.total_cmp(&nested(DEPTH, 2)), Ordering::Less);
  };
  std::thread::Builder::new()
    .stack_size(STACK)
    .spawn(walks)
    .expect("spawns")
    .join()
    .expect("walks succeed");
}

#[test]
fn deeply_nested_json_parses() {
  let depth = 1_000_000;
  let text = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
  std::thread::Builder::new()
    .stack_size(STACK)
    .spawn(move || assert!(Json::parse(&text).is_some()))
    .expect("spawns")
    .join()
    .expect("parses");
}

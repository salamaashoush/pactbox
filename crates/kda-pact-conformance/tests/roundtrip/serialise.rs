//! The reference's `SerialiseTests`: what the CBOR codecs write they read
//! back unchanged, for every stored entity and the names, types, guards and
//! values inside them, and a document carries format version 0.
//!
//! The reference also round-trips each term constructor, definition and
//! builtin form through its own `Serialise` instance; ours has none apart
//! from the module that holds them, so those go through module data, where
//! the generated modules contain every one of them.

use kda_pact_db::codec::{decode_defpact, decode_namespace, encode_defpact, encode_namespace};
use kda_pact_ir::Locations;
use kda_pact_ir::cbor::{decode_module_data, encode_module_data};
use kda_pact_value::cbor::decode::{
  Decoder, decode_decimal, decode_fully_qualified_name, decode_guard, decode_keyset, decode_keyset_name,
  decode_module_hash, decode_module_name, decode_pact_value, decode_qualified_name, decode_row, decode_schema,
  decode_stored_keyset, decode_type, document,
};
use kda_pact_value::cbor::{
  Encoder, encode_decimal, encode_document, encode_fully_qualified_name, encode_guard, encode_keyset,
  encode_keyset_name, encode_module_hash, encode_module_name, encode_pact_value, encode_qualified_name, encode_row,
  encode_schema, encode_stored_keyset, encode_type,
};

use crate::generate::Gen;
use crate::run;

/// Encodes `value`, decodes it, and requires the whole input consumed and
/// the same value back.
fn component<T: std::fmt::Debug>(
  name: &str,
  mut generate: impl FnMut(&mut Gen) -> T,
  encode: impl Fn(&mut Encoder, &T),
  decode: impl Fn(&mut Decoder<'_>) -> Option<T>,
) {
  run(name, |g| {
    let value = generate(g);
    let mut e = Encoder::new();
    encode(&mut e, &value);
    let bytes = e.into_bytes();
    let mut d = Decoder::new(&bytes);
    let back = decode(&mut d).unwrap_or_else(|| panic!("{name}: {value:?} does not decode"));
    assert!(d.rest().is_empty(), "{name}: {value:?} leaves bytes");
    assert_eq!(format!("{back:?}"), format!("{value:?}"), "{name}");
  });
}

#[test]
fn names_types_and_values() {
  component("ModuleName", Gen::module_name, encode_module_name, decode_module_name);
  component(
    "QualifiedName",
    Gen::qualified_name,
    encode_qualified_name,
    decode_qualified_name,
  );
  component("KeySetName", Gen::keyset_name, encode_keyset_name, decode_keyset_name);
  component("ModuleHash", Gen::module_hash, encode_module_hash, decode_module_hash);
  component(
    "FullyQualifiedName",
    Gen::fully_qualified_name,
    encode_fully_qualified_name,
    decode_fully_qualified_name,
  );
  component("Decimal", Gen::decimal, encode_decimal, decode_decimal);
  component("Schema", Gen::schema, encode_schema, decode_schema);
  component("Type", Gen::ty, encode_type, decode_type);
  component("KeySet", Gen::keyset, encode_keyset, decode_keyset);
  component("Guard", Gen::guard, encode_guard, decode_guard);
  component("PactValue", Gen::pact_value, encode_pact_value, decode_pact_value);
}

#[test]
fn document_version() {
  run("DocumentVersion", |g| {
    let inner: Vec<u8> = g.ident().bytes().collect();
    let stored = encode_document(&inner);
    assert_eq!(stored[0], 0, "version 0, CBOR V1");
    assert_eq!(document(&stored), Some(&inner[..]));
  });
}

#[test]
fn stored_rows() {
  run("RowData", |g| {
    let row = g.object(0, 4);
    let back = decode_row(&encode_row(&row)).unwrap();
    assert_eq!(format!("{back:?}"), format!("{row:?}"));
  });
  run("KeySet", |g| {
    let ks = g.keyset();
    assert_eq!(decode_stored_keyset(&encode_stored_keyset(&ks)), Some(ks));
  });
  run("Namespace", |g| {
    let ns = g.namespace();
    let back = decode_namespace(&encode_namespace(&ns)).unwrap();
    assert_eq!(format!("{back:?}"), format!("{ns:?}"));
  });
  run("DefPactExec", |g| {
    let state = g.defpact_state();
    let back = decode_defpact(&encode_defpact(&state)).unwrap();
    assert_eq!(format!("{back:?}"), format!("{state:?}"));
  });
}

/// A module or interface with its dependencies, written with each kind of
/// location: decoding and encoding again gives the same bytes. Expressions
/// are compared through their encoding, which is independent of where the
/// decoder places them in a definition's arena.
#[test]
fn module_data() {
  for locations in [Locations::Line, Locations::Span] {
    run("ModuleData", |g| {
      let (md, deps) = g.module_data();
      let bytes = encode_module_data(&md, deps.iter(), locations);
      let (back, back_deps) =
        decode_module_data(&bytes, locations).unwrap_or_else(|| panic!("{} does not decode", md.name()));
      assert_eq!(back_deps.keys().collect::<Vec<_>>(), deps.keys().collect::<Vec<_>>());
      assert!(
        encode_module_data(&back, back_deps.iter(), locations) == bytes,
        "{} encodes differently after decoding",
        md.name()
      );
    });
  }
}

//! The render/parse properties of the reference's `LexerParserTests.hs`
//! for names: each name rendered as the reference renders it parses back
//! to itself, over the driver's generators (1000 cases each).
//!
//! The reference also roundtrips a module name with its hash
//! (`renderHashedModuleName`), which keys its module-source table; module
//! sources here are kept with the module, so that form has no counterpart.

use kda_pact_value::{
  FullyQualifiedName, Guard, Hash, KeySet, KeySetPredicate, ModuleHash, ModuleName, NamespaceName, PactValue,
  QualifiedName, TableName,
};

const CASES: usize = 1000;

/// `identGen`: a letter, then up to six letters, digits or dashes.
fn ident(rng: &mut fastrand::Rng) -> String {
  let mut s = String::new();
  s.push(rng.alphabetic());
  for _ in 0..rng.usize(0..=6) {
    s.push(if rng.bool() { '-' } else { rng.alphanumeric() });
  }
  s
}

fn module_name(rng: &mut fastrand::Rng) -> ModuleName {
  let name = ident(rng);
  let namespace = rng.bool().then(|| NamespaceName(ident(rng).into()));
  ModuleName::new(name, namespace)
}

fn qualified_name(rng: &mut fastrand::Rng) -> QualifiedName {
  let name = ident(rng).into();
  QualifiedName {
    name,
    module: module_name(rng),
  }
}

/// `moduleHashGen`: the hash of an identifier; any 32 bytes do.
fn module_hash(rng: &mut fastrand::Rng) -> ModuleHash {
  let bytes: Vec<u8> = (0..32).map(|_| rng.u8(..)).collect();
  ModuleHash(Hash(bytes.into()))
}

#[test]
fn module_names_roundtrip() {
  let mut rng = fastrand::Rng::with_seed(10);
  for _ in 0..CASES {
    let m = module_name(&mut rng);
    assert_eq!(ModuleName::parse(&m.to_string()), Some(m.clone()), "{m}");
  }
}

#[test]
fn fully_qualified_names_roundtrip() {
  let mut rng = fastrand::Rng::with_seed(11);
  for _ in 0..CASES {
    let q = qualified_name(&mut rng);
    let f = FullyQualifiedName {
      module: q.module,
      name: q.name,
      hash: module_hash(&mut rng),
    };
    let text = format!("{f}.{{{}}}", f.hash);
    assert_eq!(FullyQualifiedName::parse(&text), Some(f), "{text}");
  }
}

#[test]
fn json_safe_table_names_roundtrip() {
  let mut rng = fastrand::Rng::with_seed(12);
  for _ in 0..CASES {
    let t = TableName {
      name: ident(&mut rng).into(),
      module: module_name(&mut rng),
    };
    let text = t.render_json_safe();
    assert_eq!(TableName::parse_json_safe(&text), Some(t), "{text}");
  }
}

/// `parsedTyNameGen` is a keyset predicate's name: rendered into a
/// keyset's JSON and read back as message data reads it.
#[test]
fn parsed_type_names_roundtrip() {
  let mut rng = fastrand::Rng::with_seed(13);
  for _ in 0..CASES {
    let predicate = if rng.bool() {
      KeySetPredicate::Custom(qualified_name(&mut rng))
    } else {
      let name = ident(&mut rng);
      match KeySetPredicate::parse(&name) {
        Some(builtin @ (KeySetPredicate::KeysAll | KeySetPredicate::KeysAny | KeySetPredicate::Keys2)) => builtin,
        _ => KeySetPredicate::CustomBare(name.into()),
      }
    };
    let ks = KeySet {
      keys: std::iter::once("k".into()).collect(),
      predicate: predicate.clone(),
    };
    let json = PactValue::Guard(std::sync::Arc::new(Guard::KeySet(ks))).to_stable_json();
    let Some((pred, _)) = json.strip_prefix("{\"pred\":\"").and_then(|r| r.split_once('"')) else {
      panic!("{json}")
    };
    assert_eq!(KeySetPredicate::parse(pred), Some(predicate), "{json}");
  }
}

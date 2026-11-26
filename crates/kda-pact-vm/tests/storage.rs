//! Stored modules against the rows pact 5.4.1's server wrote to its SQLite
//! database (`SYS:Modules`) for the same deployments (recorded with the
//! conformance oracle's `stored_modules.py`): the chain's encoding, with
//! each location as its start line. The REPL's encoding is checked by
//! reading it back.

use std::sync::Arc;

use kda_pact_db::{MemoryDb, StoredModule, WriteSemantics};
use kda_pact_ir::{Locations, ModuleData, SourceName};
use kda_pact_syntax::Entry;
use kda_pact_value::{Field, Hash, ModuleName, Object, PactValue};
use kda_pact_vm::{Machine, TxEnv};
use serde_json::Value as Json;

struct Case {
  code: String,
  hash: Hash,
  data: PactValue,
  module: ModuleName,
  stored: Vec<u8>,
}

type Error = Box<dyn std::error::Error>;

fn field<'j>(case: &'j Json, key: &str) -> Result<&'j str, Error> {
  case[key].as_str().ok_or_else(|| format!("missing {key}").into())
}

fn cases() -> Result<Vec<Case>, Error> {
  let text = std::fs::read_to_string(format!(
    "{}/tests/data/stored_modules.expected.jsonl",
    env!("CARGO_MANIFEST_DIR")
  ))?;
  text
    .lines()
    .map(|line| {
      let case: Json = serde_json::from_str(line)?;
      let keys = case["data"]["ks"]
        .as_array()
        .ok_or("missing ks")?
        .iter()
        .map(|k| Ok(PactValue::String(k.as_str().ok_or("non-string key")?.into())))
        .collect::<Result<Vec<PactValue>, Error>>()?;
      Ok(Case {
        code: field(&case, "code")?.to_owned(),
        hash: Hash(kda_pact_crypto::decode_base64url(field(&case, "hash")?.as_bytes())?.into()),
        data: PactValue::Object(Arc::new(Object::from_fields([(
          Field("ks".into()),
          PactValue::List(keys.into()),
        )]))),
        module: ModuleName::new(field(&case, "module")?, None),
        stored: kda_pact_crypto::decode_base16(field(&case, "stored")?.as_bytes())?,
      })
    })
    .collect()
}

#[test]
fn reference_rows_decode_and_encode_back_to_the_same_bytes() {
  for case in cases().unwrap() {
    let stored = StoredModule::decode(&case.stored, Locations::Line).expect("decodes");
    assert_eq!(stored.name(), &case.module);
    assert_eq!(
      stored.encode(Locations::Line).expect("encodes"),
      case.stored,
      "{}",
      case.module
    );
  }
}

#[test]
fn deployments_store_what_the_reference_stores() {
  let mut m = Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
    TxEnv::new(Hash(Vec::new().into())),
  );
  for case in cases().unwrap() {
    let mut env = TxEnv::new(case.hash.clone());
    env.data = case.data.clone();
    m.set_tx_env(env);
    let result = m.exec(&case.code);
    assert!(result.result.is_ok(), "{:?}", result.result.map(|_| ()));
    let (stored, size) = m.db_mut().read_module(&case.module).expect("read").expect("stored");
    assert_eq!(
      stored.encode(Locations::Line).expect("encodes"),
      case.stored,
      "{}",
      case.module
    );
    assert_eq!(size, case.stored.len() as u64);
  }
}

/// The REPL's encoding, with each location's file and both positions, reads
/// back to the module it was written from.
#[test]
fn repl_locations_round_trip() {
  let mut m = Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Span)),
    TxEnv::new(Hash(Vec::new().into())),
  );
  let name = SourceName::new("sub/lib.repl");
  for case in cases().unwrap() {
    let mut env = TxEnv::new(case.hash.clone());
    env.data = case.data.clone();
    m.set_tx_env(env);
    m.run_source(&name, &case.code, Entry::Repl).expect("deploys");
    let (stored, size) = m.db_mut().read_module(&case.module).expect("read").expect("stored");
    let bytes = stored.encode(Locations::Span).expect("encodes");
    assert_eq!(size, bytes.len() as u64);
    let back = StoredModule::decode(&bytes, Locations::Span).expect("decodes");
    assert_eq!(back.encode(Locations::Span).expect("encodes"), bytes);
    assert_eq!(back.hash(), stored.hash());
    let span = match &back.module {
      ModuleData::Module(md) => md.span.clone(),
      ModuleData::Interface(i) => i.span.clone(),
    };
    assert_eq!(span.source, name);
    assert!(span.end.line > span.start.line, "{span}");
  }
}

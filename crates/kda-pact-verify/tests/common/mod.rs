//! Loading Pact source into a VM and verifying modules from it.

use std::cell::RefCell;
use std::sync::Arc;

use kda_pact_db::{MemoryDb, StoredModule, WriteSemantics};
use kda_pact_ir::{Locations, SourceName};
use kda_pact_syntax::Entry;
use kda_pact_value::{Field, Guard, Hash, KeySet, KeySetPredicate, ModuleName, NamespaceName, Object, PactValue, Text};
use kda_pact_verify::{ModuleSource, VerifyOptions, VerifyReport, verify_module};
use kda_pact_vm::{Machine, TxEnv};

pub(crate) struct Loaded {
  machine: RefCell<Machine>,
}

impl ModuleSource for Loaded {
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
    self
      .machine
      .borrow_mut()
      .db_mut()
      .read_module(name)
      .ok()
      .flatten()
      .map(|(m, _)| m)
  }

  fn names(&self) -> Vec<ModuleName> {
    self.machine.borrow_mut().db_mut().module_names().unwrap_or_default()
  }
}

/// A machine with the keyset `ks` (key `admin`, signed) defined, after
/// running `sources` in order as REPL scripts.
pub(crate) fn load(sources: &[(&str, &str)]) -> Result<Loaded, String> {
  let db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
  let mut env = TxEnv::new(Hash(Arc::from(&[][..])));
  let admin = PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
    keys: std::iter::once(Text::from("admin")).collect(),
    predicate: KeySetPredicate::KeysAll,
  })));
  env.data = PactValue::Object(Arc::new(Object::from_fields([(Field(Text::from("keyset")), admin)])));
  env.signers.insert(Text::from("admin"), Vec::new());
  let mut machine = Machine::new(Box::new(db), env);
  machine
    .run_source(
      &SourceName::default(),
      "(define-keyset 'ks (read-keyset \"keyset\"))",
      Entry::Repl,
    )
    .map_err(|e| e.to_string())?;
  for (name, code) in sources {
    machine
      .run_source(&SourceName::new(name), code, Entry::Repl)
      .map_err(|e| format!("{name}: {e}"))?;
  }
  Ok(Loaded {
    machine: RefCell::new(machine),
  })
}

pub(crate) fn module(name: &str) -> ModuleName {
  match name.split_once('.') {
    Some((ns, n)) => ModuleName::new(n, Some(NamespaceName(Text::from(ns)))),
    None => ModuleName::new(name, None),
  }
}

pub(crate) fn verify(loaded: &Loaded, name: &str) -> VerifyReport {
  verify_module(&module(name), loaded, &VerifyOptions::default())
}

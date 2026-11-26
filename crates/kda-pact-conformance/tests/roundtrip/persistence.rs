//! The reference's `PersistenceTests`: keysets, module data, defpact states
//! and namespaces written through a database read back unchanged, and
//! `PactDbRegression`, a fixed sequence of transactions whose reads, keys
//! and commit logs are pinned, on SQLite and on the in-memory database.

use std::sync::Arc;

use kda_pact_db::codec::{encode_defpact, encode_namespace, encode_user_table};
use kda_pact_db::{ExecutionMode, MemoryDb, PactDb, StoredModule, TxLog, WriteSemantics, WriteType, render_table_name};
use kda_pact_db_sqlite::SqliteDb;
use kda_pact_ir::Locations;
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::cbor::{encode_row, encode_stored_keyset};
use kda_pact_value::{Field, Hash, KeySet, KeySetName, KeySetPredicate, ModuleName, Object, PactValue, TableName};
use kda_pact_vm::{Machine, TxEnv};

use crate::run;

fn databases() -> [(&'static str, Box<dyn PactDb>); 2] {
  [
    ("SQLite", Box::new(SqliteDb::open_in_memory(Locations::Line).unwrap())),
    (
      "in-memory",
      Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
    ),
  ]
}

#[test]
fn keysets_round_trip() {
  run("KeySet", |g| {
    let name = g.keyset_name();
    let ks = g.keyset();
    for (db_name, mut db) in databases() {
      db.write_keyset(&name, ks.clone()).unwrap();
      assert_eq!(db.read_keyset(&name).unwrap().as_ref(), Some(&ks), "{db_name}");
    }
  });
}

#[test]
fn module_data_round_trips() {
  run("ModuleData", |g| {
    let (module, deps) = g.module_data();
    let stored = Arc::new(StoredModule {
      module,
      deps: deps
        .into_iter()
        .map(|(f, d)| (f, kda_pact_db::DefRef::Owned(Arc::new(d))))
        .collect(),
    });
    let name = g.module_name();
    let bytes = stored.encode(Locations::Line);
    for (db_name, mut db) in databases() {
      db.write_module(&name, stored.clone()).unwrap();
      let (back, size) = db.read_module(&name).unwrap().unwrap();
      assert_eq!(size, bytes.len() as u64, "{db_name}");
      assert!(
        back.encode(Locations::Line) == bytes,
        "{db_name}: {name} reads back different"
      );
    }
  });
}

#[test]
fn defpact_states_round_trip() {
  run("DefPactExec", |g| {
    let id = g.defpact_id();
    let state = g.defpact_state();
    for (db_name, mut db) in databases() {
      db.write_defpact(&id, state.clone()).unwrap();
      let back = db.read_defpact(&id).unwrap().unwrap();
      assert_eq!(encode_defpact(&back), encode_defpact(&state), "{db_name}");
      assert_eq!(format!("{back:?}"), format!("{state:?}"), "{db_name}");
    }
  });
}

#[test]
fn namespaces_round_trip() {
  run("Namespace", |g| {
    let ns = g.namespace();
    for (db_name, mut db) in databases() {
      db.write_namespace(ns.clone()).unwrap();
      let back = db.read_namespace(&ns.name).unwrap().unwrap();
      assert_eq!(encode_namespace(&back), encode_namespace(&ns), "{db_name}");
      assert_eq!(format!("{back:?}"), format!("{ns:?}"), "{db_name}");
    }
  });
}

/// The reference's `loadModule`: the module a deployment stores.
fn load_module() -> Arc<StoredModule> {
  let mut m = Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
    TxEnv::new(Hash(Vec::new().into())),
  );
  let result = m.exec("(module test G (defcap G () true) (defun f (a: integer) 1))");
  assert!(result.result.is_ok(), "{:?}", result.result.map(|_| ()));
  m.db_mut()
    .read_module(&ModuleName::new("test", None))
    .unwrap()
    .unwrap()
    .0
}

fn row(fields: Vec<(&str, PactValue)>) -> Arc<Object> {
  Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  ))
}

fn log(domain: &str, key: &str, value: Vec<u8>) -> TxLog {
  TxLog {
    domain: domain.into(),
    key: key.into(),
    value,
  }
}

fn row_text(r: &Object) -> String {
  format!("{r:?}")
}

fn regression(db: &mut dyn PactDb) {
  let usert = TableName {
    name: "user1".into(),
    module: ModuleName::new("someModule", None),
  };
  db.begin_tx(ExecutionMode::Transactional).unwrap();
  db.create_user_table(&usert).unwrap();
  assert_eq!(
    db.commit_tx().unwrap(),
    [log("SYS:usertables", "user1", encode_user_table(&usert.module))],
    "output of commit"
  );

  assert!(
    db.begin_tx(ExecutionMode::Transactional).unwrap().is_some(),
    "expected txid"
  );
  let row1 = row(vec![("gah", PactValue::Decimal(Decimal::parse("123.454345").unwrap()))]);
  db.write_row(WriteType::Insert, &usert, "key1", row1.clone()).unwrap();
  assert_eq!(
    row_text(&db.read_row(&usert, "key1").unwrap().unwrap()),
    row_text(&row1),
    "row should be identical to its saved/recalled value"
  );
  let row2 = row(vec![
    ("gah", PactValue::Bool(false)),
    ("fh", PactValue::Integer(Integer::from(1))),
  ]);
  db.write_row(WriteType::Update, &usert, "key1", row2.clone()).unwrap();
  assert_eq!(
    row_text(&db.read_row(&usert, "key1").unwrap().unwrap()),
    row_text(&row2),
    "user update should overwrite with new value"
  );
  let ks = KeySet {
    keys: ["skdjhfskj".into()].into(),
    predicate: KeySetPredicate::KeysAll,
  };
  let ks_name = KeySetName {
    name: "ks1".into(),
    namespace: None,
  };
  db.write_keyset(&ks_name, ks.clone()).unwrap();
  assert_eq!(db.read_keyset(&ks_name).unwrap(), Some(ks.clone()));
  let md = load_module();
  let mn = ModuleName::new("test", None);
  db.write_module(&mn, md.clone()).unwrap();
  let (md_back, _) = db.read_module(&mn).unwrap().unwrap();
  assert!(
    md_back.encode(Locations::Line) == md.encode(Locations::Line),
    "module should be identical to its saved/recalled value"
  );
  let table = render_table_name(&usert);
  assert_eq!(
    db.commit_tx().unwrap(),
    [
      log(&table, "key1", encode_row(&row1)),
      log(&table, "key1", encode_row(&row2)),
      log("SYS:KeySets", "ks1", encode_stored_keyset(&ks)),
      log("SYS:Modules", "test", md.encode(Locations::Line)),
    ],
    "output of commit"
  );

  db.begin_tx(ExecutionMode::Transactional).unwrap();
  db.write_row(WriteType::Insert, &usert, "key2", row1.clone()).unwrap();
  assert_eq!(
    row_text(&db.read_row(&usert, "key2").unwrap().unwrap()),
    row_text(&row1),
    "user insert key2 pre-rollback"
  );
  assert_eq!(
    db.keys(&usert).unwrap(),
    ["key1".into(), "key2".into()],
    "keys pre-rollback"
  );
  db.rollback_tx().unwrap();

  db.begin_tx(ExecutionMode::Transactional).unwrap();
  assert!(db.read_row(&usert, "key2").unwrap().is_none(), "rollback erases key2");
  assert_eq!(db.keys(&usert).unwrap(), ["key1".into()], "keys post-rollback");
  db.commit_tx().unwrap();
}

#[test]
fn pact_db_regression() {
  for (db_name, mut db) in databases() {
    eprintln!("PactDbRegression on {db_name}");
    regression(&mut *db);
  }
}

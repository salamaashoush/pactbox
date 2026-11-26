//! Against `tests/data/pactdb.sqlite`, the database pact 5.4.1's server
//! (`pact -s`, `persistDir`) wrote while running the `/send` steps of
//! `tests/data/pactdb.scen` (data `{"ks": <K1 keys-all>}`, signed by the
//! oracle's `K1`; `#cont <step> <rollback> <ref>` continues the defpact
//! started by step `<ref>`). Steps 0 to 12 succeeded with transaction ids
//! 0 to 12; step 13 failed. `LOG_HASHES` are the `logs` of those results.
//! Our database must match it byte for byte, rows and schema, except for
//! one added index per user table.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::sync::Arc;

  use kda_pact_db::codec::{
    decode_defpact, decode_module_source, decode_namespace, encode_defpact, encode_module_source, encode_namespace,
  };
  use kda_pact_db::{DbError, DefPactState, ExecutionMode, PactDb, StoredModule, TxId, WriteType, hash_tx_logs};
  use kda_pact_db_sqlite::{Pragmas, SqliteDb};
  use kda_pact_ir::{Locations, ModuleData};
  use kda_pact_num::Integer;
  use kda_pact_value::cbor::decode::{decode_row, decode_stored_keyset};
  use kda_pact_value::cbor::{encode_row, encode_stored_keyset};
  use kda_pact_value::{
    DefPactId, Field, KeySetName, KeySetPredicate, ModuleName, NamespaceName, Object, PactValue, TableName,
  };
  use rusqlite::{Connection, OpenFlags};

  const LOG_HASHES: [&str; 13] = [
    "WVdlHgiTO9MnWGXSShLACmsdTR24lFH4rpGFI2H7ZV8",
    "8FhqWEOiSxhiKx79Wz73IYnxHs1IJPYIQcTY_QhLmTo",
    "fHe0vvygqdYoCEGPlfdYcBo0ow0ltqnKsAtPrlzAdQ4",
    "Ev0rQZAmLvKCZeZozYu4Re6NE_ljpWGD18y7bZ2QYEg",
    "O0uoec5QTdgBY03giUJdyYKmZYuvPEOAkK4VpGMX5Go",
    "BO1kw1LwexFbJx0OnQ55tH8dP81PhcPCn1qPWTWKnwI",
    "7UuwLHcHmTvZgxHTplCJ_xdu8sx6RNRwN1o-_rv9LsA",
    "hfMjw6EgLURwmXEwz2TRqVvvItYkg362rwT1SDthfvY",
    "fAZm_iIUSefqlqBvprAAch9mRzi44i9IdKGgWwNux4A",
    "6stXH8T9OtmmGdFtBpA8tiMUHdNejUkrOwEzWVXtgzM",
    "jV1NHD7j4BoKmkWAwPd00L48EMCye3Pf7KP34EcbEHk",
    "UirO_vwOFnAJi2Ah5JluKFtL1SShIy1ymP9GyKrXlZE",
    "_RNS_lmxLvBVI1B2UpMmS7E0KWJPyjbjIlcCAYHfN6s",
  ];

  const K1: &str = "9d6547f0b490ffd6e8d32414d7e2f54a7c1ea11e3090d01b1a6b827630589a1f";
  const STARTED: &str = "txMkLO7priygVuiENYiEey-sMJitLEZITFREJ2Nfe_I";
  const FINISHED: &str = "awwbBbVTSIpi5eMeSzx17inYwjHHqohg1cXGr-zk-5I";

  fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/pactdb.sqlite")
  }

  fn scratch(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("kda-pact-db-sqlite-{name}.sqlite"));
    let _ = std::fs::remove_file(&path);
    path
  }

  fn reference() -> Connection {
    Connection::open_with_flags(fixture(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
  }

  /// `(txid, rowkey, rowdata)` of every row, in insertion order.
  fn rows(conn: &Connection, table: &str) -> Vec<(i64, String, Vec<u8>)> {
    let mut stmt = conn
      .prepare(&format!("SELECT txid, rowkey, rowdata FROM \"{table}\" ORDER BY rowid"))
      .unwrap();
    stmt
      .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
      .unwrap()
      .map(Result::unwrap)
      .collect()
  }

  fn stored(table: &str, txid: u64, key: &str) -> Vec<u8> {
    rows(&reference(), table)
      .into_iter()
      .find(|(t, k, _)| *t == txid.cast_signed() && k == key)
      .map(|(_, _, v)| v)
      .unwrap()
  }

  fn module_name() -> ModuleName {
    ModuleName::new("m", Some(NamespaceName("free".into())))
  }

  fn table() -> TableName {
    TableName {
      name: "t".into(),
      module: module_name(),
    }
  }

  fn int_field(row: &Object, field: &str) -> Option<i64> {
    match row.get(field) {
      Some(PactValue::Integer(i)) => i.to_i64(),
      _ => None,
    }
  }

  #[test]
  fn reads_the_reference_database() {
    let path = scratch("read");
    std::fs::copy(fixture(), &path).unwrap();
    let mut db = SqliteDb::open(&path, Pragmas::Unchanged, Locations::Line).unwrap();

    let ks = db
      .read_keyset(&KeySetName::parse("free.admin").unwrap())
      .unwrap()
      .unwrap();
    assert_eq!(ks.keys.iter().map(|k| &**k).collect::<Vec<_>>(), [K1]);
    assert_eq!(ks.predicate, KeySetPredicate::KeysAll);
    let ns = db.read_namespace(&NamespaceName("free".into())).unwrap().unwrap();
    assert_eq!(&*ns.name.0, "free");

    assert_eq!(db.module_names().unwrap(), [module_name()]);
    let (module, size) = db.read_module(&module_name()).unwrap().unwrap();
    assert_eq!(size, 1277);
    assert_eq!(module.hash().to_string(), "1YvDb26cHp8WKj-V0Nrjw9tZvIFEW0X7zzMo8vn2fbI");
    assert_eq!(db.read_module_source(&module_name(), module.hash()).unwrap(), None);
    let ModuleData::Module(m) = &module.module else {
      panic!("free.m is a module");
    };
    assert_eq!(&*m.code, "");

    assert_eq!(
      db.keys(&table()).unwrap().iter().map(|k| &**k).collect::<Vec<_>>(),
      ["B", "a", "k1", "k2", "k3", "\u{e9}"]
    );
    let k1 = db.read_row(&table(), "k1").unwrap().unwrap();
    assert_eq!(int_field(&k1, "a"), Some(43));
    assert_eq!(k1.get("c").map(ToString::to_string).as_deref(), Some("\"h\u{e9}llo\""));
    assert_eq!(int_field(&db.read_row(&table(), "k2").unwrap().unwrap(), "a"), Some(9));
    assert!(db.read_row(&table(), "zz").unwrap().is_none());

    let Some(DefPactState::Active(exec)) = db.read_defpact(&DefPactId(STARTED.into())).unwrap() else {
      panic!("{STARTED} is running");
    };
    assert_eq!((exec.step, exec.step_count, exec.yield_.is_none()), (1, 3, true));
    assert_eq!(exec.continuation.name.to_string(), "free.m.p");
    assert!(matches!(
      db.read_defpact(&DefPactId(FINISHED.into())).unwrap(),
      Some(DefPactState::Completed)
    ));
  }

  #[test]
  fn re_encodes_every_stored_row_to_its_bytes() {
    let conn = reference();
    let check = |table: &str, reencode: &dyn Fn(&[u8]) -> Vec<u8>| {
      let all = rows(&conn, table);
      assert!(!all.is_empty(), "{table}");
      for (_, key, bytes) in all {
        assert_eq!(reencode(&bytes), bytes, "{table} {key}");
      }
    };
    check("SYS:KeySets", &|b| {
      encode_stored_keyset(&decode_stored_keyset(b).unwrap())
    });
    check("SYS:Namespaces", &|b| encode_namespace(&decode_namespace(b).unwrap()));
    check("SYS:Pacts", &|b| encode_defpact(&decode_defpact(b).unwrap()));
    check("SYS:ModuleSources", &|b| {
      encode_module_source(&decode_module_source(b).unwrap())
    });
    check("SYS:Modules", &|b| {
      StoredModule::decode(b, Locations::Line)
        .unwrap()
        .encode(Locations::Line)
    });
    check("free.m_t", &|b| encode_row(&decode_row(b).unwrap()));
  }

  fn update(a: i64) -> Arc<Object> {
    Arc::new(Object::from_fields([(
      Field("a".into()),
      PactValue::Integer(Integer::from(a)),
    )]))
  }

  /// Replays the transcript's writes, each transaction with the values the
  /// reference stored, and requires the reference's log hashes and the
  /// reference's database, byte for byte.
  #[test]
  fn replays_the_reference_transcript() {
    let path = scratch("replay");
    let mut db = SqliteDb::open(&path, Pragmas::Unchanged, Locations::Line).unwrap();
    let row = |txid: u64, key| Arc::new(decode_row(&stored("free.m_t", txid, key)).unwrap());
    let defpact = |txid: u64, key| decode_defpact(&stored("SYS:Pacts", txid, key)).unwrap();
    let module =
      |txid: u64| Arc::new(StoredModule::decode(&stored("SYS:Modules", txid, "free.m"), Locations::Line).unwrap());
    let deploy = |db: &mut SqliteDb, txid: u64| {
      let m = module(txid);
      let key = format!("free.m{{{}}}", m.hash());
      let source = decode_module_source(&stored("SYS:ModuleSources", txid, &key)).unwrap();
      db.write_module(&module_name(), m.clone()).unwrap();
      db.write_module_source(&module_name(), m.hash(), source).unwrap();
      db.create_user_table(&table()).unwrap();
    };

    for (txid, expected) in (0..).zip(LOG_HASHES) {
      assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(txid)));
      let pact = |key: &str| DefPactId(key.into());
      match txid {
        0 => db
          .write_namespace(decode_namespace(&stored("SYS:Namespaces", 0, "free")).unwrap())
          .unwrap(),
        1 => {
          let ks = decode_stored_keyset(&stored("SYS:KeySets", 1, "free.admin")).unwrap();
          db.write_keyset(&KeySetName::parse("free.admin").unwrap(), ks).unwrap();
        },
        3 => {
          db.write_row(WriteType::Insert, &table(), "k1", row(3, "k1")).unwrap();
          db.write_row(WriteType::Insert, &table(), "k2", row(3, "k2")).unwrap();
        },
        4 => {
          db.write_row(WriteType::Write, &table(), "k3", row(4, "k3")).unwrap();
          db.write_row(WriteType::Update, &table(), "k1", update(42)).unwrap();
        },
        5 => {
          db.write_row(WriteType::Update, &table(), "k1", update(43)).unwrap();
          db.write_row(WriteType::Write, &table(), "k2", row(5, "k2")).unwrap();
        },
        6 | 8 => db.write_defpact(&pact(STARTED), defpact(txid, STARTED)).unwrap(),
        7 | 9 => db.write_defpact(&pact(FINISHED), defpact(txid, FINISHED)).unwrap(),
        10 => db.write_defpact(&pact(FINISHED), DefPactState::Completed).unwrap(),
        11 => {
          for key in ["\u{e9}", "B", "a"] {
            db.write_row(WriteType::Write, &table(), key, row(11, key)).unwrap();
          }
        },
        _ => deploy(&mut db, txid),
      }
      let logs = db.commit_tx().unwrap();
      assert_eq!(hash_tx_logs(&logs).to_text(), expected, "transaction {txid}");
    }
    drop(db);

    let ours = Connection::open(&path).unwrap();
    let theirs = reference();
    let schema = |c: &Connection| -> Vec<(String, Option<String>)> {
      let mut stmt = c
        .prepare("SELECT name, sql FROM sqlite_master WHERE tbl_name <> 'SYS:PactServiceHistory' ORDER BY rowid")
        .unwrap();
      stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    assert_eq!(schema(&ours), our_schema(schema(&theirs)));
    for t in [
      "SYS:KeySets",
      "SYS:Modules",
      "SYS:Pacts",
      "SYS:Namespaces",
      "SYS:ModuleSources",
      "free.m_t",
    ] {
      assert_eq!(rows(&ours, t), rows(&theirs, t), "{t}");
    }
  }

  /// The reference's schema plus the record of when each user table was
  /// created, which reads as of an earlier transaction need, and one index
  /// per user table, which serves reads by key.
  fn our_schema(mut schema: Vec<(String, Option<String>)>) -> Vec<(String, Option<String>)> {
    let after =
      |schema: &[(String, Option<String>)], name: &str| schema.iter().position(|(n, _)| n == name).unwrap() + 1;
    let at = after(&schema, "SYS:ModuleSources_ix");
    schema.splice(
      at..at,
      [
        (
          "UserTableCreation".to_owned(),
          Some(
            "CREATE TABLE \"UserTableCreation\" (tablename TEXT PRIMARY KEY, txid UNSIGNED BIGINT NOT NULL)".to_owned(),
          ),
        ),
        ("sqlite_autoindex_UserTableCreation_1".to_owned(), None),
      ],
    );
    let at = after(&schema, "sqlite_autoindex_free.m_t_1");
    schema.insert(
      at,
      (
        "free.m_t_rowkey".to_owned(),
        Some("CREATE INDEX \"free.m_t_rowkey\" ON \"free.m_t\" (rowkey, txid)".to_owned()),
      ),
    );
    schema
  }

  fn small_row(field: &str, v: i64) -> Arc<Object> {
    Arc::new(Object::from_fields([(
      Field(field.into()),
      PactValue::Integer(Integer::from(v)),
    )]))
  }

  fn fields(row: &Object) -> Vec<String> {
    row.iter().map(|(k, _)| k.0.to_string()).collect()
  }

  #[test]
  fn ids_restart_at_zero_on_reopen_and_older_rows_shadow_newer() {
    let path = scratch("reopen");
    let mut db = SqliteDb::open(&path, Pragmas::Fast, Locations::Line).unwrap();
    for v in [1, 2] {
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      if v == 1 {
        db.create_user_table(&table()).unwrap();
      }
      db.write_row(WriteType::Write, &table(), "k", small_row("a", v))
        .unwrap();
      db.commit_tx().unwrap();
    }
    assert_eq!(db.tx_id(), TxId(2));
    drop(db);
    let mut db = SqliteDb::open(&path, Pragmas::Fast, Locations::Line).unwrap();
    assert_eq!(db.tx_id(), TxId(0));
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_row(WriteType::Write, &table(), "k", small_row("a", 3))
      .unwrap();
    db.commit_tx().unwrap();
    assert_eq!(int_field(&db.read_row(&table(), "k").unwrap().unwrap(), "a"), Some(2));
  }

  #[test]
  fn user_tables_follow_sqlite() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    assert!(matches!(db.read_row(&table(), "k"), Err(DbError::Backend(_))));
    assert!(matches!(
      db.write_row(WriteType::Write, &table(), "k", small_row("a", 1)),
      Err(DbError::Backend(_))
    ));
    db.create_user_table(&table()).unwrap();
    db.create_user_table(&table()).unwrap();
    let logs = db.commit_tx().unwrap();
    assert_eq!(
      logs.iter().map(|l| (&*l.domain, &*l.key)).collect::<Vec<_>>(),
      [("SYS:usertables", "t"), ("SYS:usertables", "t")]
    );

    db.write_row(WriteType::Write, &table(), "k", small_row("a", 1))
      .unwrap();
    db.write_row(WriteType::Write, &table(), "k", small_row("b", 2))
      .unwrap();
    assert_eq!(fields(&db.read_row(&table(), "k").unwrap().unwrap()), ["a", "b"]);
    assert!(matches!(
      db.write_row(WriteType::Insert, &table(), "k", small_row("a", 1)),
      Err(DbError::RowFound(..))
    ));
    assert!(matches!(
      db.write_row(WriteType::Update, &table(), "j", small_row("a", 1)),
      Err(DbError::NoRowFound(..))
    ));

    for (i, k) in (0..).zip(["\u{e9}", "b", "B", "a", "b"]) {
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      db.write_row(WriteType::Write, &table(), k, small_row("a", i)).unwrap();
      db.commit_tx().unwrap();
    }
    assert_eq!(
      db.keys(&table()).unwrap().iter().map(|k| &**k).collect::<Vec<_>>(),
      ["B", "a", "b", "k", "\u{e9}"]
    );
  }

  #[test]
  fn transactions_follow_the_reference() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    db.create_user_table(&table()).unwrap();
    assert!(matches!(db.rollback_tx(), Err(DbError::Backend(_))));

    assert_eq!(db.begin_tx(ExecutionMode::Local).unwrap(), None);
    assert!(matches!(db.begin_tx(ExecutionMode::Local), Err(DbError::Backend(_))));
    db.write_row(WriteType::Write, &table(), "k", small_row("a", 1))
      .unwrap();
    assert_eq!(db.commit_tx().unwrap().len(), 1);
    assert!(db.read_row(&table(), "k").unwrap().is_none());
    assert_eq!(db.tx_id(), TxId(0));

    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(0)));
    db.write_row(WriteType::Write, &table(), "k", small_row("a", 1))
      .unwrap();
    db.rollback_tx().unwrap();
    assert!(db.read_row(&table(), "k").unwrap().is_none());
    assert_eq!(db.commit_tx().unwrap().len(), 0);

    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(0)));
    db.write_row(WriteType::Write, &table(), "k", small_row("a", 1))
      .unwrap();
    assert_eq!(db.commit_tx().unwrap().len(), 1);
    assert_eq!(db.tx_id(), TxId(1));
    assert!(db.read_row(&table(), "k").unwrap().is_some());
  }

  fn module_version(txid: u64) -> Arc<StoredModule> {
    Arc::new(StoredModule::decode(&stored("SYS:Modules", txid, "free.m"), Locations::Line).unwrap())
  }

  fn read_hash(db: &mut SqliteDb) -> Option<String> {
    let (m, size) = db.read_module(&module_name()).unwrap()?;
    assert_eq!(size, m.encode(Locations::Line).len() as u64);
    Some(m.hash().to_string())
  }

  #[test]
  fn cached_modules_follow_upgrades_and_rollbacks() {
    let (v1, v2) = (module_version(2), module_version(12));
    let (h1, h2) = (Some(v1.hash().to_string()), Some(v2.hash().to_string()));
    assert_ne!(h1, h2);
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    assert_eq!(read_hash(&mut db), None);
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_module(&module_name(), v1).unwrap();
    db.commit_tx().unwrap();
    assert_eq!(read_hash(&mut db), h1);
    assert_eq!(read_hash(&mut db), h1);

    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_module(&module_name(), v2.clone()).unwrap();
    assert_eq!(read_hash(&mut db), h2);
    db.rollback_tx().unwrap();
    assert_eq!(read_hash(&mut db), h1);

    db.begin_tx(ExecutionMode::Local).unwrap();
    db.write_module(&module_name(), v2.clone()).unwrap();
    assert_eq!(read_hash(&mut db), h2);
    db.commit_tx().unwrap();
    assert_eq!(read_hash(&mut db), h1);

    db.begin_tx(ExecutionMode::Transactional).unwrap();
    assert_eq!(read_hash(&mut db), h1);
    db.write_module(&module_name(), v2).unwrap();
    assert_eq!(read_hash(&mut db), h2);
    db.commit_tx().unwrap();
    assert_eq!(read_hash(&mut db), h2);
  }

  #[test]
  fn another_connection_upgrading_a_module_empties_the_cache() {
    let path = scratch("module-cache");
    let mut ours = SqliteDb::open(&path, Pragmas::Unchanged, Locations::Line).unwrap();
    ours.begin_tx(ExecutionMode::Transactional).unwrap();
    ours.write_module(&module_name(), module_version(2)).unwrap();
    ours.commit_tx().unwrap();
    assert_eq!(read_hash(&mut ours), Some(module_version(2).hash().to_string()));

    let mut other = SqliteDb::open(&path, Pragmas::Unchanged, Locations::Line).unwrap();
    other.begin_tx(ExecutionMode::Transactional).unwrap();
    other.write_module(&module_name(), module_version(12)).unwrap();
    other.commit_tx().unwrap();
    drop(other);
    assert_eq!(read_hash(&mut ours), Some(module_version(12).hash().to_string()));
  }

  #[test]
  fn a_module_written_after_reopening_is_shadowed_by_a_later_id() {
    let path = scratch("module-reopen");
    let mut db = SqliteDb::open(&path, Pragmas::Fast, Locations::Line).unwrap();
    for _ in 0..2 {
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      db.write_module(&module_name(), module_version(2)).unwrap();
      db.commit_tx().unwrap();
    }
    drop(db);
    let mut db = SqliteDb::open(&path, Pragmas::Fast, Locations::Line).unwrap();
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_module(&module_name(), module_version(12)).unwrap();
    db.commit_tx().unwrap();
    for _ in 0..2 {
      assert_eq!(read_hash(&mut db), Some(module_version(2).hash().to_string()));
    }
  }

  /// A scope goes back to one of its transactions, keeping those before;
  /// a table created after it goes too.
  #[test]
  fn a_scope_rewinds_to_one_of_its_transactions() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let table = |name: &str| TableName {
      name: name.into(),
      module: ModuleName::new("m", None),
    };
    let row = |v: i64| {
      Arc::new(Object::from_fields([(
        Field("a".into()),
        PactValue::Integer(Integer::from(v)),
      )]))
    };
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.create_user_table(&table("t")).unwrap();
    db.write_row(WriteType::Write, &table("t"), "k", row(1)).unwrap();
    db.commit_tx().unwrap();
    assert!(db.rewind_scope(TxId(1)).is_err());
    db.begin_scope().unwrap();
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_row(WriteType::Write, &table("t"), "k", row(2)).unwrap();
    db.commit_tx().unwrap();
    let mark = db.tx_id();
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_row(WriteType::Write, &table("t"), "k", row(3)).unwrap();
    db.create_user_table(&table("u")).unwrap();
    db.commit_tx().unwrap();
    assert!(db.rewind_scope(TxId(0)).is_err());
    db.rewind_scope(mark).unwrap();
    assert_eq!(db.tx_id(), mark);
    assert_eq!(
      PactValue::Object(db.read_row(&table("t"), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(2)).to_stable_json()
    );
    assert!(db.read_row(&table("u"), "k").is_err());
    db.discard_scope().unwrap();
    assert_eq!(db.tx_id(), TxId(1));
    assert_eq!(
      PactValue::Object(db.read_row(&table("t"), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(1)).to_stable_json()
    );
  }

  /// Transactions committed in a scope are savepoints of the scope's own,
  /// all undone with it, and the transaction id comes back.
  #[test]
  fn a_scope_undoes_the_transactions_committed_in_it() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let table = TableName {
      name: "t".into(),
      module: ModuleName::new("m", None),
    };
    let row = |v: i64| {
      Arc::new(Object::from_fields([(
        Field("a".into()),
        PactValue::Integer(Integer::from(v)),
      )]))
    };
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.create_user_table(&table).unwrap();
    db.write_row(WriteType::Write, &table, "k", row(1)).unwrap();
    db.commit_tx().unwrap();
    db.begin_scope().unwrap();
    for v in [2, 3] {
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      db.write_row(WriteType::Write, &table, "k", row(v)).unwrap();
      db.write_row(WriteType::Write, &table, &format!("new{v}"), row(v))
        .unwrap();
      db.commit_tx().unwrap();
    }
    db.begin_tx(ExecutionMode::Local).unwrap();
    db.write_row(WriteType::Write, &table, "k", row(9)).unwrap();
    db.commit_tx().unwrap();
    assert_eq!(
      PactValue::Object(db.read_row(&table, "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(3)).to_stable_json()
    );
    assert_eq!(db.tx_id(), TxId(3));
    db.discard_scope().unwrap();
    assert_eq!(db.tx_id(), TxId(1));
    assert_eq!(
      PactValue::Object(db.read_row(&table, "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(1)).to_stable_json()
    );
    assert_eq!(db.keys(&table).unwrap().len(), 1);
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.commit_tx().unwrap();
  }
}

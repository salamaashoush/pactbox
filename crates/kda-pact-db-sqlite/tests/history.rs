//! Reads as of an earlier transaction, on both backends.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::sync::Arc;

  use kda_pact_db::{DbError, ExecutionMode, MemoryDb, PactDb, StoredModule, TxId, WriteSemantics, WriteType};
  use kda_pact_db_sqlite::{Pragmas, SqliteDb, SqliteSnapshot};
  use kda_pact_ir::Locations;
  use kda_pact_num::Integer;
  use kda_pact_value::{Field, ModuleName, NamespaceName, Object, PactValue, TableName, Text};
  use rusqlite::{Connection, OpenFlags};

  fn module_name() -> ModuleName {
    ModuleName::new("m", Some(NamespaceName("free".into())))
  }

  fn table(name: &str) -> TableName {
    TableName {
      name: name.into(),
      module: module_name(),
    }
  }

  /// `free.m` as the reference stored it in the fixture's transaction
  /// `txid`.
  fn module_version(txid: i64) -> Arc<StoredModule> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/pactdb.sqlite");
    let conn = Connection::open_with_flags(fixture, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let bytes: Vec<u8> = conn
      .query_row(
        "SELECT rowdata FROM \"SYS:Modules\" WHERE txid = ? AND rowkey = 'free.m'",
        [txid],
        |r| r.get(0),
      )
      .unwrap();
    Arc::new(StoredModule::decode(&bytes, Locations::Line).unwrap())
  }

  fn row(a: i64) -> Arc<Object> {
    Arc::new(Object::from_fields([(
      Field("a".into()),
      PactValue::Integer(Integer::from(a)),
    )]))
  }

  fn a(db: &mut dyn PactDb, t: &str, key: &str) -> Option<i64> {
    let row = db.read_row(&table(t), key).unwrap()?;
    match row.get("a") {
      Some(PactValue::Integer(i)) => i.to_i64(),
      _ => None,
    }
  }

  fn keys(db: &mut dyn PactDb, t: &str) -> Vec<String> {
    db.keys(&table(t)).unwrap().iter().map(ToString::to_string).collect()
  }

  fn module_hash(db: &mut dyn PactDb) -> Option<String> {
    db.read_module(&module_name())
      .unwrap()
      .map(|(m, _)| m.hash().to_string())
  }

  fn commit(db: &mut dyn PactDb, writes: impl FnOnce(&mut dyn PactDb)) {
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    writes(db);
    db.commit_tx().unwrap();
  }

  /// Three transactions: the first creates `t` with `k` and stores the
  /// module, the second updates `k`, adds `j` and creates `u`, the third
  /// updates `k` again and upgrades the module. `missing` recognises the
  /// backend's error for a table that does not exist.
  fn reads_as_of(db: &mut dyn PactDb, missing: impl Fn(&DbError) -> bool) {
    let (v1, v2) = (module_version(2), module_version(12));
    let (h1, h2) = (Some(v1.hash().to_string()), Some(v2.hash().to_string()));
    commit(db, |db| {
      db.create_user_table(&table("t")).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "k", row(1)).unwrap();
      db.write_module(&module_name(), v1).unwrap();
    });
    commit(db, |db| {
      db.write_row(WriteType::Update, &table("t"), "k", row(2)).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "j", row(1)).unwrap();
      db.create_user_table(&table("u")).unwrap();
      db.write_row(WriteType::Insert, &table("u"), "x", row(1)).unwrap();
    });
    commit(db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(3)).unwrap();
      db.write_module(&module_name(), v2).unwrap();
    });
    assert_eq!(db.tx_id(), TxId(3));
    assert_eq!(module_hash(db), h2);

    db.begin_scope_at(TxId(1)).unwrap();
    assert_eq!(db.tx_id(), TxId(1));
    assert_eq!(a(db, "t", "k"), Some(1));
    assert_eq!(a(db, "t", "j"), None);
    assert_eq!(keys(db, "t"), ["k"]);
    assert!(missing(&db.read_row(&table("u"), "x").unwrap_err()));
    assert!(missing(&db.keys(&table("u")).unwrap_err()));
    assert_eq!(module_hash(db), h1);
    assert_eq!(db.module_names().unwrap(), [module_name()]);
    assert!(db.begin_scope_at(TxId(1)).is_err());
    // The scope's own transactions see their writes and take ids from the
    // bound on.
    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(1)));
    db.write_row(WriteType::Write, &table("t"), "k", row(9)).unwrap();
    db.create_user_table(&table("u")).unwrap();
    db.write_row(WriteType::Insert, &table("u"), "y", row(9)).unwrap();
    db.commit_tx().unwrap();
    assert_eq!(a(db, "t", "k"), Some(9));
    assert_eq!(keys(db, "u"), ["y"]);
    assert_eq!(db.tx_id(), TxId(2));
    db.discard_scope().unwrap();

    assert_eq!(db.tx_id(), TxId(3));
    assert_eq!(a(db, "t", "k"), Some(3));
    assert_eq!(keys(db, "t"), ["j", "k"]);
    assert_eq!(keys(db, "u"), ["x"]);
    assert_eq!(module_hash(db), h2);

    db.begin_scope_at(TxId(2)).unwrap();
    assert_eq!(a(db, "t", "k"), Some(2));
    assert_eq!(keys(db, "t"), ["j", "k"]);
    assert_eq!(keys(db, "u"), ["x"]);
    assert_eq!(module_hash(db), h1);
    db.discard_scope().unwrap();

    db.begin_scope_at(TxId(0)).unwrap();
    assert!(missing(&db.read_row(&table("t"), "k").unwrap_err()));
    assert_eq!(module_hash(db), None);
    assert_eq!(db.module_names().unwrap(), [] as [ModuleName; 0]);
    db.discard_scope().unwrap();

    db.begin_scope_at(TxId(3)).unwrap();
    assert_eq!(a(db, "t", "k"), Some(3));
    assert_eq!(module_hash(db), h2);
    db.discard_scope().unwrap();

    assert!(db.begin_scope_at(TxId(4)).is_err());
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    assert!(db.begin_scope_at(TxId(1)).is_err());
    db.rollback_tx().unwrap();

    assert_eq!(db.tx_id(), TxId(3));
    assert_eq!(a(db, "t", "k"), Some(3));
    assert_eq!(a(db, "u", "x"), Some(1));
    assert_eq!(a(db, "u", "y"), None);
    assert_eq!(module_hash(db), h2);
  }

  #[test]
  fn memory_reads_as_of_an_earlier_transaction() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
    reads_as_of(&mut db, |e| matches!(e, DbError::NoSuchTable(_)));
  }

  #[test]
  fn sqlite_reads_as_of_an_earlier_transaction() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    reads_as_of(
      &mut db,
      |e| matches!(e, DbError::Backend(m) if m.starts_with("no such table")),
    );
  }

  /// Reads at the tip fill the module cache; a scope must not answer from
  /// it, nor leave its own modules in it.
  #[test]
  fn sqlite_module_cache_follows_the_scope() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let (v1, v2) = (module_version(2), module_version(12));
    let (h1, h2) = (Some(v1.hash().to_string()), Some(v2.hash().to_string()));
    commit(&mut db, |db| db.write_module(&module_name(), v1).unwrap());
    commit(&mut db, |db| db.write_module(&module_name(), v2).unwrap());
    assert_eq!(module_hash(&mut db), h2);
    db.begin_scope_at(TxId(1)).unwrap();
    assert_eq!(module_hash(&mut db), h1);
    assert_eq!(module_hash(&mut db), h1);
    db.discard_scope().unwrap();
    assert_eq!(module_hash(&mut db), h2);
  }

  /// A write outside any transaction is kept under the current id, as a
  /// REPL script makes them.
  #[test]
  fn memory_history_keeps_writes_outside_transactions() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
    db.create_user_table(&table("t")).unwrap();
    db.write_row(WriteType::Write, &table("t"), "k", row(1)).unwrap();
    commit(&mut db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(2)).unwrap();
    });
    db.write_row(WriteType::Write, &table("t"), "k", row(3)).unwrap();
    db.begin_scope_at(TxId(1)).unwrap();
    assert_eq!(a(&mut db, "t", "k"), Some(2));
    db.discard_scope().unwrap();
    db.begin_scope_at(TxId(0)).unwrap();
    assert!(db.read_row(&table("t"), "k").is_err());
    db.discard_scope().unwrap();
    assert_eq!(a(&mut db, "t", "k"), Some(3));
  }

  /// Without history only the current id can be read as of.
  #[test]
  fn memory_without_history_reads_only_the_latest() {
    let mut db = MemoryDb::new(WriteSemantics::Replace, Locations::Line);
    db.create_user_table(&table("t")).unwrap();
    commit(&mut db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(1)).unwrap();
    });
    assert_eq!(
      db.begin_scope_at(TxId(0)).unwrap_err(),
      DbError::Backend(Text::from("the database keeps no history"))
    );
    db.begin_scope_at(TxId(1)).unwrap();
    assert_eq!(a(&mut db, "t", "k"), Some(1));
    db.discard_scope().unwrap();
  }

  fn commits_rewound_scope(db: &mut dyn PactDb) {
    commit(db, |db| {
      db.create_user_table(&table("t")).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "k", row(1)).unwrap();
    });
    commit(db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(2)).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "old", row(99)).unwrap();
    });
    assert_eq!(db.tx_id(), TxId(2));

    // Rewind to TxId(1) inside a scope, write an alternative branch, and commit it.
    db.begin_scope_at(TxId(1)).unwrap();
    commit(db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(10)).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "new", row(42)).unwrap();
    });
    commit(db, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(20)).unwrap();
    });
    db.commit_scope().unwrap();

    assert_eq!(db.tx_id(), TxId(3));
    assert_eq!(a(db, "t", "k"), Some(20));
    assert_eq!(a(db, "t", "old"), None);
    assert_eq!(a(db, "t", "new"), Some(42));

    // Historical reads see the committed fork, not the discarded branch.
    db.begin_scope_at(TxId(2)).unwrap();
    assert_eq!(a(db, "t", "k"), Some(10));
    assert_eq!(a(db, "t", "old"), None);
    assert_eq!(a(db, "t", "new"), Some(42));
    db.discard_scope().unwrap();

    db.begin_scope_at(TxId(1)).unwrap();
    assert_eq!(a(db, "t", "k"), Some(1));
    assert_eq!(a(db, "t", "new"), None);
    db.discard_scope().unwrap();
  }

  #[test]
  fn memory_commits_a_rewound_scope() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
    commits_rewound_scope(&mut db);
  }

  #[test]
  fn sqlite_commits_a_rewound_scope() {
    let mut db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    commits_rewound_scope(&mut db);
  }

  #[test]
  fn sqlite_snapshot_reads_wal_concurrently_without_blocking_writer() {
    let path = std::env::temp_dir().join(format!("kda-pact-db-snapshot-{}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut writer = SqliteDb::open(&path, Pragmas::Wal, Locations::Line).unwrap();
    let (v1, v2) = (module_version(2), module_version(12));
    let (h1, h2) = (Some(v1.hash().to_string()), Some(v2.hash().to_string()));
    commit(&mut writer, |db| {
      db.create_user_table(&table("t")).unwrap();
      db.write_row(WriteType::Insert, &table("t"), "k", row(1)).unwrap();
      db.write_module(&module_name(), v1).unwrap();
    });
    commit(&mut writer, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(2)).unwrap();
      db.create_user_table(&table("u")).unwrap();
      db.write_row(WriteType::Insert, &table("u"), "x", row(7)).unwrap();
      db.write_module(&module_name(), v2).unwrap();
    });

    // Spawn 4 concurrent read-only snapshot threads reading different historical
    // points and performing isolated preflight-style overlay writes at the same time.
    let mut handles = Vec::new();
    for worker in 0..4 {
      let path = path.clone();
      let h1 = h1.clone();
      let h2 = h2.clone();
      handles.push(std::thread::spawn(move || {
        let mut snap = SqliteSnapshot::open(&path, Locations::Line).unwrap();
        // Historical read as of TxId(1): table `u` did not exist yet, `k` = 1, module = v1.
        snap.begin_scope_at(TxId(1)).unwrap();
        assert_eq!(a(&mut snap, "t", "k"), Some(1));
        assert!(snap.read_row(&table("u"), "x").is_err());
        assert_eq!(module_hash(&mut snap), h1);
        // Overlay write inside a transactional tx stays isolated to this snapshot.
        snap.begin_tx(ExecutionMode::Transactional).unwrap();
        snap
          .write_row(WriteType::Write, &table("t"), "k", row(100 + worker))
          .unwrap();
        snap.commit_tx().unwrap();
        assert_eq!(a(&mut snap, "t", "k"), Some(100 + worker));
        snap.discard_scope().unwrap();

        // Latest read as of TxId(2): sees table `u`, `k` = 2, module = v2.
        snap.begin_scope_at(TxId(2)).unwrap();
        assert_eq!(a(&mut snap, "t", "k"), Some(2));
        assert_eq!(a(&mut snap, "u", "x"), Some(7));
        assert_eq!(module_hash(&mut snap), h2);
        snap.discard_scope().unwrap();
      }));
    }
    // Meanwhile the writer commits another transaction concurrently.
    commit(&mut writer, |db| {
      db.write_row(WriteType::Write, &table("t"), "k", row(3)).unwrap();
    });
    for h in handles {
      h.join().unwrap();
    }

    // Online compaction on the live WAL connection drops superseded row (k=1) before TxId(2).
    let dropped = writer.compact_before(TxId(2)).unwrap();
    assert!(dropped >= 1);
    assert_eq!(a(&mut writer, "t", "k"), Some(3));
    let mut snap = SqliteSnapshot::open(&path, Locations::Line).unwrap();
    snap.begin_scope_at(TxId(3)).unwrap();
    assert_eq!(a(&mut snap, "t", "k"), Some(3));
    snap.discard_scope().unwrap();
    drop(snap);
    drop(writer);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(path.with_extension("sqlite-wal"));
    let _ = std::fs::remove_file(path.with_extension("sqlite-shm"));
  }
}

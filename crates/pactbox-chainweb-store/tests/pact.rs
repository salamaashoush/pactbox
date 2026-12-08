//! Direct unit and concurrency tests for the RocksDB-backed Pact state
//! backend (`RocksPactDb`) and `Store::local_snapshot`.

#[cfg(test)]
mod tests {
  use std::sync::Arc;
  use std::sync::atomic::{AtomicBool, Ordering};

  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_db::{DbError, ExecutionMode, TxId, WriteType};
  use pactbox_value::{Field, ModuleName, Object, PactValue, TableName, Text};

  fn row(n: i64) -> Arc<Object> {
    Arc::new(Object::from_fields([(Field("v".into()), PactValue::Integer(n.into()))]))
  }

  fn table(name: &str) -> TableName {
    TableName {
      module: ModuleName {
        namespace: None,
        name: "t".into(),
      },
      name: name.into(),
    }
  }

  fn read_n(db: &mut dyn pactbox_db::PactDb, tbl: &TableName, key: &str) -> Option<i64> {
    db.read_row(tbl, key).expect("read").map(|obj| match obj.get("v") {
      Some(PactValue::Integer(i)) => i.to_i64().expect("i64"),
      other => panic!("unexpected value: {other:?}"),
    })
  }

  #[test]
  fn keys_with_nul_bytes_and_prefixes_preserve_utf8_order_across_reopen() {
    let dir = std::env::temp_dir().join(format!("kda-rocks-pact-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let version = ChainwebVersion::development_with(ChainGraph::pair());
    let tbl = table("items");
    let raw_keys = ["a", "a\0", "a\0b", "aa", "b", "α", "β"];

    {
      let store = Store::open(&dir, version.clone()).expect("store");
      let mut chain = store.open_chain(ChainId(0)).expect("chain");
      let db = chain.state.db();
      db.begin_tx(ExecutionMode::Transactional).expect("begin");
      db.create_user_table(&tbl).expect("create");
      for (i, k) in raw_keys.iter().enumerate() {
        db.write_row(WriteType::Insert, &tbl, k, row(i64::try_from(i).expect("i64")))
          .expect("insert");
      }
      db.commit_tx().expect("commit");

      let expected: Vec<Text> = raw_keys.iter().map(|&k| Text::from(k)).collect();
      assert_eq!(db.keys(&tbl).expect("keys"), expected);
      for (i, k) in raw_keys.iter().enumerate() {
        assert_eq!(read_n(db, &tbl, k), Some(i64::try_from(i).expect("i64")));
      }
    }

    // Reopen at TxId(1) via a fresh store to verify persistence across SSTs.
    {
      let store = Store::open(&dir, version).expect("reopen");
      let mut snap = store.local_snapshot(ChainId(0), TxId(1), true).expect("snap");
      let expected: Vec<Text> = raw_keys.iter().map(|&k| Text::from(k)).collect();
      assert_eq!(snap.keys(&tbl).expect("keys"), expected);
      for (i, k) in raw_keys.iter().enumerate() {
        assert_eq!(read_n(snap.as_mut(), &tbl, k), Some(i64::try_from(i).expect("i64")));
      }
    }

    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn scopes_rewind_discard_and_atomic_commit_scope_match_sqlite_semantics() {
    let version = ChainwebVersion::development_with(ChainGraph::pair());
    let store = Store::in_memory(version).expect("store");
    let mut chain = store.open_chain(ChainId(0)).expect("chain");
    let db = chain.state.db();
    let t1 = table("t1");
    let t2 = table("t2");

    // tx 0: create t1, k = 10
    db.begin_tx(ExecutionMode::Transactional).expect("tx0");
    db.create_user_table(&t1).expect("create t1");
    db.write_row(WriteType::Insert, &t1, "k", row(10)).expect("w");
    db.commit_tx().expect("c0");

    // tx 1: update k = 20
    db.begin_tx(ExecutionMode::Transactional).expect("tx1");
    db.write_row(WriteType::Update, &t1, "k", row(20)).expect("w");
    db.commit_tx().expect("c1");

    // tx 2: create t2, write t2["x"] = 99, update t1["k"] = 30
    db.begin_tx(ExecutionMode::Transactional).expect("tx2");
    db.create_user_table(&t2).expect("create t2");
    db.write_row(WriteType::Insert, &t2, "x", row(99)).expect("w");
    db.write_row(WriteType::Update, &t1, "k", row(30)).expect("w");
    db.commit_tx().expect("c2");
    assert_eq!(db.tx_id(), TxId(3));

    // Speculative rewound scope at TxId(1) sees k = 10 and no t2, then discards cleanly.
    db.begin_scope_at(TxId(1)).expect("scope at 1");
    assert_eq!(read_n(db, &t1, "k"), Some(10));
    assert!(matches!(db.read_row(&t2, "x"), Err(DbError::Backend(_))));

    db.begin_tx(ExecutionMode::Transactional).expect("spec tx1");
    db.write_row(WriteType::Update, &t1, "k", row(777)).expect("w");
    db.commit_tx().expect("spec c1");
    assert_eq!(read_n(db, &t1, "k"), Some(777));

    // Rewind within scope back to TxId(1) undoes only the speculative tx.
    db.rewind_scope(TxId(1)).expect("rewind scope");
    assert_eq!(read_n(db, &t1, "k"), Some(10));
    db.discard_scope().expect("discard");
    assert_eq!(db.tx_id(), TxId(3));
    assert_eq!(read_n(db, &t1, "k"), Some(30));
    assert_eq!(read_n(db, &t2, "x"), Some(99));

    // Atomic reorg via begin_scope_at(TxId(1)) -> write fork -> commit_scope.
    db.begin_scope_at(TxId(1)).expect("reorg scope");
    db.begin_tx(ExecutionMode::Transactional).expect("fork tx1");
    db.write_row(WriteType::Update, &t1, "k", row(42)).expect("fork w");
    db.commit_tx().expect("fork c1");
    db.commit_scope().expect("commit scope");

    assert_eq!(db.tx_id(), TxId(2));
    assert_eq!(read_n(db, &t1, "k"), Some(42));
    assert!(matches!(db.read_row(&t2, "x"), Err(DbError::Backend(_))));
  }

  #[test]
  fn concurrent_local_snapshots_stay_isolated_under_writes_compaction_and_reorg() {
    let version = ChainwebVersion::development_with(ChainGraph::pair());
    let store = Store::in_memory(version).expect("store");
    let mut chain = store.open_chain(ChainId(0)).expect("chain");
    let tbl = table("balances");

    // Seed initial rows at tx 0..20.
    {
      let db = chain.state.db();
      db.begin_tx(ExecutionMode::Transactional).expect("tx0");
      db.create_user_table(&tbl).expect("create");
      db.write_row(WriteType::Insert, &tbl, "alice", row(0)).expect("insert");
      db.commit_tx().expect("c0");
      for n in 1..20i64 {
        db.begin_tx(ExecutionMode::Transactional).expect("tx");
        db.write_row(WriteType::Update, &tbl, "alice", row(n)).expect("update");
        db.commit_tx().expect("commit");
      }
    }

    // Read-only snapshots refuse disk mutations.
    {
      let mut ro = store.local_snapshot(ChainId(0), TxId(20), true).expect("ro");
      ro.begin_tx(ExecutionMode::Transactional).expect("tx");
      ro.write_row(WriteType::Update, &tbl, "alice", row(999)).expect("w");
      assert!(matches!(ro.commit_tx(), Err(DbError::Backend(_))));
      assert!(matches!(ro.compact_before(TxId(5)), Err(DbError::Backend(_))));
    }

    // 8 concurrent snapshot readers read both historical (tx 15) and tip while
    // writer advances, compacts below tx 15, and runs a reorg above tx 16.
    let done = Arc::new(AtomicBool::new(false));
    std::thread::scope(|s| {
      for tid in 0..8 {
        let store = store.clone();
        let tbl = tbl.clone();
        let done = Arc::clone(&done);
        s.spawn(move || {
          let mut iter = 0u64;
          while !done.load(Ordering::Relaxed) || iter < 20 {
            let historical = (tid + iter).is_multiple_of(2);
            let (at, at_tip) = if historical {
              (TxId(15), false)
            } else {
              (TxId(20), true)
            };
            let mut snap = store.local_snapshot(ChainId(0), at, at_tip).expect("snap");
            snap.begin_scope_at(at).expect("scope");
            let val = read_n(snap.as_mut(), &tbl, "alice").expect("alice exists");
            if historical {
              assert_eq!(val, 14, "historical read at tx < 15 must always see 14");
            } else {
              assert!(val >= 15, "tip read saw stale value {val}");
            }
            // Local speculative writes stay inside overlay and never leak.
            snap.begin_tx(ExecutionMode::Transactional).expect("spec tx");
            snap
              .write_row(WriteType::Update, &tbl, "alice", row(-1))
              .expect("spec w");
            snap.commit_tx().expect("spec c");
            assert_eq!(read_n(snap.as_mut(), &tbl, "alice"), Some(-1));
            snap.discard_scope().expect("discard");
            iter += 1;
          }
        });
      }

      let db = chain.state.db();
      for n in 20..40i64 {
        db.begin_tx(ExecutionMode::Transactional).expect("tx");
        db.write_row(WriteType::Update, &tbl, "alice", row(n)).expect("update");
        db.commit_tx().expect("commit");
      }
      let dropped = db.compact_before(TxId(15)).expect("compact");
      assert_eq!(dropped, 14);

      db.begin_scope_at(TxId(18)).expect("reorg");
      db.begin_tx(ExecutionMode::Transactional).expect("reorg tx");
      db.write_row(WriteType::Update, &tbl, "alice", row(500))
        .expect("reorg w");
      db.commit_tx().expect("reorg c");
      db.commit_scope().expect("commit reorg");

      done.store(true, Ordering::Relaxed);
    });

    assert_eq!(read_n(chain.state.db(), &tbl, "alice"), Some(500));
  }
}

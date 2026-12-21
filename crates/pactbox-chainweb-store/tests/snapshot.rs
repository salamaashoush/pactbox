//! Starting chains from a chainweb-node's Pact database: the development
//! network's chains 0 and 1 as chainweb-node 3.2.1 left them
//! (`pactbox-chainweb-fixtures/fixtures/development-snapshot`, whose README has the
//! provenance), imported at a block, then the node's later blocks run on
//! the imported state with every outputs hash equal to the node's: coin
//! transfers, calls into a module and table deployed before the block, a
//! module deployed after it, failures, and a cross-chain transfer redeemed
//! on chain 1 with the node's SPV proof.

#[cfg(test)]
mod tests {
  use std::io::Read;
  use std::path::{Path, PathBuf};

  use pactbox_chainweb_header::BlockHeader;
  use pactbox_chainweb_pact::Executor;
  use pactbox_chainweb_store::{ImportError, ReplayError, Rows, Snapshot, Store, StoreError, headers_beside};
  use pactbox_chainweb_sync::Recorded;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_db::TxId;

  /// The block the chains are imported at, after a module deployment and
  /// a transfer on chain 0 and before everything else.
  const AT: u64 = 8;

  fn recorded() -> Recorded {
    let text = std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-snapshot/blocks.json"))
      .expect("the recorded blocks");
    let recorded = Recorded::parse(&text).expect("a recording");
    assert_eq!(recorded.version(), "development");
    recorded
  }

  fn header(source: &Recorded, chain: u32, height: u64) -> BlockHeader {
    source
      .header(ChainId(chain), height)
      .cloned()
      .expect("a recorded block")
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-store-snapshot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  /// The node's database of `chain`, unpacked into `dir` under the name
  /// chainweb-node gives it.
  fn node_database(dir: &Path, chain: u32) -> PathBuf {
    let compressed = std::fs::read(pactbox_chainweb_fixtures::path(&format!(
      "development-snapshot/chain-{chain}.sqlite.zst"
    )))
    .expect("the recorded database");
    let mut bytes = Vec::new();
    ruzstd::decoding::StreamingDecoder::new(compressed.as_slice())
      .expect("zstd")
      .read_to_end(&mut bytes)
      .expect("zstd");
    let path = dir.join(format!("pact-v1-chain-{chain}.sqlite"));
    std::fs::write(&path, bytes).expect("unpacked");
    path
  }

  fn snapshot<'a>(database: &'a Path, source: &Recorded, chain: u32, height: u64, history: u64) -> Snapshot<'a> {
    Snapshot {
      database,
      chain: ChainId(chain),
      height,
      hash: header(source, chain, height).hash(),
      history,
      headers: None,
    }
  }

  /// `source`'s headers of `chain` in a block database laid out as
  /// chainweb-node's, beside `databases`.
  fn node_headers(databases: &Path, source: &Recorded, chain: u32, heights: std::ops::Range<u64>) {
    let mut options = rocksdb::Options::default();
    options.create_if_missing(true);
    let dir = databases.parent().expect("a parent").join("rocksDb");
    let db = rocksdb::DB::open(&options, dir).expect("a block database");
    for height in heights {
      let header = header(source, chain, height);
      let mut key = format!("-BlockHeader/{chain}/header$").into_bytes();
      key.extend_from_slice(&height.to_be_bytes());
      key.extend_from_slice(&header.hash().0);
      db.put(key, header.encode()).expect("stored");
    }
  }

  #[test]
  fn imports_at_a_block_and_runs_the_next_with_the_nodes_outputs() {
    let dir = temp_dir("replay");
    let node = temp_dir("replay-node");
    let mut source = recorded();
    let store = Store::open(&dir, ChainwebVersion::development()).expect("a store");
    let mut executor = Executor::new();
    // Each chain's ending transaction id at the snapshot and at height 20,
    // from the node's `BlockHistory`.
    for (chain, at_snapshot, at_end) in [(0, 23, 54), (1, 17, 32)] {
      let database = node_database(&node, chain);
      let imported = store
        .import_snapshot(&snapshot(&database, &source, chain, AT, AT - 1), &mut source, 4)
        .expect("imported");
      assert_eq!(imported.header.height(), AT);
      assert_eq!(imported.end_tx_id, TxId(at_snapshot));
      assert_eq!(imported.history, AT - 1);
      assert_eq!(imported.legacy, 0);
      assert_eq!(imported.tables.get("coin_coin-table").map(|r| r.keys), Some(19));
      if chain == 0 {
        assert_eq!(imported.dropped, ["free.snap-two_t2"]);
        assert_eq!(imported.rehashed, 7);
        assert_eq!(
          imported.tables.get("free.snap-test_entries"),
          Some(&Rows { rows: 1, keys: 1 })
        );
      } else {
        assert_eq!(imported.dropped, Vec::<String>::new());
        assert_eq!(imported.rehashed, 6);
      }
      assert_eq!(
        store.on_branch(ChainId(chain), 1).expect("the store").map(|h| h.hash()),
        Some(header(&source, chain, 1).hash())
      );

      let mut state = store.open_chain(ChainId(chain)).expect("the chain");
      let replayed = store
        .replay(&mut state, &mut executor, &mut source, 5, None)
        .unwrap_or_else(|e| panic!("chain {chain}: {e}"));
      assert_eq!(replayed, 20 - AT);
      let (head, end) = store.head(ChainId(chain)).expect("the store").expect("a head");
      assert_eq!(head.hash(), header(&source, chain, 20).hash());
      assert_eq!(end, TxId(at_end));
    }
  }

  /// The continuation on chain 1 proves the transfer against a chain 1
  /// header below the block it runs in: the headers imported below the
  /// snapshot are what the proof can lead to. Without them the block may
  /// still be valid, as chainweb-node found it, so it is not refused.
  #[test]
  fn spv_reaches_the_history_imported_below_the_block() {
    let node = temp_dir("spv-node");
    let mut source = recorded();
    let database = node_database(&node, 1);
    let run = |history: u64, source: &mut Recorded| {
      let dir = temp_dir(&format!("spv-{history}"));
      let store = Store::open(&dir, ChainwebVersion::development()).expect("a store");
      store
        .import_snapshot(&snapshot(&database, source, 1, 17, history), source, 8)
        .expect("imported");
      let mut state = store.open_chain(ChainId(1)).expect("the chain");
      store.replay(&mut state, &mut Executor::new(), source, 8, None)
    };
    assert_eq!(run(16, &mut source).expect("the continuation is proved"), 3);
    match run(0, &mut source) {
      Err(ReplayError::Store(StoreError::HistoryTooShort {
        chain: ChainId(1),
        stored_from: 17,
        needed_from: 1,
        ..
      })) => {},
      other => panic!("the continuation's proof leads below the snapshot: {other:?}"),
    }
  }

  /// The headers below the snapshot come from the node's block database,
  /// linked by hash up to the block, as far down as it has them; one that
  /// lacks the block's own ancestors refuses the import.
  #[test]
  fn spv_reaches_the_headers_of_the_nodes_block_database() {
    let mut source = recorded();
    let run = |name: &str, heights: std::ops::Range<u64>, source: &mut Recorded| {
      let databases = temp_dir(name).join("sqlite");
      std::fs::create_dir_all(&databases).expect("a directory");
      let database = node_database(&databases, 1);
      node_headers(&databases, source, 1, heights);
      let headers = headers_beside(&databases).expect("the block database");
      let store = Store::open(&temp_dir(&format!("{name}-store")), ChainwebVersion::development()).expect("a store");
      let snapshot = Snapshot {
        headers: Some(&headers),
        ..snapshot(&database, source, 1, 17, 2)
      };
      let imported = store.import_snapshot(&snapshot, source, 8)?;
      let history = imported.history;
      let mut state = store.open_chain(ChainId(1)).expect("the chain");
      let replayed = store
        .replay(&mut state, &mut Executor::new(), source, 8, None)
        .expect("the continuation is proved");
      Ok::<_, ImportError<_>>((history, replayed))
    };
    assert_eq!(run("headers", 1..18, &mut source).expect("imported"), (16, 3));
    assert_eq!(run("headers-compacted", 5..18, &mut source).expect("imported"), (12, 3));
    match run("headers-elsewhere", 1..5, &mut source) {
      Err(ImportError::Store(StoreError::NotAHistory { height: 14, .. })) => {},
      other => panic!("the block's ancestors are missing: {other:?}"),
    }
  }

  #[test]
  fn refuses_another_block_and_a_started_chain() {
    let dir = temp_dir("refuse");
    let node = temp_dir("refuse-node");
    let mut source = recorded();
    let database = node_database(&node, 0);
    let store = Store::open(&dir, ChainwebVersion::development()).expect("a store");
    let wrong = Snapshot {
      hash: header(&source, 1, AT).hash(),
      ..snapshot(&database, &source, 0, AT, 0)
    };
    match store.import_snapshot(&wrong, &mut source, 4) {
      Err(ImportError::OtherBlock { height: AT, found }) => assert_eq!(found, header(&source, 0, AT).hash()),
      other => panic!("another block: {other:?}"),
    }
    let genesis = Snapshot {
      height: 0,
      ..snapshot(&database, &source, 0, AT, 0)
    };
    match store.import_snapshot(&genesis, &mut source, 4) {
      Err(ImportError::NotExecuted { height: 0 }) => {},
      other => panic!("genesis: {other:?}"),
    }
    store
      .import_snapshot(&snapshot(&database, &source, 0, AT, 0), &mut source, 4)
      .expect("imported");
    match store.import_snapshot(&snapshot(&database, &source, 0, AT + 1, 0), &mut source, 4) {
      Err(ImportError::Store(StoreError::Initialised(ChainId(0)))) => {},
      other => panic!("a started chain: {other:?}"),
    }
    let in_memory = Store::in_memory(ChainwebVersion::development()).expect("a store");
    assert!(matches!(
      in_memory.import_snapshot(&snapshot(&database, &source, 0, AT, 0), &mut source, 4),
      Err(ImportError::InMemory)
    ));
  }

  /// A Pact 4 module re-encoded into Pact 5 CBOR (as mainnet's `coin` v6 is)
  /// carries an empty `tx_hash` and preserves its Pact 4 Blake2b-256 source
  /// hash; the import accepts it only when `SYS:ModuleSources` hashes to that
  /// exact stored hash.
  #[test]
  fn verifies_migrated_pact4_cbor_module_against_source_hash() {
    use std::sync::Arc;

    use pactbox_crypto::blake2b_256;
    use pactbox_db::codec::encode_module_source;
    use pactbox_ir::Locations;
    use pactbox_ir::cbor::{decode_module_data, encode_module_data};
    use pactbox_ir::env::ModuleData;
    use pactbox_value::{Hash, ModuleHash};
    use rusqlite::Connection;

    let node = temp_dir("migrated-node");
    let mut source = recorded();
    let database = node_database(&node, 1);

    let con = Connection::open(&database).expect("sqlite");
    let (txid, raw): (i64, Vec<u8>) = con
      .query_row(
        "SELECT txid, rowdata FROM \"SYS:Modules\" WHERE rowkey = 'coin' ORDER BY txid DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
      )
      .expect("coin row");
    let (mut data, deps) = decode_module_data(&raw, Locations::Line).expect("cbor coin");
    let fake_source = "(module coin GOVERNANCE (defun ok () true))";
    let source_hash = ModuleHash(Hash(Arc::from(&blake2b_256(fake_source.as_bytes())[..])));
    match &mut data {
      ModuleData::Module(m) => {
        let owned = Arc::make_mut(m);
        owned.hash = source_hash.clone();
        owned.tx_hash = Hash(Arc::from(&b""[..]));
      },
      ModuleData::Interface(_) => panic!("expected coin module"),
    }
    let migrated_bytes = encode_module_data(&data, deps.iter(), Locations::Line);
    con
      .execute(
        "UPDATE \"SYS:Modules\" SET rowdata = ? WHERE rowkey = 'coin' AND txid = ?",
        rusqlite::params![migrated_bytes, txid],
      )
      .expect("updated coin");

    // Without a matching `SYS:ModuleSources` entry, the import must refuse it.
    let dir_bad = temp_dir("migrated-bad");
    let store_bad = Store::open(&dir_bad, ChainwebVersion::development()).expect("a store");
    assert!(matches!(
      store_bad.import_snapshot(&snapshot(&database, &source, 1, AT, 0), &mut source, 4),
      Err(ImportError::ModuleHash { ref module, .. }) if module == "coin"
    ));

    // With the matching source in `SYS:ModuleSources`, the import accepts it as legacy.
    let source_key = format!("coin{{{source_hash}}}");
    con
      .execute(
        "INSERT INTO \"SYS:ModuleSources\" (txid, rowkey, rowdata) VALUES (?, ?, ?)",
        rusqlite::params![txid, source_key, encode_module_source(fake_source)],
      )
      .expect("inserted source");
    drop(con);

    let dir_ok = temp_dir("migrated-ok");
    let store_ok = Store::open(&dir_ok, ChainwebVersion::development()).expect("a store");
    let imported = store_ok
      .import_snapshot(&snapshot(&database, &source, 1, AT, 0), &mut source, 4)
      .expect("migrated module accepted");
    assert_eq!(imported.legacy, 1);
    assert_eq!(imported.rehashed, 5);
  }

  /// Mainnet's chain 7 stores `free.colorblock`, a Pact 4 module calling
  /// `txlog`, which Pact 5 dropped. chainweb-node keeps the row and fails
  /// what uses it, so it does not keep a chain from starting; bytes that are
  /// no module at all do.
  #[test]
  fn keeps_pact4_modules_pact5_cannot_read() {
    let node = temp_dir("unreadable-node");
    let mut source = recorded();
    let database = node_database(&node, 1);
    let store_module = |row: &str| {
      let con = rusqlite::Connection::open(&database).expect("sqlite");
      con
        .execute("DELETE FROM \"SYS:Modules\" WHERE rowkey = 'free.old'", [])
        .expect("deleted");
      con
        .execute(
          "INSERT INTO \"SYS:Modules\" (txid, rowkey, rowdata) VALUES (1, 'free.old', ?)",
          [row.as_bytes()],
        )
        .expect("inserted");
    };
    let mut import = |name: &str| {
      let at = snapshot(&database, &source, 1, AT, 0);
      Store::open(&temp_dir(name), ChainwebVersion::development())
        .expect("a store")
        .import_snapshot(&at, &mut source, 4)
    };
    store_module(concat!(
      r#"{"module":{"name":{"namespace":"free","name":"old"},"governance":{"keyset":"k"},"#,
      r#""hash":"rE7DU8jlQL9x_MPYuniZJf5ICBTAEHAIFQCB4blofP4","code":"","blessed":[],"interfaces":[],"imports":[]},"#,
      r#""refMap":{"f":{"ref":{"defName":"f","module":{"namespace":"free","name":"old"},"defType":"Defun","#,
      r#""funType":{"args":[],"return":"*"},"defMeta":null,"meta":{},"defBody":{"scope":{"type":"*","list":["#,
      r#"{"var":{"direct":{"pdnat":"txlog"}}}]}}}}}}"#
    ));
    assert_eq!(import("unreadable").expect("imported").unreadable, ["free.old"]);
    store_module("not a module");
    match import("undecodable") {
      Err(ImportError::Undecodable(name)) => assert_eq!(name, "free.old"),
      other => panic!("bytes that are no module: {other:?}"),
    }
  }
}

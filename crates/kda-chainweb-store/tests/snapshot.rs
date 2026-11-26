//! Starting chains from a chainweb-node's Pact database: the development
//! network's chains 0 and 1 as chainweb-node 3.2.1 left them
//! (`kda-chainweb-data/fixtures/development-snapshot`, whose README has the
//! provenance), imported at a block, then the node's later blocks run on
//! the imported state with every outputs hash equal to the node's: coin
//! transfers, calls into a module and table deployed before the block, a
//! module deployed after it, failures, and a cross-chain transfer redeemed
//! on chain 1 with the node's SPV proof.

#[cfg(test)]
mod tests {
  use std::convert::Infallible;
  use std::io::Read;
  use std::path::{Path, PathBuf};

  use kda_chainweb_header::BlockHeader;
  use kda_chainweb_pact::Executor;
  use kda_chainweb_payload::PayloadWithOutputs;
  use kda_chainweb_store::{ImportError, ReplayError, Rows, Snapshot, Store, StoreError};
  use kda_chainweb_sync::{BlockSource, SourcedBlock};
  use kda_chainweb_version::{ChainId, ChainwebVersion};
  use kda_pact_crypto::decode_base64url;
  use kda_pact_db::TxId;
  use kda_pact_value::json::Json;

  const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../kda-chainweb-data/fixtures/development-snapshot"
  );

  /// The block the chains are imported at, after a module deployment and
  /// a transfer on chain 0 and before everything else.
  const AT: u64 = 8;

  struct Recorded(Vec<SourcedBlock>);

  impl BlockSource for Recorded {
    type Error = Infallible;

    fn blocks(&mut self, chain: ChainId, after: u64, limit: usize) -> Result<Vec<SourcedBlock>, Infallible> {
      Ok(
        self
          .0
          .iter()
          .filter(|(h, _)| h.chain() == chain && h.height() > after)
          .take(limit)
          .cloned()
          .collect(),
      )
    }
  }

  fn recorded() -> Recorded {
    let text = std::fs::read_to_string(format!("{FIXTURES}/blocks.json")).expect("the recorded blocks");
    let json = Json::parse(&text).expect("JSON");
    assert_eq!(json.get("version").and_then(Json::as_str), Some("development"));
    let Some(Json::Object(chains)) = json.get("chains") else {
      panic!("no chains")
    };
    Recorded(
      chains
        .values()
        .flat_map(|blocks| blocks.as_array().expect("blocks"))
        .map(|b| {
          let bytes =
            decode_base64url(b.get("header").and_then(Json::as_str).expect("header").as_bytes()).expect("base64url");
          let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
          assert_eq!(header.hash(), carried);
          let payload = PayloadWithOutputs::from_json(b.get("payload").expect("payload")).expect("its own hashes");
          (header, payload)
        })
        .collect(),
    )
  }

  fn header(source: &Recorded, chain: u32, height: u64) -> BlockHeader {
    source
      .0
      .iter()
      .find(|(h, _)| h.chain() == ChainId(chain) && h.height() == height)
      .map(|(h, _)| h.clone())
      .expect("a recorded block")
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kda-chainweb-store-snapshot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  /// The node's database of `chain`, unpacked into `dir` under the name
  /// chainweb-node gives it.
  fn node_database(dir: &Path, chain: u32) -> PathBuf {
    let compressed = std::fs::read(format!("{FIXTURES}/chain-{chain}.sqlite.zst")).expect("the recorded database");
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
  /// snapshot are what the proof can lead to.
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
      Err(ReplayError::Block { height: 18, .. }) => {},
      other => panic!("the continuation's proof leads below the snapshot: {other:?}"),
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
}

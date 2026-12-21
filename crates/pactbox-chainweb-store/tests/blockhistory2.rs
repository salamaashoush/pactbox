//! Starting chains from a Chainweb Revolution node's Pact databases:
//! chainweb-node 3.2.1's development chains 0 and 1, and the same
//! databases after the Revolution branch's node migrated them on its
//! first start, evm/main's `BlockHistory2` and a later revision's with
//! `ctxData`
//! (`pactbox-chainweb-fixtures/fixtures/blockhistory2-snapshot`, whose README
//! has the provenance). Each migrated database imports at a block as the
//! original does, the blocks after it run with the node's outputs, and
//! what `BlockHistory2` records of the block is checked against its
//! headers.

#[cfg(test)]
mod tests {
  use std::io::Read;
  use std::path::{Path, PathBuf};

  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHeader, genesis_header};
  use pactbox_chainweb_pact::Executor;
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_store::{ImportError, Imported, Snapshot, Store, consensus_final};
  use pactbox_chainweb_sync::Recorded;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use rusqlite::Connection;

  /// The block the chains are imported at.
  const AT: u64 = 8;

  /// The databases: 3.2.1's, evm/main's migration, the later revision's.
  const KINDS: [&str; 3] = ["sqlite", "migrated.sqlite", "ctxdata.sqlite"];

  fn recorded() -> Recorded {
    let text = std::fs::read_to_string(pactbox_chainweb_fixtures::path("blockhistory2-snapshot/blocks.json"))
      .expect("the recorded blocks");
    Recorded::parse(&text).expect("a recording")
  }

  fn header(source: &Recorded, chain: u32, height: u64) -> BlockHeader {
    source
      .header(ChainId(chain), height)
      .cloned()
      .expect("a recorded block")
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-store-bh2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  /// A recorded database, unpacked into `dir` under the name
  /// chainweb-node gives it.
  fn database(dir: &Path, chain: u32, kind: &str) -> PathBuf {
    let compressed = std::fs::read(pactbox_chainweb_fixtures::path(&format!(
      "blockhistory2-snapshot/chain-{chain}.{kind}.zst"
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

  fn import(name: &str, database: &Path, source: &mut Recorded, chain: u32) -> Result<(Store, Imported), String> {
    let store = Store::open(&temp_dir(name), ChainwebVersion::development()).expect("a store");
    let snapshot = Snapshot {
      database,
      chain: ChainId(chain),
      height: AT,
      hash: header(source, chain, AT).hash(),
      history: AT - 1,
      headers: None,
    };
    let imported = store
      .import_snapshot(&snapshot, source, 4)
      .map_err(|e| format!("{e:?}"))?;
    Ok((store, imported))
  }

  #[test]
  fn migrated_databases_import_as_the_originals_and_run_on() {
    let mut source = recorded();
    for chain in [0, 1] {
      let mut runs = Vec::new();
      for kind in KINDS {
        let name = format!("{chain}-{kind}");
        let db = database(&temp_dir(&format!("{name}-node")), chain, kind);
        let (store, imported) =
          import(&name, &db, &mut source, chain).unwrap_or_else(|e| panic!("chain {chain} {kind}: {e}"));
        let mut state = store.open_chain(ChainId(chain)).expect("the chain");
        let replayed = store
          .replay(&mut state, &mut Executor::new(), &mut source, 5, None)
          .unwrap_or_else(|e| panic!("chain {chain} {kind}: {e}"));
        let (head, end) = store.head(ChainId(chain)).expect("the store").expect("a head");
        runs.push((
          imported.end_tx_id,
          imported.tables,
          imported.rehashed,
          replayed,
          head.hash(),
          end,
        ));
      }
      assert!(runs[0].3 > 0, "chain {chain} ran no block after the import");
      assert_eq!(runs[0], runs[1], "chain {chain}: 3.2.1 and evm/main");
      assert_eq!(runs[0], runs[2], "chain {chain}: 3.2.1 and the later revision");
    }
  }

  /// The branch counts a block final four difficulty windows below the
  /// latest, so on these short chains it is still genesis.
  #[test]
  fn the_final_block_is_the_migrated_databases() {
    let v = ChainwebVersion::development();
    let original = database(&temp_dir("final"), 0, "sqlite");
    assert_eq!(consensus_final(&original).map_err(|e| format!("{e:?}")), Ok(None));
    let payload = genesis_payload_hash(&v, ChainId(0)).expect("a genesis payload");
    let genesis = genesis_header(&v, ChainId(0), payload).expect("a genesis header");
    for kind in ["migrated.sqlite", "ctxdata.sqlite"] {
      let db = database(&temp_dir(&format!("final-{kind}")), 0, kind);
      let found = consensus_final(&db).map_err(|e| format!("{e:?}"));
      assert_eq!(found, Ok(Some((0, genesis.hash()))), "{kind}");
    }
  }

  /// What `BlockHistory2` records of the block must be what its headers
  /// say: the payload hash, and from the later revision the parent's fork
  /// number and creation time.
  #[test]
  fn a_recorded_payload_hash_or_context_must_match_the_headers() {
    let mut source = recorded();
    let db = database(&temp_dir("payload-node"), 0, "migrated.sqlite");
    Connection::open(&db)
      .and_then(|c| {
        c.execute(
          "UPDATE BlockHistory2 SET payloadhash = zeroblob(32) WHERE blockheight = 8",
          [],
        )
      })
      .expect("altered");
    let refused = import("payload", &db, &mut source, 0).map(|_| ());
    let zero = PayloadHash([0; 32]);
    let expected = ImportError::<()>::OtherPayload {
      height: AT,
      recorded: zero,
    };
    assert_eq!(refused, Err(format!("{expected:?}")));

    let db = database(&temp_dir("context-node"), 0, "ctxdata.sqlite");
    Connection::open(&db)
      .and_then(|c| {
        c.execute(
          "UPDATE BlockHistory2 SET ctxData = zeroblob(12) WHERE blockheight = 8",
          [],
        )
      })
      .expect("altered");
    let refused = import("context", &db, &mut source, 0).map(|_| ());
    assert_eq!(
      refused,
      Err(format!("{:?}", ImportError::<()>::OtherContext { height: AT }))
    );
  }

  /// While the branch's migration is unfinished, `BlockHistory` is still
  /// the node's, next to the new tables it has begun.
  #[test]
  fn an_unfinished_migration_reads_the_old_history() {
    let mut source = recorded();
    let db = database(&temp_dir("unfinished-node"), 0, "sqlite");
    Connection::open(&db)
      .and_then(|c| {
        c.execute_batch(
          "CREATE TABLE BlockHistory2 (blockheight UNSIGNED BIGINT NOT NULL, endingtxid UNSIGNED BIGINT NOT NULL, \
           hash BLOB NOT NULL, payloadhash BLOB NOT NULL); \
           CREATE TABLE ConsensusState (blockheight UNSIGNED BIGINT NOT NULL, hash BLOB NOT NULL, \
           payloadhash BLOB NOT NULL, safety TEXT NOT NULL);",
        )
      })
      .expect("altered");
    let (_, unfinished) = import("unfinished", &db, &mut source, 0).expect("imported");
    let original = database(&temp_dir("unfinished-original-node"), 0, "sqlite");
    let (_, imported) = import("unfinished-original", &original, &mut source, 0).expect("imported");
    assert_eq!(unfinished.end_tx_id, imported.end_tx_id);
    assert_eq!(unfinished.tables, imported.tables);
    assert!(consensus_final(&db).expect("readable").is_none());
  }
}

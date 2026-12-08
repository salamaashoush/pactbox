//! Backups, compaction and fork pruning over a development network run
//! into a store: a backup opens as a store with the same heads and state,
//! even with blocks run between copying the block store and a chain;
//! compaction keeps the state at and above its target, so later blocks
//! still run to their recorded outputs; fork pruning takes a stale
//! branch's headers and, in full, their payloads.

#[cfg(test)]
mod tests {
  use std::convert::Infallible;
  use std::path::PathBuf;

  use pactbox_api::Command;
  use pactbox_chainweb_header::BlockHeader;
  use pactbox_chainweb_pact::Executor;
  use pactbox_chainweb_payload::{BlockTransactions, PayloadWithOutputs};
  use pactbox_chainweb_store::{ForkPruning, Retention, Store, StoreError};
  use pactbox_chainweb_sync::{BlockSource, SourcedBlock};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_db::RowData;
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{Network, NetworkConfig, Tx};
  use pactbox_value::{ModuleName, PactValue, TableName};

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

  fn recorded(net: &Network) -> Recorded {
    Recorded(
      net
        .chains()
        .iter()
        .flat_map(|c| c.blocks().iter().skip(1))
        .map(|b| {
          (
            b.header.clone(),
            PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone()),
          )
        })
        .collect(),
    )
  }

  fn version() -> ChainwebVersion {
    ChainwebVersion::development_with(ChainGraph::pair())
  }

  fn network() -> Network {
    Network::new(NetworkConfig {
      version: version(),
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  /// A block on every chain with a command that pays gas, so the sender's
  /// and miner's coin rows change in each.
  fn blocks(net: &mut Network, n: usize) {
    blocks_from(net, 0, n);
  }

  fn blocks_from(net: &mut Network, first: usize, n: usize) {
    let payer = ACCOUNTS[9];
    for i in first..first + n {
      for chain in [ChainId(0), ChainId(1)] {
        let tx = Tx::exec(format!("(+ {i} 1)")).sender(payer.name).signed_by(
          payer.public_key,
          payer.secret_bytes(),
          Vec::new(),
        );
        net.send(chain, &tx).expect("sent");
      }
    }
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
  }

  fn start(store: &Store) {
    let mut executor = Executor::new();
    for chain in store.version().graph.chains() {
      let payload = pactbox_chainweb_genesis::genesis_payload(store.version(), chain)
        .expect("recorded")
        .expect("valid");
      let mut state = store.open_chain(chain).expect("chain");
      store
        .init_genesis(&mut state, &mut executor, &payload)
        .unwrap_or_else(|e| panic!("genesis of chain {chain}: {e}"));
    }
  }

  /// Every chain run to `net`'s blocks, up to `limit` blocks each.
  fn replay(store: &Store, net: &Network, limit: Option<u64>) {
    let mut source = recorded(net);
    let mut executor = Executor::new();
    for chain in [ChainId(0), ChainId(1)] {
      let mut state = store.open_chain(chain).expect("chain");
      store
        .replay(&mut state, &mut executor, &mut source, 10, limit)
        .unwrap_or_else(|e| panic!("chain {chain}: {e}"));
    }
  }

  fn coin_row(store: &Store, chain: ChainId, account: &str) -> Option<RowData> {
    let mut state = store.open_chain(chain).expect("chain");
    let table = TableName {
      name: "coin-table".into(),
      module: ModuleName::new("coin", None),
    };
    state.state.db().read_row(&table, account).expect("a read")
  }

  fn same_row(a: Option<RowData>, b: Option<RowData>) -> bool {
    a.map(|r| PactValue::Object(r).to_stable_json()) == b.map(|r| PactValue::Object(r).to_stable_json())
  }

  #[test]
  fn a_backup_opens_as_the_store_it_copied() {
    let mut net = network();
    blocks(&mut net, 6);
    let dir = temp_dir("backed-up");
    let backup = temp_dir("backup");
    let store = Store::open(&dir, version()).expect("a store");
    start(&store);
    replay(&store, &net, Some(4));
    store.backup_blocks(&backup, true).expect("the block store copied");
    // Chain 0 runs on between the block store's copy and its own.
    {
      let mut source = recorded(&net);
      let mut state = store.open_chain(ChainId(0)).expect("chain 0");
      store
        .replay(&mut state, &mut Executor::new(), &mut source, 10, None)
        .expect("runs");
    }
    for chain in [ChainId(0), ChainId(1)] {
      store.backup_chain(chain, &backup).expect("the chain copied");
    }
    let payer = ACCOUNTS[9].name;
    let copy = Store::open(&backup, version()).expect("the backup opens");
    for chain in [ChainId(0), ChainId(1)] {
      assert_eq!(
        copy.head(chain).expect("the backup"),
        store.head(chain).expect("the store"),
        "chain {chain}"
      );
      assert!(same_row(coin_row(&copy, chain, payer), coin_row(&store, chain, payer)));
    }
    assert_eq!(
      copy.head(ChainId(0)).expect("the backup").map(|(h, _)| h),
      Some(net.chain(ChainId(0)).expect("chain 0").head().header.clone())
    );
    // The backup runs on from where it was copied.
    replay(&copy, &net, None);
    for chain in [ChainId(0), ChainId(1)] {
      let (head, _) = copy.head(chain).expect("the backup").expect("a head");
      assert_eq!(head, net.chain(chain).expect("chain").head().header);
    }

    // Without the Pact databases: blocks, and no branch.
    let bare = temp_dir("bare-backup");
    store.backup_blocks(&bare, false).expect("the block store copied");
    let copy = Store::open(&bare, version()).expect("the backup opens");
    assert!(copy.cut().expect("the backup").is_empty());
    let (head, _) = store.head(ChainId(1)).expect("the store").expect("a head");
    assert_eq!(copy.header(&head.hash()).expect("the backup"), Some(head.clone()));
    assert!(copy.payload(&head.payload_hash()).expect("the backup").is_some());
    for d in [dir, backup, bare] {
      let _ = std::fs::remove_dir_all(d);
    }
  }

  #[test]
  fn compaction_keeps_the_state_from_its_target_on() {
    let mut net = network();
    blocks(&mut net, 8);
    let dir = temp_dir("compacted");
    let store = Store::open(&dir, version()).expect("a store");
    start(&store);
    replay(&store, &net, Some(6));
    let payer = ACCOUNTS[9].name;
    let before: Vec<_> = [ChainId(0), ChainId(1)]
      .into_iter()
      .map(|c| coin_row(&store, c, payer))
      .collect();
    assert_eq!(store.compaction_target(7).expect("the store"), None);
    let target = store.compaction_target(2).expect("the store").expect("a target");
    assert_eq!(target, 4);
    let mut dropped = 0;
    for chain in [ChainId(0), ChainId(1)] {
      dropped += store.compact_chain(chain, target).expect("compacted");
    }
    assert!(dropped > 0);
    for (chain, row) in [ChainId(0), ChainId(1)].into_iter().zip(before) {
      assert!(same_row(coin_row(&store, chain, payer), row), "chain {chain}");
      assert_eq!(store.first_executed(chain).expect("the store"), Some(target));
      assert!(store.executed(chain, target - 1).expect("the store").is_none());
    }
    assert!(matches!(
      store.rewind(ChainId(0), target - 1),
      Err(StoreError::NotExecuted { .. })
    ));
    // A reorganisation back to the target still has its state, and the
    // blocks after it run again to their recorded outputs.
    store.rewind(ChainId(0), target).expect("the target has state");
    replay(&store, &net, None);
    for chain in [ChainId(0), ChainId(1)] {
      let (head, end) = store.head(chain).expect("the store").expect("a head");
      let theirs = net.chain(chain).expect("chain").head();
      assert_eq!((head, end), (theirs.header.clone(), theirs.end_tx_id));
    }

    // The block history: payloads of blocks more than `keep` below the
    // target. The transaction index keeps the TTL window, 5,760 blocks
    // here, so duplicate detection still finds every command.
    let retention = Retention {
      depth: 2,
      pact: false,
      blocks: true,
      keep: 1,
      transaction_index: true,
    };
    let target = store
      .compaction_target(retention.depth)
      .expect("the store")
      .expect("a target");
    let (payloads, _, transactions) = store.compact_blocks(target, &retention).expect("compacted");
    assert!(payloads > 0);
    assert_eq!(transactions, 0);
    let old = store.on_branch(ChainId(0), 1).expect("the store").expect("a block");
    assert!(store.payload(&old.payload_hash()).expect("the store").is_none());
    let first = net.chain(ChainId(0)).expect("chain 0").block(1).expect("block 1");
    assert_eq!(located(&store, ChainId(0), &first.transactions), Some(old));
    let kept = store
      .on_branch(ChainId(0), target - 1)
      .expect("the store")
      .expect("a block");
    assert!(store.payload(&kept.payload_hash()).expect("the store").is_some());
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
  }

  /// The first command of `transactions`, where the store finds it.
  fn located(store: &Store, chain: ChainId, transactions: &BlockTransactions) -> Option<BlockHeader> {
    let command =
      Command::from_json(String::from_utf8(transactions.transactions[0].clone()).expect("utf8")).expect("a command");
    store.locate(chain, &command.hash).expect("the store").map(|(h, _)| h)
  }

  /// `--compact-transaction-index` keeps the blocks within the longest TTL
  /// of the target, measured in the version's block delay: a command
  /// mined there can still be replayed, and duplicate detection must find
  /// it. Here a block every 16 hours makes the two-day TTL three blocks.
  /// Genesis transactions are indexed as any block's, so they go too.
  #[test]
  fn the_transaction_index_keeps_the_ttl_window() {
    let slow = ChainwebVersion {
      block_delay: 172_800_000_000 / 3,
      ..version()
    };
    let mut net = Network::new(NetworkConfig {
      version: slow.clone(),
      ..NetworkConfig::development()
    })
    .expect("genesis runs");
    blocks(&mut net, 9);
    let dir = temp_dir("ttl-window");
    let store = Store::open(&dir, slow).expect("a store");
    start(&store);
    replay(&store, &net, None);
    let retention = Retention {
      depth: 2,
      pact: false,
      blocks: false,
      keep: 1,
      transaction_index: true,
    };
    let target = store
      .compaction_target(retention.depth)
      .expect("the store")
      .expect("a target");
    let below: usize = net
      .chains()
      .iter()
      .flat_map(pactbox_network::Chain::blocks)
      .filter(|b| b.header.height() < target - 3)
      .map(|b| b.transactions.transactions.len())
      .sum();
    assert!(below > 0);
    let (_, _, transactions) = store.compact_blocks(target, &retention).expect("compacted");
    assert_eq!(transactions, below as u64);
    for chain in [ChainId(0), ChainId(1)] {
      let blocks = net.chain(chain).expect("chain").blocks();
      for block in blocks.iter().filter(|b| !b.transactions.transactions.is_empty()) {
        let found = located(&store, chain, &block.transactions);
        if block.header.height() < target - 3 {
          assert_eq!(found, None, "chain {chain} block {}", block.header.height());
        } else {
          assert_eq!(
            found,
            Some(block.header.clone()),
            "chain {chain} block {}",
            block.header.height()
          );
        }
      }
    }
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
  }

  #[test]
  fn fork_pruning_takes_stale_branches() {
    let mut a = network();
    blocks_from(&mut a, 100, 1);
    a.mine().expect("mined");
    let mut b = network();
    blocks(&mut b, 9);
    let dir = temp_dir("forked");
    let store = Store::open(&dir, version()).expect("a store");
    start(&store);
    replay(&store, &b, None);
    let trunk: std::collections::BTreeSet<_> = b
      .chains()
      .iter()
      .flat_map(|c| c.blocks().iter().map(|blk| blk.header.hash()))
      .collect();
    let stale: Vec<_> = a
      .chains()
      .iter()
      .flat_map(|c| c.blocks().iter().skip(1))
      .filter(|blk| !trunk.contains(&blk.header.hash()))
      .map(|blk| {
        let payload = PayloadWithOutputs::new(blk.transactions.clone(), blk.outputs.clone());
        store.insert_block(&blk.header, &payload).expect("stored");
        blk.header.clone()
      })
      .collect();
    assert_ne!(stale.len(), 0);
    assert_eq!(store.prune_forks(ForkPruning::None, b.now()).expect("pruned"), 0);
    let dropped = store.prune_forks(ForkPruning::Full, b.now()).expect("pruned");
    assert_eq!(dropped, stale.len() as u64);
    for h in &stale {
      assert!(store.header(&h.hash()).expect("the store").is_none());
      assert!(store.payload(&h.payload_hash()).expect("the store").is_none());
    }
    for chain in [ChainId(0), ChainId(1)] {
      let (head, _) = store.head(chain).expect("the store").expect("a head");
      assert!(store.payload(&head.payload_hash()).expect("the store").is_some());
    }
    assert_eq!(
      store
        .prune_forks(ForkPruning::HeadersChecked, b.now())
        .expect("checked"),
      0
    );
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
  }
}

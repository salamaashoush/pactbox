//! Replaying the development network's chains into a store: genesis from
//! chainweb-node's recorded payloads, then every block from a block
//! source, a cross-chain transfer redeemed against the store's own
//! branch, a restart, and a block that fails part way.

#[cfg(test)]
mod tests {
  use std::convert::Infallible;
  use std::path::PathBuf;
  use std::sync::Arc;

  use pactbox_api::{Command, CommandResult, PactResult};
  use pactbox_chainweb_pact::{BlockEnv, BlockLimits, Executor, Miner};
  use pactbox_chainweb_payload::PayloadWithOutputs;
  use pactbox_chainweb_store::{ReplayError, Store};
  use pactbox_chainweb_sync::{BlockSource, SourcedBlock};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{Network, NetworkConfig, Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::{Field, Object, PactValue};

  /// A network's sealed blocks, from height 1.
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

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn succeeded(r: &pactbox_api::CommandResult) {
    assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
  }

  /// A transfer on chain 0, then a cross-chain transfer from chain 0 to
  /// chain 1 redeemed with an SPV proof.
  fn transfers(net: &mut Network) {
    let [from, to, ..] = ACCOUNTS;
    let amount = |a: &str| PactValue::Decimal(Decimal::parse(a).expect("decimal"));
    let r = net
      .send(
        ChainId(0),
        &Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.5)", from.name, to.name))
          .sender(from.name)
          .signed_by(
            from.public_key,
            from.secret_bytes(),
            vec![
              cap("coin.TRANSFER", vec![string(from.name), string(to.name), amount("1.5")]).expect("cap"),
              cap("coin.GAS", Vec::new()).expect("cap"),
            ],
          ),
      )
      .expect("chain 0");
    succeeded(&r);
    let step0 = net
      .send(
        ChainId(0),
        &Tx::exec(format!(
          "(coin.transfer-crosschain \"{}\" \"{}\" (read-keyset \"ks\") \"1\" 2.0)",
          from.name, to.name
        ))
        .data(PactValue::Object(Arc::new(Object::from_fields([(
          Field("ks".into()),
          PactValue::List(Arc::new([string(to.public_key)])),
        )]))))
        .sender(from.name)
        .signed_by(
          from.public_key,
          from.secret_bytes(),
          vec![
            cap(
              "coin.TRANSFER_XCHAIN",
              vec![string(from.name), string(to.name), amount("2.0"), string("1")],
            )
            .expect("cap"),
            cap("coin.GAS", Vec::new()).expect("cap"),
          ],
        ),
      )
      .expect("chain 0");
    succeeded(&step0);
    let key = step0.req_key.hash().expect("a request key");
    let proof = net.mine_spv_proof(ChainId(0), &key, ChainId(1)).expect("provable");
    let id = step0.continuation.as_ref().expect("a defpact").id.clone();
    let step1 = net
      .send(
        ChainId(1),
        &Tx::cont(id, 1).proof(proof.to_base64()).sender(to.name).signed_by(
          to.public_key,
          to.secret_bytes(),
          Vec::new(),
        ),
      )
      .expect("chain 1");
    succeeded(&step1);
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

  /// `/poll` finds a genesis transaction as chainweb-node does: the
  /// genesis block's transactions are indexed with it.
  #[test]
  fn genesis_transactions_are_found_in_the_genesis_block() {
    let version = ChainwebVersion::development();
    let store = Store::in_memory(version.clone()).expect("store");
    let payload = pactbox_chainweb_genesis::genesis_payload(&version, ChainId(0))
      .expect("recorded")
      .expect("valid");
    let mut state = store.open_chain(ChainId(0)).expect("chain 0");
    let genesis = store
      .init_genesis(&mut state, &mut Executor::new(), &payload)
      .expect("genesis runs");
    let txs = &payload.transactions.transactions;
    assert!(txs.len() > 1);
    for (position, tx) in txs.iter().enumerate() {
      let key = Command::from_json(tx).expect("a command").hash;
      assert_eq!(
        store.locate(ChainId(0), &key).expect("the index"),
        Some((genesis.clone(), position))
      );
    }
  }

  #[test]
  fn a_network_replays_into_a_store_and_resumes_after_a_restart() {
    let mut net = network();
    transfers(&mut net);
    let dir = temp_dir("resume");
    {
      let store = Store::open(&dir, version()).expect("store");
      start(&store);
      let mut source = recorded(&net);
      let mut executor = Executor::new();
      for chain in [ChainId(0), ChainId(1)] {
        let mut state = store.open_chain(chain).expect("chain");
        let n = store
          .replay(&mut state, &mut executor, &mut source, 3, None)
          .unwrap_or_else(|e| panic!("chain {chain}: {e}"));
        let head = net.chain(chain).expect("chain").head();
        assert_eq!(n, head.header.height());
        let (stored, end) = store.head(chain).expect("store").expect("a head");
        assert_eq!(stored, head.header);
        assert_eq!(end, head.end_tx_id);
      }
      assert_eq!(store.cut().expect("cut").len(), 2);
    }

    // More blocks after a restart: the store resumes from its heads.
    let payer = ACCOUNTS[9];
    for i in 0..3 {
      let tx =
        Tx::exec(format!("(+ {i} 1)"))
          .sender(payer.name)
          .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
      net.send(ChainId(1), &tx).expect("chain 1");
    }
    let store = Store::open(&dir, version()).expect("reopened");
    let mut source = recorded(&net);
    let mut executor = Executor::new();
    let mut state = store.open_chain(ChainId(1)).expect("chain 1");
    let before = store.head(ChainId(1)).expect("store").expect("a head").0.height();
    let n = store
      .replay(&mut state, &mut executor, &mut source, 2, None)
      .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(before + n, net.chain(ChainId(1)).expect("chain 1").height());
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_failed_block_is_undone_when_the_chain_reopens() {
    let mut net = network();
    transfers(&mut net);
    let dir = temp_dir("undo");
    let store = Store::open(&dir, version()).expect("store");
    start(&store);
    let mut source = recorded(&net);
    let mut executor = Executor::new();
    let mut state = store.open_chain(ChainId(0)).expect("chain 0");
    store
      .replay(&mut state, &mut executor, &mut source, 10, Some(1))
      .expect("the first block");
    let (head, end) = store.head(ChainId(0)).expect("store").expect("a head");

    // The transfer's block with its output altered: the header still
    // commits to the payload, so only running it finds the difference.
    let mut source = recorded(&net);
    let (header, payload) = source
      .0
      .iter_mut()
      .find(|(h, _)| h.chain() == ChainId(0) && h.height() == head.height() + 1)
      .expect("the next block");
    let mut outputs = payload.outputs.clone();
    outputs.outputs[0] = respaced(&outputs.outputs[0]);
    *payload = PayloadWithOutputs::new(payload.transactions.clone(), outputs);
    let mut fields = header.fields().clone();
    fields.payload_hash = payload.payload.hash;
    *header = pactbox_chainweb_header::BlockHeader::new(fields);
    match store.replay(&mut state, &mut executor, &mut source, 10, None) {
      Err(ReplayError::Block { height, .. }) => assert_eq!(height, head.height() + 1),
      other => panic!("{other:?}"),
    }
    assert!(state.state.db().tx_id() > end, "the failed block wrote");
    drop(state);
    let mut state = store.open_chain(ChainId(0)).expect("reopened");
    assert_eq!(state.state.db().tx_id(), end);
    assert_eq!(store.head(ChainId(0)).expect("store").expect("a head").0, head);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// A block that repeats a command replays, as chainweb-node 3.2.1
  /// accepts it, and the command is found at its first position, where
  /// 3.2.1's `/poll` and SPV proofs find it.
  #[test]
  fn a_block_repeating_a_command_replays_and_locates_its_first_run() {
    let mut net = network();
    let payer = ACCOUNTS[9];
    let tx = Tx::exec("(+ 1 2)")
      .sender(payer.name)
      .signed_by(payer.public_key, payer.secret_bytes(), Vec::new());
    net.send(ChainId(0), &tx).expect("chain 0");
    let version = version();
    let chain = net.chain_mut(ChainId(0)).expect("chain 0");
    let single = chain.block(1).expect("the command's block").clone();
    let genesis = chain.block(0).expect("genesis").header.clone();
    let command = Command::from_json(String::from_utf8(single.transactions.transactions[0].clone()).expect("utf8"))
      .expect("command");
    let miner = Miner::from_json(&single.transactions.miner_data).expect("miner");
    let repeated = chain
      .as_of(0, |c| {
        let spv = c.spv();
        c.state_mut().set_spv(spv);
        let block = BlockEnv {
          version: &version,
          chain: ChainId(0),
          parent: &genesis,
        };
        Executor::new().new_block(
          c.state_mut(),
          &block,
          &miner,
          BlockLimits::chainweb(u64::from(u32::MAX)),
          &[command.clone(), command.clone()],
          |_| Vec::new(),
        )
      })
      .expect("the genesis state opens")
      .expect("built")
      .payload;
    let mut fields = single.header.fields().clone();
    fields.payload_hash = repeated.payload.hash;
    let header = pactbox_chainweb_header::BlockHeader::new(fields);

    let dir = temp_dir("repeated");
    let store = Store::open(&dir, version.clone()).expect("store");
    start(&store);
    let mut source = Recorded(vec![(header.clone(), repeated)]);
    let mut state = store.open_chain(ChainId(0)).expect("chain 0");
    let n = store
      .replay(&mut state, &mut Executor::new(), &mut source, 10, None)
      .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(n, 1);
    let (found, position) = store
      .locate(ChainId(0), &command.hash)
      .expect("store")
      .expect("located");
    assert_eq!((found, position), (header, 0));
    drop(state);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// A block repeating a transfer that chainweb-node 3.2.1 ran and
  /// accepted on its development network, its outputs as it computed them
  /// (`pactbox-chainweb-fixtures`, `development-repeat`): the block replays
  /// from genesis to those outputs, both runs of the transfer in them, and
  /// the store finds the command where that node's `/poll` did.
  #[test]
  fn a_block_chainweb_node_ran_with_a_repeated_command_replays() {
    let fixture = |name: &str| {
      std::fs::read_to_string(pactbox_chainweb_fixtures::path(&format!("development-repeat/{name}"))).unwrap()
    };
    let version = ChainwebVersion::development();
    let mut source = pactbox_chainweb_sync::Recorded::parse(&fixture("blocks.json")).expect("a recording");
    let (header, payload) = source.all()[0].clone();
    let dir = temp_dir("repeated-recorded");
    let store = Store::open(&dir, version.clone()).expect("store");
    let genesis = pactbox_chainweb_genesis::genesis_payload(&version, ChainId(0))
      .expect("recorded")
      .expect("valid");
    let mut state = store.open_chain(ChainId(0)).expect("chain 0");
    store
      .init_genesis(&mut state, &mut Executor::new(), &genesis)
      .expect("genesis runs");
    let n = store
      .replay(&mut state, &mut Executor::new(), &mut source, 10, None)
      .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(n, 1);

    let results: Vec<CommandResult> = payload
      .outputs
      .outputs
      .iter()
      .map(|o| CommandResult::from_json(o).expect("an output"))
      .collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].req_key, results[1].req_key);
    assert_ne!(results[0].logs, results[1].logs);
    let key = results[0].req_key.hash().expect("a request key");
    let (found, position) = store.locate(ChainId(0), &key).expect("store").expect("located");
    assert_eq!((found, position), (header, 0));
    let polled = pactbox_value::json::Json::parse(&fixture("poll.json")).expect("JSON");
    let polled =
      CommandResult::from_json(polled.get(&key.to_string()).expect("its result").encode()).expect("a result");
    assert_eq!(polled.logs, results[0].logs);
    drop(state);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// The JSON with a space after its first `"gas":`.
  fn respaced(bytes: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(bytes)
      .replacen("\"gas\":", "\"gas\": ", 1)
      .into_bytes()
  }
}

//! A node's Minimal and EVM chains when a sync fails: only a block its
//! provider proves invalid is refused, and only that block; an engine
//! that fails or a payload copy that is not the committed one refuses
//! nothing; a fork that fails leaves the chain on the branch it held; the
//! cut the node serves still braids; and a node whose engine lost blocks
//! across a restart gives them back to it.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::{BTreeMap, BTreeSet};
  use std::sync::{Arc, Mutex};

  use alloy_eips::eip4895::Withdrawal;
  use pactbox_chainweb_evm::{
    Address, B256, BlockNumberOrTag, Bytes, EngineError, EvmHeader, EvmPayload, ExecutionEngine, ExecutionPayloadData,
    ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId,
    PayloadStatus, PayloadStatusEnum, RpcLog, beacon_block_root, evm_timestamp, requests_hash, reward_withdrawal,
    transactions_root, withdrawals_root,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHeader, Cut, Versions, child_fields, genesis_header};
  use pactbox_chainweb_node::{ChainProvider, Follower, Node, NodeConfig, NodeError, PayloadProviders, Start};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::PeerDb;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
  use pactbox_value::json::Json;

  use crate::common::{Chainweb, FakeNet};

  const EVM: ChainId = ChainId(20);
  const MINIMAL: ChainId = ChainId(25);
  const CLOCK: i64 = 1_796_513_700_000_000;

  /// An Engine API that holds the blocks it was given and follows the
  /// forkchoice it is told, as reth does; a block it is told is invalid
  /// it answers `INVALID` naming its parent, and it can be taken down.
  #[derive(Default)]
  struct State {
    /// Every EVM header the test made, by hash, standing in for the
    /// payload the engine rebuilds its header from.
    library: BTreeMap<B256, EvmHeader>,
    held: BTreeSet<B256>,
    head: B256,
    invalid: BTreeSet<B256>,
    down: bool,
  }

  #[derive(Clone, Default)]
  struct Engine(Arc<Mutex<State>>);

  impl Engine {
    fn new(genesis: &EvmHeader) -> Self {
      let engine = Self::default();
      {
        let mut s = engine.0.lock().expect("a lock");
        s.library.insert(genesis.block_hash(), genesis.clone());
        s.held.insert(genesis.block_hash());
        s.head = genesis.block_hash();
      }
      engine
    }

    /// The same engine having lost every block above `keep`, as one
    /// stopped before persisting them.
    fn truncated(&self, keep: &EvmHeader) -> Self {
      let s = self.0.lock().expect("a lock");
      let mut held = BTreeSet::new();
      let mut at = Some(keep.clone());
      while let Some(h) = at {
        held.insert(h.block_hash());
        at = s.library.get(&h.parent_hash).cloned();
      }
      Self(Arc::new(Mutex::new(State {
        library: s.library.clone(),
        held,
        head: keep.block_hash(),
        invalid: BTreeSet::new(),
        down: false,
      })))
    }

    fn learn(&self, header: &EvmHeader) {
      self
        .0
        .lock()
        .expect("a lock")
        .library
        .insert(header.block_hash(), header.clone());
    }

    fn head(&self) -> B256 {
      self.0.lock().expect("a lock").head
    }

    fn set_down(&self, down: bool) {
      self.0.lock().expect("a lock").down = down;
    }

    fn up(&self) -> Result<std::sync::MutexGuard<'_, State>, EngineError> {
      let s = self.0.lock().expect("a lock");
      if s.down {
        return Err(EngineError::Transport("connection refused".to_owned()));
      }
      Ok(s)
    }
  }

  impl ExecutionEngine for Engine {
    fn chain_id(&self) -> Result<u64, EngineError> {
      Ok(1789)
    }

    fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
      let s = self.up()?;
      let mut at = s.library.get(&s.head).cloned();
      let BlockNumberOrTag::Number(n) = block else {
        return Ok(at);
      };
      while let Some(h) = at.take() {
        if h.number == n {
          return Ok(Some(h));
        }
        at = s.library.get(&h.parent_hash).cloned();
      }
      Ok(None)
    }

    fn syncing(&self) -> Result<bool, EngineError> {
      self.up().map(|_| false)
    }

    fn logs(&self, _block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
      Ok(Vec::new())
    }

    fn forkchoice_updated_v3(
      &self,
      state: ForkchoiceState,
      _attributes: Option<PayloadAttributes>,
    ) -> Result<ForkchoiceUpdated, EngineError> {
      let mut s = self.up()?;
      if !s.held.contains(&state.head_block_hash) {
        return Ok(ForkchoiceUpdated {
          payload_status: PayloadStatus::new(PayloadStatusEnum::Syncing, None),
          payload_id: None,
        });
      }
      s.head = state.head_block_hash;
      Ok(ForkchoiceUpdated {
        payload_status: PayloadStatus::new(PayloadStatusEnum::Valid, Some(state.head_block_hash)),
        payload_id: None,
      })
    }

    fn new_payload_v4(
      &self,
      payload: ExecutionPayloadV3,
      _versioned_hashes: Vec<B256>,
      _parent_beacon_block_root: B256,
      _execution_requests: Vec<Bytes>,
    ) -> Result<PayloadStatus, EngineError> {
      let mut s = self.up()?;
      let v1 = &payload.payload_inner.payload_inner;
      if s.invalid.contains(&v1.block_hash) {
        return Ok(PayloadStatus::new(
          PayloadStatusEnum::Invalid {
            validation_error: "invalid block".to_owned(),
          },
          Some(v1.parent_hash),
        ));
      }
      if !s.held.contains(&v1.parent_hash) || !s.library.contains_key(&v1.block_hash) {
        return Ok(PayloadStatus::new(PayloadStatusEnum::Syncing, None));
      }
      s.held.insert(v1.block_hash);
      Ok(PayloadStatus::new(PayloadStatusEnum::Valid, Some(v1.block_hash)))
    }

    fn get_payload_v4(&self, _id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
      Err(EngineError::Rpc {
        code: EngineError::UNKNOWN_PAYLOAD,
        message: "unknown payload".to_owned(),
      })
    }
  }

  /// The headers of one height on every chain, each block's EVM payload
  /// on chain 20 and Minimal payload on the Minimal chains.
  #[derive(Clone)]
  struct Level {
    headers: BTreeMap<ChainId, BlockHeader>,
    evm: EvmPayload,
    minimal: BTreeMap<ChainId, MinimalPayload>,
  }

  impl Level {
    fn cut(&self, version: &ChainwebVersion) -> Cut {
      Cut::new(&Versions::new(vec![version.clone()]), self.headers.clone()).expect("a cut")
    }

    fn at(&self, chain: ChainId) -> &BlockHeader {
      &self.headers[&chain]
    }
  }

  struct World {
    version: ChainwebVersion,
    genesis: Level,
  }

  impl World {
    fn new() -> Self {
      let version = ChainwebVersion::evm_development();
      let headers = version
        .graph
        .chains()
        .map(|c| {
          let pin = genesis_payload_hash(&version, c).expect("a pin");
          (c, genesis_header(&version, c, pin).expect("a genesis header"))
        })
        .collect();
      let eth = Json::parse(
        &std::fs::read_to_string(pactbox_chainweb_fixtures::path("evm-development/eth.json")).expect("eth.json"),
      )
      .expect("JSON");
      let block0 = eth
        .get("chains")
        .and_then(|c| c.get("20"))
        .and_then(|c| c.get("blocks"))
        .and_then(Json::as_array)
        .and_then(|b| b.first())
        .expect("block 0");
      let evm = EvmPayload::header_only(EvmHeader::from_json(&block0.to_text()).expect("a genesis EVM header"));
      Self {
        genesis: Level {
          headers,
          evm,
          minimal: BTreeMap::new(),
        },
        version,
      }
    }

    fn reward(&self, height: u64) -> u64 {
      miner_reward(height, self.version.graph.order()).0
    }

    /// The level above `parent`, its blocks told apart from their
    /// siblings by `nonce` and its EVM block paying `miner`.
    fn next(&self, parent: &Level, nonce: u64, miner: Address) -> Level {
      let height = parent.at(EVM).height() + 1;
      let reward = self.reward(height);
      let evm = evm_child(&parent.evm.header, parent.at(EVM), miner, reward);
      let mut minimal = BTreeMap::new();
      let mut headers = BTreeMap::new();
      for (&c, p) in &parent.headers {
        let payload_hash = match self.version.provider(c) {
          Some(ProviderKind::Minimal) => {
            let m = MinimalPayload {
              version: self.version.code,
              chain: c,
              height,
              reward,
              redeem_chain: ChainId(0),
              redeem_account: Vec::new(),
            };
            let hash = m.hash();
            minimal.insert(c, m);
            hash
          },
          _ if c == EVM => evm.payload_hash(),
          _ => PayloadHash([0; 32]),
        };
        let adjacents: Vec<&BlockHeader> = self
          .version
          .graph
          .adjacent(c)
          .iter()
          .map(|a| &parent.headers[a])
          .collect();
        let after = adjacents
          .iter()
          .map(|a| a.creation_time())
          .fold(p.creation_time(), i64::max);
        let fields = child_fields(
          &self.version,
          p,
          &adjacents,
          payload_hash,
          after + 30_000_000,
          nonce,
          p.fork_number(),
        )
        .expect("a child");
        headers.insert(c, BlockHeader::new(fields));
      }
      Level { headers, evm, minimal }
    }

    /// `n` levels above `from`.
    fn levels(&self, from: &Level, n: usize, nonce: u64, miner: Address) -> Vec<Level> {
      let mut out: Vec<Level> = Vec::with_capacity(n);
      for _ in 0..n {
        let next = self.next(out.last().unwrap_or(from), nonce, miner);
        out.push(next);
      }
      out
    }
  }

  /// The EVM block on `parent_evm` the Chainweb block on `cw_parent`
  /// carries, paying `miner`.
  fn evm_child(parent_evm: &EvmHeader, cw_parent: &BlockHeader, miner: Address, reward: u64) -> EvmPayload {
    let height = cw_parent.height() + 1;
    let withdrawals: Vec<Withdrawal> = vec![reward_withdrawal(height, miner, reward)];
    let transactions: Vec<Bytes> = Vec::new();
    let header = EvmHeader {
      parent_hash: parent_evm.block_hash(),
      beneficiary: miner,
      transactions_root: transactions_root(&transactions),
      number: height,
      gas_used: 0,
      timestamp: evm_timestamp(parent_evm.timestamp, cw_parent.creation_time()),
      withdrawals_root: withdrawals_root(&withdrawals),
      parent_beacon_block_root: beacon_block_root(cw_parent.hash()),
      requests_hash: requests_hash(&[]),
      ..parent_evm.clone()
    };
    EvmPayload {
      header,
      data: Some(ExecutionPayloadData {
        transactions,
        withdrawals,
        expected_blob_versioned_hashes: Vec::new(),
        execution_requests: Vec::new(),
      }),
    }
  }

  fn miner(byte: u8) -> Address {
    Address::repeat_byte(byte)
  }

  /// Stores `levels`' headers and their payloads as candidates, as the
  /// follower does, and teaches the engine their EVM headers.
  fn stored(store: &Store, engine: &Engine, levels: &[Level]) {
    for level in levels {
      engine.learn(&level.evm.header);
      store
        .insert_evm_candidate(&level.evm.payload_hash(), &level.evm.encode_rlp())
        .expect("a candidate");
      for m in level.minimal.values() {
        store.insert_minimal_candidate(m).expect("a candidate");
      }
      for h in level.headers.values() {
        store.insert_header(h).expect("a header");
      }
    }
  }

  fn open(store: &Store, engine: &Engine) -> Node {
    // The peer here serves Minimal and EVM payloads only, so the node runs
    // no Pact provider and follows the Pact chains header-only.
    let mut providers = PayloadProviders {
      pact: Some(BTreeMap::new()),
      ..PayloadProviders::default()
    };
    providers.engines.insert(EVM, Arc::new(engine.clone()));
    let config = NodeConfig {
      payload_providers: providers,
      ..NodeConfig::default()
    };
    Node::open_with(store.clone(), Box::new(|| CLOCK), config).expect("the node")
  }

  fn started(world: &World) -> (Store, Engine, Node) {
    let store = Store::in_memory(world.version.clone()).expect("a store");
    let engine = Engine::new(&world.genesis.evm.header);
    let node = open(&store, &engine);
    node.start_from_genesis().expect("genesis");
    assert_eq!(node.provider(EVM), ChainProvider::Evm);
    (store, engine, node)
  }

  fn braids(world: &World, node: &Node) {
    Cut::new(&Versions::new(vec![world.version.clone()]), node.cut()).expect("the served cut braids");
  }

  /// An engine that does not answer refuses nothing and leaves the chain
  /// where it was, the others moving on and the served cut braiding; once
  /// it answers, the same cut is reached.
  #[test]
  fn an_engine_that_fails_refuses_nothing_and_the_chain_recovers() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let levels = world.levels(&world.genesis, 3, 0, miner(1));
    stored(&store, &engine, &levels);
    let cut = levels[2].cut(&world.version);

    engine.set_down(true);
    let advanced = node.advance(&cut);
    assert!(
      matches!(&advanced[&EVM], Err(NodeError::Provider { chain, .. }) if *chain == EVM),
      "{:?}",
      advanced[&EVM]
    );
    advanced[&MINIMAL].as_ref().expect("the Minimal chain moves on");
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(world.genesis.at(EVM)));
    assert_eq!(store.refused().expect("refused"), BTreeSet::new());
    braids(&world, &node);
    assert_eq!(node.cut()[&EVM], *world.genesis.at(EVM));

    engine.set_down(false);
    let advanced = node.advance(&cut);
    assert_eq!(advanced[&EVM].as_ref().expect("synced").executed, 3);
    assert_eq!(node.cut(), cut.headers().clone());
    assert_eq!(engine.head(), levels[2].evm.block_hash());
  }

  /// The engine proving the second of three blocks invalid refuses that
  /// block alone: the first joins the branch, and the cut the node serves
  /// braids around the chain left behind.
  #[test]
  fn a_block_proven_invalid_is_the_only_one_refused() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let levels = world.levels(&world.genesis, 3, 0, miner(1));
    stored(&store, &engine, &levels);
    engine
      .0
      .lock()
      .expect("a lock")
      .invalid
      .insert(levels[1].evm.block_hash());
    let cut = levels[2].cut(&world.version);

    let advanced = node.advance(&cut);
    match &advanced[&EVM] {
      Err(NodeError::Invalid { header, .. }) => assert_eq!(**header, *levels[1].at(EVM)),
      other => panic!("{other:?}"),
    }
    assert_eq!(
      store.refused().expect("refused"),
      BTreeSet::from([levels[1].at(EVM).hash()])
    );
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[0].at(EVM)));
    assert_eq!(engine.head(), levels[0].evm.block_hash());
    braids(&world, &node);
    assert!(matches!(
      &node.advance(&cut)[&EVM],
      Err(NodeError::RefusedBefore(h)) if *h == levels[1].at(EVM).hash()
    ));
  }

  /// A provider that does not hold the base of the fork it is handed
  /// stays where it is; the node does not move the branch past what the
  /// provider reached, and resolves the fork again from the provider's
  /// own state when it can.
  #[test]
  fn a_provider_short_of_the_fork_does_not_move_the_branch() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let levels = world.levels(&world.genesis, 2, 0, miner(1));
    stored(&store, &engine, &levels[1..]);
    for h in levels[0].headers.values() {
      store.insert_header(h).expect("a header");
    }
    for m in levels[0].minimal.values() {
      store.insert_minimal_candidate(m).expect("a candidate");
    }
    engine.learn(&levels[0].evm.header);
    // The branch claims the first block, which the provider never saw and
    // whose payload is nowhere.
    store
      .replace_synced(EVM, 0, std::slice::from_ref(levels[0].at(EVM)))
      .expect("synced");
    let cut = levels[1].cut(&world.version);

    let advanced = node.advance(&cut);
    assert!(
      matches!(&advanced[&EVM], Err(NodeError::Provider { .. })),
      "{:?}",
      advanced[&EVM]
    );
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[0].at(EVM)));
    assert_eq!(store.refused().expect("refused"), BTreeSet::new());
    assert_eq!(engine.head(), world.genesis.evm.block_hash());

    // With the payload at hand, the fork is resolved from genesis, where
    // the provider stands.
    store
      .insert_evm_candidate(&levels[0].evm.payload_hash(), &levels[0].evm.encode_rlp())
      .expect("a candidate");
    let advanced = node.advance(&cut);
    advanced[&EVM].as_ref().expect("resolved from the provider's state");
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[1].at(EVM)));
    assert_eq!(engine.head(), levels[1].evm.block_hash());
  }

  /// A node whose engine lost the blocks above the first across a restart
  /// gives them back to it from the store before it follows on; one that
  /// cannot takes the branch back to what the engine holds.
  #[test]
  fn a_restart_with_the_engine_behind_reconciles_the_two() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let levels = world.levels(&world.genesis, 4, 0, miner(1));
    stored(&store, &engine, &levels[..3]);
    for (_, r) in node.advance(&levels[2].cut(&world.version)) {
      r.expect("synced");
    }
    drop(node);

    let behind = engine.truncated(&levels[0].evm.header);
    let node = open(&store, &behind);
    assert_eq!(behind.head(), levels[2].evm.block_hash());
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[2].at(EVM)));
    stored(&store, &behind, &levels[3..]);
    let advanced = node.advance(&levels[3].cut(&world.version));
    assert_eq!(advanced[&EVM].as_ref().expect("synced").executed, 1);
    assert_eq!(behind.head(), levels[3].evm.block_hash());
    drop(node);

    let lost = behind.truncated(&levels[0].evm.header);
    lost
      .0
      .lock()
      .expect("a lock")
      .invalid
      .insert(levels[2].evm.block_hash());
    let node = open(&store, &lost);
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[0].at(EVM)));
    assert_eq!(lost.head(), levels[0].evm.block_hash());
    assert_eq!(store.refused().expect("refused"), BTreeSet::new());
    braids(&world, &node);
  }

  /// A cut on another branch moves a Minimal and an EVM chain onto it,
  /// the engine following.
  #[test]
  fn a_reorganisation_moves_minimal_and_evm_chains() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let a = world.levels(&world.genesis, 3, 0, miner(1));
    let b = world.levels(&a[0], 2, 7, miner(2));
    stored(&store, &engine, &a);
    stored(&store, &engine, &b);
    for (_, r) in node.advance(&a[2].cut(&world.version)) {
      r.expect("synced");
    }
    let advanced = node.advance(&b[1].cut(&world.version));
    for chain in [EVM, MINIMAL] {
      let moved = advanced[&chain].as_ref().expect("reorganised");
      assert_eq!((moved.executed, moved.rewound), (2, 2), "chain {chain}");
      assert_eq!(store.tip(chain).expect("a tip").as_ref(), Some(b[1].at(chain)));
    }
    assert_eq!(engine.head(), b[1].evm.block_hash());
    assert_eq!(node.cut(), b[1].cut(&world.version).headers().clone());
  }

  /// A fork whose second block is invalid leaves the EVM chain, and its
  /// engine, on the branch it held, refusing that block alone, while the
  /// cut the node serves braids.
  #[test]
  fn a_failed_fork_leaves_the_chain_on_its_branch() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let a = world.levels(&world.genesis, 3, 0, miner(1));
    let b = world.levels(&a[0], 2, 7, miner(2));
    stored(&store, &engine, &a);
    stored(&store, &engine, &b);
    for (_, r) in node.advance(&a[2].cut(&world.version)) {
      r.expect("synced");
    }
    engine.0.lock().expect("a lock").invalid.insert(b[1].evm.block_hash());
    let advanced = node.advance(&b[1].cut(&world.version));
    match &advanced[&EVM] {
      Err(NodeError::Invalid { header, .. }) => assert_eq!(**header, *b[1].at(EVM)),
      other => panic!("{other:?}"),
    }
    assert_eq!(store.refused().expect("refused"), BTreeSet::from([b[1].at(EVM).hash()]));
    assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(a[2].at(EVM)));
    assert_eq!(engine.head(), a[2].evm.block_hash());
    braids(&world, &node);
    let served = &node.cut()[&EVM];
    assert_eq!(
      store.on_branch(EVM, served.height()).expect("read").as_ref(),
      Some(served)
    );
  }

  /// A peer that sends an EVM body other than the one the header commits
  /// to (altered transactions, a blob hash no transaction carries, or no
  /// body at all for an engine that cannot fetch one) is a failing peer:
  /// nothing of it is kept and the block is not refused. The right body
  /// from another peer is then taken and the block runs.
  #[test]
  fn a_poisoned_evm_body_is_the_peers_fault_not_the_blocks() {
    let world = World::new();
    let levels = world.levels(&world.genesis, 1, 0, miner(1));
    let good = levels[0].evm.clone();
    let mut altered = good.clone();
    if let Some(d) = altered.data.as_mut() {
      d.transactions.push(Bytes::from_static(&[0x02, 0xc0]));
    }
    let mut blob = good.clone();
    if let Some(d) = blob.data.as_mut() {
      d.expected_blob_versioned_hashes.push(B256::repeat_byte(1));
    }
    let stripped = EvmPayload {
      data: None,
      ..good.clone()
    };
    for poisoned in [altered, blob, stripped] {
      let (store, engine, node) = started(&world);
      engine.learn(&good.header);
      let peer_with = |payload: &EvmPayload| {
        let mut headers: BTreeMap<_, _> = world.genesis.headers.values().map(|h| (h.hash(), h.clone())).collect();
        headers.extend(levels[0].headers.values().map(|h| (h.hash(), h.clone())));
        let mut net = FakeNet::default();
        let (peer, _, _) = net.add(
          "peer.example.com",
          Chainweb {
            instance: world.version.name.clone(),
            headers,
            minimal: levels[0].minimal.values().map(|m| (m.hash(), m.clone())).collect(),
            evm: BTreeMap::from([(payload.payload_hash(), payload.clone())]),
            tip: levels[0].headers.iter().map(|(c, h)| (*c, h.hash())).collect(),
            ..Chainweb::default()
          },
        );
        (net, peer)
      };

      let (net, peer) = peer_with(&poisoned);
      let mut follower = Follower::start(
        &store,
        net,
        PeerDb::of(&world.version, [peer]),
        Start::Stored,
        node.providers().kinds(),
      )
      .expect("the stored cut");
      let round = follower.round(None).expect("the peer answers");
      assert!(round.from.is_none(), "{round:?}");
      assert!(round.refused.iter().any(|r| r.contains("payload")), "{round:?}");
      assert_eq!(store.evm_candidate(&good.payload_hash()).expect("read"), None);
      assert_eq!(store.refused().expect("refused"), BTreeSet::new());

      let (net, peer) = peer_with(&good);
      let mut follower = Follower::start(
        &store,
        net,
        PeerDb::of(&world.version, [peer]),
        Start::Stored,
        node.providers().kinds(),
      )
      .expect("the stored cut");
      let round = follower.round(None).expect("the peer answers");
      assert!(round.from.is_some(), "{round:?}");
      for (chain, r) in node.advance(follower.cut()) {
        r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
      }
      assert_eq!(store.tip(EVM).expect("a tip").as_ref(), Some(levels[0].at(EVM)));
      assert_eq!(engine.head(), good.block_hash());
    }
  }

  /// A Minimal payload fetched from a peer is not served until its
  /// provider has validated it.
  #[test]
  fn minimal_payloads_are_served_once_validated() {
    let world = World::new();
    let (store, engine, node) = started(&world);
    let levels = world.levels(&world.genesis, 1, 0, miner(1));
    stored(&store, &engine, &levels);
    let payload = &levels[0].minimal[&MINIMAL];
    assert_eq!(store.minimal_payload(&payload.hash()).expect("read"), None);
    assert_eq!(
      store.minimal_candidate(&payload.hash()).expect("read").as_ref(),
      Some(payload)
    );
    for (_, r) in node.advance(&levels[0].cut(&world.version)) {
      r.expect("synced");
    }
    assert_eq!(
      store.minimal_payload(&payload.hash()).expect("read").as_ref(),
      Some(payload)
    );
  }
}

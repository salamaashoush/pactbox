//! The node when something goes wrong: a block Pact refuses takes the
//! followed cut back and its branch out, and a command that runs out of
//! time in a block being built is undone and badlisted. And a pushed cut
//! whose headers and payloads come attached: they are taken without asking
//! the peer, and the payloads, which come without outputs, get them when
//! their blocks run.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::time::Duration;

  use pactbox_api::LocalOptions;
  use pactbox_api::{Command, PactResult};
  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, Versions, child_fields, genesis_header};
  use pactbox_chainweb_node::{
    ChainProvider, Follower, Node, NodeConfig, NodeError, PactChainConfig, PayloadProviders, Start,
  };
  use pactbox_chainweb_payload::{BlockOutputs, PayloadHash, PayloadWithOutputs};
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::PeerDb;
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base16;
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{LocalResult, Network, NetworkConfig, Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::PactValue;

  use crate::common::{Chainweb, FakeNet};

  fn pair() -> ChainwebVersion {
    ChainwebVersion::development_with(ChainGraph::pair())
  }

  fn network() -> Network {
    Network::new(NetworkConfig {
      version: pair(),
      ..NetworkConfig::development()
    })
    .expect("genesis runs")
  }

  /// A signed transfer from the first development account on chain 0.
  fn transfer_command(net: &Network, amount: &str) -> Command {
    let [from, to, ..] = ACCOUNTS;
    let secret: [u8; 32] = decode_base16(from.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let s = |t: &str| PactValue::String(t.into());
    let decimal = PactValue::Decimal(Decimal::parse(amount).expect("decimal"));
    let tx = Tx::exec(format!("(coin.transfer \"{}\" \"{}\" {amount})", from.name, to.name))
      .sender(from.name)
      .signed_by(
        from.public_key,
        secret,
        vec![
          cap("coin.TRANSFER", vec![s(from.name), s(to.name), decimal]).expect("cap"),
          cap("coin.GAS", Vec::new()).expect("cap"),
        ],
      );
    let created = net.now() / 1_000_000 - 60;
    tx.command(&tx.payload("development", ChainId(0), created, amount))
  }

  fn balance(node: &mut Node, net: &mut Network) -> String {
    let [from, ..] = ACCOUNTS;
    let tx = Tx::exec(format!("(coin.get-balance \"{}\")", from.name)).sender(from.name);
    let command = net.command(ChainId(0), &tx).expect("a command");
    let options = LocalOptions {
      skip_signatures: true,
      ..LocalOptions::default()
    };
    match node.local(ChainId(0), &command, options) {
      Ok(LocalResult::Legacy(r)) => pactbox_value::json::Json::parse(&r.to_json())
        .and_then(|j| j.get("result").map(pactbox_value::json::Json::to_text))
        .expect("a result"),
      other => panic!("{other:?}"),
    }
  }

  fn node(net: &Network, tx_time_limit: Option<Duration>) -> Node {
    let now = net.now();
    let store = Store::in_memory(pair()).expect("a store");
    let config = NodeConfig {
      tx_time_limit,
      ..NodeConfig::default()
    };
    let node = Node::open_with(store, Box::new(move || now), config).expect("the node");
    node.start_from_genesis().expect("genesis runs");
    node
  }

  /// With a local timeout, a `/local` call still running when it passes
  /// answers chainweb-node's `LocalTimeout`: the interrupt stops Pact at
  /// its next gas charge. A call within the limit, or with no limit,
  /// answers as before.
  /// What a follower with no node behind it runs: every chain's payloads
  /// verified against their headers and kept, not executed.
  fn verifying(version: &ChainwebVersion) -> BTreeMap<ChainId, ChainProvider> {
    version.graph.chains().map(|c| (c, ChainProvider::Verified)).collect()
  }

  #[test]
  fn a_local_call_out_of_time_answers_timed_out() {
    let mut net = network();
    let [from, ..] = ACCOUNTS;
    let tx = Tx::exec("(fold (+) 0 (enumerate 1 200000))")
      .sender(from.name)
      .gas_limit(10_000_000);
    let command = net.command(ChainId(0), &tx).expect("a command");
    let options = LocalOptions {
      skip_signatures: true,
      ..LocalOptions::default()
    };
    let local = |local_timeout| {
      let now = net.now();
      let config = NodeConfig {
        local_timeout,
        ..NodeConfig::default()
      };
      let node = Node::open_with(
        Store::in_memory(pair()).expect("a store"),
        Box::new(move || now),
        config,
      )
      .expect("the node");
      node.start_from_genesis().expect("genesis runs");
      let started = std::time::Instant::now();
      let result = node.local(ChainId(0), &command, options).expect("an answer");
      (result, started.elapsed())
    };
    let (unlimited, took) = local(None);
    match unlimited {
      LocalResult::Legacy(r) => assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result),
      other => panic!("{other:?}"),
    }
    assert!(matches!(
      local(Some(took * 20 + Duration::from_secs(2))).0,
      LocalResult::Legacy(_)
    ));
    let (stopped, stopped_after) = local(Some(took / 10));
    assert!(matches!(stopped, LocalResult::Timeout), "{stopped:?}");
    assert!(stopped_after < took, "{stopped_after:?} against {took:?}");
    assert!(matches!(local(Some(Duration::ZERO)).0, LocalResult::Timeout));
  }

  #[test]
  fn a_command_out_of_time_is_undone_left_out_and_badlisted() {
    let mut net = network();
    let command = transfer_command(&net, "1.0");
    let key = command.hash;
    let miner = net.miner().clone();

    let patient = node(&net, None);
    patient
      .submit(ChainId(0), std::slice::from_ref(&command))
      .expect("taken");
    let (_, built) = patient.new_block(ChainId(0), &miner, &[]).expect("a block");
    assert_eq!(built.commands.len(), 1);
    assert_eq!(built.timed_out, None);

    let mut hasty = node(&net, Some(Duration::ZERO));
    let before = balance(&mut hasty, &mut net);
    hasty.submit(ChainId(0), &[command]).expect("taken");
    let (_, built) = hasty.new_block(ChainId(0), &miner, &[]).expect("a block");
    assert_eq!(built.commands.len(), 0);
    assert_eq!(built.timed_out, Some(key));
    assert_eq!(built.invalid, vec![key]);
    assert_eq!(built.payload.outputs.outputs.len(), 0);
    assert_eq!(hasty.pending(ChainId(0)).expect("chain 0"), Vec::new());
    let badlisted = hasty.poll(ChainId(0), &key, 0).expect("the store").expect("badlisted");
    assert!(matches!(badlisted.result, PactResult::Failure(_)));
    assert_eq!(balance(&mut hasty, &mut net), before);
  }

  #[test]
  fn a_block_pact_refuses_is_reported_with_its_hash() {
    let mut net = network();
    net.mine().expect("mined");
    net.mine().expect("mined");
    let version = pair();
    let versions = Versions::new(vec![version.clone()]);
    let node = node(&net, None);
    let mut heads = BTreeMap::new();
    for chain in net.chains() {
      for block in chain.blocks().iter().skip(1) {
        let payload = PayloadWithOutputs::new(block.transactions.clone(), block.outputs.clone());
        node.store().insert_block(&block.header, &payload).expect("stored");
      }
      heads.insert(chain.id(), chain.head().header.clone());
    }
    // Chain 0's head again, with outputs that are not what its
    // transactions give: a consistent header and payload Pact refuses.
    let top = &net.chains()[0].head();
    let forged = PayloadWithOutputs::new(
      top.transactions.clone(),
      BlockOutputs {
        coinbase: b"{}".to_vec(),
        outputs: top.outputs.outputs.clone(),
      },
    );
    let mut fields = top.header.fields().clone();
    fields.payload_hash = forged.payload.hash;
    let bad = BlockHeader::new(fields);
    node.store().insert_block(&bad, &forged).expect("stored");
    heads.insert(ChainId(0), bad.clone());
    let cut = Cut::new(&versions, heads).expect("a cut");
    let advanced = node.advance(&cut);
    match &advanced[&ChainId(0)] {
      Err(e @ NodeError::Refused { header, .. }) => {
        assert_eq!(header.hash(), bad.hash());
        assert!(e.to_string().contains("refused"), "{e}");
      },
      other => panic!("{other:?}"),
    }
    assert!(advanced[&ChainId(1)].is_ok());
    let (head, _) = node.store().head(ChainId(0)).expect("the store").expect("a head");
    assert_eq!(head.hash(), bad.parent());
    // Not run again.
    match &node.advance(&cut)[&ChainId(0)] {
      Err(NodeError::RefusedBefore(hash)) => assert_eq!(*hash, bad.hash()),
      other => panic!("{other:?}"),
    }
  }

  /// `rounds` empty blocks on every chain above `cut`.
  fn grow(
    v: &ChainwebVersion,
    headers: &mut BTreeMap<BlockHash, BlockHeader>,
    mut cut: BTreeMap<ChainId, BlockHeader>,
    rounds: u64,
  ) -> BTreeMap<ChainId, BlockHeader> {
    for _ in 0..rounds {
      let time = cut.values().map(BlockHeader::creation_time).max().expect("a cut") + 30_000_000;
      let mut next = BTreeMap::new();
      for (&chain, parent) in &cut {
        let adjacents: Vec<&BlockHeader> = v.graph.adjacent(chain).iter().map(|a| &cut[a]).collect();
        let fields =
          child_fields(v, parent, &adjacents, parent.payload_hash(), time, 0, v.fork_number).expect("fields");
        let header = BlockHeader::new(fields);
        headers.insert(header.hash(), header.clone());
        next.insert(chain, header);
      }
      cut = next;
    }
    cut
  }

  #[test]
  fn a_refused_block_takes_the_cut_back_and_its_branch_is_not_followed_again() {
    let v = pair();
    let versions = Versions::new(vec![v.clone()]);
    let mut payloads: BTreeMap<PayloadHash, PayloadWithOutputs> = BTreeMap::new();
    let mut genesis = BTreeMap::new();
    for c in v.graph.chains() {
      let p = genesis_payload(&v, c).expect("recorded").expect("valid");
      genesis.insert(c, genesis_header(&v, c, p.payload.hash).expect("a genesis header"));
      payloads.insert(p.payload.hash, p);
    }
    let mut headers = BTreeMap::new();
    let tip = grow(&v, &mut headers, genesis.clone(), 4);
    let mut all = headers.clone();
    for g in genesis.values() {
      all.insert(g.hash(), g.clone());
    }
    let web = Chainweb {
      instance: v.name.clone(),
      headers: all,
      payloads,
      tip: tip.iter().map(|(c, h)| (*c, h.hash())).collect(),
      ..Chainweb::default()
    };
    let mut net = FakeNet::default();
    let (peer, _, counts) = net.add("bad.example.com", web);
    let store = Store::in_memory(v.clone()).expect("a store");
    let mut f =
      Follower::start(&store, net, PeerDb::of(&v, [peer.clone()]), Start::At(1), verifying(&v)).expect("a root cut");
    while f.round(None).expect("the peer answers").from.is_some() {}
    assert_eq!(f.cut().headers(), &tip);

    // Pact refuses chain 0's block at height 3.
    let bad = headers
      .values()
      .find(|h| h.chain() == ChainId(0) && h.height() == 3)
      .expect("the block")
      .clone();
    f.refuse(bad.hash()).expect("taken back");
    let cut = f.cut().clone();
    assert_eq!(cut.get(ChainId(0)).map(BlockHeader::hash), Some(bad.parent()));
    assert_eq!(cut.get(ChainId(1)).map(BlockHeader::height), Some(3));
    assert!(Cut::new(&versions, cut.headers().clone()).is_ok(), "the cut braids");
    assert_eq!(store.stored_cut().expect("the store"), Some(cut.clone()));

    // The peer's cut holds the refused block's descendants: not taken.
    let asked = counts.lock().expect("a lock").cut;
    let round = f.round(None).expect("the peer answers");
    assert_eq!(round.from, None);
    assert!(
      round.refused.iter().any(|r| r.contains("a block Pact refused")),
      "{round:?}"
    );
    assert_eq!(f.cut(), &cut);
    assert!(counts.lock().expect("a lock").cut > asked);
    let failures = f.peers().lock().get(&peer.address).map(|e| e.failures);
    assert!(failures.is_some_and(|n| n >= 2), "{failures:?}");
  }

  #[test]
  fn a_pushed_cut_brings_its_headers_and_payloads() {
    let mut net = network();
    let command = transfer_command(&net, "1.0");
    net.submit(ChainId(0), &command).expect("taken");
    net.mine().expect("mined");
    let v = pair();
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-pushed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::open(&dir, v.clone()).expect("a store");
    let mut web = Chainweb {
      instance: v.name.clone(),
      ..Chainweb::default()
    };
    let mut tips = BTreeMap::new();
    for chain in net.chains() {
      let blocks = chain.blocks();
      let (below, top) = blocks.split_at(blocks.len() - 1);
      for b in below {
        let payload = PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone());
        if b.header.height() > 0 {
          store.insert_block(&b.header, &payload).expect("stored");
        }
        web.payloads.insert(payload.payload.hash, payload);
        web.headers.insert(b.header.hash(), b.header.clone());
      }
      web.tip.insert(chain.id(), below[below.len() - 1].header.hash());
      tips.insert(chain.id(), top[0].clone());
    }
    let height = tips[&ChainId(0)].header.height() - 1;
    let mut fake = FakeNet::default();
    let (peer, _, counts) = fake.add("pusher.example.com", web);
    let mut f = Follower::start(
      &store,
      fake,
      PeerDb::of(&v, [peer.clone()]),
      Start::At(height),
      PayloadProviders::default()
        .resolve(&v, &PactChainConfig::default())
        .kinds(),
    )
    .expect("a root cut");
    let now = net.now();
    let node = Node::open(store.clone(), Box::new(move || now)).expect("the node");
    node.start_from_genesis().expect("genesis runs");
    let asked = |c: &std::sync::Mutex<crate::common::Counts>| {
      let c = c.lock().expect("a lock");
      (c.branch, c.payloads)
    };
    let before = asked(&counts);
    let mut pushed = pactbox_chainweb_sync::CutHashes::of(tips.values().map(|b| &b.header), &v.name, Some(peer));
    for b in tips.values() {
      let payload = PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone());
      let data = pactbox_chainweb_payload::PayloadData::parse(&payload.data_json()).expect("its data");
      pushed.headers.insert(b.header.hash(), b.header.clone());
      pushed.payloads.insert(data.payload.hash, data);
    }
    let round = f.offered(&pushed).expect("taken");
    assert!(round.from.is_some(), "{round:?}");
    assert_eq!(asked(&counts), before);
    let pushed_top = &tips[&ChainId(0)].header;
    assert!(store.payload(&pushed_top.payload_hash()).expect("the store").is_none());
    assert!(
      store
        .payload_data(&pushed_top.payload_hash())
        .expect("the store")
        .is_some()
    );
    for (chain, r) in node.advance(f.cut()) {
      r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
    }
    let (head, _) = node.store().head(ChainId(0)).expect("the store").expect("a head");
    assert_eq!(&head, pushed_top);
    let full = store
      .payload(&pushed_top.payload_hash())
      .expect("the store")
      .expect("with outputs");
    assert_eq!(full.outputs, tips[&ChainId(0)].outputs);
    let polled = node
      .poll(ChainId(0), &command.hash, 0)
      .expect("the store")
      .expect("mined");
    assert!(matches!(polled.result, PactResult::Success(_)), "{:?}", polled.result);
    drop(node);
    drop(f);
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
  }

  #[test]
  fn a_refused_block_stays_refused_after_restart() {
    let mut net = network();
    net.mine().expect("mined");
    let v = pair();
    let versions = Versions::new(vec![v.clone()]);
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let bad_header = {
      let store = Store::open(&dir, v.clone()).expect("store");
      let now = net.now();
      let node = Node::open(store, Box::new(move || now)).expect("node");
      node.start_from_genesis().expect("genesis");

      let block0 = net.chain(ChainId(0)).expect("c0").block(1).expect("b1").clone();
      let block1 = net.chain(ChainId(1)).expect("c1").block(1).expect("b1").clone();
      let mut bad_outputs = block0.outputs.clone();
      bad_outputs.coinbase = br#"{"tampered":true}"#.to_vec();
      let bad_payload = PayloadWithOutputs::new(block0.transactions.clone(), bad_outputs);
      let mut fields = block0.header.fields().clone();
      fields.payload_hash = bad_payload.payload.hash;
      let bad_header = BlockHeader::new(fields);

      let good_payload1 = PayloadWithOutputs::new(block1.transactions.clone(), block1.outputs.clone());
      node.store().insert_block(&bad_header, &bad_payload).expect("stored");
      node
        .store()
        .insert_block(&block1.header, &good_payload1)
        .expect("stored");

      let cut = Cut::new(
        &versions,
        BTreeMap::from([(ChainId(0), bad_header.clone()), (ChainId(1), block1.header.clone())]),
      )
      .expect("cut");
      let results = node.advance(&cut);
      assert!(
        matches!(results.get(&ChainId(0)), Some(Err(NodeError::Refused { .. }))),
        "{results:?}"
      );
      bad_header
    };

    // Reopen from disk: the refused block is remembered immediately.
    let store = Store::open(&dir, v.clone()).expect("reopened");
    let now = net.now();
    let node = Node::open(store, Box::new(move || now)).expect("reopened node");
    let head1 = node.store().head(ChainId(1)).expect("store").expect("head1").0;
    let cut = Cut::new(
      &versions,
      BTreeMap::from([(ChainId(0), bad_header.clone()), (ChainId(1), head1)]),
    )
    .expect("cut");
    let results = node.advance(&cut);
    assert!(
      matches!(
        results.get(&ChainId(0)),
        Some(Err(NodeError::RefusedBefore(h))) if *h == bad_header.hash()
      ),
      "{results:?}"
    );
    drop(node);
    let _ = std::fs::remove_dir_all(dir);
  }

  #[test]
  fn a_failed_reorg_keeps_the_original_branch_intact() {
    let mut net_a = network();
    let tx_a = transfer_command(&net_a, "5.0");
    net_a.submit(ChainId(0), &tx_a).expect("submitted");
    net_a.mine().expect("block 1 on branch A");
    net_a.mine().expect("block 2 on branch A");

    let mut net_b = network();
    let tx_b = transfer_command(&net_b, "25.0");
    net_b.submit(ChainId(0), &tx_b).expect("submitted");
    net_b.mine().expect("block 1 on branch B");
    net_b.mine().expect("block 2 on branch B");

    let v = pair();
    let versions = Versions::new(vec![v.clone()]);
    let mut node = node(&net_a, None);

    // Advance node to branch A (height 2 on both chains).
    for chain in net_a.chains() {
      for b in chain.blocks().iter().skip(1) {
        let p = PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone());
        node.store().insert_block(&b.header, &p).expect("stored");
      }
    }
    let cut_a = Cut::new(
      &versions,
      net_a
        .chains()
        .iter()
        .map(|c| (c.id(), c.head().header.clone()))
        .collect(),
    )
    .expect("cut A");
    for (chain, r) in node.advance(&cut_a) {
      r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
    }
    let head_a = node.store().head(ChainId(0)).expect("store").expect("head A").0;
    let balance_a = balance(&mut node, &mut net_a);

    // Build a competing branch B from genesis whose block 1 is valid and block 2 is tampered.
    let b1 = net_b.chain(ChainId(0)).expect("c0").block(1).expect("b1").clone();
    let b2 = net_b.chain(ChainId(0)).expect("c0").block(2).expect("b2").clone();
    let p1 = PayloadWithOutputs::new(b1.transactions.clone(), b1.outputs.clone());
    let mut bad_outputs = b2.outputs.clone();
    bad_outputs.coinbase = br#"{"tampered":true}"#.to_vec();
    let tampered_payload = PayloadWithOutputs::new(b2.transactions.clone(), bad_outputs);
    let mut fields = b2.header.fields().clone();
    fields.payload_hash = tampered_payload.payload.hash;
    let tampered_header = BlockHeader::new(fields);

    node.store().insert_block(&b1.header, &p1).expect("stored b1");
    node
      .store()
      .insert_block(&tampered_header, &tampered_payload)
      .expect("stored bad b2");
    for b in net_b.chain(ChainId(1)).expect("c1").blocks().iter().skip(1) {
      let p = PayloadWithOutputs::new(b.transactions.clone(), b.outputs.clone());
      node.store().insert_block(&b.header, &p).expect("stored c1");
    }

    let cut_b = Cut::new(
      &versions,
      BTreeMap::from([
        (ChainId(0), tampered_header.clone()),
        (
          ChainId(1),
          net_b
            .chain(ChainId(1))
            .expect("c1")
            .block(1)
            .expect("c1 b1")
            .header
            .clone(),
        ),
      ]),
    )
    .expect("cut B");
    let results = node.advance(&cut_b);
    assert!(
      matches!(
        results.get(&ChainId(0)),
        Some(Err(NodeError::Refused { header, .. })) if header.hash() == tampered_header.hash()
      ),
      "{results:?}"
    );

    // Chain 0 must still be on branch A with identical head, branch, and Pact state.
    let (head_after, _) = node.store().head(ChainId(0)).expect("store").expect("head");
    assert_eq!(head_after, head_a);
    assert_eq!(balance(&mut node, &mut net_a), balance_a);
    assert!(
      node.poll(ChainId(0), &tx_a.hash, 0).expect("poll").is_some(),
      "branch A's transaction is still indexed"
    );
    assert!(
      node.poll(ChainId(0), &tx_b.hash, 0).expect("poll").is_none(),
      "branch B's transaction must not be indexed"
    );
  }
}

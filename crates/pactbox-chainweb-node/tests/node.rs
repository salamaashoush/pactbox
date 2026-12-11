//! The node without the network. Over chainweb-node 3.2.1's development
//! network (`pactbox-chainweb-fixtures/fixtures/development-snapshot`): chains 0
//! and 1 imported from the node's Pact databases at height 8 and the
//! other eighteen started from genesis, following in-process peers that
//! serve the node's recorded blocks, every block run with the node's
//! outputs hash, and the service API answering `/poll` and `/local` byte
//! for byte as chainweb-node answered them. Then a reorganisation: the
//! node runs one branch, the cut moves to a heavier one, and the node
//! rewinds, runs it, and takes the orphaned command back into its pool.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::path::{Path, PathBuf};

  use pactbox_api::LocalOptions;
  use pactbox_api::{Command, CommandResult, PactResult};
  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{BlockHeader, Cut, Versions, genesis_header};
  use pactbox_chainweb_node::{Advanced, Follower, Node, PactChainConfig, PayloadProviders, Running, Start};
  use pactbox_chainweb_payload::PayloadWithOutputs;
  use pactbox_chainweb_rest::AccessLog;
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{Dial, PeerDb, Recorded};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{LocalResult, Network, NetworkConfig, Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::PactValue;
  use pactbox_value::json::Json;

  use crate::common::{Chainweb, FakeNet};

  /// The block chains 0 and 1 are imported at.
  const AT: u64 = 8;

  /// A little after the recorded node's last block, in microseconds.
  const CLOCK: i64 = 1_795_721_500_000_000;

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  fn recorded() -> Recorded {
    let text = std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-snapshot/blocks.json"))
      .expect("the recorded blocks");
    Recorded::parse(&text).expect("a recording")
  }

  /// The node's Pact databases of chains 0 and 1, unpacked into `dir`
  /// under the names chainweb-node gives them.
  fn databases(dir: &Path) {
    for chain in [0, 1] {
      let compressed = std::fs::read(pactbox_chainweb_fixtures::path(&format!(
        "development-snapshot/chain-{chain}.sqlite.zst"
      )))
      .expect("the recorded database");
      let mut bytes = Vec::new();
      ruzstd::decoding::StreamingDecoder::new(compressed.as_slice())
        .expect("zstd")
        .read_to_end(&mut bytes)
        .expect("zstd");
      std::fs::write(dir.join(format!("pact-v1-chain-{chain}.sqlite")), bytes).expect("unpacked");
    }
  }

  /// A peer with the recorded network: its genesis blocks, every recorded
  /// block, and the recorded node's cut.
  fn recorded_peer(version: &ChainwebVersion, source: &Recorded) -> Chainweb {
    let mut web = Chainweb {
      instance: version.name.clone(),
      ..Chainweb::default()
    };
    for chain in version.graph.chains() {
      let payload = genesis_payload(version, chain).expect("recorded").expect("valid");
      let header = genesis_header(version, chain, payload.payload.hash).expect("a genesis header");
      web.payloads.insert(payload.payload.hash, payload);
      web.headers.insert(header.hash(), header);
    }
    for (header, payload) in source.all() {
      web.payloads.insert(payload.payload.hash, payload.clone());
      web.headers.insert(header.hash(), header.clone());
      let tip = web.tip.entry(header.chain()).or_insert(header.hash());
      if web.headers[tip].height() < header.height() {
        *tip = header.hash();
      }
    }
    web
  }

  /// A bare HTTP/1.1 exchange: the status and body.
  fn post(address: SocketAddr, path: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(address).expect("the node listens");
    write!(
      stream,
      "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
      body.len()
    )
    .expect("sent");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("a reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("a response");
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    (status, body.to_owned())
  }

  fn follow_to_the_end<D: Dial>(f: &mut Follower<'_, D>, running: &Running) -> BTreeMap<ChainId, u64> {
    let mut executed = BTreeMap::new();
    while f.round(None).expect("the peer answers").from.is_some() {
      running.advance(f.cut().clone()).expect("the node runs");
      for (chain, r) in running.progress().expect("the node runs") {
        let Advanced { executed: n, rewound } = r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
        assert_eq!(rewound, 0);
        *executed.entry(chain).or_default() += n;
      }
    }
    executed
  }

  #[test]
  fn runs_the_recorded_network_and_answers_as_its_node_did() {
    let version = ChainwebVersion::development();
    let dir = temp_dir("recorded");
    let node_databases = temp_dir("recorded-databases");
    databases(&node_databases);
    let source = recorded();
    let imported_at: Vec<BlockHeader> = [0, 1]
      .map(|c| source.header(ChainId(c), AT).cloned().expect("a recorded block"))
      .to_vec();
    let tips: BTreeMap<ChainId, BlockHeader> = {
      let web = recorded_peer(&version, &source);
      web.tip.iter().map(|(c, h)| (*c, web.headers[h].clone())).collect()
    };
    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("node.example.com", recorded_peer(&version, &source));

    let store = Store::open(&dir, version.clone()).expect("the store");
    let init = {
      let (store, node_databases) = (store.clone(), node_databases.clone());
      move || -> Result<Node, String> {
        let mut source = source;
        let node = Node::open(store, Box::new(|| CLOCK)).map_err(|e| e.to_string())?;
        let imported = node
          .import_snapshot(&node_databases, &imported_at, AT - 1, &mut source)
          .map_err(|e| e.to_string())?;
        assert_eq!(imported.len(), 2);
        let started = node.start_from_genesis().map_err(|e| e.to_string())?;
        assert_eq!(started.len(), 18);
        Ok(node)
      }
    };
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let running = Running::start(init, listener, AccessLog::Stdout).expect("the node starts");

    let mut follower = Follower::start(
      &store,
      net,
      PeerDb::of(&version, [peer]),
      Start::At(0),
      PayloadProviders::default()
        .resolve(&version, &PactChainConfig::default())
        .kinds(),
    )
    .expect("the genesis cut");
    let executed = follow_to_the_end(&mut follower, &running);
    assert_eq!(follower.cut().headers(), &tips);
    for (chain, tip) in &tips {
      let first = if chain.0 < 2 { AT } else { 0 };
      assert_eq!(
        executed.get(chain).copied(),
        Some(tip.height() - first),
        "chain {chain}"
      );
    }

    let service = Json::parse(
      &std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-snapshot/service.json")).expect("recorded"),
    )
    .expect("JSON");
    let pact =
      |chain: &Json, api: &str| format!("/chainweb/0.0/development/chain/{}/pact/api/v1/{api}", chain.to_text());
    let recorded_reply = |r: &Json| {
      let status = r
        .get("status")
        .map(Json::to_text)
        .and_then(|s| s.parse().ok())
        .expect("a status");
      (status, r.get("body").and_then(Json::as_str).expect("a body").to_owned())
    };
    let locals = service.get("local").and_then(Json::as_array).expect("local");
    let polls = service.get("poll").and_then(Json::as_array).expect("poll");
    assert_eq!((locals.len(), polls.len()), (4, 2));
    for l in locals {
      let chain = l.get("chain").expect("a chain");
      let query = l.get("query").and_then(Json::as_str).expect("a query");
      let command = l.get("command").expect("a command").to_text();
      let reply = post(running.address(), &format!("{}{query}", pact(chain, "local")), &command);
      assert_eq!(
        reply,
        recorded_reply(l),
        "/local {}",
        l.get("request").map_or_default(Json::to_text)
      );
    }
    for p in polls {
      let keys = p.get("requestKeys").expect("keys").to_text();
      let reply = post(
        running.address(),
        &pact(p.get("chain").expect("a chain"), "poll"),
        &format!("{{\"requestKeys\":{keys}}}"),
      );
      assert_eq!(reply, recorded_reply(p), "/poll {keys}");
    }
  }

  /// A reader of the node's cut while it runs a dozen blocks on each of
  /// twenty chains sees the cut before and the cut after, never one in
  /// between, as Chainweb makes a cut current only once every provider
  /// synced to it.
  #[test]
  fn the_cut_moves_only_once_every_chain_has_synced() {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let version = ChainwebVersion::development();
    let source = recorded();
    let store = Store::in_memory(version.clone()).expect("the store");
    for (header, payload) in source.all() {
      store.insert_block(header, payload).expect("stored");
    }
    let node = Arc::new(Node::open(store, Box::new(|| CLOCK)).expect("the node"));
    assert_eq!(node.start_from_genesis().expect("genesis").len(), 20);
    let tips: BTreeMap<ChainId, BlockHeader> = {
      let web = recorded_peer(&version, &source);
      web.tip.iter().map(|(c, h)| (*c, web.headers[h].clone())).collect()
    };
    let cut = Cut::new(&Versions::new(vec![version.clone()]), tips).expect("a cut");
    let before = node.cut();
    let done = Arc::new(AtomicBool::new(false));
    let reader = {
      let (node, done) = (Arc::clone(&node), Arc::clone(&done));
      std::thread::spawn(move || {
        let mut seen = BTreeSet::new();
        while !done.load(Ordering::Relaxed) {
          seen.insert(node.cut().values().map(BlockHeader::hash).collect::<Vec<_>>());
        }
        seen
      })
    };
    let advanced = node.advance(&cut);
    done.store(true, Ordering::Relaxed);
    let seen = reader.join().expect("the reader");
    for (chain, r) in &advanced {
      assert!(r.as_ref().is_ok_and(|a| a.executed > 0), "chain {chain}: {r:?}");
    }
    let after = node.cut();
    assert_ne!(before, after);
    let ends: BTreeSet<Vec<_>> = [&before, &after]
      .into_iter()
      .map(|c| c.values().map(BlockHeader::hash).collect())
      .collect();
    assert!(seen.is_subset(&ends), "{} cuts seen", seen.len());
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  /// A transfer of `amount` from the first development account to the
  /// second, on chain 0.
  fn transfer(net: &mut Network, amount: &str) -> CommandResult {
    let [from, to, ..] = ACCOUNTS;
    let decimal = PactValue::Decimal(Decimal::parse(amount).expect("decimal"));
    let r = net
      .send(
        ChainId(0),
        &Tx::exec(format!("(coin.transfer \"{}\" \"{}\" {amount})", from.name, to.name))
          .sender(from.name)
          .signed_by(
            from.public_key,
            from.secret_bytes(),
            vec![
              cap("coin.TRANSFER", vec![string(from.name), string(to.name), decimal]).expect("cap"),
              cap("coin.GAS", Vec::new()).expect("cap"),
            ],
          ),
      )
      .expect("chain 0");
    assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result);
    r
  }

  /// Every block of `net` above genesis, into `store`.
  fn store_blocks(store: &Store, net: &Network) {
    for chain in net.chains() {
      for block in chain.blocks().iter().skip(1) {
        let payload = PayloadWithOutputs::new(block.transactions.clone(), block.outputs.clone());
        store.insert_block(&block.header, &payload).expect("stored");
      }
    }
  }

  fn heads(net: &Network) -> BTreeMap<ChainId, BlockHeader> {
    net.chains().iter().map(|c| (c.id(), c.head().header.clone())).collect()
  }

  /// The recipient's balance as `/local` reads it on the node and on the
  /// network whose branch it runs.
  fn balances(node: &mut Node, net: &mut Network) -> (Json, Json) {
    let [_, to, ..] = ACCOUNTS;
    let tx = Tx::exec(format!("(coin.get-balance \"{}\")", to.name)).sender(to.name);
    let command: Command = net.command(ChainId(0), &tx).expect("a command");
    let options = LocalOptions {
      skip_signatures: true,
      ..LocalOptions::default()
    };
    let result = |r: Result<LocalResult, String>| match r {
      Ok(LocalResult::Legacy(r)) => Json::parse(&r.to_json())
        .and_then(|j| j.get("result").cloned())
        .expect("a result"),
      other => panic!("{other:?}"),
    };
    (
      result(node.local(ChainId(0), &command, options).map_err(|e| format!("{e:?}"))),
      result(net.local(ChainId(0), &command, options).map_err(|e| e.to_string())),
    )
  }

  #[test]
  fn a_heavier_branch_is_run_after_rewinding_and_its_orphans_return_to_the_pool() {
    let version = ChainwebVersion::development_with(ChainGraph::pair());
    let config = || NetworkConfig {
      version: version.clone(),
      ..NetworkConfig::development()
    };
    // Both networks start from the same genesis and part at height 1.
    let mut a = Network::new(config()).expect("genesis runs");
    let orphan = transfer(&mut a, "1.0");
    a.mine().expect("mined");
    let mut b = Network::new(config()).expect("genesis runs");
    let mined = transfer(&mut b, "2.0");
    b.mine().expect("mined");
    b.mine().expect("mined");

    let dir = temp_dir("reorg");
    let store = Store::open(&dir, version.clone()).expect("a store");
    store_blocks(&store, &a);
    store_blocks(&store, &b);
    let now = b.now();
    let mut node = Node::open(store, Box::new(move || now)).expect("the node");
    assert_eq!(node.start_from_genesis().expect("genesis runs").len(), 2);
    let versions = Versions::new(vec![version.clone()]);

    let cut_a = Cut::new(&versions, heads(&a)).expect("a cut");
    for (chain, r) in node.advance(&cut_a) {
      assert_eq!(
        r.expect("runs"),
        Advanced {
          executed: 2,
          rewound: 0
        },
        "chain {chain}"
      );
    }
    let orphan_key = orphan.req_key.hash().expect("a request key");
    let polled = node
      .poll(ChainId(0), &orphan_key, 0)
      .expect("the store")
      .expect("in a block");
    assert_eq!(
      polled.to_json(),
      a.poll(ChainId(0), &orphan_key).expect("in a block").to_json()
    );
    let (ours, theirs) = balances(&mut node, &mut a);
    assert_eq!(ours, theirs);

    // Chain 1's first block is the same on both: neither holds a command
    // and its adjacent parent is chain 0's genesis.
    let cut_b = Cut::new(&versions, heads(&b)).expect("a cut");
    let advanced = node.advance(&cut_b);
    assert_eq!(
      advanced[&ChainId(0)].as_ref().expect("runs"),
      &Advanced {
        executed: 3,
        rewound: 2
      }
    );
    assert_eq!(
      advanced[&ChainId(1)].as_ref().expect("runs"),
      &Advanced {
        executed: 2,
        rewound: 1
      }
    );
    assert_eq!(node.store().cut().expect("the store"), heads(&b));
    assert!(node.poll(ChainId(0), &orphan_key, 0).expect("the store").is_none());
    let mined_key = mined.req_key.hash().expect("a request key");
    assert_eq!(
      node
        .poll(ChainId(0), &mined_key, 0)
        .expect("the store")
        .map(|r| r.to_json()),
      b.poll(ChainId(0), &mined_key).map(|r| r.to_json())
    );
    assert_eq!(node.pending(ChainId(0)).expect("chain 0"), vec![orphan_key]);
    let (ours, theirs) = balances(&mut node, &mut b);
    assert_eq!(ours, theirs);

    // Back to the first branch, now heavier once it grows.
    a.mine().expect("mined");
    a.mine().expect("mined");
    store_blocks(node.store(), &a);
    let cut_a = Cut::new(&versions, heads(&a)).expect("a cut");
    let advanced = node.advance(&cut_a);
    assert_eq!(
      advanced[&ChainId(0)].as_ref().expect("runs"),
      &Advanced {
        executed: 4,
        rewound: 3
      }
    );
    assert_eq!(
      advanced[&ChainId(1)].as_ref().expect("runs"),
      &Advanced {
        executed: 3,
        rewound: 2
      }
    );
    assert_eq!(node.store().cut().expect("the store"), heads(&a));
    assert_eq!(node.pending(ChainId(0)).expect("chain 0"), vec![mined_key]);
    assert!(node.poll(ChainId(0), &orphan_key, 0).expect("the store").is_some());
  }
}

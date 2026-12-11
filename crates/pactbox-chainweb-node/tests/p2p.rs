//! Two nodes on the P2P network, in-process over TLS on localhost, over
//! chainweb-node 3.2.1's development network
//! (`pactbox-chainweb-fixtures/fixtures/development-snapshot`). The first runs the
//! recorded blocks to a cut below the recorded node's; the second knows
//! only the first, by its peer id, and syncs from its P2P API alone:
//! headers and payloads, and the history its snapshot import needs. Then
//! the first moves to the recorded node's cut, which reaches the second by
//! gossip, not polling: the first puts it to the second, which fetches
//! what it names. A transaction sent to the first reaches the second's
//! mempool through mempool sync, and the second's identity and peer
//! database outlive it.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::path::{Path, PathBuf};
  use std::sync::mpsc::Receiver;
  use std::time::{Duration, Instant};

  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{BlockHeader, Cut, Versions, genesis_header};
  use pactbox_chainweb_mempool::{hashes_json, parse_members};
  use pactbox_chainweb_node::{Follower, Node, P2p, P2pConfig, PactChainConfig, PayloadProviders, Running, Start};
  use pactbox_chainweb_rest::AccessLog;
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{BlockSource, CutHashes, Dial, Https, Method, NetworkId, PeerDb, Recorded, RestSource};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base16;
  use pactbox_network::genesis::ACCOUNTS;
  use pactbox_network::{Tx, cap};
  use pactbox_num::Decimal;
  use pactbox_value::PactValue;

  /// The block chains 0 and 1 are imported at.
  const AT: u64 = 8;
  /// The cut the first node runs before it moves to the recorded node's.
  const BELOW: u64 = 15;
  /// A little after the recorded node's last block, in microseconds.
  const CLOCK: i64 = 1_795_721_500_000_000;
  const PATIENCE: Duration = Duration::from_secs(60);

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-p2p-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
  }

  fn recorded() -> Recorded {
    let text = std::fs::read_to_string(pactbox_chainweb_fixtures::path("development-snapshot/blocks.json"))
      .expect("the recorded blocks");
    Recorded::parse(&text).expect("a recording")
  }

  /// The recorded node's Pact databases of chains 0 and 1, unpacked into
  /// `dir`.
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

  fn config(dir: &Path) -> P2pConfig {
    let mut config = P2pConfig::new(
      "127.0.0.1:0".parse().expect("an address"),
      Some("127.0.0.1".to_owned()),
      dir.join("p2p"),
    );
    config.mempool_poll = Duration::from_millis(500);
    config.save_every = Duration::from_millis(200);
    config
  }

  /// A node over the store in `dir`: chains 0 and 1 imported from the
  /// recorded databases with their history from `source`, the others from
  /// genesis; serving both APIs.
  fn node<S: BlockSource + Send + 'static>(
    store: Store,
    databases: &Path,
    source: S,
    p2p: P2p,
  ) -> (Running, SocketAddr) {
    let init = {
      let databases = databases.to_owned();
      move || -> Result<Node, String> {
        let mut source = source;
        let node = Node::open(store, Box::new(|| CLOCK)).map_err(|e| e.to_string())?;
        let at: Vec<BlockHeader> = [0, 1]
          .map(|c| recorded().header(ChainId(c), AT).cloned().expect("a recorded block"))
          .to_vec();
        node
          .import_snapshot(&databases, &at, AT - 1, &mut source)
          .map_err(|e| e.to_string())?;
        node.start_from_genesis().map_err(|e| e.to_string())?;
        Ok(node)
      }
    };
    let (server, network) = p2p.split().expect("TLS");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let running = Running::start_with(init, listener, AccessLog::Stdout, None, Some(server)).expect("the node starts");
    network.start(&Https::new("development")).expect("sessions start");
    let address = running.address();
    (running, address)
  }

  fn advance(running: &Running, cut: Cut) {
    running.advance(cut).expect("the node runs");
    for (chain, r) in running.progress().expect("the node runs") {
      r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
    }
  }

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

  /// Waits for a cut put to the node that names `heads`.
  fn pushed(offered: &Receiver<CutHashes>, heads: &BTreeMap<ChainId, BlockHeader>) -> CutHashes {
    let began = Instant::now();
    loop {
      let left = PATIENCE.checked_sub(began.elapsed()).expect("the cut is put in time");
      let cut = offered.recv_timeout(left).expect("a cut is put");
      if cut
        .hashes
        .iter()
        .all(|(c, (_, h))| heads.get(c).map(BlockHeader::hash) == Some(*h))
      {
        return cut;
      }
    }
  }

  /// A transfer from the first development account, signed, created a
  /// minute before the nodes' clock.
  fn transfer() -> pactbox_api::Command {
    let [sender, to, ..] = ACCOUNTS;
    let secret: [u8; 32] = decode_base16(sender.secret_key.as_bytes())
      .expect("hex")
      .try_into()
      .expect("32 bytes");
    let name = |s: &str| PactValue::String(s.into());
    let amount = PactValue::Decimal(Decimal::parse("1.0").expect("decimal"));
    let tx = Tx::exec(format!("(coin.transfer \"{}\" \"{}\" 1.0)", sender.name, to.name))
      .sender(sender.name)
      .signed_by(
        sender.public_key,
        secret,
        vec![
          cap("coin.TRANSFER", vec![name(sender.name), name(to.name), amount]).expect("cap"),
          cap("coin.GAS", Vec::new()).expect("cap"),
        ],
      );
    tx.command(&tx.payload("development", ChainId(0), CLOCK / 1_000_000 - 60, "p2p-test"))
  }

  #[test]
  fn a_node_syncs_from_another_over_p2p_and_takes_its_gossip_and_transactions() {
    let version = ChainwebVersion::development();
    let versions = Versions::new(vec![version.clone()]);
    let source = recorded();
    let level = |height: u64| -> BTreeMap<ChainId, BlockHeader> {
      version
        .graph
        .chains()
        .map(|c| (c, source.header(c, height).cloned().expect("a recorded block")))
        .collect()
    };
    let mut tips: BTreeMap<ChainId, BlockHeader> = BTreeMap::new();
    for (header, _) in source.all() {
      let tip = tips.entry(header.chain()).or_insert_with(|| header.clone());
      if tip.height() < header.height() {
        *tip = header.clone();
      }
    }

    // The first node has every recorded block and runs them to a cut
    // below the recorded node's.
    let dir_a = temp_dir("a");
    let databases_a = temp_dir("a-databases");
    databases(&databases_a);
    let store_a = Store::open(&dir_a, version.clone()).expect("a store");
    for chain in version.graph.chains() {
      let payload = genesis_payload(&version, chain).expect("recorded").expect("valid");
      let header = genesis_header(&version, chain, payload.payload.hash).expect("a genesis header");
      store_a.insert_block(&header, &payload).expect("stored");
    }
    for (header, payload) in source.all() {
      store_a.insert_block(header, payload).expect("stored");
    }
    let p2p_a = P2p::open(config(&dir_a), &version, PeerDb::of(&version, []), CLOCK).expect("P2P");
    let a = p2p_a.me().cloned().expect("an address");
    let (running_a, service_a) = node(store_a, &databases_a, recorded(), p2p_a);
    advance(&running_a, Cut::new(&versions, level(BELOW)).expect("a cut"));

    // The second knows only the first, by its peer id, and fetches
    // everything from its P2P API.
    let dir_b = temp_dir("b");
    let databases_b = temp_dir("b-databases");
    databases(&databases_b);
    let mut p2p_b = P2p::open(config(&dir_b), &version, PeerDb::of(&version, [a.clone()]), CLOCK).expect("P2P");
    let b = p2p_b.me().cloned().expect("an address");
    let offered = p2p_b.offered().expect("the offered cuts");
    let peers_b = p2p_b.peers();
    let history = RestSource::over(Https::new("development").dial(&a).expect("the first node"));
    let store_b = Store::open(&dir_b, version.clone()).expect("a store");
    let (running_b, _) = node(store_b.clone(), &databases_b, history, p2p_b);
    let mut follower = Follower::start(
      &store_b,
      Https::new("development"),
      peers_b,
      Start::At(0),
      PayloadProviders::default()
        .resolve(&version, &PactChainConfig::default())
        .kinds(),
    )
    .expect("the genesis cut, over P2P");
    while follower.round(None).expect("the first node answers").from.is_some() {
      advance(&running_b, follower.cut().clone());
    }
    assert_eq!(follower.cut().headers(), &level(BELOW));
    assert_eq!(store_b.cut().expect("the store"), level(BELOW));

    // The first moves to the recorded node's cut, which is put to the
    // second; it follows from where the cut came.
    advance(&running_a, Cut::new(&versions, tips.clone()).expect("a cut"));
    let cut = pushed(&offered, &tips);
    assert_eq!(cut.origin.as_ref(), Some(&a));
    let round = follower.offered(&cut).expect("the store");
    assert_eq!(round.from.as_ref(), Some(&a), "{:?}", round.refused);
    advance(&running_b, follower.cut().clone());
    assert_eq!(store_b.cut().expect("the store"), tips);

    // A transaction sent to the first reaches the second's mempool.
    let command = transfer();
    let (status, keys) = post(
      service_a,
      "/chainweb/0.0/development/chain/0/pact/api/v1/send",
      &format!("{{\"cmds\":[{}]}}", command.to_json()),
    );
    assert_eq!(status, 200, "{keys}");
    let mut api_b = Https::new("development").dial(&b).expect("the second node");
    let asked = hashes_json(&[command.hash]);
    let began = Instant::now();
    loop {
      let members = api_b
        .call(Method::Post, "chain/0/mempool/member", Some(&asked))
        .expect("the second node's mempool");
      if parse_members(&members) == Some(vec![true]) {
        break;
      }
      assert!(began.elapsed() < PATIENCE, "the transaction did not arrive");
      std::thread::sleep(Duration::from_millis(200));
    }

    // The first learnt of the second from its announcement, and lists it.
    let mut api_a = Https::new("development").dial(&a).expect("the first node");
    assert!(api_a.peers(NetworkId::Cut).expect("its peers").contains(&b));

    // The second's peer id and peer database outlive it.
    std::thread::sleep(Duration::from_millis(500));
    let again = P2p::open(config(&dir_b), &version, PeerDb::of(&version, []), CLOCK).expect("P2P");
    assert_eq!(again.me().and_then(|m| m.id), b.id);
    let restored = again
      .peers()
      .lock()
      .get(&a.address)
      .cloned()
      .expect("the first node, from disk");
    assert_eq!(restored.info, a);
    assert!(!restored.sticky);
    assert!(restored.networks.contains(&NetworkId::Mempool(ChainId(19))));
  }
}

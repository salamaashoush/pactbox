//! The Chainweb Revolution branch's `evm-development` network as the
//! pinned reference recorded it (`pactbox-chainweb-fixtures/fixtures/
//! evm-development`): a node with the reference's own provider
//! configuration (Minimal on the Minimal chains, Pact and EVM chains
//! without a provider) follows an in-process peer serving the reference's
//! headers and Minimal payloads to the reference's cut, every Minimal block
//! accepted by its provider; then its service and P2P APIs answer every
//! recorded request the reference answered without its EVM provider,
//! with the reference's status, content type and body, byte for byte.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::fmt::Write as _;
  use std::io::{Read, Write};
  use std::net::{SocketAddr, TcpStream};
  use std::sync::{Arc, Mutex, mpsc};

  use pactbox_chainweb_evm::{
    B256, BlockNumberOrTag, Bytes, EngineError, EvmHeader, ExecutionEngine, ExecutionPayloadEnvelopeV4,
    ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId, PayloadStatus,
    PayloadStatusEnum, RpcLog,
  };
  use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, HeaderFields, Versions};
  use pactbox_chainweb_node::{ChainProvider, Follower, Node, NodeConfig, NodeError, PayloadProviders, Served, Start};
  use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
  use pactbox_chainweb_rest::p2p::{P2p, p2p_router};
  use pactbox_chainweb_rest::{AccessLog, Service, Throttles};
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{CutHashes, PeerDb, Peers};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base64url;
  use pactbox_value::json::Json;
  use tokio::sync::Notify;

  use crate::common::{Chainweb, FakeNet};

  /// A little after the reference mined its blocks, in microseconds.
  const CLOCK: i64 = 1_796_513_700_000_000;

  fn fixture(name: &str) -> Json {
    Json::parse(&pactbox_chainweb_fixtures::read(&format!("evm-development/{name}"))).expect("JSON")
  }

  fn entries<'a>(json: &'a Json, key: &str) -> &'a [Json] {
    json.get(key).and_then(Json::as_array).expect("entries")
  }

  /// The reference's headers, and its Minimal payloads by hash.
  fn recorded(version: &ChainwebVersion) -> (Vec<BlockHeader>, BTreeMap<PayloadHash, MinimalPayload>) {
    let headers = fixture("headers.json");
    let Some(Json::Object(chains)) = headers.get("chains") else {
      panic!("no chains")
    };
    let headers: Vec<BlockHeader> = chains
      .values()
      .flat_map(|items| items.as_array().expect("a list").to_vec())
      .map(|text| {
        let bytes = decode_base64url(text.as_str().expect("text").as_bytes()).expect("base64url");
        BlockHeader::decode(&bytes).expect("a header").0
      })
      .collect();
    let mut minimal = BTreeMap::new();
    for e in entries(&fixture("payloads.json"), "payloads") {
      let chain = ChainId(
        e.get("chain")
          .map(Json::to_text)
          .and_then(|c| c.parse().ok())
          .expect("a chain"),
      );
      let Some(bytes) = e.get("responseBase64").and_then(Json::as_str) else {
        continue;
      };
      if ChainProvider::of(version, chain) == ChainProvider::Minimal {
        let p = MinimalPayload::decode(&decode_base64url(bytes.as_bytes()).expect("base64url")).expect("a payload");
        minimal.insert(p.hash(), p);
      }
    }
    (headers, minimal)
  }

  /// The reference's cut, by chain.
  fn recorded_cut() -> BTreeMap<ChainId, BlockHash> {
    let service = fixture("service.json");
    let cut = entries(&service, "service")
      .iter()
      .find(|e| e.get("name").and_then(Json::as_str) == Some("cut"))
      .and_then(|e| e.get("response").and_then(Json::as_str))
      .and_then(CutHashes::parse)
      .expect("the recorded cut");
    cut.hashes.iter().map(|(c, (_, h))| (*c, *h)).collect()
  }

  /// Serves the node's service and P2P APIs over plain HTTP.
  fn serve(node: Arc<Node>, version: &ChainwebVersion) -> (SocketAddr, SocketAddr) {
    let (ready, started) = mpsc::channel();
    let peers: Peers = PeerDb::of(version, []).into();
    std::thread::spawn(move || {
      let backend: Arc<dyn pactbox_chainweb_rest::Backend> = Arc::new(Served::new(node));
      let log = std::env::temp_dir().join(format!("pactbox-chainweb-node-revolution-{}.log", std::process::id()));
      let service = Service {
        backend: Arc::clone(&backend),
        log: Arc::new(AccessLog::File(Mutex::new(std::io::LineWriter::new(
          std::fs::File::create(log).expect("a log"),
        )))),
        blocks: Arc::new(Notify::new()),
      };
      let (offered, _cuts) = mpsc::channel();
      let p2p = P2p {
        backend,
        peers,
        offered,
        probe: Arc::new(|_, _| Ok(())),
        throttles: Throttles::new(1_000, 1_000, 1_000),
      };
      let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
      runtime.block_on(async move {
        let service_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let p2p_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("a port");
        ready
          .send((
            service_listener.local_addr().expect("an address"),
            p2p_listener.local_addr().expect("an address"),
          ))
          .expect("the test waits");
        let p2p = axum::serve(
          p2p_listener,
          p2p_router(p2p).into_make_service_with_connect_info::<SocketAddr>(),
        );
        tokio::spawn(async move { p2p.await.expect("served") });
        axum::serve(
          service_listener,
          pactbox_chainweb_rest::router(service).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("served");
      });
    });
    started.recv().expect("the servers start")
  }

  struct Reply {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
  }

  /// A bare HTTP/1.1 exchange of a recorded request.
  fn exchange(address: SocketAddr, e: &Json) -> Reply {
    let field = |k: &str| e.get(k).and_then(Json::as_str);
    let method = field("method").expect("a method");
    let path = field("path").expect("a path");
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(accept) = field("accept") {
      let _ = write!(request, "Accept: {accept}\r\n");
    }
    let body = field("body");
    if let Some(body) = body {
      let content_type = field("contentType").unwrap_or("application/json");
      let _ = write!(
        request,
        "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
        body.len()
      );
    }
    request.push_str("\r\n");
    request.push_str(body.unwrap_or(""));
    let mut stream = TcpStream::connect(address).expect("the server listens");
    stream.write_all(request.as_bytes()).expect("sent");
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).expect("a reply");
    let split = reply.windows(4).position(|w| w == b"\r\n\r\n").expect("a response");
    let head = String::from_utf8_lossy(&reply[..split]).into_owned();
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).expect("a status");
    let content_type = head.lines().find_map(|l| {
      l.to_ascii_lowercase()
        .strip_prefix("content-type: ")
        .map(|_| l[14..].to_owned())
    });
    Reply {
      status,
      content_type,
      body: reply[split + 4..].to_vec(),
    }
  }

  /// Read-only in-process execution engine seeded with the recorded genesis
  /// block from `evm-development/eth.json`, used to verify all 32 EVM REST
  /// answers recorded from the reference node.
  struct GenesisEngine {
    chain_id: u64,
    genesis: EvmHeader,
  }

  impl ExecutionEngine for GenesisEngine {
    fn chain_id(&self) -> Result<u64, EngineError> {
      Ok(self.chain_id)
    }

    fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
      Ok(match block {
        BlockNumberOrTag::Number(0)
        | BlockNumberOrTag::Latest
        | BlockNumberOrTag::Safe
        | BlockNumberOrTag::Finalized => Some(self.genesis.clone()),
        BlockNumberOrTag::Number(_) => None,
      })
    }

    fn syncing(&self) -> Result<bool, EngineError> {
      Ok(false)
    }

    fn logs(&self, _block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
      Ok(Vec::new())
    }

    fn forkchoice_updated_v3(
      &self,
      _state: ForkchoiceState,
      _attributes: Option<PayloadAttributes>,
    ) -> Result<ForkchoiceUpdated, EngineError> {
      Ok(ForkchoiceUpdated {
        payload_status: PayloadStatus::new(PayloadStatusEnum::Valid, Some(self.genesis.block_hash())),
        payload_id: None,
      })
    }

    fn new_payload_v4(
      &self,
      _payload: ExecutionPayloadV3,
      _versioned_hashes: Vec<B256>,
      _parent_beacon_block_root: B256,
      _execution_requests: Vec<Bytes>,
    ) -> Result<PayloadStatus, EngineError> {
      Ok(PayloadStatus::new(
        PayloadStatusEnum::Valid,
        Some(self.genesis.block_hash()),
      ))
    }

    fn get_payload_v4(&self, _id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
      Err(EngineError::Rpc {
        code: EngineError::UNKNOWN_PAYLOAD,
        message: "unknown payload".to_owned(),
      })
    }
  }

  /// Engines for chains 20..=24 seeded from `evm-development/eth.json`.
  fn recorded_evm_providers() -> PayloadProviders {
    let eth = fixture("eth.json");
    let chains = eth.get("chains").expect("chains");
    // The recorded node ran upstream's default configuration, which
    // enables no Pact provider: its Pact chains are header-only.
    let mut providers = PayloadProviders {
      pact: Some(BTreeMap::new()),
      ..PayloadProviders::default()
    };
    for cid in 20u32..=24 {
      let entry = chains.get(&cid.to_string()).expect("chain entry");
      let block0 = entry
        .get("blocks")
        .and_then(Json::as_array)
        .and_then(|a| a.first())
        .expect("block 0");
      let chain_id = u64::from(1789 + cid - 20);
      let genesis = EvmHeader::from_json(&block0.to_text()).expect("genesis");
      providers
        .engines
        .insert(ChainId(cid), Arc::new(GenesisEngine { chain_id, genesis }));
    }
    providers
  }

  /// Every recorded answer of `list` this node gives byte for byte; how
  /// many were compared.
  fn replay(service: SocketAddr, p2p: SocketAddr, list: &[Json], api: Option<&str>) -> usize {
    let mut compared = 0;
    for e in list {
      let name = e.get("name").and_then(Json::as_str).expect("a name");
      let on_p2p = match api {
        Some(api) => api == "p2p",
        None => e.get("api").and_then(Json::as_str) == Some("p2p") || name.contains(" p2p "),
      };
      let reply = exchange(if on_p2p { p2p } else { service }, e);
      let status = e.get("status").map(Json::to_text).and_then(|s| s.parse().ok());
      let content_type = e.get("responseType").and_then(Json::as_str).map(str::to_owned);
      let body = if let Some(b64) = e.get("responseBase64").and_then(Json::as_str) {
        decode_base64url(b64.as_bytes()).expect("base64url")
      } else {
        let text = e.get("response").and_then(Json::as_str).unwrap_or_default();
        if name == "info" {
          text
            .replace(
              "\"nodePackageVersion\":\"3.2.1\"",
              &format!("\"nodePackageVersion\":\"{}\"", env!("CARGO_PKG_VERSION")),
            )
            .into_bytes()
        } else {
          text.as_bytes().to_vec()
        }
      };
      let ours = String::from_utf8_lossy(&reply.body).into_owned();
      assert_eq!(Some(reply.status), status, "{name}: {ours}");
      assert_eq!(reply.content_type, content_type, "{name}");
      assert_eq!(reply.body, body, "{name}: {ours}");
      compared += 1;
    }
    compared
  }

  /// A Minimal block whose payload claims another reward than the block
  /// pays is refused by the provider, leaves the chain where it was, and
  /// stays refused.
  #[test]
  fn a_minimal_block_its_provider_refuses_stays_refused() {
    let version = ChainwebVersion::evm_development();
    let (headers, _) = recorded(&version);
    let store = Store::in_memory(version.clone()).expect("a store");
    let node = Node::open(store.clone(), Box::new(|| CLOCK)).expect("the node");
    node.start_from_genesis().expect("genesis");
    let genesis: BTreeMap<ChainId, BlockHeader> = headers
      .iter()
      .filter(|h| h.height() == 0)
      .map(|h| (h.chain(), h.clone()))
      .collect();
    let chain = ChainId(25);
    let mined = headers
      .iter()
      .find(|h| h.chain() == chain && h.height() == 1)
      .expect("a block on chain 25");
    let claim = MinimalPayload {
      reward: 1,
      ..MinimalPayload::genesis(version.code, chain, 1)
    };
    let forged = BlockHeader::new(HeaderFields {
      payload_hash: claim.hash(),
      ..mined.fields().clone()
    });
    store.insert_header(&forged).expect("stored");
    store.insert_minimal_payload(&claim).expect("kept");
    let mut heads = genesis.clone();
    heads.insert(chain, forged.clone());
    let cut = Cut::new(&Versions::new(vec![version.clone()]), heads).expect("a cut");

    let advanced = node.advance(&cut);
    match &advanced[&chain] {
      Err(NodeError::Invalid { header, error }) => {
        assert_eq!(header.hash(), forged.hash());
        assert!(error.contains("claims 1 GStu"), "{error}");
      },
      other => panic!("{other:?}"),
    }
    assert_eq!(node.cut().get(&chain), genesis.get(&chain));
    assert!(store.refused().expect("refused").contains(&forged.hash()));
    assert!(matches!(
      &node.advance(&cut)[&chain],
      Err(NodeError::RefusedBefore(h)) if *h == forged.hash()
    ));
  }

  #[test]
  fn follows_the_reference_and_answers_as_it_did() {
    let version = ChainwebVersion::evm_development();
    let (headers, minimal) = recorded(&version);
    let cut = recorded_cut();
    let web = Chainweb {
      instance: version.name.clone(),
      headers: headers.iter().map(|h| (h.hash(), h.clone())).collect(),
      minimal,
      tip: cut.clone(),
      ..Chainweb::default()
    };
    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("reference.example.com", web);

    let store = Store::in_memory(version.clone()).expect("a store");
    let config = NodeConfig {
      payload_providers: recorded_evm_providers(),
      ..NodeConfig::default()
    };
    let node = Arc::new(Node::open_with(store.clone(), Box::new(|| CLOCK), config).expect("the node"));
    assert_eq!(node.start_from_genesis().expect("genesis").len(), 98);
    for h in headers.iter().filter(|h| h.height() == 0) {
      assert_eq!(
        store.tip(h.chain()).expect("a tip").as_ref(),
        Some(h),
        "chain {}",
        h.chain()
      );
    }

    let mut follower = Follower::start(
      &store,
      net,
      PeerDb::of(&version, [peer]),
      Start::At(0),
      node.providers().kinds(),
    )
    .expect("the genesis cut");
    let mut executed: BTreeMap<ChainId, u64> = BTreeMap::new();
    while follower.round(None).expect("the peer answers").from.is_some() {
      for (chain, r) in node.advance(follower.cut()) {
        let a = r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
        assert_eq!(a.rewound, 0);
        *executed.entry(chain).or_default() += a.executed;
      }
    }
    let joined: BTreeMap<ChainId, BlockHash> = follower.cut().headers().iter().map(|(c, h)| (*c, h.hash())).collect();
    assert_eq!(joined, cut);
    let served: BTreeMap<ChainId, BlockHash> = node.cut().iter().map(|(c, h)| (*c, h.hash())).collect();
    assert_eq!(served, cut);
    let minimal_blocks: u64 = executed
      .iter()
      .filter(|(c, _)| ChainProvider::of(&version, **c) == ChainProvider::Minimal)
      .map(|(_, n)| n)
      .sum();
    assert!(minimal_blocks >= 73, "{minimal_blocks} Minimal blocks");

    let (service, p2p) = serve(Arc::clone(&node), &version);
    let recorded_service = fixture("service.json");
    let mut compared = replay(service, p2p, entries(&recorded_service, "service"), Some("service"));
    compared += replay(service, p2p, entries(&recorded_service, "p2p"), Some("p2p"));
    compared += replay(service, p2p, entries(&fixture("payloads.json"), "payloads"), None);
    compared += replay(service, p2p, entries(&fixture("batches.json"), "batches"), None);
    compared += replay(service, p2p, entries(&fixture("minimal-genesis.json"), "genesis"), None);
    assert!(
      compared >= 758,
      "{compared} answers compared (all Minimal + EVM answers)"
    );
  }
}

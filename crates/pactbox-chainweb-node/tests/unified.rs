//! Every chain through one provider resolution: on the Chainweb
//! Revolution branch's `evm-development`, a node configured as the
//! binary configures it by default runs Pact on chains 0 to 19 from the
//! genesis payloads the branch's Pact provider runs, under the genesis
//! headers the version pins, beside Minimal on the rest; and a node that
//! runs only some chains follows the same network to the same cut,
//! serving every chain's headers but payloads, Pact and work only for its
//! own.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::sync::Arc;

  use pactbox_api::{LocalOptions, PactResult};
  use pactbox_chainweb_header::{BlockHash, BlockHeader};
  use pactbox_chainweb_node::config::{Config, Loaded};
  use pactbox_chainweb_node::{ChainProvider, Follower, Node, NodeConfig, NodeError, Served, Start};
  use pactbox_chainweb_pact::LocalResult;
  use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
  use pactbox_chainweb_rest::Backend;
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{CutHashes, PeerDb};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base64url;
  use pactbox_network::{Network, NetworkConfig, Tx};
  use pactbox_value::json::Json;

  use crate::common::{Chainweb, FakeNet};

  const CLOCK: i64 = 1_796_513_700_000_000;

  fn fixture(name: &str) -> Json {
    Json::parse(&pactbox_chainweb_fixtures::read(&format!("evm-development/{name}"))).expect("JSON")
  }

  /// The reference's headers and its Minimal payloads.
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
    let payloads = fixture("payloads.json");
    for e in payloads.get("payloads").and_then(Json::as_array).expect("payloads") {
      let chain = ChainId(
        e.get("chain")
          .map(Json::to_text)
          .and_then(|c| c.parse().ok())
          .expect("a chain"),
      );
      let Some(bytes) = e.get("responseBase64").and_then(Json::as_str) else {
        continue;
      };
      if version.provider(chain) == Some(pactbox_chainweb_version::ProviderKind::Minimal) {
        let p = MinimalPayload::decode(&decode_base64url(bytes.as_bytes()).expect("base64url")).expect("a payload");
        minimal.insert(p.hash(), p);
      }
    }
    (headers, minimal)
  }

  fn recorded_cut() -> BTreeMap<ChainId, BlockHash> {
    let service = fixture("service.json");
    let cut = service
      .get("service")
      .and_then(Json::as_array)
      .expect("entries")
      .iter()
      .find(|e| e.get("name").and_then(Json::as_str) == Some("cut"))
      .and_then(|e| e.get("response").and_then(Json::as_str))
      .and_then(CutHashes::parse)
      .expect("the recorded cut");
    cut.hashes.iter().map(|(c, (_, h))| (*c, *h)).collect()
  }

  /// A configuration read from `files` over the defaults.
  fn configured(files: &[&str]) -> Config {
    let files: Vec<(String, String)> = files
      .iter()
      .enumerate()
      .map(|(i, t)| (format!("file{i}.yaml"), (*t).to_owned()))
      .collect();
    Loaded::read(&files).expect("a configuration").config
  }

  /// A node on evm-development as `config` resolves its providers,
  /// started from genesis.
  fn node(version: &ChainwebVersion, config: &Config) -> (Store, Arc<Node>) {
    config
      .payload_providers
      .validate(version)
      .expect("a valid configuration");
    let store = Store::in_memory(version.clone()).expect("a store");
    let node_config = NodeConfig {
      payload_providers: config.providers(version),
      ..NodeConfig::default()
    };
    let node = Node::open_with(store.clone(), Box::new(|| CLOCK), node_config).expect("the node");
    assert_eq!(node.start_from_genesis().expect("genesis").len(), 98);
    (store, Arc::new(node))
  }

  /// Follows the recorded reference from genesis to its cut.
  fn follow(version: &ChainwebVersion, store: &Store, node: &Node) -> BTreeMap<ChainId, BlockHash> {
    let (headers, minimal) = recorded(version);
    let web = Chainweb {
      instance: version.name.clone(),
      headers: headers.iter().map(|h| (h.hash(), h.clone())).collect(),
      minimal,
      tip: recorded_cut(),
      ..Chainweb::default()
    };
    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("reference.example.com", web);
    let mut follower = Follower::start(
      store,
      net,
      PeerDb::of(version, [peer]),
      Start::At(0),
      node.providers().kinds(),
    )
    .expect("the genesis cut");
    while follower.round(None).expect("the peer answers").from.is_some() {
      for (chain, r) in node.advance(follower.cut()) {
        r.unwrap_or_else(|e| panic!("chain {chain}: {e}"));
      }
    }
    node.cut().iter().map(|(c, h)| (*c, h.hash())).collect()
  }

  #[test]
  fn evm_development_runs_pact_on_its_pact_chains_under_the_pinned_genesis() {
    let version = ChainwebVersion::evm_development();
    let (store, node) = node(&version, &configured(&[]));
    let pact: Vec<ChainId> = node.providers().chains(ChainProvider::Pact).collect();
    assert_eq!(pact, (0..20).map(ChainId).collect::<Vec<_>>());
    assert_eq!(node.running(), pact);

    // The genesis headers are the reference's, committing to the pins,
    // while the payloads run are the branch's own.
    let (headers, _) = recorded(&version);
    for h in headers.iter().filter(|h| h.height() == 0 && h.chain().0 < 20) {
      assert_eq!(
        store.tip(h.chain()).expect("a tip").as_ref(),
        Some(h),
        "chain {}",
        h.chain()
      );
    }
    let ran = PayloadHash::parse("1I4CRQ2BGFZEFr7_X_U1hMPPZI4YMbfxEr6cyrRYlsA").expect("a hash");
    assert!(store.payload(&ran).expect("the store").is_some());

    assert_eq!(follow(&version, &store, &node), recorded_cut());

    // Chain 0's Pact state is the genesis it ran.
    let mut net = Network::new(NetworkConfig::evm_development()).expect("a network");
    let command = net
      .command(
        ChainId(0),
        &Tx::exec("(coin.get-balance \"sender00\")").sender("sender00"),
      )
      .expect("a command");
    let options = LocalOptions {
      skip_signatures: true,
      ..LocalOptions::default()
    };
    match node.local(ChainId(0), &command, options) {
      Ok(LocalResult::Legacy(r)) => assert!(matches!(r.result, PactResult::Success(_)), "{:?}", r.result),
      other => panic!("{other:?}"),
    }
  }

  #[test]
  fn a_node_running_some_chains_follows_to_the_same_cut_serving_only_its_own() {
    let version = ChainwebVersion::evm_development();
    let (full_store, full) = node(&version, &configured(&[]));
    let subset_config = configured(&["chainweb:\n  payloadProviders:\n    '0-9': null\n    25-60: null\n"]);
    let (subset_store, subset) = node(&version, &subset_config);
    for chain in [0, 9, 25, 60] {
      assert_eq!(
        subset.provider(ChainId(chain)),
        ChainProvider::Disabled,
        "chain {chain}"
      );
    }
    assert_eq!(subset.provider(ChainId(10)), ChainProvider::Pact);
    assert_eq!(subset.provider(ChainId(61)), ChainProvider::Minimal);

    let cut = recorded_cut();
    assert_eq!(follow(&version, &full_store, &full), cut);
    assert_eq!(follow(&version, &subset_store, &subset), cut);

    let full_api = Served::new(Arc::clone(&full));
    let subset_api = Served::new(Arc::clone(&subset));
    let (headers, _) = recorded(&version);
    let minimal_block = |chain: u32| {
      headers
        .iter()
        .find(|h| h.chain() == ChainId(chain) && h.height() == 1)
        .expect("a block")
        .clone()
    };
    // Headers of every chain, its own or not.
    for chain in [0, 30, 61] {
      let h = &headers.iter().find(|h| h.chain() == ChainId(chain)).expect("a header");
      assert_eq!(
        subset_api.header(h.chain(), &h.hash()).expect("the store").as_ref(),
        Some(*h)
      );
    }
    // Payloads only of its own chains.
    let theirs = minimal_block(30);
    assert!(
      full_api
        .minimal_payload(theirs.chain(), &theirs.payload_hash())
        .expect("the store")
        .is_some()
    );
    assert!(
      subset_api
        .minimal_payload(theirs.chain(), &theirs.payload_hash())
        .expect("the store")
        .is_none()
    );
    let ours = minimal_block(61);
    assert!(
      subset_api
        .minimal_payload(ours.chain(), &ours.payload_hash())
        .expect("the store")
        .is_some()
    );
    // Pact only on its own Pact chains.
    assert!(subset.running().iter().all(|c| c.0 >= 10));
    assert!(matches!(subset.pending(ChainId(0)), Err(NodeError::NotRunning(_))));
    assert!(subset.pending(ChainId(10)).is_ok());
  }

  /// A header the follower fetched is not served until its chain's
  /// provider accepted its block: one whose payload the provider refuses
  /// is never served, though the node holds it.
  #[test]
  fn a_header_is_served_only_once_its_provider_accepted_its_block() {
    use pactbox_chainweb_header::HeaderFields;

    let version = ChainwebVersion::evm_development();
    let (store, node) = node(&version, &configured(&[]));
    let (headers, mut minimal) = recorded(&version);
    let chain = ChainId(25);
    let mined = headers
      .iter()
      .find(|h| h.chain() == chain && h.height() == 1)
      .expect("a block on chain 25")
      .clone();
    let claim = MinimalPayload {
      reward: 1,
      ..MinimalPayload::genesis(version.code, chain, 1)
    };
    let forged = BlockHeader::new(HeaderFields {
      payload_hash: claim.hash(),
      ..mined.fields().clone()
    });
    minimal.insert(claim.hash(), claim);
    let genesis: BTreeMap<ChainId, BlockHash> = headers
      .iter()
      .filter(|h| h.height() == 0)
      .map(|h| (h.chain(), h.hash()))
      .collect();
    let mut tip = genesis.clone();
    tip.insert(chain, forged.hash());
    let mut web_headers: BTreeMap<BlockHash, BlockHeader> = headers.iter().map(|h| (h.hash(), h.clone())).collect();
    web_headers.insert(forged.hash(), forged.clone());
    let web = Chainweb {
      instance: version.name.clone(),
      headers: web_headers,
      minimal,
      tip,
      ..Chainweb::default()
    };
    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("forger.example.com", web);
    let mut follower = Follower::start(
      &store,
      net,
      PeerDb::of(&version, [peer]),
      Start::At(0),
      node.providers().kinds(),
    )
    .expect("the genesis cut");
    assert!(follower.round(None).expect("the peer answers").from.is_some());
    assert_eq!(follower.cut().get(chain), Some(&forged));
    let api = Served::new(Arc::clone(&node));
    assert!(store.known_header(&forged.hash()).expect("the store").is_some());
    assert_eq!(api.header(chain, &forged.hash()).expect("the store"), None);

    let advanced = node.advance(follower.cut());
    assert!(matches!(&advanced[&chain], Err(NodeError::Invalid { header, .. }) if header.hash() == forged.hash()));
    follower.refuse(forged.hash()).expect("refused");
    assert_eq!(api.header(chain, &forged.hash()).expect("the store"), None);
    assert_eq!(
      node.cut().get(&chain).map(BlockHeader::hash),
      genesis.get(&chain).copied()
    );
  }
}

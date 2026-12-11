//! Following peers without the network: in-process peers serve recorded
//! mainnet blocks, and a development network grown here with a fork. The
//! node starts from a cut, follows the peers' cuts, validates and stores
//! what it fetches, takes the heavier branch of a fork while keeping both,
//! refuses an invalid header, and after a restart fetches no payload twice.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, Headers, Versions, child_fields, genesis_header};
  use pactbox_chainweb_node::{ChainProvider, Follower, Start};
  use pactbox_chainweb_payload::{PayloadHash, PayloadWithOutputs};
  use pactbox_chainweb_store::Store;
  use pactbox_chainweb_sync::{Dial, PeerDb};
  use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base64url;
  use pactbox_value::json::Json;

  use crate::common::{Chainweb, FakeNet};

  struct NoGenesis;

  impl Headers for NoGenesis {
    fn header(&self, _: ChainId, _: &BlockHash) -> Option<&BlockHeader> {
      None
    }

    fn genesis(&self, _: u32, _: ChainId) -> Option<&BlockHeader> {
      None
    }
  }

  /// The highest cut `web`'s headers extend `root` to, block by block.
  fn highest_cut(versions: &Versions, web: &Chainweb, root: Cut) -> Cut {
    let mut cut = root;
    loop {
      let before = cut.clone();
      for h in web.headers.values() {
        if cut.get(h.chain()).is_some_and(|c| c.hash() == h.parent())
          && let Ok(extended) = cut.extend(versions, h.clone(), &NoGenesis)
        {
          cut = extended;
        }
      }
      if cut == before {
        return cut;
      }
    }
  }

  /// What a follower with no node behind it runs: every chain's payloads
  /// verified against their headers and kept, not executed.
  fn verifying(version: &ChainwebVersion) -> BTreeMap<ChainId, ChainProvider> {
    version.graph.chains().map(|c| (c, ChainProvider::Verified)).collect()
  }

  fn follow_to_the_end<D: Dial>(f: &mut Follower<'_, D>) -> usize {
    let mut rounds = 0;
    while f.round(None).expect("a peer answers").from.is_some() {
      rounds += 1;
    }
    rounds
  }

  fn recorded_mainnet() -> Chainweb {
    let json = Json::parse(
      &std::fs::read_to_string(pactbox_chainweb_fixtures::path("mainnet01-recent.json")).expect("the recording"),
    )
    .expect("JSON");
    let Some(Json::Object(chains)) = json.get("chains") else {
      panic!("no chains")
    };
    let mut web = Chainweb {
      instance: "mainnet01".to_owned(),
      ..Chainweb::default()
    };
    for blocks in chains.values() {
      for b in blocks.as_array().expect("blocks") {
        let bytes =
          decode_base64url(b.get("header").and_then(Json::as_str).expect("header").as_bytes()).expect("base64url");
        let (header, _) = BlockHeader::decode(&bytes).expect("a header");
        let payload = PayloadWithOutputs::from_json(b.get("payload").expect("payload")).expect("a payload");
        web.payloads.insert(payload.payload.hash, payload);
        web.headers.insert(header.hash(), header);
      }
    }
    web
  }

  #[test]
  fn follows_recorded_mainnet_blocks_and_resumes_without_fetching_again() {
    const ROOT: u64 = 7_439_004;
    let v = ChainwebVersion::mainnet01();
    let versions = Versions::new(vec![v.clone()]);
    let mut web = recorded_mainnet();
    let root: BTreeMap<ChainId, BlockHeader> = web
      .headers
      .values()
      .filter(|h| h.height() == ROOT)
      .map(|h| (h.chain(), h.clone()))
      .collect();
    let root = Cut::new(&versions, root).expect("the recorded blocks have a level cut");
    let top = highest_cut(&versions, &web, root);
    web.tip = top.headers().iter().map(|(c, h)| (*c, h.hash())).collect();
    let mut net = FakeNet::default();
    let (peer, _, counts) = net.add("fr-1.example.com", web);

    let store = Store::in_memory(v.clone()).expect("a store");
    let mut f = Follower::start(
      &store,
      net.clone(),
      PeerDb::of(&v, [peer.clone()]),
      Start::At(ROOT),
      verifying(&v),
    )
    .expect("a root cut");
    assert!(f.cut().headers().values().all(|h| h.height() == ROOT));
    assert!(follow_to_the_end(&mut f) >= 1);
    assert_eq!(f.cut(), &top);
    let above_root = top.height() - ROOT * 20;
    for h in top.headers().values() {
      let stored = store.header(&h.hash()).expect("the store").expect("the cut's header");
      assert!(store.payload(&stored.payload_hash()).expect("the store").is_some());
    }
    let first_payloads = counts.lock().expect("a lock").payloads;
    assert_eq!(first_payloads, 20 + above_root);

    // A restart with no root resumes from the cut the store followed.
    let mut resumed = Follower::start(
      &store,
      net.clone(),
      PeerDb::of(&v, [peer.clone()]),
      Start::Stored,
      verifying(&v),
    )
    .expect("the stored cut");
    assert_eq!(resumed.cut(), &top);
    assert_eq!(follow_to_the_end(&mut resumed), 0);
    assert_eq!(counts.lock().expect("a lock").payloads, first_payloads);

    // A restart from the same root takes what the store has.
    let mut again =
      Follower::start(&store, net, PeerDb::of(&v, [peer]), Start::At(ROOT), verifying(&v)).expect("a root cut");
    follow_to_the_end(&mut again);
    assert_eq!(again.cut(), &top);
    assert_eq!(counts.lock().expect("a lock").payloads, first_payloads);
  }

  struct Dev {
    v: ChainwebVersion,
    versions: Versions,
    payloads: BTreeMap<PayloadHash, PayloadWithOutputs>,
    genesis: BTreeMap<ChainId, BlockHeader>,
  }

  impl Dev {
    fn new() -> Self {
      let v = ChainwebVersion::development_with(ChainGraph::pair());
      let mut payloads = BTreeMap::new();
      let mut genesis = BTreeMap::new();
      for c in v.graph.chains() {
        let p = genesis_payload(&v, c).expect("recorded").expect("valid");
        genesis.insert(c, genesis_header(&v, c, p.payload.hash).expect("a genesis header"));
        payloads.insert(p.payload.hash, p);
      }
      Self {
        versions: Versions::new(vec![v.clone()]),
        v,
        payloads,
        genesis,
      }
    }

    /// `rounds` blocks on every chain above `cut`, `spacing` seconds apart,
    /// added to `headers`.
    fn grow(
      &self,
      headers: &mut BTreeMap<BlockHash, BlockHeader>,
      mut cut: BTreeMap<ChainId, BlockHeader>,
      rounds: u64,
      spacing: i64,
    ) -> BTreeMap<ChainId, BlockHeader> {
      for _ in 0..rounds {
        let time = cut.values().map(BlockHeader::creation_time).max().expect("a cut") + spacing * 1_000_000;
        let mut next = BTreeMap::new();
        for (&chain, parent) in &cut {
          let adjacents: Vec<&BlockHeader> = self.v.graph.adjacent(chain).iter().map(|a| &cut[a]).collect();
          let fields = child_fields(
            &self.v,
            parent,
            &adjacents,
            parent.payload_hash(),
            time,
            0,
            self.v.fork_number,
          )
          .expect("fields");
          let header = BlockHeader::new(fields);
          headers.insert(header.hash(), header.clone());
          next.insert(chain, header);
        }
        cut = next;
      }
      cut
    }

    fn web(&self, headers: &BTreeMap<BlockHash, BlockHeader>, tip: &BTreeMap<ChainId, BlockHeader>) -> Chainweb {
      let mut all = headers.clone();
      for g in self.genesis.values() {
        all.insert(g.hash(), g.clone());
      }
      Chainweb {
        instance: self.v.name.clone(),
        headers: all,
        payloads: self.payloads.clone(),
        tip: tip.iter().map(|(c, h)| (*c, h.hash())).collect(),
        ..Chainweb::default()
      }
    }
  }

  #[test]
  fn a_heavier_branch_wins_and_both_are_stored() {
    let dev = Dev::new();
    let mut trunk_headers = BTreeMap::new();
    let trunk = dev.grow(&mut trunk_headers, dev.genesis.clone(), 3, 30);
    let mut a_headers = trunk_headers.clone();
    let a = dev.grow(&mut a_headers, trunk.clone(), 2, 30);
    let mut b_headers = trunk_headers.clone();
    let b = dev.grow(&mut b_headers, trunk.clone(), 3, 31);

    let mut net = FakeNet::default();
    let (pa, _, _) = net.add("a.example.com", dev.web(&a_headers, &a));
    let (pb, web_b, _) = net.add("b.example.com", dev.web(&b_headers, &trunk));
    let store = Store::in_memory(dev.v.clone()).expect("a store");
    let mut f = Follower::start(
      &store,
      net,
      PeerDb::of(&dev.v, [pa, pb]),
      Start::At(3),
      verifying(&dev.v),
    )
    .expect("a root cut");

    follow_to_the_end(&mut f);
    assert_eq!(f.cut().headers(), &a);

    // b publishes its longer branch: the node switches to it.
    web_b.lock().expect("a lock").tip = b.iter().map(|(c, h)| (*c, h.hash())).collect();
    follow_to_the_end(&mut f);
    assert_eq!(f.cut().headers(), &b);
    for h in a.values().chain(b.values()) {
      assert!(store.header(&h.hash()).expect("the store").is_some(), "{}", h.hash());
    }

    // a's lighter cut is old to the node and changes nothing.
    assert_eq!(f.round(None).expect("peers answer").from, None);
    assert_eq!(f.cut().headers(), &b);
    assert!(
      Cut::new(&dev.versions, f.cut().headers().clone()).is_ok(),
      "the joined cut braids"
    );
  }

  #[test]
  fn an_invalid_header_is_refused() {
    let dev = Dev::new();
    let mut headers = BTreeMap::new();
    let trunk = dev.grow(&mut headers, dev.genesis.clone(), 2, 30);
    let mut forged = dev.grow(&mut headers, trunk, 1, 30);
    let mut fields = forged[&ChainId(0)].fields().clone();
    fields.target[31] ^= 1;
    let bad = BlockHeader::new(fields);
    headers.insert(bad.hash(), bad.clone());
    forged.insert(ChainId(0), bad);

    let mut net = FakeNet::default();
    let (peer, _, _) = net.add("forger.example.com", dev.web(&headers, &forged));
    let store = Store::in_memory(dev.v.clone()).expect("a store");
    let mut f =
      Follower::start(&store, net, PeerDb::of(&dev.v, [peer]), Start::At(2), verifying(&dev.v)).expect("a root cut");
    let round = f.round(None).expect("the peer answers");
    assert_eq!(round.from, None);
    assert!(
      round
        .refused
        .iter()
        .any(|r| r.contains("IncorrectTarget") || r.contains("target")),
      "{round:?}"
    );
    assert!(f.cut().headers().values().all(|h| h.height() == 2));
    assert!(store.header(&forged[&ChainId(1)].hash()).expect("the store").is_none());
  }
}

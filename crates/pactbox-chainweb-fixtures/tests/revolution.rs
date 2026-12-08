//! The Chainweb Revolution reference, replayed without the network:
//! chainweb-node evm/main bad4d1ae's own development network
//! (`fixtures/development`, `hashedAdjacentRecord` from genesis on a graph
//! of degree three) and its `evm-development` (`fixtures/evm-development`,
//! 98 chains of degree four); and a chainweb-node 3.2.1 development node
//! (`fixtures/development-3.2.1`), which nothing here may change.
//! `revolution/record.py` records them; the README has the provenance.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_fixtures::read;
  use pactbox_chainweb_genesis::{genesis_payload, genesis_payload_hash};
  use pactbox_chainweb_header::{
    BlockHash, BlockHeader, Headers, Versions, Work, WorkHeader, genesis_header, validate,
  };
  use pactbox_chainweb_pact::{MinerReward, miner_reward};
  use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
  use pactbox_chainweb_sync::CutHashes;
  use pactbox_chainweb_version::hash_map::chain_order_on;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, ForkHeight, Forks, OnChains, ProviderKind};
  use pactbox_crypto::{decode_base64url, encode_base16};
  use pactbox_value::json::Json;

  fn header(text: &str) -> BlockHeader {
    let bytes = decode_base64url(text.as_bytes()).expect("base64url");
    let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
    assert_eq!(header.hash(), carried);
    header
  }

  /// Every header a recording holds, by hash.
  fn headers(json: &str) -> BTreeMap<BlockHash, BlockHeader> {
    let json = Json::parse(json).expect("JSON");
    let Some(Json::Object(chains)) = json.get("chains") else {
      panic!("no chains")
    };
    chains
      .values()
      .flat_map(|items| match items {
        Json::Array(items) => items.iter().filter_map(Json::as_str).map(header).collect::<Vec<_>>(),
        _ => panic!("not a list"),
      })
      .map(|h| (h.hash(), h))
      .collect()
  }

  /// The `powHash` of each `header/updates` event, by block hash.
  fn pow_hashes(stream: &str) -> BTreeMap<BlockHash, String> {
    stream
      .lines()
      .filter_map(|line| line.strip_prefix("data:"))
      .map(|data| {
        let event = Json::parse(data).expect("an event");
        let hash = event
          .get("header")
          .and_then(|h| h.get("hash"))
          .and_then(Json::as_str)
          .and_then(BlockHash::parse)
          .expect("a hash");
        let pow = event.get("powHash").and_then(Json::as_str).expect("powHash");
        (hash, pow.to_owned())
      })
      .collect()
  }

  /// The work bodies `GET mining/work` answered, which went back solved
  /// unchanged (the networks take any nonce).
  fn works(json: &str) -> Vec<WorkHeader> {
    let json = Json::parse(json).expect("JSON");
    let Some(Json::Array(works)) = json.get("works") else {
      panic!("no works")
    };
    works
      .iter()
      .map(|w| {
        let text = w.get("work").and_then(Json::as_str).expect("work");
        WorkHeader::decode(&decode_base64url(text.as_bytes()).expect("base64url")).expect("work")
      })
      .collect()
  }

  fn big_endian(hash: [u8; 32]) -> String {
    let mut h = hash;
    h.reverse();
    encode_base16(&h)
  }

  /// The development network as the Revolution branch defines it: every
  /// fork at genesis but `migratePlatformShare`, `hashedAdjacentRecord`
  /// included.
  fn branch_development() -> ChainwebVersion {
    let mut v = ChainwebVersion::development();
    v.forks = Forks::new(Fork::ALL.into_iter().map(|f| {
      let at = if f == Fork::MigratePlatformShare {
        ForkHeight::Never
      } else {
        ForkHeight::Genesis
      };
      (f, OnChains::All(at))
    }));
    v
  }

  /// Every block the reference mined, its proof-of-work hash as the update
  /// stream reports it and the work it was mined from, on a graph of
  /// degree three, where the hashed work is as long as the header bytes.
  #[test]
  fn hashed_work_and_pow_hashes_match_the_branch_development_network() {
    let v = branch_development();
    let legacy = ChainwebVersion::development();
    let headers = headers(&read("development/headers.json"));
    let pows = pow_hashes(&read("development/header-updates.txt"));
    assert!(pows.len() >= 60, "{} events", pows.len());
    for (hash, pow) in &pows {
      let h = &headers[hash];
      assert_eq!(&big_endian(h.pow_hash(&v)), pow, "{hash}");
      assert_ne!(&big_endian(h.pow_hash(&legacy)), pow, "{hash}");
    }
    let works = works(&read("development/work.json"));
    let mined: Vec<&BlockHeader> = headers.values().filter(|h| h.height() > 0).collect();
    assert_eq!(works.len(), mined.len());
    for h in mined {
      let work = WorkHeader::of(h, &v);
      assert!(work.work.hashes_adjacents());
      assert_eq!(work.work.as_bytes().len(), 286);
      assert!(works.contains(&work), "no work for {}", h.hash());
    }
  }

  /// chainweb-node 3.2.1's development network: its genesis headers are
  /// ours, its blocks validate with their parents, and its proof-of-work
  /// hashes are those of the header bytes, the adjacent record unhashed.
  #[test]
  fn development_on_3_2_1_is_untouched() {
    let v = ChainwebVersion::development();
    let genesis = headers(&read("development-3.2.1/genesis.json"));
    assert_eq!(genesis.len(), 20);
    for h in genesis.values() {
      let payload = genesis_payload(&v, h.chain()).expect("recorded").expect("parses");
      assert_eq!(genesis_header(&v, h.chain(), payload.payload.hash).as_ref(), Some(h));
    }
    let window = headers(&read("development-3.2.1/headers.json"));
    let streamed = headers(&read("development-3.2.1/streamed.json"));
    let pows = pow_hashes(&read("development-3.2.1/header-updates.txt"));
    assert_eq!(pows.len(), 40);
    for (hash, pow) in &pows {
      let h = &streamed[hash];
      assert_eq!(&big_endian(h.pow_hash(&v)), pow, "{hash}");
      assert_eq!(Work::of(h, &v).as_bytes(), h.encode_without_hash().as_slice());
    }
    let known = known(window.into_iter().chain(genesis).collect());
    let versions = Versions::new(vec![v.clone()]);
    let lowest = known
      .0
      .values()
      .filter(|h| h.height() > 0)
      .map(BlockHeader::height)
      .min();
    let mut validated = 0;
    for h in known.0.values().filter(|h| Some(h.height()) > lowest) {
      validate(&versions, i64::MAX, &known, h, h.hash()).unwrap_or_else(|e| panic!("{}: {e}", h.hash()));
      validated += 1;
    }
    assert!(validated >= 80, "{validated} validated");
  }

  struct Known(BTreeMap<BlockHash, BlockHeader>);

  impl Headers for Known {
    fn header(&self, _: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.0.get(hash)
    }

    fn genesis(&self, _: u32, chain: ChainId) -> Option<&BlockHeader> {
      self.0.values().find(|h| h.chain() == chain && h.height() == 0)
    }
  }

  /// Work that went back unchanged decodes to the work's own header bytes
  /// nowhere: under the hashed layout it is solved onto the header it was
  /// issued for.
  #[test]
  fn recorded_hashed_work_solves_onto_its_header() {
    let v = branch_development();
    let headers = headers(&read("development/headers.json"));
    for h in headers.values().filter(|h| h.height() > 0) {
      let work = Work::of(h, &v);
      assert!(work.hashed_on(&v));
      assert_eq!(work.payload_hash(), Some(h.payload_hash()));
      assert_eq!(work.solve(h, &v).as_ref(), Some(h));
    }
  }

  /// The recorded answers of a `service.json`, by name.
  fn answers(file: &str, list: &str) -> BTreeMap<String, Json> {
    let json = Json::parse(&read(file)).expect("JSON");
    let Some(Json::Array(entries)) = json.get(list) else {
      panic!("no {list}")
    };
    entries
      .iter()
      .map(|e| {
        (
          e.get("name").and_then(Json::as_str).expect("a name").to_owned(),
          e.clone(),
        )
      })
      .collect()
  }

  fn body(entry: &Json) -> &str {
    entry.get("response").and_then(Json::as_str).expect("a text body")
  }

  fn known(headers: BTreeMap<BlockHash, BlockHeader>) -> Known {
    Known(headers)
  }

  /// Every chain's genesis header is the reference's: built over the
  /// pinned payload hashes, stale ones included.
  #[test]
  fn evm_development_genesis_headers_are_the_references() {
    let v = ChainwebVersion::evm_development();
    let recorded = headers(&read("evm-development/headers.json"));
    let genesis: Vec<&BlockHeader> = recorded.values().filter(|h| h.height() == 0).collect();
    assert_eq!(genesis.len(), 98);
    for h in genesis {
      let pin = genesis_payload_hash(&v, h.chain()).expect("pinned");
      assert_eq!(
        genesis_header(&v, h.chain(), pin).as_ref(),
        Some(h),
        "chain {}",
        h.chain()
      );
    }
  }

  /// Every block the reference mined validates here, its proof-of-work
  /// hash is the update stream's and its work is the work the reference
  /// issued: 286 bytes where the header's are 322.
  #[test]
  fn evm_development_blocks_validate_and_hash_their_work() {
    let v = ChainwebVersion::evm_development();
    let recorded = headers(&read("evm-development/headers.json"));
    let pows = pow_hashes(&read("evm-development/header-updates.txt"));
    let works = works(&read("evm-development/work.json"));
    let versions = Versions::new(vec![v.clone()]);
    let mined: Vec<BlockHeader> = recorded.values().filter(|h| h.height() > 0).cloned().collect();
    assert!(mined.len() >= 50, "{} blocks", mined.len());
    let known = known(recorded);
    for h in &mined {
      validate(&versions, i64::MAX, &known, h, h.hash()).unwrap_or_else(|e| panic!("{}: {e}", h.hash()));
      let work = WorkHeader::of(h, &v);
      assert_eq!(work.work.as_bytes().len(), 286);
      assert_eq!(h.encode_without_hash().len(), 322);
      assert!(works.contains(&work), "no work for {}", h.hash());
      if let Some(pow) = pows.get(&h.hash()) {
        assert_eq!(&big_endian(h.pow_hash(&v)), pow, "{}", h.hash());
      }
    }
    assert!(pows.len() >= mined.len() - 1, "{} events", pows.len());
  }

  /// Every Minimal payload the reference served re-encodes to its bytes,
  /// writes its JSON byte for byte, hashes to what its header commits to
  /// and pays the reward divided among 98 chains in `GStu`.
  #[test]
  fn minimal_payloads_are_the_references() {
    let v = ChainwebVersion::evm_development();
    let json = Json::parse(&read("evm-development/payloads.json")).expect("JSON");
    let Some(Json::Array(answers)) = json.get("payloads") else {
      panic!("no payloads")
    };
    let number = |e: &Json, k: &str| match e.get(k) {
      Some(Json::Number(n)) => n.parse::<u64>().expect("a number"),
      _ => panic!("no {k}"),
    };
    let mut checked = 0;
    for e in answers {
      let chain = ChainId(u32::try_from(number(e, "chain")).expect("a chain"));
      let Some(ProviderKind::Minimal) = v.provider(chain) else {
        continue;
      };
      let height = number(e, "height");
      if height == 0 {
        assert_eq!(number(e, "status"), 404, "genesis by its pin");
        continue;
      }
      assert_eq!(number(e, "status"), 200);
      let hash = e
        .get("payloadHash")
        .and_then(Json::as_str)
        .and_then(PayloadHash::parse)
        .expect("hash");
      let payload = if let Some(b) = e.get("responseBase64").and_then(Json::as_str) {
        let bytes = decode_base64url(b.as_bytes()).expect("base64url");
        let p = MinimalPayload::decode(&bytes).expect("a payload");
        assert_eq!(p.encode(), bytes);
        p
      } else {
        let text = body(e);
        let p = MinimalPayload::from_json(text).expect("a payload");
        assert_eq!(p.to_json(), text);
        p
      };
      assert_eq!(payload.hash(), hash);
      assert_eq!(
        (payload.version, payload.chain, payload.height),
        (v.code, chain, height)
      );
      assert_eq!(MinerReward(payload.reward), miner_reward(height, 98));
      checked += 1;
    }
    assert!(checked >= 4 * 40, "{checked} answers");
  }

  /// The Minimal genesis payloads: the provider stores and serves each
  /// under the hash of its own version code, while evm-development pins
  /// the hashes computed with evm-testnet's code, which evm-testnet pins
  /// correctly.
  #[test]
  fn minimal_genesis_payloads_and_their_pins() {
    let dev = ChainwebVersion::evm_development();
    let testnet = ChainwebVersion::evm_testnet();
    for chain in (25..98).map(ChainId) {
      let stale = MinimalPayload::genesis(testnet.code, chain, 0).hash();
      assert_eq!(genesis_payload_hash(&dev, chain), Some(stale), "{chain}");
      assert_eq!(genesis_payload_hash(&testnet, chain), Some(stale), "{chain}");
      assert_ne!(MinimalPayload::genesis(dev.code, chain, 0).hash(), stale);
    }
    let json = Json::parse(&read("evm-development/minimal-genesis.json")).expect("JSON");
    let Some(Json::Array(answers)) = json.get("genesis") else {
      panic!("no genesis")
    };
    assert_eq!(answers.len(), 6);
    for e in answers {
      let Some(Json::Number(chain)) = e.get("chain") else {
        panic!("chain")
      };
      let chain = ChainId(chain.parse().expect("a chain"));
      let bytes = decode_base64url(
        e.get("responseBase64")
          .and_then(Json::as_str)
          .expect("a body")
          .as_bytes(),
      )
      .expect("base64url");
      let ours = MinimalPayload::genesis(dev.code, chain, 0);
      assert_eq!(bytes, ours.encode());
      assert_eq!(
        e.get("storedHash").and_then(Json::as_str),
        Some(ours.hash().to_string().as_str())
      );
    }
  }

  /// The branch lists a cut's 98 chains, `/info`'s, and a header's
  /// adjacent parents in the order of a `HashMap` keyed by the bare
  /// chain number, and a cut's id follows it.
  #[test]
  fn evm_development_lists_chains_in_the_branchs_order() {
    let service = answers("evm-development/service.json", "service");
    let mut expected: Vec<ChainId> = (0..98).map(ChainId).collect();
    expected.sort_by_key(|c| chain_order_on("evm-development", *c));
    let info = Json::parse(body(&service["info"])).expect("JSON");
    let Some(Json::Array(listed)) = info.get("nodeChains") else {
      panic!("no nodeChains")
    };
    let listed: Vec<ChainId> = listed
      .iter()
      .filter_map(Json::as_str)
      .map(|c| ChainId(c.parse().expect("a chain")))
      .collect();
    assert_eq!(listed, expected);
    assert_eq!(&listed[..6], &[0, 32, 64, 96, 1, 33].map(ChainId));
    let text = body(&service["cut"]);
    let cut = CutHashes::parse(text).expect("a cut");
    assert_eq!(cut.to_json(), text);
    let recorded = headers(&read("evm-development/headers.json"));
    let heads: Vec<&BlockHeader> = cut
      .hashes
      .values()
      .map(|(_, hash)| recorded.get(hash).expect("a recorded head"))
      .collect();
    assert_eq!(CutHashes::of(heads, "evm-development", None).to_json(), text);
    // The page asks for heights 0 and 1, below which a recording may
    // have mined further.
    let page = body(&service["header object"]);
    for h in recorded
      .values()
      .filter(|h| h.chain() == ChainId(25) && h.height() <= 1)
    {
      assert!(page.contains(&h.to_object_json("evm-development")), "{}", h.hash());
    }
  }
}

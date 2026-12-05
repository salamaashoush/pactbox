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

  use kda_chainweb_fixtures::read;
  use kda_chainweb_genesis::genesis_payload;
  use kda_chainweb_header::{BlockHash, BlockHeader, Headers, Versions, Work, WorkHeader, genesis_header, validate};
  use kda_chainweb_version::{ChainId, ChainwebVersion, Fork, ForkHeight, Forks, OnChains};
  use kda_pact_crypto::{decode_base64url, encode_base16};
  use kda_pact_value::json::Json;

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
    let known = Known(window.into_iter().chain(genesis).collect());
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
}

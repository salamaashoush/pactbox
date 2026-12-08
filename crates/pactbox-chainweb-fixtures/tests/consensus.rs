//! Consensus validation of real mainnet headers, without the network:
//! `fixtures/mainnet01-headers.json` (windows of headers on every chain
//! across mainnet's difficulty forks, its twenty-chain transition, a fork
//! number increase and recent epochs, recorded from a kda-community
//! bootstrap node; `README.md` has the provenance) and the parents the
//! blocks of `fixtures/mainnet01-recent.json` need. Every header whose
//! parents were recorded validates as Chainweb validates it, the genesis
//! headers validate as their own parents, the recorded cuts braid, and
//! each failure kind Chainweb reports is triggered by a mutated header.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{
    BlockHash, BlockHeader, Cut, CutError, Failure, Headers, ValidationError, Versions, genesis_header, validate,
  };
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork};
  use pactbox_crypto::decode_base64url;
  use pactbox_value::json::Json;

  const SECOND: i64 = 1_000_000;

  /// Mainnet's headers: the recorded ones and every chain's genesis.
  struct Mainnet {
    v: ChainwebVersion,
    headers: BTreeMap<(ChainId, BlockHash), BlockHeader>,
    genesis: BTreeMap<ChainId, BlockHeader>,
    /// When the headers were recorded, the clock they are validated at.
    recorded: i64,
  }

  impl Headers for Mainnet {
    fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.headers.get(&(chain, *hash))
    }

    fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader> {
      (code == self.v.code).then(|| self.genesis.get(&chain)).flatten()
    }
  }

  fn header(text: &str) -> BlockHeader {
    let bytes = decode_base64url(text.as_bytes()).expect("base64url");
    let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
    assert_eq!(header.hash(), carried);
    header
  }

  fn mainnet() -> Mainnet {
    let v = ChainwebVersion::mainnet01();
    let json = Json::parse(include_str!("../fixtures/mainnet01-headers.json")).expect("JSON");
    assert_eq!(json.get("version").and_then(Json::as_str), Some("mainnet01"));
    let recorded = match json.get("recorded") {
      Some(Json::Number(n)) => n.parse::<i64>().expect("seconds") * SECOND,
      _ => panic!("no recording time"),
    };
    let Some(Json::Object(chains)) = json.get("headers") else {
      panic!("no headers")
    };
    let mut headers = BTreeMap::new();
    for list in chains.values() {
      for h in list.as_array().expect("headers") {
        let h = header(h.as_str().expect("base64url"));
        headers.insert((h.chain(), h.hash()), h);
      }
    }
    let recent = Json::parse(include_str!("../fixtures/mainnet01-recent.json")).expect("JSON");
    let Some(Json::Object(chains)) = recent.get("chains") else {
      panic!("no chains")
    };
    for blocks in chains.values() {
      for b in blocks.as_array().expect("blocks") {
        let h = header(b.get("header").and_then(Json::as_str).expect("header"));
        headers.insert((h.chain(), h.hash()), h);
      }
    }
    let genesis: BTreeMap<ChainId, BlockHeader> = v
      .graph
      .chains()
      .map(|c| {
        let payload = genesis_payload(&v, c).expect("recorded").expect("valid");
        (
          c,
          genesis_header(&v, c, payload.payload.hash).expect("a genesis header"),
        )
      })
      .collect();
    for g in genesis.values() {
      headers.insert((g.chain(), g.hash()), g.clone());
    }
    Mainnet {
      v,
      headers,
      genesis,
      recorded,
    }
  }

  impl Mainnet {
    /// Whether everything `h`'s validation looks up was recorded.
    fn has_parents(&self, h: &BlockHeader) -> bool {
      let genesis = self.v.genesis_height(h.chain()) == Some(h.height());
      (genesis || self.headers.contains_key(&(h.chain(), h.parent())))
        && h
          .fields()
          .adjacents
          .iter()
          .all(|(c, a)| self.headers.contains_key(&(*c, *a)) || (genesis && self.genesis.contains_key(c)))
    }

    fn check(&self, h: &BlockHeader) -> Result<(), ValidationError> {
      validate(&Versions::known(), self.recorded, self, h, h.hash())
    }

    fn at(&self, chain: u32, height: u64) -> Vec<&BlockHeader> {
      self
        .headers
        .values()
        .filter(|h| h.chain() == ChainId(chain) && h.height() == height)
        .collect()
    }

    /// The header at `height` on `chain` that a recorded header at the next
    /// height builds on, or the only one.
    fn canonical(&self, chain: u32, height: u64) -> &BlockHeader {
      let candidates = self.at(chain, height);
      let next = self.at(chain, height + 1);
      candidates
        .iter()
        .copied()
        .find(|c| next.iter().any(|n| n.parent() == c.hash()))
        .or_else(|| (candidates.len() == 1).then(|| candidates[0]))
        .unwrap_or_else(|| panic!("no canonical header at {height} on chain {chain}"))
    }

    fn cut_at(&self, heights: impl IntoIterator<Item = (u32, u64)>) -> BTreeMap<ChainId, BlockHeader> {
      heights
        .into_iter()
        .map(|(c, h)| {
          let header = if self.v.genesis_height(ChainId(c)) == Some(h) {
            self.genesis[&ChainId(c)].clone()
          } else {
            self.canonical(c, h).clone()
          };
          (ChainId(c), header)
        })
        .collect()
    }
  }

  #[test]
  fn recorded_headers_validate() {
    let m = mainnet();
    let mut validated = 0;
    let mut boundaries = Vec::new();
    for h in m.headers.values() {
      if !m.has_parents(h) {
        continue;
      }
      m.check(h)
        .unwrap_or_else(|e| panic!("chain {} height {}: {e:?}", h.chain(), h.height()));
      validated += 1;
      if h.height() > 0 && m.v.is_last_in_epoch(h.height() - 1) && !boundaries.contains(&h.height()) {
        boundaries.push(h.height());
      }
    }
    // The 1,040 distinct recorded headers (the 1,033 windows and the
    // recent blocks), all but the 201 at the bottom of a window above
    // genesis, whose parents were not recorded. Genesis headers are their
    // own parents.
    assert_eq!(validated, 839);
    boundaries.sort_unstable();
    assert_eq!(
      boundaries,
      [
        12, 240, 452_760, 452_880, 771_360, 771_480, 852_120, 7_156_800, 7_430_280, 7_430_400, 7_439_040
      ]
    );
  }

  /// Each era of the difficulty adjustment, and each rule change, is
  /// crossed by headers that validate.
  #[test]
  fn the_windows_cross_mainnets_forks() {
    let m = mainnet();
    let validated_at = |height: u64| {
      (0..20)
        .flat_map(|c| m.at(c, height))
        .filter(|h| m.has_parents(h))
        .count()
    };
    let v = &m.v;
    let c0 = ChainId(0);
    // The first epochs adjust every 12 blocks with the legacy rule,
    // measured to the new block's creation time and with emergency
    // adjustments possible.
    assert!(!v.forks.active(Fork::SlowEpoch, c0, 11, 0));
    assert!(!v.forks.active(Fork::OldTargetGuard, c0, 11, 0));
    assert_eq!(validated_at(12), 10);
    assert_eq!(validated_at(240), 10);
    // The last legacy epoch measured to the new block, then to the parent.
    assert!(!v.forks.active(Fork::OldTargetGuard, c0, 452_759, 0));
    assert!(v.forks.active(Fork::OldTargetGuard, c0, 452_879, 0));
    assert_eq!(validated_at(452_760), 10);
    assert_eq!(validated_at(452_880), 10);
    // The last legacy adjustment and the first averaged one.
    assert!(!v.forks.active(Fork::OldDaGuard, c0, 771_360, 0));
    assert!(v.forks.active(Fork::OldDaGuard, c0, 771_480, 0));
    assert_eq!(validated_at(771_360), 10);
    assert_eq!(validated_at(771_480), 10);
    for h in [771_413, 771_414, 771_415, 771_416] {
      assert_eq!(validated_at(h), 10, "{h}");
    }
    // Fork votes are checked from skipFeatureFlagValidation.
    for h in [530_499, 530_500, 530_501] {
      assert_eq!(validated_at(h), 10, "{h}");
    }
    // The twenty-chain transition: the new chains' first blocks, and the
    // first epoch boundary all twenty chains adjust at together.
    for h in [852_054, 852_055, 852_056, 852_057] {
      assert_eq!(validated_at(h), 20, "{h}");
    }
    assert_eq!(validated_at(852_120), 20);
    // The fork number went to 1 at the start of the fork epoch at
    // 7,156,800, once the last epoch's votes decided it.
    let start = m.canonical(0, 7_156_800);
    let parent = m.canonical(0, 7_156_799);
    assert!(v.is_fork_epoch_start(7_156_800));
    assert!(v.votes_decide(parent.fork_votes()));
    assert_eq!((parent.fork_number(), start.fork_number()), (0, 1));
    assert_eq!(validated_at(7_156_800), 20);
    // Votes are counted at the end of a fork epoch and reset at its start.
    assert!(!v.is_fork_vote_block(7_430_280));
    assert!(v.is_fork_vote_block(7_430_279));
    assert_eq!(validated_at(7_430_280), 20);
    assert_eq!(validated_at(7_430_400), 20);
  }

  #[test]
  fn genesis_headers_are_their_own_parents() {
    let m = mainnet();
    for g in m.genesis.values() {
      assert_eq!(m.check(g), Ok(()), "chain {}", g.chain());
    }
    // A genesis header is checked against its version's genesis target.
    let mut fields = m.genesis[&ChainId(12)].fields().clone();
    fields.target = m.genesis[&ChainId(3)].fields().target;
    let forged = BlockHeader::new(fields);
    assert_eq!(
      m.check(&forged),
      Err(ValidationError::Invalid(vec![Failure::IncorrectGenesisTarget]))
    );
    // Chainweb's genesis parent check reads, by operator precedence, as
    // always true: a genesis header with another parent hash validates.
    let mut fields = m.genesis[&ChainId(3)].fields().clone();
    fields.parent = m.genesis[&ChainId(4)].parent();
    assert_eq!(m.check(&BlockHeader::new(fields)), Ok(()));
  }

  /// Mutations of recent headers trigger the failure kinds not already
  /// covered by chainweb-node's own cases (`pactbox-chainweb-header`'s
  /// `tests/reference.rs`).
  #[test]
  fn mutated_recent_headers_fail() {
    let m = mainnet();
    let h = m.canonical(5, 7_439_005);
    let fail = |fields: pactbox_chainweb_header::HeaderFields, claimed: BlockHash| {
      validate(&Versions::known(), m.recorded, &m, &BlockHeader::new(fields), claimed)
    };
    let mut f = h.fields().clone();
    f.adjacents[1].1 = BlockHash([7; 32]);
    assert_eq!(
      fail(f, h.hash()),
      Err(ValidationError::Invalid(vec![Failure::MissingAdjacentParent]))
    );
    let mut f = h.fields().clone();
    f.version = 0x0000_0006;
    assert_eq!(fail(f, h.hash()), Err(ValidationError::UnknownVersion(6)));
    let mut f = h.fields().clone();
    f.chain = ChainId(20);
    assert_eq!(
      fail(f, h.hash()),
      Err(ValidationError::UnknownChain {
        version: 5,
        chain: ChainId(20)
      })
    );
    // A block in the future of the clock it is validated at.
    assert_eq!(
      validate(&Versions::known(), h.creation_time() - 1, &m, h, h.hash()),
      Err(ValidationError::Invalid(vec![Failure::BlockInTheFuture]))
    );
    // Proof of work alone: the header's own hash is claimed, so only the
    // nonce makes it invalid.
    let mut f = h.fields().clone();
    f.nonce ^= 1;
    let forged = BlockHeader::new(f.clone());
    assert_eq!(
      fail(f, forged.hash()),
      Err(ValidationError::Invalid(vec![Failure::IncorrectPow]))
    );
  }

  #[test]
  fn recorded_cuts_braid() {
    let m = mainnet();
    let versions = Versions::known();
    let ten = |h: u64| (0..10).map(move |c| (c, h));
    let twenty = |h: u64| (0..20).map(move |c| (c, h));

    // Ten chains before the transition, twenty once every chain is there.
    for h in [1, 13, 452_760, 771_480, 852_053] {
      assert!(Cut::new(&versions, m.cut_at(ten(h))).is_ok(), "{h}");
    }
    for h in [852_054, 852_056, 852_120, 7_156_800, 7_430_280, 7_430_400, 7_439_040] {
      assert!(Cut::new(&versions, m.cut_at(twenty(h))).is_ok(), "{h}");
    }
    // Mid-transition, the new chains' first blocks name the old chains'
    // headers, which follow the old graph and do not name them back.
    let transition = ten(852_054).chain((10..20).map(|c| (c, 852_055)));
    assert!(Cut::new(&versions, m.cut_at(transition)).is_ok());
    // Adjacent chains one block apart braid; two apart do not.
    let mixed = twenty(852_056).map(|(c, h)| (c, if c % 2 == 0 { h - 1 } else { h }));
    assert!(Cut::new(&versions, m.cut_at(mixed)).is_ok());
    let apart = twenty(852_056).map(|(c, h)| (c, if c == 0 { h - 2 } else { h }));
    assert!(matches!(
      Cut::new(&versions, m.cut_at(apart)),
      Err(CutError::InvalidPair { .. })
    ));
    // The new chains join only when every old chain has reached the
    // twenty-chain graph's height.
    assert!(matches!(
      Cut::new(&versions, m.cut_at(ten(852_054))),
      Err(CutError::Chains { .. })
    ));
    let early = ten(852_053).chain((10..20).map(|c| (c, 852_054)));
    assert!(matches!(
      Cut::new(&versions, m.cut_at(early)),
      Err(CutError::Chains { .. })
    ));
    // A header of the wrong branch on one chain does not braid.
    let mut forged = m.cut_at(ten(13));
    forged.insert(ChainId(4), {
      let mut f = m.canonical(4, 13).fields().clone();
      f.parent = BlockHash([1; 32]);
      BlockHeader::new(f)
    });
    assert!(matches!(Cut::new(&versions, forged), Err(CutError::InvalidPair { .. })));
  }

  /// Extending the last ten-chain cut header by header to the twenty-chain
  /// graph: the new chains' genesis headers join as the last old chain
  /// reaches 852,054, then their first blocks extend the cut.
  #[test]
  fn cuts_extend_across_the_twenty_chain_transition() {
    let m = mainnet();
    let versions = Versions::known();
    let mut cut = Cut::new(&versions, m.cut_at((0..10).map(|c| (c, 852_053)))).expect("a cut");
    for c in 0..10 {
      assert_eq!(cut.headers().len(), 10);
      cut = cut
        .extend(&versions, m.canonical(c, 852_054).clone(), &m)
        .unwrap_or_else(|e| panic!("chain {c}: {e}"));
    }
    assert_eq!(cut.headers().len(), 20);
    assert_eq!(cut.get(ChainId(15)), m.genesis.get(&ChainId(15)));
    for height in [852_055, 852_056] {
      for c in 0..20 {
        cut = cut
          .extend(&versions, m.canonical(c, height).clone(), &m)
          .unwrap_or_else(|e| panic!("chain {c} at {height}: {e}"));
      }
    }
    assert_eq!(
      Cut::new(&versions, cut.headers().clone()).map(|c| c.height()),
      Ok(20 * 852_056)
    );
    // A header the cut already has does not extend it, nor one whose
    // adjacent parent the cut has passed.
    assert!(matches!(
      cut.extend(&versions, m.canonical(3, 852_056).clone(), &m),
      Err(CutError::NonMonotonic { .. })
    ));
    let behind = Cut::new(&versions, m.cut_at((0..20).map(|c| (c, 852_056)))).expect("a cut");
    let mut f = m.canonical(3, 852_057).fields().clone();
    f.adjacents[0].1 = m.canonical(f.adjacents[0].0.0, 852_054).hash();
    assert!(matches!(
      behind.extend(&versions, BlockHeader::new(f), &m),
      Err(CutError::InvalidExtension { .. })
    ));
  }
}

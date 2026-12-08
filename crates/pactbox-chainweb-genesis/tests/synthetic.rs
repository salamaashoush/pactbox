//! Networks no public node serves, grown from their genesis headers:
//! development (no proof of work, the first epoch's start faked, every
//! fork from genesis) and testnet04 (the legacy difficulty adjustment,
//! proof of work), each over several difficulty epochs with block times
//! that move the target, and testnet04 across its twenty-chain transition.
//! Every block is made as a miner makes it (`child_fields`, a nonce found
//! where the target is within reach) and must validate; every round's
//! headers must form a cut.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_genesis::genesis_payload;
  use pactbox_chainweb_header::{
    BlockHash, BlockHeader, Cut, Failure, Headers, ValidationError, Versions, child_fields, difficulty, genesis_header,
    validate,
  };
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, MAX_TARGET};

  const SECOND: i64 = 1_000_000;

  struct Net {
    v: ChainwebVersion,
    headers: BTreeMap<(ChainId, BlockHash), BlockHeader>,
    genesis: BTreeMap<ChainId, BlockHeader>,
  }

  impl Headers for Net {
    fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.headers.get(&(chain, *hash))
    }

    fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader> {
      (code == self.v.code).then(|| self.genesis.get(&chain)).flatten()
    }
  }

  impl Net {
    fn new(v: ChainwebVersion) -> Self {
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
      let headers = genesis.values().map(|g| ((g.chain(), g.hash()), g.clone())).collect();
      Self { v, headers, genesis }
    }

    fn genesis_cut(&self) -> BTreeMap<ChainId, BlockHeader> {
      self
        .genesis
        .iter()
        .filter(|(c, _)| self.v.genesis_height(**c) == Some(0))
        .map(|(c, g)| (*c, g.clone()))
        .collect()
    }
  }

  #[derive(Default, Debug)]
  struct Grown {
    validated: usize,
    /// Headers whose target was out of reach to mine, which fail only
    /// their proof of work.
    unmined: usize,
    /// Heights at which a new difficulty epoch started with a target
    /// other than its parent's.
    retargets: Vec<u64>,
  }

  /// Grows every chain of `cut` a block per round for `rounds` rounds, a
  /// round taking `spacing(round)`, validating every block and every
  /// round's cut.
  fn grow(net: &mut Net, cut: &mut BTreeMap<ChainId, BlockHeader>, rounds: u64, spacing: impl Fn(u64) -> i64) -> Grown {
    let versions = Versions::known();
    let mut grown = Grown::default();
    let mut time = cut.values().map(BlockHeader::creation_time).max().expect("a cut");
    for round in 0..rounds {
      time += spacing(round);
      let height = cut.values().map(BlockHeader::height).min().expect("a cut");
      let graph = net.v.graph_at(height).clone();
      let mut grown_cut = BTreeMap::new();
      for (&chain, parent) in cut.iter() {
        let adjacents: Vec<&BlockHeader> = graph.adjacent(chain).iter().map(|a| &cut[a]).collect();
        let payload = PayloadHash(parent.payload_hash().0);
        let creation = time + i64::from(chain.0);
        let mut fields = child_fields(&net.v, parent, &adjacents, payload, creation, 0, net.v.fork_number)
          .unwrap_or_else(|e| panic!("chain {chain} at {height}: {e}"));
        let reachable = difficulty::difficulty(&fields.target).is_ok_and(|d| d[3..].iter().all(|b| *b == 0));
        let unminable = !net.v.cheats.disable_pow && !reachable;
        if !net.v.cheats.disable_pow && reachable {
          while !difficulty::meets_target(&fields.target, &BlockHeader::new(fields.clone()).pow_hash(&net.v)) {
            fields.nonce += 1;
          }
        }
        if fields.target != *parent.target() {
          grown.retargets.push(fields.height);
        }
        let header = BlockHeader::new(fields);
        match validate(&versions, creation, net, &header, header.hash()) {
          Ok(()) => grown.validated += 1,
          Err(ValidationError::Invalid(f)) if f == [Failure::IncorrectPow] && unminable => grown.unmined += 1,
          Err(e) => panic!("chain {chain} at {}: {e:?}", header.height()),
        }
        net.headers.insert((chain, header.hash()), header.clone());
        grown_cut.insert(chain, header);
      }
      let min = grown_cut.values().map(BlockHeader::height).min().expect("a cut");
      for (chain, g) in &net.genesis {
        if net.v.genesis_height(*chain) == Some(min) {
          grown_cut.insert(*chain, g.clone());
        }
      }
      Cut::new(&versions, grown_cut.clone()).unwrap_or_else(|e| panic!("round {round}: {e}"));
      *cut = grown_cut;
    }
    grown.retargets.dedup();
    grown
  }

  /// Block times that make the difficulty rise, then fall.
  fn uneven(round: u64) -> i64 {
    if (round / 30).is_multiple_of(2) {
      20 * SECOND
    } else {
      45 * SECOND
    }
  }

  #[test]
  fn development_grows_from_genesis() {
    let mut net = Net::new(ChainwebVersion::development());
    let mut cut = net.genesis_cut();
    let grown = grow(&mut net, &mut cut, 250, uneven);
    assert_eq!(grown.validated, 20 * 250);
    // The first window adjusts every 12 blocks, then every 120.
    assert_eq!(grown.retargets, [12, 24, 36, 48, 60, 72, 84, 96, 108, 120, 240]);
    // Without proof of work a target of zero is not refused for its work,
    // and its difficulty is an arithmetic error, as Chainweb's division
    // by zero is.
    let parent = &cut[&ChainId(0)];
    let adjacents: Vec<&BlockHeader> = net.v.graph.adjacent(ChainId(0)).iter().map(|a| &cut[a]).collect();
    let time = parent.creation_time() + 30 * SECOND;
    let mut fields = child_fields(&net.v, parent, &adjacents, PayloadHash([0; 32]), time, 0, 1).expect("fields");
    fields.target = [0; 32];
    let zero = BlockHeader::new(fields);
    assert_eq!(
      validate(&Versions::known(), time, &net, &zero, zero.hash()),
      Err(ValidationError::Arithmetic(difficulty::ArithmeticError::ZeroTarget))
    );
  }

  #[test]
  fn testnet04_grows_from_genesis() {
    let mut net = Net::new(ChainwebVersion::testnet04());
    let mut cut = net.genesis_cut();
    let grown = grow(&mut net, &mut cut, 250, uneven);
    assert_eq!((grown.validated, grown.unmined), (10 * 250, 0));
    // Faster blocks than the target raise the difficulty from the
    // easiest; slower ones cannot lower the largest target further.
    assert_eq!(grown.retargets, [12, 24, 48, 60, 72, 84, 108, 120]);
    assert!(cut.values().all(|h| *h.target() != MAX_TARGET));
  }

  /// testnet04's ten chains from a cut just below the twenty-chain graph,
  /// through the new chains' genesis and first epoch boundary.
  #[test]
  fn testnet04_grows_to_twenty_chains() {
    let v = ChainwebVersion::testnet04();
    let to_twenty = v.genesis_height(ChainId(10)).expect("chain 10");
    let mut net = Net::new(v);
    let start = to_twenty - 4;
    let time = 1_600_000_000 * SECOND;
    let mut cut: BTreeMap<ChainId, BlockHeader> = net
      .genesis_cut()
      .into_iter()
      .map(|(c, g)| {
        let mut f = g.fields().clone();
        f.height = start;
        f.creation_time = time + i64::from(c.0);
        f.epoch_start = time - 3600 * SECOND;
        let h = BlockHeader::new(f);
        net.headers.insert((c, h.hash()), h.clone());
        (c, h)
      })
      .collect();
    let grown = grow(&mut net, &mut cut, 40, |_| 30 * SECOND);
    assert_eq!(cut.len(), 20);
    // The new chains start from a target far beyond this test's mining, so
    // their blocks are checked for every rule but proof of work until the
    // epoch boundary averages their targets with the old chains'.
    assert_eq!((grown.validated, grown.unmined), (10 * 40 + 10, 10 * 35));
    assert!(grown.retargets.contains(&(to_twenty - to_twenty % 120 + 120)));
  }
}

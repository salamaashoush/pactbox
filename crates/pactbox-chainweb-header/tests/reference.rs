//! chainweb-node's own header validation cases
//! (`test/unit/Chainweb/Test/BlockHeader/Validation.hs` at the revision
//! `pactbox-chainweb-genesis`'s README names): real mainnet headers with their
//! parents and adjacent parents, each mutated the way the reference test
//! mutates it and expected to fail with exactly the failure kinds it
//! expects.
//!
//! Chainweb mutates a header's fields and keeps the hash it carries, and
//! looks parents up by the hash they are stored under, so here a mutated
//! header keeps its claimed hash and mutated parents stay filed under
//! theirs.

#[cfg(test)]
mod tests {
  use pactbox_chainweb_header::{
    BlockHash, BlockHeader, Failure, HeaderFields, Headers, ValidationError, Versions, fork_number, fork_state,
    fork_votes, next_fork_state, validate,
  };
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base64url;

  use Failure::{
    AdjacentChainMismatch, AdjacentParentChainMismatch, BlockInTheFuture, ChainMismatch, CreatedBeforeParent,
    IncorrectEpoch, IncorrectForkNumber, IncorrectHash, IncorrectHeight, IncorrectPow, IncorrectTarget,
    IncorrectWeight, InvalidAdjacentVersion, InvalidForkVotes, MissingParent, UnknownForkNumber, VersionMismatch,
  };

  struct Fixture {
    header: &'static str,
    parent: &'static str,
    adjacents: [&'static str; 3],
  }

  const SECOND: i64 = 1_000_000;
  const MINUTE: i64 = 60 * SECOND;
  const HOUR: i64 = 60 * MINUTE;
  const RECAP: u32 = 1;

  /// A header with its parents, each with the hash it is known by.
  #[derive(Clone)]
  struct Case {
    header: HeaderFields,
    claimed: BlockHash,
    parent: HeaderFields,
    parent_hash: BlockHash,
    adjacents: Vec<(HeaderFields, BlockHash)>,
  }

  fn decode(text: &str) -> (HeaderFields, BlockHash) {
    let bytes = decode_base64url(text.as_bytes()).expect("base64url");
    let (header, carried) = BlockHeader::decode(&bytes).expect("a header");
    assert_eq!(header.hash(), carried);
    (header.fields().clone(), carried)
  }

  impl Case {
    fn of(f: &Fixture) -> Self {
      let (header, claimed) = decode(f.header);
      let (parent, parent_hash) = decode(f.parent);
      Self {
        header,
        claimed,
        parent,
        parent_hash,
        adjacents: f.adjacents.iter().map(|a| decode(a)).collect(),
      }
    }

    fn h(mut self, f: impl FnOnce(&mut HeaderFields)) -> Self {
      f(&mut self.header);
      self
    }

    fn p(mut self, f: impl FnOnce(&mut HeaderFields)) -> Self {
      f(&mut self.parent);
      self
    }

    fn a(mut self, f: impl Fn(&mut HeaderFields)) -> Self {
      for (a, _) in &mut self.adjacents {
        f(a);
      }
      self
    }

    fn a0(mut self, f: impl FnOnce(&mut HeaderFields)) -> Self {
      f(&mut self.adjacents[0].0);
      self
    }

    fn a1(mut self, f: impl FnOnce(&mut HeaderFields)) -> Self {
      f(&mut self.adjacents[1].0);
      self
    }

    fn check(&self, expected: &[Failure]) {
      let store = Store {
        entries: std::iter::once((self.claimed, BlockHeader::new(self.header.clone())))
          .chain(std::iter::once((
            self.parent_hash,
            BlockHeader::new(self.parent.clone()),
          )))
          .chain(self.adjacents.iter().map(|(a, h)| (*h, BlockHeader::new(a.clone()))))
          .collect(),
      };
      let header = BlockHeader::new(self.header.clone());
      let now = 1_795_700_000 * SECOND;
      let mut actual = match validate(&Versions::known(), now, &store, &header, self.claimed) {
        Ok(()) => Vec::new(),
        Err(ValidationError::Invalid(failures)) => failures,
        Err(e) => panic!("{e:?}"),
      };
      let mut expected = expected.to_vec();
      actual.sort_unstable();
      expected.sort_unstable();
      assert_eq!(actual, expected, "height {}", self.header.height);
    }
  }

  /// Chainweb's test lookup: by stored hash alone, the first entry first.
  struct Store {
    entries: Vec<(BlockHash, BlockHeader)>,
  }

  impl Headers for Store {
    fn header(&self, _: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.entries.iter().find(|(h, _)| h == hash).map(|(_, b)| b)
    }

    fn genesis(&self, _: u32, _: ChainId) -> Option<&BlockHeader> {
      None
    }
  }

  fn flip_bit0(bytes: &mut [u8; 32]) {
    bytes[0] ^= 1;
  }

  fn set_votes(f: &mut HeaderFields, votes: u32) {
    f.fork_state = fork_state(fork_number(f.fork_state), votes);
  }

  fn add_votes(f: &mut HeaderFields, add: u32) {
    set_votes(f, fork_votes(f.fork_state).wrapping_add(add));
  }

  fn set_number(f: &mut HeaderFields, number: u32) {
    f.fork_state = fork_state(number, fork_votes(f.fork_state));
  }

  #[test]
  fn mainnet_headers_validate() {
    for f in [
      &MAINNET_318266,
      &MAINNET_475492,
      &MAINNET_6321599,
      &MAINNET_6321600,
      &MAINNET_6326122,
      &MAINNET_6326123,
      &LEGACY_DA,
    ] {
      Case::of(f).check(&[]);
    }
  }

  #[test]
  fn invalid_headers() {
    let hdr = Case::of(&MAINNET_318266);
    let parent_time = hdr.parent.creation_time;
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      (
        hdr.clone().h(|h| h.creation_time = i64::MAX),
        vec![IncorrectHash, IncorrectPow, BlockInTheFuture],
      ),
      (
        hdr.clone().h(|h| h.creation_time += SECOND),
        vec![IncorrectHash, IncorrectPow],
      ),
      (
        Case {
          claimed: BlockHash([0; 32]),
          ..hdr.clone()
        },
        vec![IncorrectHash],
      ),
      (
        hdr.clone().h(|h| h.creation_time = parent_time),
        vec![IncorrectHash, IncorrectPow, CreatedBeforeParent],
      ),
      (
        {
          let mut c = hdr.clone();
          flip_bit0(&mut c.claimed.0);
          c
        },
        vec![IncorrectHash],
      ),
      (
        hdr.clone().h(|h| flip_bit0(&mut h.target)),
        vec![IncorrectHash, IncorrectPow, IncorrectTarget],
      ),
      (
        hdr.clone().p(|p| p.height = 318_359),
        vec![IncorrectHeight, IncorrectEpoch, IncorrectTarget],
      ),
      (hdr.clone().h(|h| flip_bit0(&mut h.parent.0)), vec![MissingParent]),
      (
        hdr.clone().h(|h| flip_bit0(&mut h.payload_hash.0)),
        vec![IncorrectHash, IncorrectPow],
      ),
      (
        hdr.clone().h(|h| h.epoch_start += SECOND),
        vec![IncorrectHash, IncorrectPow, IncorrectEpoch],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  #[test]
  fn invalid_headers_continued() {
    let hdr = Case::of(&MAINNET_318266);
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      (
        hdr.clone().h(|h| h.chain = ChainId(1)),
        vec![IncorrectHash, IncorrectPow, ChainMismatch, AdjacentChainMismatch],
      ),
      (
        hdr.clone().h(|h| h.version = RECAP),
        vec![
          IncorrectHash,
          IncorrectPow,
          UnknownForkNumber,
          VersionMismatch,
          InvalidForkVotes,
          IncorrectForkNumber,
          CreatedBeforeParent,
          AdjacentChainMismatch,
          InvalidAdjacentVersion,
          InvalidForkVotes,
        ],
      ),
      (
        hdr.clone().h(|h| {
          h.weight = [0; 32];
          h.weight[0] = 10;
        }),
        vec![IncorrectHash, IncorrectPow, IncorrectWeight],
      ),
      (
        hdr.clone().h(|h| h.weight[0] = h.weight[0].wrapping_add(1)),
        vec![IncorrectHash, IncorrectPow, IncorrectWeight],
      ),
      (
        hdr.clone().h(|h| h.height = 10),
        vec![IncorrectHash, IncorrectPow, IncorrectHeight],
      ),
      (
        hdr.clone().h(|h| h.height += 1),
        vec![IncorrectHash, IncorrectPow, IncorrectHeight],
      ),
      (hdr.clone().h(|h| h.nonce = 0), vec![IncorrectHash, IncorrectPow]),
      (hdr.clone().h(|h| h.nonce += 1), vec![IncorrectHash, IncorrectPow]),
      (
        hdr.clone().h(|h| {
          h.fork_state = 1 << 56;
          h.height = 530_499;
        }),
        vec![IncorrectHash, IncorrectPow, IncorrectHeight],
      ),
      (
        hdr.clone().h(|h| {
          h.fork_state = 1 << 56;
          h.height = 530_500;
        }),
        vec![
          IncorrectHash,
          IncorrectPow,
          InvalidForkVotes,
          IncorrectForkNumber,
          IncorrectHeight,
          InvalidForkVotes,
        ],
      ),
      (
        hdr.clone().h(|h| h.adjacents.clear()),
        vec![IncorrectHash, IncorrectPow, AdjacentChainMismatch],
      ),
      (hdr.clone().a(|a| a.version = RECAP), vec![InvalidAdjacentVersion]),
      (
        hdr.clone().a0(|a| a.chain = ChainId(0)),
        vec![AdjacentParentChainMismatch],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  #[test]
  fn fork_state_rules() {
    let hdr0 = Case::of(&MAINNET_475492);
    let hdr = Case::of(&MAINNET_6326122);
    let hp = [IncorrectHash, IncorrectPow];
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      // Before skipFeatureFlagValidation nothing is checked.
      (
        hdr0.clone().h(|h| set_number(h, fork_number(h.fork_state) + 1)),
        hp.to_vec(),
      ),
      (hdr0.clone().h(|h| add_votes(h, 1000)), hp.to_vec()),
      (hdr0.clone().h(|h| add_votes(h, 2000)), hp.to_vec()),
      (hdr0.clone().h(|h| add_votes(h, 1)), hp.to_vec()),
      // A vote block.
      (
        hdr.clone().h(|h| set_number(h, fork_number(h.fork_state) + 1)),
        vec![IncorrectHash, IncorrectPow, IncorrectForkNumber],
      ),
      (hdr.clone().h(|h| add_votes(h, 1000)), hp.to_vec()),
      (
        hdr.clone().h(|h| add_votes(h, 1)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes, InvalidForkVotes],
      ),
      (
        hdr.clone().h(|h| add_votes(h, 2000)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes, InvalidForkVotes],
      ),
      (
        hdr.clone().p(|p| set_votes(p, 1000)).h(|h| set_votes(h, 1000)),
        hp.to_vec(),
      ),
      (
        hdr.clone().p(|p| set_votes(p, 1000)).h(|h| set_votes(h, 2000)),
        hp.to_vec(),
      ),
      (
        hdr.clone().p(|p| set_votes(p, 2000)).h(|h| set_votes(h, 0)),
        vec![InvalidForkVotes, InvalidForkVotes],
      ),
      (
        hdr.clone().p(|p| set_votes(p, 2000)).h(|h| set_votes(h, 1999)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes, InvalidForkVotes],
      ),
      (
        hdr.clone().p(|p| set_number(p, 250)).h(|h| set_number(h, 250)),
        vec![IncorrectHash, IncorrectPow, UnknownForkNumber],
      ),
      (
        hdr.clone().p(|p| set_number(p, 250)).h(|h| set_number(h, 249)),
        vec![IncorrectHash, IncorrectPow, IncorrectForkNumber, UnknownForkNumber],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  #[test]
  fn fork_epoch_end() {
    let hdr1 = Case::of(&MAINNET_6321599);
    let hp = [IncorrectHash, IncorrectPow];
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      // The end of a fork epoch counts the votes.
      (
        hdr1.clone().h(|h| add_votes(h, 1000)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes],
      ),
      (
        hdr1.clone().p(|p| set_votes(p, 1000)).h(|h| set_votes(h, 1000)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes],
      ),
      (
        hdr1
          .clone()
          .p(|p| set_votes(p, 1000))
          .a(|a| set_votes(a, 1000))
          .h(|h| set_votes(h, 1000)),
        hp.to_vec(),
      ),
      (
        hdr1
          .clone()
          .p(|p| set_votes(p, 1000))
          .a0(|a| set_votes(a, 1000))
          .h(|h| set_votes(h, 500)),
        hp.to_vec(),
      ),
      (
        hdr1
          .clone()
          .p(|p| set_votes(p, 1000))
          .a0(|a| set_votes(a, 1000))
          .a1(|a| set_votes(a, 1000))
          .h(|h| set_votes(h, 500)),
        vec![IncorrectHash, IncorrectPow, InvalidForkVotes],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  #[test]
  fn fork_epoch_start() {
    let hdr2 = Case::of(&MAINNET_6321600);
    let hp = [IncorrectHash, IncorrectPow];
    let number = fork_number(hdr2.parent.fork_state);
    let casting = ChainwebVersion::mainnet01().fork_vote_casting_length;
    let votes = |n: u64| u32::try_from(n).expect("small") * 1000;
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      // The start of a fork epoch resets the votes and decides the number.
      (hdr2.clone().p(|p| add_votes(p, 2000)).h(|h| set_votes(h, 0)), vec![]),
      (
        hdr2.clone().p(|p| add_votes(p, 2000)).h(|h| set_votes(h, 1000)),
        hp.to_vec(),
      ),
      (
        hdr2.clone().p(|p| add_votes(p, 2000)).h(|h| set_votes(h, 2000)),
        vec![
          IncorrectHash,
          IncorrectPow,
          InvalidForkVotes,
          InvalidForkVotes,
          InvalidForkVotes,
        ],
      ),
      (
        hdr2.clone().p(|p| add_votes(p, 2000)).h(|h| set_votes(h, 3000)),
        vec![
          IncorrectHash,
          IncorrectPow,
          InvalidForkVotes,
          InvalidForkVotes,
          InvalidForkVotes,
        ],
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting + 120)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number)),
        vec![IncorrectForkNumber],
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting + 120)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number + 1)),
        hp.to_vec(),
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting * 2 / 3 - 1)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number)),
        vec![],
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting * 2 / 3 - 1)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number + 1)),
        vec![IncorrectHash, IncorrectPow, IncorrectForkNumber],
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting * 2 / 3 + 1)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number + 1)),
        hp.to_vec(),
      ),
      (
        hdr2
          .clone()
          .p(|p| set_votes(p, votes(casting * 2 / 3 + 1)))
          .h(|h| set_votes(h, 0))
          .h(|h| set_number(h, number)),
        vec![IncorrectForkNumber],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  fn double(target: &[u8; 32]) -> [u8; 32] {
    let mut out = [0; 32];
    let mut carry = 0u16;
    for (o, t) in out.iter_mut().zip(target) {
      let v = u16::from(*t) * 2 + carry;
      *o = v.to_le_bytes()[0];
      carry = v >> 8;
    }
    out
  }

  fn half_up(target: &[u8; 32]) -> [u8; 32] {
    let mut out = [0; 32];
    let mut rem = 0u16;
    for i in (0..32).rev() {
      let v = (rem << 8) | u16::from(target[i]);
      out[i] = (v / 2).to_le_bytes()[0];
      rem = v % 2;
    }
    if rem == 1 {
      for o in &mut out {
        let (v, carry) = o.overflowing_add(1);
        *o = v;
        if !carry {
          break;
        }
      }
    }
    out
  }

  /// Chainweb's case of a recap-development epoch boundary built from a
  /// mainnet header: the parent's and adjacent parents' one-hour epochs
  /// leave the target unchanged.
  fn da_case() -> Case {
    let base = Case::of(&MAINNET_318266);
    let mainnet = ChainwebVersion::mainnet01();
    let parent = BlockHeader::new(base.parent.clone());
    let adjacents: Vec<BlockHeader> = base
      .adjacents
      .iter()
      .map(|(a, _)| BlockHeader::new(a.clone()))
      .collect();
    let adjacent_refs: Vec<&BlockHeader> = adjacents.iter().collect();
    let state = next_fork_state(&mainnet, &parent, &adjacent_refs, parent.fork_number());
    let target = base.parent.target;
    base
      .h(|h| {
        h.version = RECAP;
        h.fork_state = state;
        h.height = 600_000;
        h.epoch_start = HOUR;
        h.target = target;
        h.creation_time = 2 * HOUR;
      })
      .p(|p| {
        p.version = RECAP;
        p.creation_time = HOUR;
        p.epoch_start = 0;
        p.height = 599_999;
      })
      .a(|a| {
        a.version = RECAP;
        a.creation_time = HOUR;
        a.target = target;
        a.epoch_start = 0;
      })
  }

  #[test]
  fn difficulty_adjustment() {
    let hdr = da_case();
    let target = hdr.parent.target;
    let expected = [IncorrectHash, IncorrectPow, AdjacentChainMismatch, UnknownForkNumber];
    let with = |extra: &[Failure]| [extra, &expected[..]].concat();
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      (hdr.clone(), expected.to_vec()),
      (
        hdr.clone().h(|h| h.epoch_start = SECOND + HOUR),
        with(&[IncorrectEpoch]),
      ),
      (
        hdr
          .clone()
          .p(|p| p.creation_time = 2 * HOUR)
          .a(|a| a.creation_time = 2 * HOUR)
          .h(|h| {
            h.epoch_start = 2 * HOUR;
            h.target = double(&target);
            h.creation_time = 3 * HOUR;
          }),
        with(&[IncorrectWeight]),
      ),
      (
        hdr
          .clone()
          .p(|p| p.creation_time = 30 * MINUTE)
          .a(|a| a.creation_time = 30 * MINUTE)
          .h(|h| {
            h.epoch_start = 30 * MINUTE;
            h.target = half_up(&target);
            h.creation_time = 3 * HOUR;
          }),
        with(&[IncorrectWeight]),
      ),
      (
        hdr.clone().p(|p| p.creation_time = 30 * MINUTE).h(|h| {
          h.epoch_start = 30 * MINUTE;
          h.target = target;
          h.creation_time = 3 * HOUR;
        }),
        with(&[IncorrectTarget]),
      ),
      (
        hdr.clone().p(|p| p.creation_time = 30 * MINUTE).h(|h| {
          h.epoch_start = 30 * MINUTE;
          h.target = double(&target);
          h.creation_time = 3 * HOUR;
        }),
        with(&[IncorrectWeight, IncorrectTarget]),
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  #[test]
  fn legacy_difficulty_adjustment() {
    let hdr = Case::of(&LEGACY_DA);
    let cases: Vec<(Case, Vec<Failure>)> = vec![
      (hdr.clone(), vec![]),
      (
        hdr.clone().h(|h| h.target[0] = h.target[0].wrapping_add(1)),
        vec![IncorrectHash, IncorrectPow, IncorrectWeight, IncorrectTarget],
      ),
      (hdr.clone().p(|p| p.epoch_start = 0), vec![IncorrectTarget]),
      (
        hdr.clone().p(|p| p.creation_time = 0),
        vec![IncorrectTarget, IncorrectEpoch],
      ),
    ];
    for (case, expected) in cases {
      case.check(&expected);
    }
  }

  const LEGACY_DA: Fixture = Fixture {
    header: "AAAAAAAAAAA_z6O3cKYFALWkfYX5u1mHlFtc6m2WzkGyfpxOiulPgdj213nd8hNCAwACAAAAKNL9BjFylWotmGlC3rla-zHjLWZCDGG47may6L1ae9kDAAAA7_-rMA7UiQz_XeraRer-t8P2e_8-Re9HI1RaWMmAyQAFAAAArdgCPhV4s40pYFtd33MfIvT_aNmSQC8BAl7Kszbi_m3ompSQKQSQuVbBqJHsmwTQvJlyxtaXrHyzZAAAAAAAAOtnvFu0Pe4bQU_3jXijQkKuxRQkwpmROWLrEcU4EmB3AAAAAP4UmaUADZnXBwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAwCcJAAAAAAAFAAAAomkWtXCmBQABfTg_apMwAEiTnEtTDSfsw05RrfAUyla41lBEhgeIvc01oE_HRwWw",
    parent: "AAAAAAAAAACiaRa1cKYFAFmK5kokRr2Fr1ThRJgyGZMDeYdjtR39rDLQCJTCCRLAAwACAAAAqop56-rmaZlP3cJ8ovBMFh0b13YKJKusxDQ6e-rY5qYDAAAA6OdCZnblItB_EHfWRU8HoVTTa8JCG3bcsfHqSCPuLXkFAAAAiSc1iYB55Z_WBNNNbXbBYxorn4UE5e9To3pkGAyFVg1nyi1HTRbA2OW66_x5xU7Jgj8tiqTiDb5WZAAAAAAAAPoy4IlkdUrT13QLpkmjs-O_Tfcdin9_XxN5p5QYNzDzAAAAAC6_SZU0gpbXBwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAvycJAAAAAAAFAAAAim-83W-mBQAQDFzNxfwJALWkfYX5u1mHlFtc6m2WzkGyfpxOiulPgdj213nd8hNC",
    adjacents: [
      "AAAAAAAAAADGdEe1cKYFAIknNYmAeeWf1gTTTW12wWMaK5-FBOXvU6N6ZBgMhVYNAwAAAAAAWYrmSiRGvYWvVOFEmDIZkwN5h2O1Hf2sMtAIlMIJEsAGAAAAoMmMNHSLx2wpeeJn8lXRAQZub-WogHiPaGYjgy0qIiYJAAAAWxaxAJCLTuupkbNvOep8LDFEGk-6m6w9C-BSUX3aMztULiyLjgVYj-tJ3mh0jTliCJ8-ae90BDymawAAAAAAAL2hV48ZKfa-SbrWH9tHcDW9Oj70qbf2d1LPyqhX13K0BQAAACvhOnkx9qxiBwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAvycJAAAAAAAFAAAA2_xh3G-mBQAAVugAKTcyAK3YAj4VeLONKWBbXd9zHyL0_2jZkkAvAQJeyrM24v5t",
      "AAAAAAAAAAB9T2i0cKYFAKqKeevq5mmZT93CfKLwTBYdG9d2CiSrrMQ0Onvq2OamAwAAAAAAWYrmSiRGvYWvVOFEmDIZkwN5h2O1Hf2sMtAIlMIJEsAEAAAAh7BgJ4wxjG-OKGOgKPajOT5ywh1l29syB19A9B-mdbsHAAAAKZlUzTfZQBCLI5MTAWzW0mvOORYiQ_btd49N3CWomCBUJiHnZBlRe74hC19btnFxBdWan7D-C04UYgAAAAAAAIyzoodCtQ9Kdczg9pzXeqVPncAn6WgmscfupIb-n-bbAgAAAIiXRcBcsif7BwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAvycJAAAAAAAFAAAAUjDf3G-mBQADAeXeuu4hAyjS_QYxcpVqLZhpQt65Wvsx4y1mQgxhuO5msui9WnvZ",
      "AAAAAAAAAAAaeyy1cKYFAOjnQmZ25SLQfxB31kVPB6FU02vCQht23LHx6kgj7i15AwAAAAAAWYrmSiRGvYWvVOFEmDIZkwN5h2O1Hf2sMtAIlMIJEsABAAAAV6d6LbiVwJ28s-N5uMmVpXxGEA-CwWMBCgiH16XGZcQIAAAAYB68abZbinHjE2RW-F_imNz8YelXj5KRsKy0CoX3bJWPPdqLJ59WXprzBoRWm317ioRu1dW-vP9ZYgAAAAAAAI5y7btLk5ykQLaB9x0OGNEvcScbtsagoPN2F7bgbx23AwAAAJ3kLThfYhvcBwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAvycJAAAAAAAFAAAAeMMA3G-mBQAJgYTO0ebsAO__qzAO1IkM_13q2kXq_rfD9nv_PkXvRyNUWljJgMkA",
    ],
  };

  const MAINNET_318266: Fixture = Fixture {
    header: "AEbpAIzqpiins1r8v54FAJru7keLmw3rHfSVm9wkTHWQBBTwEPwEg8RA99vzMuj-AwACAAAAy7QSAHoIeFj0JXide_co-OaEzzYWbeZhAfphXI8-IR0GAAAAa-PzO_zUmk1yLOyt2kD3iI6cehKqQ_KdK8D6qZ-X6X4IAAAA79Vw2kqbVDHm9WDzksFwxZcmx5OJJNW-ge7jVa3HiHbtgKwxXj4Eovf97ELmo_iBruVLoK_Yann5LQIAAAAAAL701u70FOrdivm6quNUsKgfi2L8zYHeyOI0j2gfP16jBwAAANz0ZdfSwLZkAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAOtsEAAAAAAAFAAAAT3hhzb-eBQAAAPvI7fkAAFFuYkCHZRcNl1k3-A1EZvyPxhiFKdHZwZRTqos57aiO",
    parent: "AFHBANxHkLyt2kf7v54FAByxfFrR-pBP8iMLDNKO0SSt-ntTEh1IVT2E4mSPkq02AwACAAAAfaGIEe7a-wGT8OdEXz9RvlzJVkJgmEPmzk42bzjQOi0GAAAAjFsgdB2riCtIs0j40vovGGfcFIZmKPnxEXEekcV28eUIAAAAQcKA2py0L5t1Z1u833Z93V5N4hoKv_7-ZejC_QKTCzTtgKwxXj4Eovf97ELmo_iBruVLoK_Yann5LQIAAAAAALFMJ1gcC8oKW90MW2xY07gN10bM2-GvdC7fDvKDDwAPBwAAAJkPwMVeS7ZkAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAOdsEAAAAAAAFAAAAT3hhzb-eBQAAAGFSDbQAAJru7keLmw3rHfSVm9wkTHWQBBTwEPwEg8RA99vzMuj-",
    adjacents: [
      "ACcMAPA_ii9z0Ez7v54FAEHCgNqctC-bdWdbvN92fd1eTeIaCr_-_mXowv0Ckws0AwADAAAAxnGpa89fzxURJdpCA92MZmlDtgG9AZFVPCsCwNyDly8HAAAAHLF8WtH6kE_yIwsM0o7RJK36e1MSHUhVPYTiZI-SrTYJAAAAzmf29gDZjNcpxkw3EP9JgnU3-ARNJ14NisscofzzARCjTKbuwLbdyjay0MQ3l7xPGULH_yLMDPh4LQIAAAAAADbjm8GoWvx_3YNJ47vz54_LXV95MTKI4drB2fk5AdPlCAAAADS2qD13VlhnAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAOdsEAAAAAAAFAAAA0wwnzb-eBQAAAAnWry0AAO_VcNpKm1Qx5vVg85LBcMWXJseTiSTVvoHu41Wtx4h2",
      "AAARACjupkPfZFz8v54FAIxbIHQdq4grSLNI-NL6Lxhn3BSGZij58RFxHpHFdvHlAwABAAAAfdHDK_Q8xoD-W0nBPPBPMOgs1VukuCImYwCNnaBUwOMFAAAA4eefM0SUltzJ0Qszo3N0R9B4w_ap2_M2e6nlKEqJmkoHAAAAHLF8WtH6kE_yIwsM0o7RJK36e1MSHUhVPYTiZI-SrTbiMNKcS7VzGITdCwrGSYWrFNQvGP7KAzjbLQIAAAAAABlK0LefdM1J4t_Qeg6xAVNNDKEOhiEmNKe6SK9N6TAZBgAAALFBPU7YDgRoAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAOdsEAAAAAAAFAAAA2eJ0y7-eBQAAAORH5OUAAGvj8zv81JpNcizsrdpA94iOnHoSqkPynSvA-qmfl-l-",
      "AABPAIw5kEeHUtD7v54FAH2hiBHu2vsBk_DnRF8_Ub5cyVZCYJhD5s5ONm840DotAwAAAAAAPYZZ2yg5iXsMOyKqKKUhrGaboexUhUVK8e-fhn3FzNkEAAAAu_A9WCeRoLM17g_jc0A2UnhvCQFe5LCtTnaze9LqajQHAAAAHLF8WtH6kE_yIwsM0o7RJK36e1MSHUhVPYTiZI-SrTbP1aVtUvTRaiRyg9hCVSPXuIpf3IjuwHaBKgIAAAAAABQWMBli4UbscIslyPPH2ItcNaY2_Fm7yFucQM86oqojAgAAAFy5ttLGN19tAQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAOdsEAAAAAAAFAAAAddFMzL-eBQAAALuSPmYAAMu0EgB6CHhY9CV4nXv3KPjmhM82Fm3mYQH6YVyPPiEd",
    ],
  };

  const MAINNET_475492: Fixture = Fixture {
    header: "AAAAAAAAAACnKMTLCqMFAPLMEAsBh7vLnOh9053meOcuahQ_ezuUWynN1sMwSWqQAwACAAAA_5afAofRZMA5Lz_ZG1Y0l6PJFTWueyU_4GbGWGtt_aoDAAAAs4MViuWgDm1nCgvyE5kzgG-_eZhCJupijIoh2z9cy0MFAAAA760lZUnDPEzHB6SKPbfOhFjpNNYDCuUXfxjvO3W4AckYhLsC8eqcLrj_VXvO_p1n4hz5QVR4ul3FpwAAAAAAAEQxBl7xgdFiynPSwT5ZNOcH8fiWKTdX9j09CUDn2irbAAAAAGHDHxemCKYkBAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAZEEHAAAAAAAFAAAAx9MnbwqjBQAdLDW8JkF8ALVfqYGwKAkKf4NHKGRn1autmwMCCgXM-ZHa2zwgRk3R",
    parent: "AAAAAAAAAABEtTTKCqMFAEjmr_NPBprFiWD_WhyvMzQCiHGxnE1sYKeKGTOPjvD5AwACAAAAMrWEo-w-oixyUqELYmgOvRU7Z7FTjPzNLJCYXu26OuIDAAAA4c_RjHJ0N4gH6uN3TLpowhFIUGFRUe1celP6BwyFBwAFAAAAF2p4lSHRyyPrQ8GF1akfJM9EfzYSSsx5NI5IHtavNXEYhLsC8eqcLrj_VXvO_p1n4hz5QVR4ul3FpwAAAAAAAPDGI9fJxK4qRkWzcPv64tL1wNu0j76Vws5_oXrHsrPxAAAAAGJcPGAFgqQkBAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAY0EHAAAAAAAFAAAAx9MnbwqjBQAAybvnn0-KAPLMEAsBh7vLnOh9053meOcuahQ_ezuUWynN1sMwSWqQ",
    adjacents: [
      "AAAAAAAAAADjy2TKCqMFABdqeJUh0csj60PBhdWpHyTPRH82EkrMeTSOSB7WrzVxAwAAAAAASOav808GmsWJYP9aHK8zNAKIcbGcTWxgp4oZM4-O8PkGAAAAR8k4YCs8tUNx_xN-6pBWwK6ZsQM4aVqNdChpN59IDoQJAAAAHq0_GIZUoec-dF3DHYqzMyJmaOdGdnaw4FtuQuO2LOvjgZy5BaDXFN80S7hBeqGZ2cWTwRs5c-2BtgAAAAAAAMYc1v2Uw5BO6zQXlJ5l5oGsLo-rGkpweUWRftVgIkeHBQAAAP8ehKwH-DP2AwAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAY0EHAAAAAAAFAAAAuHnmcQqjBQAAfJOEnJ3EAO-tJWVJwzxMxwekij23zoRY6TTWAwrlF38Y7zt1uAHJ",
      "AAAAAAAAAABpbsjKCqMFADK1hKPsPqIsclKhC2JoDr0VO2exU4z8zSyQmF7tujriAwAAAAAASOav808GmsWJYP9aHK8zNAKIcbGcTWxgp4oZM4-O8PkEAAAA9wHcfWI2MNTrJuoPxllY3pm7BVa4Zgr8Ojdufj4oLw4HAAAAe1EOiqoneVZjUWfvqItXpXBais2UiUeoqcvc32prVo4q7OJWUH7TcdN9wcJMzNuUmuZtySQqALShowAAAAAAACNm7rsELSjBjDerkGAB1JSp3Ink0NG0t7Wqupyi3cqBAgAAAHjeCa0pNJQ0BAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAY0EHAAAAAAAFAAAAf6OvbgqjBQAGddYi31ibAP-WnwKH0WTAOS8_2RtWNJejyRU1rnslP-Bmxlhrbf2q",
      "AAAAAAAAAABF8PnKCqMFAOHP0YxydDeIB-rjd0y6aMIRSFBhUVHtXHpT-gcMhQcAAwAAAAAASOav808GmsWJYP9aHK8zNAKIcbGcTWxgp4oZM4-O8PkBAAAA5fRcXeTuKnS5Q4DuydXASBIX29tMsytHjEP21Vf2Ah0IAAAAJvJibit6A2QiqrOZmRe9zJRjW7PtmLJ51hDMUh1UyX4MFPyyFPku-007fa_t4ax7z5uSCQnTRLz1pAAAAAAAAHkJOGZlsei0ZFfkYdc0bBM7I39OmrLZlJTegBfLHNSYAwAAAH1mw3DMvaAaBAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAY0EHAAAAAAAFAAAAhQs5cAqjBQAAKCAqaKcvALODFYrloA5tZwoL8hOZM4Bvv3mYQibqYoyKIds_XMtD",
    ],
  };

  const MAINNET_6321599: Fixture = Fixture {
    header: "AAAAAAAAAADkbOK8qUIGAErqtdJ81GDCMMFgxeIwMew9tO3hTljEOCKMNYLw1VkeAwAFAAAAwcy63dPjpUIuDOxd9wo5xVSiZikajymn6a075O5LRn8KAAAAOwAo3wpfLlSGMyTIiHQDPWl66RL3PAl5Ocv7CalKAF0PAAAAzhn6nhsIZedkTXHI2OsdGX2ByWuP6zDH53nbYuhNGgqMxa3IHfpOHmRmcuwyTdgPkOgvMYYryqVeAAAAAAAAADZyExanIQE5DJE9ZB0F4nE0G2J7gY3V74d4QwAK2q_lAAAAAO4ITfE64KWBLFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAv3VgAAAAAAAFAAAAIU3u6KhCBgDWUeflZRYKoD2ha_3IfZl3nhigrGZG5PFKYt5vsGh6TY6bO10cZ6iV",
    parent: "AAAAAAAAAABslEi7qUIGACj7AZW9Vkte1AgKrjuqRBTRcr3Mvy_FV0YkTSgz0N6zAwAFAAAAXEd0PM6l6XoBtNBTxhTNRsJbLn8L1MJ0e8IcG8h6TvkKAAAAp1YlI2HcbSlssAYZZTxJtIafQV2rSTdbkOzGPX_fRzQPAAAAvL2kzVpBlD2Kdzm9RRUUy5-ZqUTZO-gKiR_E_tFUyb-Mxa3IHfpOHmRmcuwyTdgPkOgvMYYryqVeAAAAAAAAAK229tCQqWjy2oLNSFGbjrcYanCcBmU5vlRDaSp5UwASAAAAAHcmyzVydPF-LFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAvnVgAAAAAAAFAAAAIU3u6KhCBgBEIkGRyb41k0rqtdJ81GDCMMFgxeIwMew9tO3hTljEOCKMNYLw1Vke",
    adjacents: [
      "AAAAAAAAAAATjoy8qUIGAFxHdDzOpel6AbTQU8YUzUbCWy5_C9TCdHvCHBvIek75AwAAAAAAKPsBlb1WS17UCAquO6pEFNFyvcy_L8VXRiRNKDPQ3rMHAAAAtu24rFjWNvDdtSjeitACnjr2mmhbxhmU4VfGZ23d1VMIAAAAMkQooEWfaXJw1liX87P_kXeUuHmbgfJITV66WjnMZO3wbCKrZg5RLzyBTYJuIWukp4y3M4hN19peAAAAAAAAAGHafKXb-s3k5GEQRXNia_38QsY9joXVHh-5W2BUSpXbBQAAAA4Eb5aYPU65K1ICAAAAAAAAAAAAAAAAAAAAAAAAAAAAvnVgAAAAAAAFAAAAY5W_6ahCBgD_bA_L6YjLZ8HMut3T46VCLgzsXfcKOcVUomYpGo8pp-mtO-TuS0Z_",
      "AAAAAAAAAAAzq0W7qUIGAKdWJSNh3G0pbLAGGWU8SbSGn0Fdq0k3W5Dsxj1_30c0AwAAAAAAKPsBlb1WS17UCAquO6pEFNFyvcy_L8VXRiRNKDPQ3rMLAAAAClFapQDLHLRD3aAFqb2V7gzM0h1RmRud-4DpSr4JxkQTAAAAsh5AfwMyDvvAPDQ2jFEkX8ErSUtiFzclBV5XBYY2TyeU8z0Qi5oYmuyx_jEsazhgqZ5QzQNQq_heAAAAAAAAAAR6NoCC_zgY_CcrpVh6wmEIzMfY2h7zkST26Y8sKHY5CgAAAFUY6iybXTKPFFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAvnVgAAAAAAAFAAAAs64d6ahCBgA4piV-WN0XkjsAKN8KXy5UhjMkyIh0Az1peukS9zwJeTnL-wmpSgBd",
      "AAAAAAAAAADz6Sm7qUIGALy9pM1aQZQ9inc5vUUVFMufmalE2TvoCokfxP7RVMm_AwAAAAAAKPsBlb1WS17UCAquO6pEFNFyvcy_L8VXRiRNKDPQ3rMOAAAA_a6mCUpjlh-0u_ylDCgwZRTmoHge5Pt3Bn-8MK36S_cQAAAASLYNLxbMDBGNuSn_afQDcKUdg2N8d96jUxnZZR54HcoEoyymQsM6uk4gnlLMs6s1zUepHIh4685eAAAAAAAAAD5JuLycrXXJGsmc1KpNq-asCPXJQ8KsqYUIse4ZTreLDwAAAN60c_FW7eMGFFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAvnVgAAAAAAAFAAAA-B-U6KhCBgAzMCfK3uQOYs4Z-p4bCGXnZE1xyNjrHRl9gclrj-swx-d522LoTRoK",
    ],
  };

  const MAINNET_6321600: Fixture = Fixture {
    header: "AAAAAAAAAAANZku_qUIGAD2ha_3IfZl3nhigrGZG5PFKYt5vsGh6TY6bO10cZ6iVAwAFAAAAcsFm3g5DIqDtQb2mWPOAH_oInypK_Czr_TRCrp-2qS4KAAAAzMnWf0KX3FjRJN_iUaHZx2Yv7gv_UQxsJtOvIBVHpvEPAAAAXBFz4-qe0cj3a5zwYY1aSR2O783dbdfNpHqFcbh-PJ6B05Rjv8-pzEkaEvR-uVo2kh8UrTxnvfZdAAAAAAAAADYR5b0EHyNPZ7PGKPQUx-NoXscUeucl83_6Vs1L99HdAAAAAF8YsrX1VV-ELFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAwHVgAAAAAAAFAAAA5GzivKlCBgB2CSV3HSKdfPtROsut_7VjkhCH-E6QYcEUk1aJsUEC8C8RaG0DBY2_",
    parent: "AAAAAAAAAADkbOK8qUIGAErqtdJ81GDCMMFgxeIwMew9tO3hTljEOCKMNYLw1VkeAwAFAAAAwcy63dPjpUIuDOxd9wo5xVSiZikajymn6a075O5LRn8KAAAAOwAo3wpfLlSGMyTIiHQDPWl66RL3PAl5Ocv7CalKAF0PAAAAzhn6nhsIZedkTXHI2OsdGX2ByWuP6zDH53nbYuhNGgqMxa3IHfpOHmRmcuwyTdgPkOgvMYYryqVeAAAAAAAAADZyExanIQE5DJE9ZB0F4nE0G2J7gY3V74d4QwAK2q_lAAAAAO4ITfE64KWBLFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAv3VgAAAAAAAFAAAAIU3u6KhCBgDWUeflZRYKoD2ha_3IfZl3nhigrGZG5PFKYt5vsGh6TY6bO10cZ6iV",
    adjacents: [
      "AAAAAAAAAABv_k69qUIGAMHMut3T46VCLgzsXfcKOcVUomYpGo8pp-mtO-TuS0Z_AwAAAAAASuq10nzUYMIwwWDF4jAx7D207eFOWMQ4Iow1gvDVWR4HAAAAg0lPrNDq4gGyqneJYv-cptgp-CW3etrxL_NdlVURGrMIAAAA2IuXh5kMcspjp4TvSRdNf5gEwbUYCXNqGImNV3p29nvwbCKrZg5RLzyBTYJuIWukp4y3M4hN19peAAAAAAAAAIo7s6lgENppqdsqxYgvNqgEBIvAVoHmOryceo4xuk-VBQAAAKPSYtIdJgG8K1ICAAAAAAAAAAAAAAAAAAAAAAAAAAAAv3VgAAAAAAAFAAAAY5W_6ahCBgD9Zi-ZXW9KsnLBZt4OQyKg7UG9pljzgB_6CJ8qSvws6_00Qq6ftqku",
      "AAAAAAAAAACJGvO-qUIGADsAKN8KXy5UhjMkyIh0Az1peukS9zwJeTnL-wmpSgBdAwAAAAAASuq10nzUYMIwwWDF4jAx7D207eFOWMQ4Iow1gvDVWR4LAAAAL27uWSy88TsqeJ0ktSsvV6mMIk6e4AsgLL1ABku4XV8TAAAAm_UMpdSy3Ye0Ahk4dvFO7wa_MWiPDH0k7IjcICROMK-U8z0Qi5oYmuyx_jEsazhgqZ5QzQNQq_heAAAAAAAAAMq9Yfa1UfbrtlmJ1_IED4uads9BCDwJI-cqceenaNarCgAAACxwGh0hbeSRFFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAv3VgAAAAAAAFAAAAs64d6ahCBgAMpVdM4gBxeMzJ1n9Cl9xY0STf4lGh2cdmL-4L_1EMbCbTryAVR6bx",
      "AAAAAAAAAADN0se9qUIGAM4Z-p4bCGXnZE1xyNjrHRl9gclrj-swx-d522LoTRoKAwAAAAAASuq10nzUYMIwwWDF4jAx7D207eFOWMQ4Iow1gvDVWR4OAAAAkLFCpU1MfxXYVxNGyxGkoPvL9r76KH0GDqGrPFyV8TcQAAAAekjQVjq4DuPGDcB4X0EKOnP1XUMF-HWD5OPUn-rySwIEoyymQsM6uk4gnlLMs6s1zUepHIh4685eAAAAAAAAAHzCrp7_9mBJVUofOGGkHN09ZM8tdCV8eRzgixtNLsRfDwAAANyRDi28LJcJFFICAAAAAAAAAAAAAAAAAAAAAAAAAAAAv3VgAAAAAAAFAAAA-B-U6KhCBgDPdD2Lc4VTIlwRc-PqntHI92uc8GGNWkkdju_N3W3XzaR6hXG4fjye",
    ],
  };

  const MAINNET_6326122: Fixture = Fixture {
    header: "AAAAAAAAAAAqEbRkyUIGAErkjXAZksxOrJJ9_yWsGXmR2-7PLQXj-egE2MGADlVuAwAFAAAAvY7ZzQ25m2OF1xo_u4PdplvSNAyA7tD23JK80KEQyRoKAAAABG_JSLkgpikZcGUXKrgnra_mH6NtbOKLXAyY1SZtdEgPAAAAJj85k10xzWVEih9kGpvUp1cjxqXCGqbXXbRC4ftSnGlWVIRpxqk3nMbCaAs1N3MiJP4pbsS24FJmAAAAAAAAAFVRDdzh8cwftq1OCLznnEXtAWs23No8ieHfP_K9BS-KAAAAAAmv7Z2hz_19WlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaodgAAAAAAAFAAAAY-dC18hCBgBBIDIJPAHEKE8w1sP7q3j8x2w0NI3FVqqZdKa0DYQL6D3Qmn2M0jGt",
    parent: "AAAAAAAAAAChAupjyUIGANiFdvMIWp_ju7l-_R_O-SOpHLGVNTYnbM7HgtZVecCpAwAFAAAATN-wBWveMrd2_NquzbvIufU0EvplxGDw10PU-s-32lYKAAAA46Z3xj6yOvP0Tzg50mQT9NC65sQwiyyOrbG72RjxqIMPAAAAZ2w6RhnbUVf5PCL_d4hy1f-8Xt2-baJ3lVj3ISgwVrRWVIRpxqk3nMbCaAs1N3MiJP4pbsS24FJmAAAAAAAAAKQE1ZBSu-cGZOYycv11Z00VVhINXQAzNwOD_3BHhwmgAAAAADBR1syGVX17WlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaYdgAAAAAAAFAAAAY-dC18hCBgBQJWBZhTZGPkrkjXAZksxOrJJ9_yWsGXmR2-7PLQXj-egE2MGADlVu",
    adjacents: [
      "AAAAAAAAAAAwFJhkyUIGAEzfsAVr3jK3dvzars27yLn1NBL6ZcRg8NdD1PrPt9pWAwAAAAAA2IV28whan-O7uX79H875I6kcsZU1NidszseC1lV5wKkHAAAAL-fZuds4DKn039O6ZXTxXffmvDAgmouWwi3idWyJWwAIAAAABGjPCyThBGHt7newXOUaFOVC0KeM0FlXAukb6UQ3pS1h4c2sReizxZqlwtzy1Ke1pHYxpJy_WChmAAAAAAAAAKgz8jols_l9CsAqlNHCxUvHzm6frQfkE9fzyD3gXvb5BQAAAI2N6IFYWcq2WVICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaYdgAAAAAAAFAAAAKz1U18hCBgAlEE8VUX1LIr2O2c0NuZtjhdcaP7uD3aZb0jQMgO7Q9tySvNChEMka",
      "AAAAAAAAAABrauZiyUIGAOOmd8Y-sjrz9E84OdJkE_TQuubEMIssjq2xu9kY8aiDAwAAAAAA2IV28whan-O7uX79H875I6kcsZU1NidszseC1lV5wKkLAAAAP3-Mje9H9iv9FPFxdG2aXRtLmEBe-2mrJi2A4AwJxSkTAAAAzC_KPaKRpTZXuANLM-u6PmH0bnPYpdmn6pG6CmY5GJ_D7ZlqTba36lnJsTsIancoww7-80DB8kVmAAAAAAAAALDIcUfna6BtbTWuF5s2ildbsB3UGLcVWQG2UsJNbs5rCgAAACJ-sl77Nm2NQlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaYdgAAAAAAAFAAAAANBY2MhCBgB4IFWFDr2KnwRvyUi5IKYpGXBlFyq4J62v5h-jbWzii1wMmNUmbXRI",
      "AAAAAAAAAABeGaljyUIGAGdsOkYZ21FX-Twi_3eIctX_vF7dvm2id5VY9yEoMFa0AwAAAAAA2IV28whan-O7uX79H875I6kcsZU1NidszseC1lV5wKkOAAAAXZHxkQPHqwm4tYpBSKtc068oJPydEhjp_kentfvc49sQAAAA7x84Ch3gCLUY7osydZf9mNRzUPgfYITtd_KGZNwwkJA-B1a-ePDkmTuHTUlk5YeNf7clt73uz8BlAAAAAAAAAMnuCE80e-a4v564Ru86UnMFv34tFZVUaeEWJoByKMYMDwAAAPqsyZPVHeUCQlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaYdgAAAAAAAFAAAAagET1shCBgA7KC14h640jCY_OZNdMc1lRIofZBqb1KdXI8alwhqm1120QuH7Upxp",
    ],
  };

  const MAINNET_6326123: Fixture = Fixture {
    header: "AAAAAAAAAAAGZmBnyUIGAE8w1sP7q3j8x2w0NI3FVqqZdKa0DYQL6D3Qmn2M0jGtAwAFAAAAaKJ8NbpwJLO9Y6Fw-BiSUa8FOsx_dQD8v9SW6tOrbHYKAAAATRwvZd-7F-HR4k98kMPncHsrhFMUPD0wH_Pi228v00APAAAAkEh_PW2APnFclf6FmFhS821y4adwnEFosG7L8_5LVYtWVIRpxqk3nMbCaAs1N3MiJP4pbsS24FJmAAAAAAAAAFzn3j7jZsY4kC4qg85hL3J-P-z7ayqopscHc5kmRru2AAAAAOIMBW-8SX6AWlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAa4dgAAAAAAAFAAAAY-dC18hCBgAFdTEo0KuoiKBa9IgIWTpPcM24qflo3ZTkzfJmX1Z-bu1bJ-4Za3XK",
    parent: "AAAAAAAAAAAqEbRkyUIGAErkjXAZksxOrJJ9_yWsGXmR2-7PLQXj-egE2MGADlVuAwAFAAAAvY7ZzQ25m2OF1xo_u4PdplvSNAyA7tD23JK80KEQyRoKAAAABG_JSLkgpikZcGUXKrgnra_mH6NtbOKLXAyY1SZtdEgPAAAAJj85k10xzWVEih9kGpvUp1cjxqXCGqbXXbRC4ftSnGlWVIRpxqk3nMbCaAs1N3MiJP4pbsS24FJmAAAAAAAAAFVRDdzh8cwftq1OCLznnEXtAWs23No8ieHfP_K9BS-KAAAAAAmv7Z2hz_19WlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaodgAAAAAAAFAAAAY-dC18hCBgBBIDIJPAHEKE8w1sP7q3j8x2w0NI3FVqqZdKa0DYQL6D3Qmn2M0jGt",
    adjacents: [
      "AAAAAAAAAACz7Y9lyUIGAL2O2c0NuZtjhdcaP7uD3aZb0jQMgO7Q9tySvNChEMkaAwAAAAAASuSNcBmSzE6skn3_JawZeZHb7s8tBeP56ATYwYAOVW4HAAAAFdKo9zn5ql2pN5O3tZp0JWpbktfy6zojur-Q6VVCIvkIAAAA1TsrO72AI8U4TPjaQim713Qet9x8Rb8rqboJq3Gv0qlh4c2sReizxZqlwtzy1Ke1pHYxpJy_WChmAAAAAAAAAE97E83uN_ixiRiwt_E9Sj6yYbNLsxOHV3TbFfIR_zyPBQAAAPYf9WgZ3ku5WVICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaodgAAAAAAAFAAAAKz1U18hCBgA7KAlhBSHqRGiifDW6cCSzvWOhcPgYklGvBTrMf3UA_L_UlurTq2x2",
      "AAAAAAAAAAA4u3BlyUIGAARvyUi5IKYpGXBlFyq4J62v5h-jbWzii1wMmNUmbXRIAwAAAAAASuSNcBmSzE6skn3_JawZeZHb7s8tBeP56ATYwYAOVW4LAAAAmb8fwIXBTIazxlpIQFPytsVehpp84GRQOgj8PjlvGi8TAAAAZ70hnqbhX8hft05VvQV9N8iEYmnbriBrcefeQiHDkM3D7ZlqTba36lnJsTsIancoww7-80DB8kVmAAAAAAAAAO4MEV4v6lPPzg1h1TF7Nmd69n2o1GhpF5x8I89dmPZoCgAAABUhL4IOAu6PQlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaodgAAAAAAAFAAAAANBY2MhCBgDONC-15wdGgE0cL2Xfuxfh0eJPfJDD53B7K4RTFDw9MB_z4ttvL9NA",
      "AAAAAAAAAACBN_tkyUIGACY_OZNdMc1lRIofZBqb1KdXI8alwhqm1120QuH7UpxpAwAAAAAASuSNcBmSzE6skn3_JawZeZHb7s8tBeP56ATYwYAOVW4OAAAAfoLIDaWE5pbRBv9Y287JswmhksqwsJGs5a_KVWsVOpwQAAAAp62_wP5swyl6EVw_AUP3B6uf5dQ0ToiShK68bRlRI-Y-B1a-ePDkmTuHTUlk5YeNf7clt73uz8BlAAAAAAAAAIxiIpzB44QiabdOzLONhTENWBpFv3jmfnMy4VWIRrm_DwAAACF9xC1WL2kFQlICAAAAAAAAAAAAAAAAAAAAAAAAAAAAaodgAAAAAAAFAAAAagET1shCBgBIzBJfaqYQR5BIfz1tgD5xXJX-hZhYUvNtcuGncJxBaLBuy_P-S1WL",
    ],
  };
}

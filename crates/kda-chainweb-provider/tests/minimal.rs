//! The Minimal provider against the Chainweb Revolution reference's
//! evm-development network (`kda-chainweb-fixtures`, `evm-development`):
//! every Minimal block the reference mined is accepted with its payload
//! sent along or kept, the payload the provider makes for each block's
//! parent is the one the reference made, and each check refuses a block
//! that fails it.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::convert::Infallible;

  use kda_chainweb_fixtures::read;
  use kda_chainweb_header::{BlockHash, BlockHeader};
  use kda_chainweb_pact::miner_reward;
  use kda_chainweb_payload::{MinimalPayload, PayloadHash};
  use kda_chainweb_provider::{
    ConsensusPayload, ConsensusState, EvaluationCtx, ForkInfo, MinimalConfig, MinimalError, MinimalProvider,
    MinimalStore, NewBlockCtx, PayloadProvider, SyncState,
  };
  use kda_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
  use kda_pact_crypto::decode_base64url;
  use kda_pact_value::json::Json;

  #[derive(Default)]
  struct Kept(BTreeMap<PayloadHash, MinimalPayload>);

  impl MinimalStore for Kept {
    type Error = Infallible;

    fn payload(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, Infallible> {
      Ok(self.0.get(hash).cloned())
    }

    fn insert(&mut self, payload: &MinimalPayload) -> Result<(), Infallible> {
      self.0.insert(payload.hash(), payload.clone());
      Ok(())
    }
  }

  /// The account the reference's Minimal payloads redeem to.
  const ACCOUNT: &[u8] = b"0xd42d71cdc2A0a78fE7fBE7236c19925f62C442bA";

  /// The reference's evm-development headers, by hash, and the binary
  /// payloads it served, by payload hash.
  fn recorded() -> (BTreeMap<BlockHash, BlockHeader>, BTreeMap<PayloadHash, Vec<u8>>) {
    let json = Json::parse(&read("evm-development/headers.json")).expect("JSON");
    let Some(Json::Object(chains)) = json.get("chains") else {
      panic!("no chains")
    };
    let headers = chains
      .values()
      .flat_map(|items| match items {
        Json::Array(items) => items.clone(),
        _ => panic!("not a list"),
      })
      .map(|text| {
        let bytes = decode_base64url(text.as_str().expect("text").as_bytes()).expect("base64url");
        let (h, _) = BlockHeader::decode(&bytes).expect("a header");
        (h.hash(), h)
      })
      .collect();
    let json = Json::parse(&read("evm-development/payloads.json")).expect("JSON");
    let Some(Json::Array(answers)) = json.get("payloads") else {
      panic!("no payloads")
    };
    let payloads = answers
      .iter()
      .filter_map(|e| {
        let bytes = decode_base64url(e.get("responseBase64")?.as_str()?.as_bytes()).ok()?;
        let hash = PayloadHash::parse(e.get("payloadHash")?.as_str()?)?;
        Some((hash, bytes))
      })
      .collect();
    (headers, payloads)
  }

  fn ctx(parent: &BlockHeader, header: &BlockHeader, data: Option<Vec<u8>>) -> EvaluationCtx {
    EvaluationCtx {
      parent_creation_time: parent.creation_time(),
      parent_hash: parent.hash(),
      parent_height: parent.height(),
      parent_fork_number: parent.fork_number(),
      miner_reward: miner_reward(header.height(), 98).0,
      payload: ConsensusPayload {
        hash: header.payload_hash(),
        data,
      },
    }
  }

  fn at(header: &BlockHeader) -> ConsensusState {
    let s = SyncState::of(header);
    ConsensusState {
      latest: s,
      safe: s,
      finalized: s,
    }
  }

  fn provider(chain: ChainId) -> MinimalProvider<Kept> {
    let config = MinimalConfig {
      redeem_chain: ChainId(0),
      redeem_account: ACCOUNT.to_vec(),
    };
    MinimalProvider::new(ChainwebVersion::evm_development().code, chain, config, Kept::default())
  }

  /// Every Minimal block the reference mined: accepted with its payload
  /// sent along, then again with it kept; and the payload made for its
  /// parent is the reference's.
  #[test]
  fn the_references_minimal_blocks_are_accepted_and_made_alike() {
    let v = ChainwebVersion::evm_development();
    let (headers, payloads) = recorded();
    let mut checked = 0;
    for h in headers.values().filter(|h| h.height() > 0) {
      if v.provider(h.chain()) != Some(ProviderKind::Minimal) {
        continue;
      }
      let parent = &headers[&h.parent()];
      let bytes = payloads[&h.payload_hash()].clone();
      let mut sent = provider(h.chain());
      let fork = ForkInfo {
        trace: vec![ctx(parent, h, Some(bytes.clone()))],
        base_payload: parent.payload_hash(),
        target: at(h),
        new_block: None,
      };
      assert_eq!(sent.sync_to(&fork), Ok(at(h)));
      assert!(sent.latest_payload().is_none());
      let mut store = Kept::default();
      store
        .insert(&MinimalPayload::decode(&bytes).expect("a payload"))
        .expect("kept");
      let mut kept = MinimalProvider::new(v.code, h.chain(), MinimalConfig::default(), store);
      let fork = ForkInfo {
        trace: vec![ctx(parent, h, None)],
        ..fork
      };
      assert_eq!(kept.sync_to(&fork), Ok(at(h)));

      let mut miner = provider(h.chain());
      let next = ForkInfo {
        trace: Vec::new(),
        base_payload: parent.payload_hash(),
        target: at(parent),
        new_block: Some(NewBlockCtx {
          miner_reward: miner_reward(h.height(), 98).0,
          parent_creation_time: parent.creation_time(),
          parent_fork_number: parent.fork_number(),
        }),
      };
      miner.sync_to(&next).expect("synced");
      let made = miner.latest_payload().expect("a payload to mine");
      assert_eq!(made.payload_hash, h.payload_hash());
      assert_eq!(made.data.as_deref(), Some(bytes.as_slice()));
      assert_eq!((made.parent_hash, made.parent_height), (parent.hash(), parent.height()));
      checked += 1;
    }
    assert!(checked >= 40, "{checked} blocks");
  }

  /// Each of Chainweb's checks, in its order.
  #[test]
  fn a_block_failing_a_check_is_refused() {
    let v = ChainwebVersion::evm_development();
    let (headers, payloads) = recorded();
    let h = headers
      .values()
      .find(|h| h.height() > 0 && v.provider(h.chain()) == Some(ProviderKind::Minimal))
      .expect("a Minimal block");
    let parent = &headers[&h.parent()];
    let good = MinimalPayload::decode(&payloads[&h.payload_hash()]).expect("a payload");
    let p = provider(h.chain());
    let base = ctx(parent, h, None);
    assert_eq!(p.validate(&good, &base), Ok(()));
    let other_chain = MinimalPayload {
      chain: ChainId(h.chain().0 + 1),
      ..good.clone()
    };
    assert!(matches!(
      p.validate(&other_chain, &base),
      Err(MinimalError::ChainId { .. })
    ));
    let higher = MinimalPayload {
      height: good.height + 1,
      ..good.clone()
    };
    assert!(matches!(p.validate(&higher, &base), Err(MinimalError::Height { .. })));
    let richer = MinimalPayload {
      reward: good.reward + 1,
      ..good.clone()
    };
    assert!(matches!(
      p.validate(&richer, &base),
      Err(MinimalError::MinerReward { .. })
    ));
    let elsewhere = MinimalPayload {
      redeem_chain: ChainId(7),
      ..good.clone()
    };
    assert!(matches!(p.validate(&elsewhere, &base), Err(MinimalError::Hash { .. })));
    let with_other_bytes = EvaluationCtx {
      payload: ConsensusPayload {
        hash: h.payload_hash(),
        data: Some(elsewhere.encode()),
      },
      ..base.clone()
    };
    assert_eq!(p.validate(&good, &with_other_bytes), Err(MinimalError::PayloadData));
    let mut missing = provider(h.chain());
    let fork = ForkInfo {
      trace: vec![base],
      base_payload: parent.payload_hash(),
      target: at(h),
      new_block: None,
    };
    assert_eq!(missing.sync_to(&fork), Err(MinimalError::Missing(h.payload_hash())));
  }
}

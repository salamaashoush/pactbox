//! Mainnet's emergency difficulty adjustment: before `slowEpoch` (parent
//! height 80,000), a block more than five expected epochs after its epoch
//! started takes an adjusted target mid-epoch, measured to its own
//! creation time, while its epoch start stays. None of mainnet's epochs
//! below 80,000 on the chains sampled was slow enough to trigger one, so
//! the parents here are made up.

#[cfg(test)]
mod tests {
  use pactbox_chainweb_header::{
    BlockHash, BlockHeader, Failure, HeaderFields, Headers, ValidationError, Versions, child_fields, difficulty,
    genesis_parent_hash, validate,
  };
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion, max_target_div};

  const SECOND: i64 = 1_000_000;
  const HOUR: i64 = 3600 * SECOND;
  const NOW: i64 = 1_574_000_000 * SECOND;

  struct Store(Vec<BlockHeader>);

  impl Headers for Store {
    fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
      self.0.iter().find(|h| h.chain() == chain && h.hash() == *hash)
    }

    fn genesis(&self, _: u32, _: ChainId) -> Option<&BlockHeader> {
      None
    }
  }

  fn made_up(v: &ChainwebVersion, chain: u32, height: u64, epoch_start: i64) -> BlockHeader {
    let chain = ChainId(chain);
    BlockHeader::new(HeaderFields {
      fork_state: 0,
      creation_time: NOW - 10 * SECOND,
      parent: genesis_parent_hash(v.code, chain),
      adjacents: v
        .graph_at(height)
        .adjacent(chain)
        .iter()
        .map(|&a| (a, genesis_parent_hash(v.code, a)))
        .collect(),
      target: max_target_div(1000),
      payload_hash: PayloadHash([0; 32]),
      chain,
      weight: [0; 32],
      height,
      version: v.code,
      epoch_start,
      nonce: 0,
    })
  }

  /// A block on chain 0 after a parent at `height` whose epoch started six
  /// hours earlier, mined, with its store.
  fn after_slow_epoch(height: u64) -> (BlockHeader, BlockHeader, Store) {
    let v = ChainwebVersion::mainnet01();
    let start = NOW - 6 * HOUR;
    let parent = made_up(&v, 0, height, start);
    let adjacents: Vec<BlockHeader> = [2, 3, 5].iter().map(|&c| made_up(&v, c, height, start)).collect();
    let refs: Vec<&BlockHeader> = adjacents.iter().collect();
    let mut fields = child_fields(&v, &parent, &refs, PayloadHash([1; 32]), NOW, 0, 0).expect("fields");
    while !difficulty::meets_target(&fields.target, &BlockHeader::new(fields.clone()).pow_hash(&v)) {
      fields.nonce += 1;
    }
    let mut store = adjacents;
    store.push(parent.clone());
    (BlockHeader::new(fields), parent, Store(store))
  }

  #[test]
  fn a_slow_epoch_adjusts_mid_epoch_before_80000() {
    let (header, parent, store) = after_slow_epoch(1000);
    let v = ChainwebVersion::mainnet01();
    assert!(!v.is_last_in_epoch(1000));
    // The difficulty of 1,000 (and a little) over six hours against one:
    // 167 after rounding up.
    assert_eq!(*header.target(), max_target_div(167));
    assert_eq!(header.epoch_start(), parent.epoch_start());
    assert_eq!(
      validate(&Versions::known(), NOW, &store, &header, header.hash()),
      Ok(())
    );

    // The parent's target is no longer the block's.
    let mut f = header.fields().clone();
    f.target = *parent.target();
    let unadjusted = BlockHeader::new(f);
    let Err(ValidationError::Invalid(failures)) =
      validate(&Versions::known(), NOW, &store, &unadjusted, unadjusted.hash())
    else {
      panic!("an invalid header")
    };
    assert!(failures.contains(&Failure::IncorrectTarget));
    assert!(failures.contains(&Failure::IncorrectWeight));
  }

  #[test]
  fn a_slow_epoch_is_ordinary_from_80000() {
    let (header, parent, store) = after_slow_epoch(80_000);
    assert_eq!(header.target(), parent.target());
    assert_eq!(
      validate(&Versions::known(), NOW, &store, &header, header.hash()),
      Ok(())
    );
  }
}

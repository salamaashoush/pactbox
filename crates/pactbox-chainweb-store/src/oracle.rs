//! SPV against the store: Chainweb's `HeaderOracle` for a block, the
//! chain's branch from the version's proof window up to the block's
//! parent.

use std::collections::BTreeMap;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_spv::{self as spv, HeaderOracle};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork};
use pactbox_db::DefPactExec;
use pactbox_value::{Object, Text};
use pactbox_vm::SpvSupport;

use crate::db::{BlocksDb, CF_BRANCH_HASH, decode_branch_key};

pub struct StoreOracle {
  db: BlocksDb,
  chain: ChainId,
  lower: u64,
  upper: u64,
  post_chainweb231: bool,
  /// When validating a candidate fork before committing it to `branch`,
  /// headers stored in `branch` above `fork_height` belong to the old
  /// branch and are replaced by `overlay`.
  fork_height: Option<u64>,
  overlay: BTreeMap<BlockHash, u64>,
}

impl StoreOracle {
  /// `createSpv`: the window (`minimumBlockHeaderHistory`) is taken at the
  /// parent's height and fork number and counted down from the parent, no
  /// lower than the chain's genesis.
  pub(crate) fn new(db: BlocksDb, version: &ChainwebVersion, parent: &BlockHeader) -> Self {
    Self::with_overlay(db, version, parent, None, BTreeMap::new())
  }

  pub(crate) fn on_fork(
    db: BlocksDb,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    fork_height: u64,
    overlay: BTreeMap<BlockHash, u64>,
  ) -> Self {
    Self::with_overlay(db, version, parent, Some(fork_height), overlay)
  }

  fn with_overlay(
    db: BlocksDb,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    fork_height: Option<u64>,
    overlay: BTreeMap<BlockHash, u64>,
  ) -> Self {
    let chain = parent.chain();
    let upper = parent.height();
    let fork_number = u32::try_from(parent.fields().fork_state & 0xffff_ffff).unwrap_or(u32::MAX);
    let genesis = version.genesis_height(chain).unwrap_or(0);
    let lower = match *version.spv_proof_root_valid_window.at(upper, fork_number) {
      Some(window) => upper.saturating_sub(window).max(genesis),
      None => genesis,
    };
    Self {
      db,
      chain,
      lower,
      upper,
      post_chainweb231: version.forks.active(Fork::Chainweb231Pact, chain, upper, fork_number),
      fork_height,
      overlay,
    }
  }
}

impl HeaderOracle for StoreOracle {
  fn chain(&self) -> ChainId {
    self.chain
  }

  fn in_bounds(&self, hash: &BlockHash) -> bool {
    if let Some(&height) = self.overlay.get(hash) {
      return (self.lower..=self.upper).contains(&height);
    }
    let found = self
      .db
      .get_cf(CF_BRANCH_HASH, &hash.0)
      .ok()
      .flatten()
      .and_then(|bytes| decode_branch_key(&bytes).ok());
    found.is_some_and(|(chain, height)| {
      let max_stored = self.fork_height.map_or(self.upper, |f| self.upper.min(f));
      chain == self.chain && (self.lower..=max_stored).contains(&height)
    })
  }

  fn post_chainweb231(&self) -> bool {
    self.post_chainweb231
  }
}

impl SpvSupport for StoreOracle {
  fn verify(&self, proof_type: &str, payload: &Object) -> Result<Object, Text> {
    spv::verify_spv(self, proof_type, payload)
  }

  fn verify_continuation(&self, proof: &str) -> Result<DefPactExec, Text> {
    spv::verify_continuation(self, proof)
  }
}

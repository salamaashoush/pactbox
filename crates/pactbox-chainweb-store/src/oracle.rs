//! SPV against the store: Chainweb's `HeaderOracle` for a block, the
//! chain's branch from the version's proof window up to the block's
//! parent.

use std::cell::Cell;
use std::collections::BTreeMap;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_spv::{self as spv, HeaderOracle};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork};
use pactbox_db::DefPactExec;
use pactbox_value::{Object, Text};
use pactbox_vm::SpvSupport;

use crate::StoreError;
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
  /// The lowest header the window needs stored: a genesis header is no
  /// block's proof target and an import does not store it.
  needed_from: u64,
  /// The chain's lowest stored header, where a snapshot's history starts.
  stored_from: u64,
  /// A proof's header the store does not have.
  unknown: Cell<Option<BlockHash>>,
}

impl StoreOracle {
  /// `createSpv`: the window (`minimumBlockHeaderHistory`) is taken at the
  /// parent's height and fork number and counted down from the parent, no
  /// lower than the chain's genesis.
  pub(crate) fn new(db: BlocksDb, version: &ChainwebVersion, parent: &BlockHeader, stored_from: u64) -> Self {
    Self::with_overlay(db, version, parent, stored_from, None, BTreeMap::new())
  }

  pub(crate) fn on_fork(
    db: BlocksDb,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    stored_from: u64,
    fork_height: u64,
    overlay: BTreeMap<BlockHash, u64>,
  ) -> Self {
    Self::with_overlay(db, version, parent, stored_from, Some(fork_height), overlay)
  }

  fn with_overlay(
    db: BlocksDb,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    stored_from: u64,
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
      needed_from: lower.max(genesis + 1),
      stored_from,
      unknown: Cell::new(None),
    }
  }

  pub(crate) fn needed_from(&self) -> u64 {
    self.needed_from
  }

  /// Why a block that failed on this oracle may be valid all the same: a
  /// proof in it leads to a header the store does not have, and headers of
  /// the proof window are missing from the store, so the header may be one
  /// of them.
  #[must_use]
  pub fn doubt(&self) -> Option<StoreError> {
    let header = self.unknown.get().filter(|_| self.stored_from > self.needed_from)?;
    Some(StoreError::HistoryTooShort {
      chain: self.chain,
      header,
      stored_from: self.stored_from,
      needed_from: self.needed_from,
    })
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
    if found.is_none() {
      self.unknown.set(Some(*hash));
    }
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

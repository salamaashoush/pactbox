//! Non-consuming snapshots and replayable branches for [`crate::Network`].
//!
//! Snapshots are addressed by [`SnapshotId`]. Reverting to an ancestor
//! detaches any intermediate snapshots along the active history into kept
//! branches (storing the minimal undo/replay [`NetworkDelta`] between adjacent
//! snapshots), so a later revert can fast-forward back into a fixture branch
//! without re-executing it (section 4.3 of `docs/plans/js-testing-and-bundlers.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use pactbox_chainweb_mempool::Mempool;
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
use pactbox_chainweb_version::ChainId;
use pactbox_db::TxId;

#[cfg(feature = "evm")]
use pactbox_chainweb_evm::SimEvmChain;

use crate::chain::ChainDelta;

/// Identifies a saved restore point on a [`crate::Network`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SnapshotId(pub u64);

impl fmt::Display for SnapshotId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}", self.0)
  }
}

/// The state change between two snapshots, kept so [`crate::Network::revert_snapshot`]
/// can fast-forward into a previously reverted branch (e.g. `loadFixture`).
#[derive(Clone, Debug)]
pub(crate) struct NetworkDelta {
  pub(crate) chains: Vec<ChainDelta>,
  pub(crate) end_minimal: BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>>,
  #[cfg(feature = "evm")]
  pub(crate) end_evm: BTreeMap<ChainId, SimEvmChain>,
  pub(crate) end_clock_offset_micros: i64,
  pub(crate) end_simulated: Duration,
  pub(crate) end_nonces: u64,
}

/// Metadata recorded at a snapshot boundary (always at a sealed block with
/// empty pending queues on every chain).
#[derive(Clone, Debug)]
pub(crate) struct SnapshotNode {
  pub(crate) height: u64,
  pub(crate) open_tx_ids: Vec<TxId>,
  pub(crate) coinbases: Vec<Option<Vec<u8>>>,
  pub(crate) mempools: Vec<Mempool>,
  pub(crate) minimal: BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>>,
  #[cfg(feature = "evm")]
  pub(crate) evm: BTreeMap<ChainId, SimEvmChain>,
  pub(crate) clock_offset_micros: i64,
  pub(crate) simulated: Duration,
  pub(crate) nonces: u64,
  /// `Some(parent)` when detached onto a replayable branch; `None` when on the
  /// active history spine.
  pub(crate) parent: Option<SnapshotId>,
  /// Forward delta `parent -> self` when detached onto a replayable branch.
  pub(crate) delta: Option<NetworkDelta>,
}

/// Tree of active and replayable snapshots owned by one [`crate::Network`].
#[derive(Clone, Debug, Default)]
pub(crate) struct SnapshotStore {
  next_id: u64,
  nodes: BTreeMap<SnapshotId, SnapshotNode>,
  /// Snapshots currently lying on the active chain history, in ascending order.
  active: Vec<SnapshotId>,
}

pub(crate) struct RevertPlan {
  /// Lowest common ancestor already on the active history spine.
  pub(crate) lca: SnapshotId,
  /// Snapshots currently on the active spine strictly above `lca`, ascending.
  pub(crate) to_detach: Vec<SnapshotId>,
  /// Detached snapshots from `lca` down to `target` to replay in forward order.
  pub(crate) to_replay: Vec<SnapshotId>,
}

impl SnapshotStore {
  pub(crate) fn record(&mut self, node: SnapshotNode) -> SnapshotId {
    self.next_id += 1;
    let id = SnapshotId(self.next_id);
    self.nodes.insert(id, node);
    self.active.push(id);
    id
  }

  pub(crate) fn get(&self, id: SnapshotId) -> Option<&SnapshotNode> {
    self.nodes.get(&id)
  }

  /// Plans the rewind + replay steps needed to reach `target`.
  pub(crate) fn plan_revert(&self, target: SnapshotId) -> Option<RevertPlan> {
    if !self.nodes.contains_key(&target) {
      return None;
    }
    let mut to_replay = Vec::new();
    let mut cursor = target;
    let lca_idx = loop {
      if let Some(idx) = self.active.iter().position(|&id| id == cursor) {
        break idx;
      }
      to_replay.push(cursor);
      cursor = self.nodes.get(&cursor)?.parent?;
    };
    to_replay.reverse();
    let lca = self.active[lca_idx];
    let to_detach = self.active[lca_idx + 1..].to_vec();
    Some(RevertPlan {
      lca,
      to_detach,
      to_replay,
    })
  }

  /// Truncates the active spine to `lca` (inclusive).
  pub(crate) fn truncate_active_to(&mut self, lca: SnapshotId) {
    if let Some(idx) = self.active.iter().position(|&id| id == lca) {
      self.active.truncate(idx + 1);
    }
  }

  /// Moves `id` onto a kept branch rooted at `parent` with forward `delta`.
  pub(crate) fn attach_branch(&mut self, id: SnapshotId, parent: SnapshotId, delta: NetworkDelta) {
    if let Some(node) = self.nodes.get_mut(&id) {
      node.parent = Some(parent);
      node.delta = Some(delta);
    }
  }

  /// Takes the stored replay delta for `id` and puts `id` back on the active spine.
  pub(crate) fn take_replay(&mut self, id: SnapshotId) -> Option<NetworkDelta> {
    let node = self.nodes.get_mut(&id)?;
    node.parent = None;
    let delta = node.delta.take()?;
    self.active.push(id);
    Some(delta)
  }

  /// Forgets `id` and any detached branch snapshots whose ancestry depends on it.
  pub(crate) fn release(&mut self, id: SnapshotId) -> bool {
    if self.nodes.remove(&id).is_none() {
      return false;
    }
    self.active.retain(|&a| a != id);
    let mut removed = BTreeSet::new();
    removed.insert(id);
    loop {
      let children: Vec<SnapshotId> = self
        .nodes
        .iter()
        .filter_map(|(&cid, node)| node.parent.filter(|p| removed.contains(p)).map(|_| cid))
        .collect();
      if children.is_empty() {
        break;
      }
      for cid in children {
        self.nodes.remove(&cid);
        removed.insert(cid);
      }
    }
    true
  }

  pub(crate) fn clear(&mut self) {
    self.nodes.clear();
    self.active.clear();
  }
}

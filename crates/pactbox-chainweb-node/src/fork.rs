//! What a chain's provider is asked to sync to when the cut moves: the
//! blocks between the chain's branch and the cut's header, each with the
//! context it runs in, and where the chain's consensus then stands, as
//! Chainweb's cut processing builds a `ForkInfo` (`forkInfoForHeader`,
//! `resolveForkInfo`). The branch is the provider's state, so the fork
//! point is found directly rather than by asking the provider first.

use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_pact::miner_reward;
use pactbox_chainweb_provider::{
  ConsensusState, EvaluationCtx, ForkInfo, NewBlockCtx, SyncState, final_height, safe_height,
};
use pactbox_chainweb_store::Store;
use pactbox_chainweb_version::ChainwebVersion;

use crate::node::NodeError;

/// The miner reward of a block at `height`, in `GStu`.
pub(crate) fn reward(version: &ChainwebVersion, height: u64) -> u64 {
  miner_reward(height, version.graph_at(height).order()).0
}

/// The fork bringing `target`'s chain from its branch to `target`: the
/// blocks above the last block the two share, oldest first, and, with
/// `new_block`, the context of the block to mine on `target`.
///
/// # Errors
///
/// A header between `target` and the branch the store does not have, or
/// storage failing.
pub(crate) fn fork_info(
  store: &Store,
  version: &ChainwebVersion,
  target: &BlockHeader,
  new_block: bool,
) -> Result<ForkInfo, NodeError> {
  let chain = target.chain();
  let mut new = Vec::new();
  let mut at = target.clone();
  let fork = loop {
    if store.on_branch(chain, at.height())?.map(|h| h.hash()) == Some(at.hash()) {
      break at;
    }
    let parent = parent_of(store, &at)?;
    new.push(at);
    at = parent;
  };
  new.reverse();
  let first = store.branch_start(chain)?.unwrap_or(0);
  let ancestor = |height: u64| -> Result<SyncState, NodeError> {
    if let Some(h) = new.iter().find(|h| h.height() == height) {
      return Ok(SyncState::of(h));
    }
    let height = height.max(first);
    store
      .on_branch(chain, height)?
      .map(|h| SyncState::of(&h))
      .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s block at {height}")))
  };
  fork_over(version, &fork, &new, target, new_block, ancestor)
}

/// The fork bringing a chain from `from`, wherever it stands, to `target`:
/// the blocks above the last block the two share. For a provider whose
/// state is not the store's branch.
///
/// # Errors
///
/// A header between `from` or `target` and the block they share that the
/// store does not have, or storage failing.
pub(crate) fn fork_from(
  store: &Store,
  version: &ChainwebVersion,
  from: &BlockHeader,
  target: &BlockHeader,
  new_block: bool,
) -> Result<ForkInfo, NodeError> {
  let (mut a, mut b) = (from.clone(), target.clone());
  let mut new = Vec::new();
  while a.hash() != b.hash() {
    match a.height().cmp(&b.height()) {
      std::cmp::Ordering::Greater => a = parent_of(store, &a)?,
      std::cmp::Ordering::Less => {
        let parent = parent_of(store, &b)?;
        new.push(b);
        b = parent;
      },
      std::cmp::Ordering::Equal => {
        let parent = parent_of(store, &b)?;
        new.push(b);
        b = parent;
        a = parent_of(store, &a)?;
      },
    }
  }
  new.reverse();
  let first = store.branch_start(target.chain())?.unwrap_or(0);
  let ancestor = |height: u64| -> Result<SyncState, NodeError> {
    let mut h = target.clone();
    while h.height() > height.max(first) {
      h = parent_of(store, &h)?;
    }
    Ok(SyncState::of(&h))
  };
  fork_over(version, &a, &new, target, new_block, ancestor)
}

fn parent_of(store: &Store, header: &BlockHeader) -> Result<BlockHeader, NodeError> {
  store
    .known_header(&header.parent())?
    .ok_or_else(|| NodeError::Missing(format!("header {}", header.parent())))
}

/// The fork over `new`, ascending from the block after `base` to `target`,
/// with the target's safe and final blocks found by `ancestor`.
fn fork_over(
  version: &ChainwebVersion,
  base: &BlockHeader,
  new: &[BlockHeader],
  target: &BlockHeader,
  new_block: bool,
  ancestor: impl Fn(u64) -> Result<SyncState, NodeError>,
) -> Result<ForkInfo, NodeError> {
  let chain = target.chain();
  let mut trace = Vec::with_capacity(new.len());
  let mut parent = base;
  for header in new {
    trace.push(EvaluationCtx::of(
      parent,
      header,
      reward(version, header.height()),
      None,
    ));
    parent = header;
  }
  let latest = target.height();
  Ok(ForkInfo {
    trace,
    base_payload: base.payload_hash(),
    target: ConsensusState {
      latest: SyncState::of(target),
      safe: ancestor(safe_height(version, chain, latest))?,
      finalized: ancestor(final_height(version, chain, latest))?,
    },
    new_block: new_block.then(|| NewBlockCtx::on(target, reward(version, latest + 1))),
  })
}

/// Where `head`'s chain stands with `head` its latest block.
///
/// # Errors
///
/// Storage failing, or a branch missing a block below `head`.
pub(crate) fn state_at(
  store: &Store,
  version: &ChainwebVersion,
  head: &BlockHeader,
) -> Result<ConsensusState, NodeError> {
  let fork = fork_info(store, version, head, false)?;
  Ok(fork.target)
}

#[cfg(test)]
mod tests {
  use pactbox_chainweb_header::{BlockHash, HeaderFields, genesis_header};
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_version::ChainId;
  use pactbox_db::TxId;

  use super::*;

  fn child(parent: &BlockHeader, nonce: u64) -> BlockHeader {
    let f = parent.fields();
    BlockHeader::new(HeaderFields {
      parent: parent.hash(),
      height: f.height + 1,
      creation_time: f.creation_time + 30_000_000,
      payload_hash: PayloadHash([u8::try_from(f.height % 251).unwrap_or(0); 32]),
      nonce,
      ..f.clone()
    })
  }

  /// A branch of 40 blocks on one chain, and a fork of four blocks off its
  /// 37th, both in the store, the fork off the branch.
  fn forked() -> (Store, ChainwebVersion, Vec<BlockHeader>, Vec<BlockHeader>) {
    let version = ChainwebVersion::evm_development();
    let store = Store::in_memory(version.clone()).expect("a store");
    let genesis = genesis_header(&version, ChainId(30), PayloadHash([0; 32])).expect("chain 30");
    let mut branch = vec![genesis];
    while branch.len() < 41 {
      let next = child(branch.last().expect("a block"), 0);
      branch.push(next);
    }
    let (history, first) = branch.split_at(40);
    store.start_branch(history, &first[0], TxId(0)).expect("a branch");
    let mut fork = vec![child(&branch[37], 1)];
    while fork.len() < 4 {
      let next = child(fork.last().expect("a block"), 1);
      fork.push(next);
    }
    for h in &fork {
      store.insert_header(h).expect("stored");
    }
    (store, version, branch, fork)
  }

  #[test]
  fn a_fork_runs_from_where_it_leaves_the_branch() {
    let (store, version, branch, fork) = forked();
    let target = fork.last().expect("a tip");
    let info = fork_info(&store, &version, target, true).expect("a fork");
    assert_eq!(info.base(), branch[37].hash());
    assert_eq!(info.base_payload, branch[37].payload_hash());
    assert_eq!(
      info.block_hashes(),
      fork.iter().map(BlockHeader::hash).collect::<Vec<BlockHash>>()
    );
    let parents: Vec<&BlockHeader> = std::iter::once(&branch[37]).chain(&fork).collect();
    for ((ctx, parent), header) in info.trace.iter().zip(parents).zip(&fork) {
      assert_eq!(
        *ctx,
        EvaluationCtx::of(parent, header, reward(&version, header.height()), None)
      );
    }
    // Safe is 30 blocks below the tip at 41 on a graph of diameter four,
    // on the shared branch; final is four windows below, so genesis.
    assert_eq!(info.target.latest, SyncState::of(target));
    assert_eq!(info.target.safe, SyncState::of(&branch[11]));
    assert_eq!(info.target.finalized, SyncState::of(&branch[0]));
    assert_eq!(info.new_block, Some(NewBlockCtx::on(target, reward(&version, 42))));
  }

  #[test]
  fn a_block_on_the_branch_is_a_rewind_with_nothing_to_run() {
    let (store, version, branch, _) = forked();
    let info = fork_info(&store, &version, &branch[35], false).expect("a fork");
    assert_eq!(info.trace, Vec::new());
    assert_eq!(info.base(), branch[35].hash());
    assert_eq!(info.new_block, None);
  }

  #[test]
  fn a_header_whose_ancestors_are_missing_is_no_fork() {
    let (store, version, _, fork) = forked();
    let orphan = child(&child(&fork[3], 2), 2);
    store.insert_header(&orphan).expect("stored");
    assert!(matches!(
      fork_info(&store, &version, &orphan, false),
      Err(NodeError::Missing(_))
    ));
  }
}

//! Where a chain's consensus stands: its latest block, and below it the
//! blocks it treats as safe and as final. Neither is stored by consensus;
//! both follow from the latest block's height, as the Revolution branch
//! computes them on every sync.

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

/// A block a provider is synced to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncState {
  pub height: u64,
  pub hash: BlockHash,
  pub payload_hash: PayloadHash,
}

impl SyncState {
  #[must_use]
  pub fn of(header: &BlockHeader) -> Self {
    Self {
      height: header.height(),
      hash: header.hash(),
      payload_hash: header.payload_hash(),
    }
  }
}

/// A chain's latest, safe and final blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsensusState {
  pub latest: SyncState,
  pub safe: SyncState,
  pub finalized: SyncState,
}

/// The height of the final block when the latest is at `height`: four
/// difficulty windows below it, never below the chain's genesis.
#[must_use]
pub fn final_height(version: &ChainwebVersion, chain: ChainId, height: u64) -> u64 {
  let genesis = version.genesis_height(chain).unwrap_or(0);
  height.saturating_sub(4 * version.window).max(genesis)
}

/// The height of the safe block when the latest is at `height`: six
/// times one more than the graph's diameter below it, never below the
/// chain's genesis.
#[must_use]
pub fn safe_height(version: &ChainwebVersion, chain: ChainId, height: u64) -> u64 {
  let genesis = version.genesis_height(chain).unwrap_or(0);
  let diameter = u64::try_from(version.graph_at(height).diameter()).unwrap_or(u64::MAX);
  height
    .saturating_sub(6u64.saturating_mul(diameter.saturating_add(1)))
    .max(genesis)
}

/// The consensus state of a chain whose latest block is `latest`, the
/// safe and final blocks looked up among its ancestors by height.
/// `None` when an ancestor is not found.
pub fn consensus_state(
  version: &ChainwebVersion,
  latest: &BlockHeader,
  mut ancestor: impl FnMut(u64) -> Option<BlockHeader>,
) -> Option<ConsensusState> {
  let chain = latest.chain();
  let mut at = |height: u64| {
    if height == latest.height() {
      Some(SyncState::of(latest))
    } else {
      ancestor(height).map(|h| SyncState::of(&h))
    }
  };
  Some(ConsensusState {
    latest: SyncState::of(latest),
    safe: at(safe_height(version, chain, latest.height()))?,
    finalized: at(final_height(version, chain, latest.height()))?,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn safe_and_final_follow_the_window_and_the_diameter() {
    let mainnet = ChainwebVersion::mainnet01();
    assert_eq!(final_height(&mainnet, ChainId(0), 7_000_000), 7_000_000 - 480);
    assert_eq!(safe_height(&mainnet, ChainId(0), 7_000_000), 7_000_000 - 24);
    assert_eq!(final_height(&mainnet, ChainId(0), 100), 0);
    // Chain 10 began with the twenty-chain graph at 852,054.
    assert_eq!(safe_height(&mainnet, ChainId(10), 852_060), 852_054);
    let evm = ChainwebVersion::evm_development();
    assert_eq!(safe_height(&evm, ChainId(30), 1_000), 1_000 - 30);
    assert_eq!(final_height(&evm, ChainId(30), 1_000), 1_000 - 480);
  }
}

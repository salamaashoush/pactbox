//! The seam between Chainweb's consensus and the execution of a chain's
//! blocks, as the Chainweb Revolution draws it: consensus settles which
//! headers are a chain's branch and hands its provider the blocks to run
//! (a [`ForkInfo`]); the provider runs them, or stops where it cannot, and
//! says where it got to (a [`ConsensusState`]), and offers the payload of
//! the next block to mine ([`NewPayload`]).
//!
//! A provider owns its payloads. Pact runs commands; the Minimal provider
//! ([`MinimalProvider`]) only records the miner's reward claim; an EVM
//! provider drives an Ethereum execution client. Nothing here does I/O,
//! so a node and an in-process network share it.

mod minimal;
mod state;

pub use minimal::{MinimalConfig, MinimalError, MinimalProvider, MinimalStore};
pub use state::{ConsensusState, SyncState, consensus_state, final_height, safe_height};

use std::fmt;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::ChainId;

/// A block's payload as consensus passes it on: its hash, and its bytes
/// when a peer sent them along with the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsensusPayload {
  pub hash: PayloadHash,
  pub data: Option<Vec<u8>>,
}

/// What a block runs in, from its parent header: Chainweb's
/// `EvaluationCtx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvaluationCtx {
  pub parent_creation_time: i64,
  pub parent_hash: BlockHash,
  pub parent_height: u64,
  pub parent_fork_number: u32,
  /// The block's miner reward in `GStu`.
  pub miner_reward: u64,
  pub payload: ConsensusPayload,
}

impl EvaluationCtx {
  /// The context `header` runs in on `parent`, paying `miner_reward`
  /// `GStu`, with the payload bytes a peer sent along with it.
  #[must_use]
  pub fn of(parent: &BlockHeader, header: &BlockHeader, miner_reward: u64, data: Option<Vec<u8>>) -> Self {
    Self {
      parent_creation_time: parent.creation_time(),
      parent_hash: parent.hash(),
      parent_height: parent.height(),
      parent_fork_number: parent.fork_number(),
      miner_reward,
      payload: ConsensusPayload {
        hash: header.payload_hash(),
        data,
      },
    }
  }

  /// The height of the block the context is for.
  #[must_use]
  pub fn height(&self) -> u64 {
    self.parent_height + 1
  }
}

/// What a provider needs to make the payload of the next block on its
/// latest one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewBlockCtx {
  /// In `GStu`.
  pub miner_reward: u64,
  pub parent_creation_time: i64,
  pub parent_fork_number: u32,
}

impl NewBlockCtx {
  /// The context of the block to mine on `parent`, paying `miner_reward`
  /// `GStu`.
  #[must_use]
  pub fn on(parent: &BlockHeader, miner_reward: u64) -> Self {
    Self {
      miner_reward,
      parent_creation_time: parent.creation_time(),
      parent_fork_number: parent.fork_number(),
    }
  }
}

/// A request to bring a provider to `target`: the blocks after
/// `base_payload` on the way, oldest first; with `new_block`, then to
/// offer a payload to mine on the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkInfo {
  pub trace: Vec<EvaluationCtx>,
  pub base_payload: PayloadHash,
  pub target: ConsensusState,
  pub new_block: Option<NewBlockCtx>,
}

impl ForkInfo {
  /// The block the trace starts on: the first block's parent, or for an
  /// empty trace the target itself.
  #[must_use]
  pub fn base(&self) -> BlockHash {
    self.trace.first().map_or(self.target.latest.hash, |c| c.parent_hash)
  }

  /// The hash of each block of the trace, in its order: a block's hash is
  /// the next one's parent, and the last is the target.
  #[must_use]
  pub fn block_hashes(&self) -> Vec<BlockHash> {
    let mut hashes: Vec<BlockHash> = self.trace.iter().skip(1).map(|c| c.parent_hash).collect();
    if !self.trace.is_empty() {
      hashes.push(self.target.latest.hash);
    }
    hashes
  }
}

/// The payload a provider offers for the next block on `parent_hash`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPayload {
  pub chain: ChainId,
  pub parent_height: u64,
  pub parent_hash: BlockHash,
  pub payload_hash: PayloadHash,
  pub data: Option<Vec<u8>>,
  /// A revision count for the parent: a miner prefers the highest.
  pub number: u64,
  pub tx_count: u64,
  pub size: u64,
  pub output_size: u64,
  pub fees: u64,
}

/// What a provider's failure to reach a fork's target proves about the
/// fork's blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
  /// The block at this height is invalid where it stands: the payload its
  /// header commits to fails a check in the block's context. Only this
  /// block is refused; the blocks before it are not in question.
  Invalid { height: u64 },
  /// The payload of the block at this height is missing, or the bytes at
  /// hand are not the payload its header commits to. Another copy may be
  /// valid, so nothing is refused.
  Unavailable { height: u64 },
  /// The provider, its engine or its store failed: nothing is known about
  /// the blocks, and the sync can be tried again.
  Provider,
}

/// Why a provider stopped short of a fork's target, and what that proves.
#[derive(Debug, PartialEq, Eq)]
pub struct SyncError<E> {
  pub fault: Fault,
  pub error: E,
}

impl<E: fmt::Display> fmt::Display for SyncError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self.fault {
      Fault::Invalid { height } | Fault::Unavailable { height } => {
        write!(f, "block at height {height}: {}", self.error)
      },
      Fault::Provider => write!(f, "{}", self.error),
    }
  }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for SyncError<E> {}

/// A chain's execution, behind the seam.
pub trait PayloadProvider {
  type Error;

  /// Runs `fork`'s trace and moves to its target, offering a payload to
  /// mine when asked to. Returns the state reached: the target, or the
  /// last block run before one that failed.
  ///
  /// # Errors
  ///
  /// A block the provider refuses, or the provider failing.
  fn sync_to(&mut self, fork: &ForkInfo) -> Result<ConsensusState, Self::Error>;

  /// The payload to mine on the latest block, once a sync asked for one.
  fn latest_payload(&self) -> Option<&NewPayload>;
}

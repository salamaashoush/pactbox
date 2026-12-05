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

use kda_chainweb_header::BlockHash;
use kda_chainweb_payload::PayloadHash;
use kda_chainweb_version::ChainId;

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

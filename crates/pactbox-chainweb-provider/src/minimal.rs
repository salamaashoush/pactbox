//! The Minimal provider: a chain whose blocks carry no transactions, only
//! the miner's claim to the reward and where it may be redeemed. A
//! payload depends on its height and reward alone, not on the chain's
//! history, so the provider keeps no state of its own: it checks each
//! block's payload against the block's context, keeps it, and makes the
//! next one when asked.

use std::fmt;

use pactbox_chainweb_payload::{MinimalPayload, PayloadHash};
use pactbox_chainweb_version::ChainId;

use crate::{
  ConsensusState, EvaluationCtx, Fault, ForkInfo, NewBlockCtx, NewPayload, PayloadProvider, SyncError, SyncState,
};

/// Where a Minimal chain's payloads are kept.
pub trait MinimalStore {
  type Error;

  /// The payload with `hash`, if kept.
  ///
  /// # Errors
  ///
  /// The store failing.
  fn payload(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, Self::Error>;

  /// Keeps a payload under its hash.
  ///
  /// # Errors
  ///
  /// The store failing.
  fn insert(&mut self, payload: &MinimalPayload) -> Result<(), Self::Error>;
}

/// What the payloads a node mines claim: the chain and account the reward
/// is redeemed on, in that chain's provider's format. Chainweb's default,
/// chain 0 and an empty account, most likely burns the reward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinimalConfig {
  pub redeem_chain: ChainId,
  pub redeem_account: Vec<u8>,
}

impl Default for MinimalConfig {
  fn default() -> Self {
    Self {
      redeem_chain: ChainId(0),
      redeem_account: Vec::new(),
    }
  }
}

/// Why a Minimal block is refused, or its payload not found: Chainweb's
/// `PayloadValidationFailure`, checked in its order.
#[derive(Debug, PartialEq, Eq)]
pub enum MinimalError<E> {
  ChainId {
    expected: ChainId,
    actual: ChainId,
  },
  Height {
    expected: u64,
    actual: u64,
  },
  MinerReward {
    expected: u64,
    actual: u64,
  },
  Hash {
    expected: PayloadHash,
    actual: PayloadHash,
  },
  /// Bytes sent along with the block that are not the payload's encoding.
  PayloadData,
  /// Bytes sent along with the block that are not a payload.
  Undecodable(PayloadHash),
  /// A payload neither sent along nor kept.
  Missing(PayloadHash),
  Store(E),
}

impl<E: fmt::Display> fmt::Display for MinimalError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::ChainId { expected, actual } => write!(f, "payload of chain {actual} on chain {expected}"),
      Self::Height { expected, actual } => write!(f, "payload of height {actual} at height {expected}"),
      Self::MinerReward { expected, actual } => write!(f, "payload claims {actual} GStu, the block pays {expected}"),
      Self::Hash { expected, actual } => write!(f, "payload hashes to {actual}, the block names {expected}"),
      Self::PayloadData => f.write_str("payload data that is not the payload's encoding"),
      Self::Undecodable(hash) => write!(f, "payload data for {hash} that does not decode"),
      Self::Missing(hash) => write!(f, "no payload {hash}"),
      Self::Store(e) => write!(f, "{e}"),
    }
  }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for MinimalError<E> {}

impl<E> MinimalError<E> {
  /// What the error, raised for the block at `height`, proves about it.
  #[must_use]
  pub fn fault_at(&self, height: u64) -> Fault {
    match self {
      Self::ChainId { .. } | Self::Height { .. } | Self::MinerReward { .. } => Fault::Invalid { height },
      Self::Hash { .. } | Self::PayloadData | Self::Undecodable(_) | Self::Missing(_) => Fault::Unavailable { height },
      Self::Store(_) => Fault::Provider,
    }
  }
}

/// A Minimal chain's provider over its payload store.
pub struct MinimalProvider<S> {
  version: u32,
  chain: ChainId,
  config: MinimalConfig,
  store: S,
  latest: Option<NewPayload>,
}

impl<S: MinimalStore> MinimalProvider<S> {
  /// The provider of `chain` on the network with version code `version`.
  pub fn new(version: u32, chain: ChainId, config: MinimalConfig, store: S) -> Self {
    Self {
      version,
      chain,
      config,
      store,
      latest: None,
    }
  }

  #[must_use]
  pub fn store(&self) -> &S {
    &self.store
  }

  /// Checks a block's payload against the block's context, Chainweb's
  /// `validatePayload`. The version code, the parent hash and its creation
  /// time are not checked: a Minimal payload does not depend on them.
  ///
  /// # Errors
  ///
  /// The first check that fails.
  pub fn validate(&self, payload: &MinimalPayload, ctx: &EvaluationCtx) -> Result<(), MinimalError<S::Error>> {
    if payload.chain != self.chain {
      return Err(MinimalError::ChainId {
        expected: self.chain,
        actual: payload.chain,
      });
    }
    if payload.height != ctx.height() {
      return Err(MinimalError::Height {
        expected: ctx.height(),
        actual: payload.height,
      });
    }
    if payload.reward != ctx.miner_reward {
      return Err(MinimalError::MinerReward {
        expected: ctx.miner_reward,
        actual: payload.reward,
      });
    }
    Self::identify(payload, ctx)
  }

  /// Whether `payload` is the one the block's header commits to, and the
  /// bytes sent along with it its encoding.
  fn identify(payload: &MinimalPayload, ctx: &EvaluationCtx) -> Result<(), MinimalError<S::Error>> {
    let hash = payload.hash();
    if hash != ctx.payload.hash {
      return Err(MinimalError::Hash {
        expected: ctx.payload.hash,
        actual: hash,
      });
    }
    if ctx.payload.data.as_ref().is_some_and(|d| *d != payload.encode()) {
      return Err(MinimalError::PayloadData);
    }
    Ok(())
  }

  /// Checks one block's payload against its context and keeps it.
  ///
  /// # Errors
  ///
  /// A payload neither sent along nor kept, one that fails a check, or
  /// the store failing.
  pub fn accept(&mut self, ctx: &EvaluationCtx) -> Result<(), MinimalError<S::Error>> {
    let payload = self.payload_of(ctx)?;
    // Bytes that are not the committed payload say nothing about the
    // block, so they are told apart before its context is checked.
    Self::identify(&payload, ctx)?;
    self.validate(&payload, ctx)?;
    self.store.insert(&payload).map_err(MinimalError::Store)
  }

  /// Makes the payload of the next block on `latest`, the one a miner is
  /// then offered.
  pub fn offer(&mut self, latest: &SyncState, next: NewBlockCtx) {
    let payload = MinimalPayload {
      version: self.version,
      chain: self.chain,
      height: latest.height + 1,
      reward: next.miner_reward,
      redeem_chain: self.config.redeem_chain,
      redeem_account: self.config.redeem_account.clone(),
    };
    let data = payload.encode();
    self.latest = Some(NewPayload {
      chain: self.chain,
      parent_height: latest.height,
      parent_hash: latest.hash,
      payload_hash: payload.hash(),
      size: u64::try_from(data.len()).unwrap_or(u64::MAX),
      data: Some(data),
      number: 0,
      tx_count: 0,
      output_size: 0,
      fees: 0,
    });
  }

  /// The payload of a block: the bytes sent along with it, else the one
  /// kept under its hash.
  fn payload_of(&self, ctx: &EvaluationCtx) -> Result<MinimalPayload, MinimalError<S::Error>> {
    if let Some(data) = &ctx.payload.data {
      return MinimalPayload::decode(data).map_err(|_| MinimalError::Undecodable(ctx.payload.hash));
    }
    self
      .store
      .payload(&ctx.payload.hash)
      .map_err(MinimalError::Store)?
      .ok_or(MinimalError::Missing(ctx.payload.hash))
  }
}

impl<S: MinimalStore> MinimalProvider<S> {
  /// [`PayloadProvider::sync_to`], with what a failure proves about the
  /// block it failed on.
  ///
  /// # Errors
  ///
  /// The first block whose payload is missing or fails a check, or the
  /// store failing.
  pub fn sync(&mut self, fork: &ForkInfo) -> Result<ConsensusState, SyncError<MinimalError<S::Error>>> {
    for ctx in &fork.trace {
      self.accept(ctx).map_err(|error| SyncError {
        fault: error.fault_at(ctx.height()),
        error,
      })?;
    }
    if let Some(next) = fork.new_block {
      self.offer(&fork.target.latest, next);
    }
    Ok(fork.target)
  }
}

impl<S: MinimalStore> PayloadProvider for MinimalProvider<S> {
  type Error = MinimalError<S::Error>;

  fn sync_to(&mut self, fork: &ForkInfo) -> Result<ConsensusState, Self::Error> {
    self.sync(fork).map_err(|e| e.error)
  }

  fn latest_payload(&self) -> Option<&NewPayload> {
    self.latest.as_ref()
  }
}

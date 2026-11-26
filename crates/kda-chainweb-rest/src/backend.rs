//! What the routes ask of what they serve, and where they find it.
//!
//! A backend is not `Send`: a node's store and every chain's Pact state
//! live on one thread, as the in-process network does. It is installed on
//! the thread that serves the routes ([`install`]), which runs them on a
//! single-threaded runtime, and the routes reach it there
//! ([`with_backend`]) without holding it across an `.await`.

use std::cell::RefCell;
use std::fmt;
use std::ops::Bound;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_mempool::{HighwaterMark, LookupResult, PendingTransactions, Transaction};
use kda_chainweb_pact::{LocalOptions, LocalResult};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_spv::{OutputProof, ProofError};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult};
use kda_pact_crypto::PactHash;

/// A failure of the backend itself, answered with a 500.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Internal(pub String);

impl fmt::Display for Internal {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// Why `/send` or `/local` did not take a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
  /// Chainweb's text for the refusal, answered with a 400.
  Bad(String),
  Internal(Internal),
}

impl From<Internal> for Refused {
  fn from(e: Internal) -> Self {
    Self::Internal(e)
  }
}

/// Why `/spv` has no proof.
#[derive(Clone, Debug)]
pub enum SpvFailure {
  Proof(ProofError),
  Internal(Internal),
}

impl From<Internal> for SpvFailure {
  fn from(e: Internal) -> Self {
    Self::Internal(e)
  }
}

/// A Chainweb node as its service and P2P APIs see it: chains with their
/// headers, each chain's Pact service and mempool.
pub trait Backend {
  fn version(&self) -> &ChainwebVersion;

  /// The cut: each chain's head, in chain order.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn heads(&self) -> Result<Vec<BlockHeader>, Internal>;

  /// The header at `height` on the branch that ends at `chain`'s head.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal>;

  /// A header of `chain` the backend has, on its branch or not.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal>;

  /// Up to `limit` of `chain`'s headers, every one the backend has,
  /// ascending by height and then hash from `from`, none above `max`.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, Internal>;

  /// The payload with outputs of a block of `chain` the backend has.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn payload(&self, chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal>;

  /// `/send`: every command passes the mempool's checks or none is taken.
  ///
  /// # Errors
  ///
  /// The refusal, with Chainweb's text.
  fn send(&mut self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Refused>;

  /// `/local`.
  ///
  /// # Errors
  ///
  /// A command that cannot be validated, with Chainweb's text.
  fn local(&mut self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused>;

  /// The result of the command `key` in a block on `chain`'s branch at
  /// least `depth` blocks below the head, with the block's metadata, or
  /// the failure a node reports for a command it badlisted.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal>;

  /// The block on `chain`'s branch that holds the command `key`.
  ///
  /// # Errors
  ///
  /// The backend failing.
  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal>;

  /// `/spv`: the proof of the output of the command `key` on `chain`,
  /// for redemption on `target`.
  ///
  /// # Errors
  ///
  /// No proof, or the backend failing.
  fn spv(&mut self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, SpvFailure>;

  /// The on-demand mining client's `/make-blocks`: mines `rounds` rounds;
  /// `None` for a backend that mines no blocks of its own, which serves no
  /// such route.
  ///
  /// # Errors
  ///
  /// A round that cannot be mined.
  fn make_blocks(&mut self, rounds: u64) -> Option<Result<(), Internal>> {
    let _ = rounds;
    None
  }

  /// For a backend that mines on a schedule of its own: seals what is
  /// due, and says how long until it should be asked again (`None` for
  /// not until transactions or blocks come); `None` for a backend without
  /// one.
  ///
  /// # Errors
  ///
  /// A block that cannot be mined.
  fn produce(&mut self) -> Option<Result<Option<Duration>, Internal>> {
    None
  }

  /// Whether the service API serves the header and block update streams
  /// (chainweb-node's `--header-stream`).
  fn header_stream(&self) -> bool {
    false
  }

  /// The node's configuration as the P2P API's `GET /config` answers it,
  /// for a backend that is a configured node.
  fn config(&self) -> Option<String> {
    None
  }

  /// The mempool P2P API's `getPending`: the chain's pending hashes, or
  /// those inserted since `since`, and its high-water mark.
  ///
  /// # Errors
  ///
  /// A chain without a mempool, or the backend failing.
  fn mempool_pending(&self, chain: ChainId, since: Option<HighwaterMark>) -> Result<PendingTransactions, Internal> {
    let _ = since;
    Err(no_mempool(chain))
  }

  /// `member`: whether the chain's mempool holds each of these.
  ///
  /// # Errors
  ///
  /// A chain without a mempool, or the backend failing.
  fn mempool_member(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<bool>, Internal> {
    let _ = hashes;
    Err(no_mempool(chain))
  }

  /// `lookup`: the pending transactions with these hashes, encoded.
  ///
  /// # Errors
  ///
  /// A chain without a mempool, or the backend failing.
  fn mempool_lookup(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<LookupResult<String>>, Internal> {
    let _ = hashes;
    Err(no_mempool(chain))
  }

  /// `insert`: transactions from a peer, through the mempool's checks and
  /// the Pact service's; those that fail them are dropped.
  ///
  /// # Errors
  ///
  /// A chain without a mempool, or the backend failing.
  fn mempool_insert(&mut self, chain: ChainId, txs: Vec<Transaction>) -> Result<(), Internal> {
    let _ = txs;
    Err(no_mempool(chain))
  }
}

fn no_mempool(chain: ChainId) -> Internal {
  Internal(format!("no mempool for chain {chain}"))
}

thread_local! {
  static BACKEND: RefCell<Option<Box<dyn Backend>>> = const { RefCell::new(None) };
}

/// Puts `backend` on this thread, where the routes served on it find it.
pub fn install(backend: Box<dyn Backend>) {
  BACKEND.set(Some(backend));
}

/// Runs `f` on the backend installed on this thread; `None` without one.
pub fn with_backend<T>(f: impl FnOnce(&mut dyn Backend) -> T) -> Option<T> {
  BACKEND.with_borrow_mut(|b| b.as_mut().map(|b| f(&mut **b)))
}

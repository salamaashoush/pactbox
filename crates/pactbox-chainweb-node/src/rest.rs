//! The node as a thread-safe backend of Chainweb's service and P2P APIs
//! (`pactbox-chainweb-rest`): headers and payloads from its store, the cut of
//! what Pact has run, and each chain's Pact service and mempool.

use std::ops::Bound;
use std::sync::Arc;

use pactbox_api::{Command, CommandResult, LocalOptions};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_mempool::{HighwaterMark, LookupResult, PendingTransactions, Transaction};
use pactbox_chainweb_pact::LocalResult;
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_rest::{Backend, EventProofError, Internal, Refused, SpvFailure};
use pactbox_chainweb_spv::OutputProof;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_crypto::PactHash;

use crate::mining::Mining;
use crate::node::{Local, Node, NodeError, Proof, Submission};

/// A thread-safe node served over Chainweb's service and P2P APIs.
pub struct Served {
  node: Arc<Node>,
  version: ChainwebVersion,
  header_stream: bool,
  config: Option<String>,
  mining: Option<Mining>,
}

impl Served {
  #[must_use]
  pub fn new(node: Arc<Node>) -> Self {
    let version = node.version().clone();
    Self {
      node,
      version,
      header_stream: false,
      config: None,
      mining: None,
    }
  }

  /// The node serving the header and block update streams, as
  /// chainweb-node's `--header-stream` does.
  #[must_use]
  pub fn with_header_stream(mut self, header_stream: bool) -> Self {
    self.header_stream = header_stream;
    self
  }

  /// The node answering the P2P API's `GET /config` with `config`
  /// (`config::Loaded::published`).
  #[must_use]
  pub fn with_config(mut self, config: Option<String>) -> Self {
    self.config = config;
    self
  }

  /// Notifies `mining`'s in-node schedule whenever transactions are inserted
  /// via `/send` or P2P mempool sync.
  #[must_use]
  pub(crate) fn with_mining(mut self, mining: Option<Mining>) -> Self {
    self.mining = mining;
    self
  }
}

fn internal(e: impl std::fmt::Display) -> Internal {
  Internal(e.to_string())
}

impl Backend for Served {
  fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
    Ok(self.node.cut().into_values().collect())
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
    self.node.store().on_branch(chain, height).map_err(internal)
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .node
        .store()
        .header(hash)
        .map_err(internal)?
        .filter(|h| h.chain() == chain),
    )
  }

  fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, Internal> {
    self
      .node
      .store()
      .headers_from(chain, from, max, limit)
      .map_err(internal)
  }

  fn provider(&self, chain: ChainId) -> Option<ProviderKind> {
    self.node.provider(chain).kind(&self.version, chain)
  }

  fn minimal_payload(&self, chain: ChainId, hash: &PayloadHash) -> Result<Option<MinimalPayload>, Internal> {
    Ok(
      self
        .node
        .store()
        .minimal_payload(hash)
        .map_err(internal)?
        .filter(|p| p.chain == chain),
    )
  }

  fn evm_payload(
    &self,
    chain: ChainId,
    height: u64,
    hash: &PayloadHash,
    binary: bool,
  ) -> Result<Option<Vec<u8>>, Internal> {
    self.node.evm_payload(chain, height, hash, binary).map_err(internal)
  }

  fn evm_payload_batch(
    &self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
    binary: bool,
  ) -> Result<Vec<u8>, Internal> {
    self.node.evm_payload_batch(chain, wanted, binary).map_err(internal)
  }

  fn event_proof(
    &self,
    target: ChainId,
    source: ChainId,
    height: u64,
    transaction: u64,
    event: u64,
  ) -> Result<String, EventProofError> {
    self.node.event_proof(target, source, height, transaction, event)
  }

  fn payload(&self, _chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal> {
    self.node.store().payload(hash).map_err(internal)
  }

  fn send(&self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Refused> {
    let keys = self.node.submit(chain, commands).map_err(|e| match e {
      Submission::Unreadable(e) => Refused::Bad(e.to_string()),
      Submission::Rejected(e) => Refused::Bad(e.to_string()),
      Submission::Node(e) => Refused::Internal(internal(e)),
    })?;
    if let Some(mining) = &self.mining {
      mining.inserted(chain);
    }
    Ok(keys)
  }

  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused> {
    self.node.local(chain, command, options).map_err(|e| match e {
      Local::Invalid(e) => Refused::Bad(e.to_string()),
      Local::Node(e) => Refused::Internal(internal(e)),
    })
  }

  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal> {
    match self.node.poll(chain, key, depth) {
      Err(NodeError::NotRunning(_)) => Ok(None),
      r => r.map_err(internal),
    }
  }

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .node
        .store()
        .locate(chain, key)
        .map_err(internal)?
        .map(|(header, _)| header),
    )
  }

  fn spv(&self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, SpvFailure> {
    self.node.spv_proof(chain, key, target).map_err(|e| match e {
      Proof::Proof(e) => SpvFailure::Proof(e),
      Proof::Node(e) => SpvFailure::Internal(internal(e)),
    })
  }

  fn header_stream(&self) -> bool {
    self.header_stream
  }

  fn config(&self) -> Option<String> {
    self.config.clone()
  }

  fn mempool_pending(&self, chain: ChainId, since: Option<HighwaterMark>) -> Result<PendingTransactions, Internal> {
    self.node.mempool_pending(chain, since).map_err(internal)
  }

  fn mempool_member(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<bool>, Internal> {
    self.node.mempool_member(chain, hashes).map_err(internal)
  }

  fn mempool_lookup(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<LookupResult<String>>, Internal> {
    self.node.mempool_lookup(chain, hashes).map_err(internal)
  }

  fn mempool_insert(&self, chain: ChainId, txs: Vec<Transaction>) -> Result<(), Internal> {
    self.node.mempool_insert(chain, txs).map_err(internal)?;
    if let Some(mining) = &self.mining {
      mining.inserted(chain);
    }
    Ok(())
  }
}

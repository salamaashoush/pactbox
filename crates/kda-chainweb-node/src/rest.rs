//! The node as a backend of Chainweb's service and P2P APIs
//! (`kda-chainweb-rest`): headers and payloads from its store, the cut of
//! what Pact has run, and each chain's Pact service and mempool.

use std::cell::RefCell;
use std::ops::Bound;
use std::rc::Rc;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_mempool::{HighwaterMark, LookupResult, PendingTransactions, Transaction};
use kda_chainweb_pact::{LocalOptions, LocalResult};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_rest::{Backend, Internal, Refused, SpvFailure};
use kda_chainweb_spv::OutputProof;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult};
use kda_pact_crypto::PactHash;

use crate::node::{Local, Node, NodeError, Proof, Submission};

/// A node served on the thread that owns it, alongside whatever else runs
/// there (bringing it to the cut it follows).
pub struct Served {
  node: Rc<RefCell<Node>>,
  version: ChainwebVersion,
  header_stream: bool,
  config: Option<String>,
}

impl Served {
  #[must_use]
  pub fn new(node: Rc<RefCell<Node>>) -> Self {
    let version = node.borrow().version().clone();
    Self {
      node,
      version,
      header_stream: false,
      config: None,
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
}

fn internal(e: impl std::fmt::Display) -> Internal {
  Internal(e.to_string())
}

impl Backend for Served {
  fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
    Ok(
      self
        .node
        .borrow()
        .store()
        .cut()
        .map_err(internal)?
        .into_values()
        .collect(),
    )
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
    self.node.borrow().store().on_branch(chain, height).map_err(internal)
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .node
        .borrow()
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
      .borrow()
      .store()
      .headers_from(chain, from, max, limit)
      .map_err(internal)
  }

  fn payload(&self, _chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal> {
    self.node.borrow().store().payload(hash).map_err(internal)
  }

  fn send(&mut self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Refused> {
    let keys = self.node.borrow_mut().submit(chain, commands).map_err(|e| match e {
      Submission::Unreadable(e) => Refused::Bad(e.to_string()),
      Submission::Rejected(e) => Refused::Bad(e.to_string()),
      Submission::Node(e) => Refused::Internal(internal(e)),
    })?;
    crate::mining::inserted(chain);
    Ok(keys)
  }

  fn local(&mut self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused> {
    self
      .node
      .borrow_mut()
      .local(chain, command, options)
      .map_err(|e| match e {
        Local::Invalid(e) => Refused::Bad(e.to_string()),
        Local::Node(e) => Refused::Internal(internal(e)),
      })
  }

  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal> {
    match self.node.borrow().poll(chain, key, depth) {
      Err(NodeError::NotRunning(_)) => Ok(None),
      r => r.map_err(internal),
    }
  }

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
    Ok(
      self
        .node
        .borrow()
        .store()
        .locate(chain, key)
        .map_err(internal)?
        .map(|(header, _)| header),
    )
  }

  fn spv(&mut self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, SpvFailure> {
    self.node.borrow().spv_proof(chain, key, target).map_err(|e| match e {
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
    Ok(self.node.borrow().mempool(chain).map_err(internal)?.get_pending(since))
  }

  fn mempool_member(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<bool>, Internal> {
    Ok(self.node.borrow().mempool(chain).map_err(internal)?.member(hashes))
  }

  fn mempool_lookup(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<LookupResult<String>>, Internal> {
    let node = self.node.borrow();
    let pool = node.mempool(chain).map_err(internal)?;
    Ok(
      pool
        .lookup(hashes)
        .into_iter()
        .map(|r| r.map(Transaction::encode))
        .collect(),
    )
  }

  fn mempool_insert(&mut self, chain: ChainId, txs: Vec<Transaction>) -> Result<(), Internal> {
    self
      .node
      .borrow_mut()
      .with_pool(chain, |pool| pool.insert(txs))
      .map_err(internal)?;
    crate::mining::inserted(chain);
    Ok(())
  }
}

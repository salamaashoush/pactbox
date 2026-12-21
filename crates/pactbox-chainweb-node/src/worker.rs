//! The Pact provider: a chain's `!Send` Pact state (`RocksPactDb` over
//! `RocksDB`), its `Executor` and its `Mempool`, owned by the chain's
//! driver on the driver's shard ([`crate::driver`]). It runs the blocks of
//! a fork, builds blocks to mine, checks mempool submissions, and compacts
//! its state.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pactbox_api::Command;
use pactbox_chainweb_genesis::genesis_payload_hash;
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_mempool::sync::{self, Pool};
use pactbox_chainweb_mempool::{
  Config, HighwaterMark, Limits, LookupResult, Mempool, PendingTransactions, Rejected, Transaction,
};
use pactbox_chainweb_pact::{
  BlockEnv, BlockLimits, ExecSettings, Executor, Miner, NewBlock, pre_insert_check, validate_raw,
};
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_chainweb_provider::{ConsensusState, ForkInfo, NewPayload, PayloadProvider};
use pactbox_chainweb_store::{ChainState, ReplayError, Store, StoreError, StoreOracle};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::PactHash;

use crate::driver::{Context, Failure, Provider};
use crate::metrics::Metrics;
use crate::node::{NodeError, Submission};

/// A parent header paired with a newly built candidate block.
pub(crate) type BuiltBlock = (BlockHeader, NewBlock);

/// A Pact chain's configuration, the node's with the chain's own limits.
#[derive(Clone)]
pub(crate) struct WorkerConfig {
  pub store: Store,
  pub version: ChainwebVersion,
  pub settings: ExecSettings,
  pub miner: Miner,
  pub limits: Limits,
  pub reintroduce: bool,
  pub tx_time_limit: Option<Duration>,
  pub local_timeout: Option<Duration>,
  pub metrics: Arc<Metrics>,
  pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

pub(crate) struct Runner {
  chain: ChainId,
  config: WorkerConfig,
  state: ChainState,
  executor: Executor,
  mempool: Mempool,
}

impl Runner {
  /// `chain`'s Pact service over its state in the store, running
  /// `genesis` first when given.
  ///
  /// # Errors
  ///
  /// Storage failing, or the genesis block failing.
  pub(crate) fn open(
    chain: ChainId,
    config: WorkerConfig,
    genesis: Option<PayloadWithOutputs>,
  ) -> Result<Self, NodeError> {
    let mut executor = Executor::new();
    let mut state = config.store.open_chain(chain)?;
    let committed = genesis_payload_hash(&config.version, chain);
    if let Some(payload) = genesis
      && let Err(e) = config.store.init_genesis_under(
        &mut state,
        &mut executor,
        &payload,
        committed.unwrap_or(payload.payload.hash),
      )
    {
      return Err(match e {
        ReplayError::Store(e) => NodeError::Store(e),
        e => NodeError::Genesis(chain, e.to_string()),
      });
    }
    let mempool_config = Config::new(chain, config.version.name.clone(), config.limits.clone());
    let mempool = Mempool::new(mempool_config, (config.clock)());
    Ok(Self {
      chain,
      config,
      state,
      executor,
      mempool,
    })
  }

  pub(crate) fn mempool_len(&self) -> usize {
    self.mempool.len()
  }

  pub(crate) fn pending_hashes(&self) -> Vec<PactHash> {
    self.mempool.pending_hashes()
  }

  pub(crate) fn is_badlisted(&self, key: PactHash) -> bool {
    self.mempool.is_badlisted(&key)
  }

  pub(crate) fn mempool_pending(&self, since: Option<HighwaterMark>) -> PendingTransactions {
    self.mempool.get_pending(since)
  }

  pub(crate) fn mempool_member(&self, hashes: &[PactHash]) -> Vec<bool> {
    self.mempool.member(hashes)
  }

  pub(crate) fn mempool_lookup(&self, hashes: &[PactHash]) -> Vec<LookupResult<String>> {
    self
      .mempool
      .lookup(hashes)
      .into_iter()
      .map(|r| r.map(Transaction::encode))
      .collect()
  }

  pub(crate) fn mempool_insert(&mut self, txs: Vec<Transaction>) -> Result<(), NodeError> {
    self.with_pool(|pool| pool.insert(txs))
  }

  pub(crate) fn mempool_batches_for(
    &mut self,
    remote: &BTreeSet<PactHash>,
  ) -> Result<Vec<Vec<Transaction>>, NodeError> {
    self.with_pool(|pool| pool.batches_for(remote))
  }

  fn head(&self) -> Result<BlockHeader, NodeError> {
    Ok(
      self
        .config
        .store
        .head(self.chain)?
        .ok_or(NodeError::NotRunning(self.chain))?
        .0,
    )
  }

  fn payload(&self, header: &BlockHeader) -> Result<PayloadWithOutputs, NodeError> {
    self
      .config
      .store
      .payload(&header.payload_hash())?
      .ok_or_else(|| NodeError::Missing(format!("the payload of {}", header.hash())))
  }

  fn transactions(&self, header: &BlockHeader) -> Result<Vec<Transaction>, NodeError> {
    let payload = self.payload(header)?;
    payload
      .transactions
      .transactions
      .iter()
      .map(|tx| {
        Transaction::decode(tx, pactbox_chainweb_pact::sig_schemes(&self.config.version, self.chain))
          .map_err(|e| NodeError::Missing(format!("a transaction of {}: {e}", header.hash())))
      })
      .collect()
  }

  /// Runs `new`, which extends the branch at its head `parent`, each block
  /// joining the branch once it ran; the blocks before one that fails stay.
  fn extend_branch(&mut self, mut parent: BlockHeader, new: Vec<BlockHeader>) -> Result<(), NodeError> {
    let chain = self.chain;
    let mut mined = Vec::new();
    let mut failed = None;
    let no_extra = BTreeSet::new();
    for header in new {
      self.state.state.db().begin_scope().map_err(StoreError::from)?;
      let oracle = Rc::new(self.config.store.oracle(&parent));
      match self.validate_in_scope(&parent, &header, &oracle, u64::MAX, &no_extra) {
        Ok(new_payload) => {
          self.state.state.db().commit_scope().map_err(StoreError::from)?;
          let end = self.state.state.db().tx_id();
          if let Some(full) = new_payload {
            self.config.store.insert_payload(&full)?;
          }
          self.config.store.extend(&header, end)?;
          mined.extend(self.transactions(&header)?);
          parent = header;
        },
        Err(e) => {
          let _ = self.state.state.db().discard_scope();
          failed = Some(e);
          break;
        },
      }
    }
    let now = (self.config.clock)();
    self.mempool.mark_validated(&mined, now);
    match failed {
      None => Ok(()),
      Some(e) => {
        if let NodeError::Refused { header, .. } = &e {
          self.config.metrics.refused(chain);
          self.config.store.mark_refused(&header.hash())?;
        }
        Err(e)
      },
    }
  }

  fn reorg(&mut self, fork: &BlockHeader, new: &[BlockHeader]) -> Result<(), NodeError> {
    let chain = self.chain;
    let Some((_, fork_end)) = self.config.store.executed(chain, fork.height())? else {
      return Err(NodeError::ForkBelowState {
        chain,
        height: fork.height(),
      });
    };
    self
      .state
      .state
      .db()
      .begin_scope_at(fork_end)
      .map_err(StoreError::from)?;

    let mut overlay: BTreeMap<BlockHash, u64> = BTreeMap::new();
    let mut fork_seen: BTreeSet<PactHash> = BTreeSet::new();
    let mut executed = Vec::with_capacity(new.len());
    let mut parent = fork.clone();

    for header in new {
      let oracle = Rc::new(
        self
          .config
          .store
          .oracle_on_fork(&parent, fork.height(), overlay.clone()),
      );
      match self.validate_in_scope(&parent, header, &oracle, fork.height(), &fork_seen) {
        Ok(new_payload) => {
          let end = self.state.state.db().tx_id();
          let txs = match &new_payload {
            Some(p) => &p.transactions.transactions,
            None => &self.payload(header)?.transactions.transactions,
          };
          for tx in txs {
            let key = Command::from_json(tx)
              .map_err(|e| StoreError::Corrupt(format!("a transaction of {}: {e}", header.hash())))?
              .hash;
            fork_seen.insert(key);
          }
          overlay.insert(header.hash(), header.height());
          executed.push((header.clone(), end, new_payload));
          parent = header.clone();
        },
        Err(e) => {
          let _ = self.state.state.db().discard_scope();
          if let NodeError::Refused { header, .. } = &e {
            self.config.metrics.refused(chain);
            self.config.store.mark_refused(&header.hash())?;
          }
          return Err(e);
        },
      }
    }

    self.state.state.db().commit_scope().map_err(StoreError::from)?;
    let left = self.config.store.replace_branch(chain, fork.height(), &executed)?;
    let mut orphaned = Vec::new();
    if self.config.reintroduce {
      for h in &left {
        orphaned.extend(self.transactions(h)?);
      }
    }
    let mut mined = Vec::new();
    for (h, _, _) in &executed {
      mined.extend(self.transactions(h)?);
    }
    let now = (self.config.clock)();
    if orphaned.is_empty() {
      self.mempool.mark_validated(&mined, now);
    } else {
      self.mempool.process_fork(orphaned, mined, now);
    }
    Ok(())
  }

  fn validate_in_scope(
    &mut self,
    parent: &BlockHeader,
    header: &BlockHeader,
    oracle: &Rc<StoreOracle>,
    max_height: u64,
    extra_seen: &BTreeSet<PactHash>,
  ) -> Result<Option<PayloadWithOutputs>, NodeError> {
    let chain = self.chain;
    let payload = self.config.store.payload(&header.payload_hash())?;
    let data = match payload {
      Some(_) => None,
      None => Some(
        self
          .config
          .store
          .payload_data(&header.payload_hash())?
          .ok_or_else(|| NodeError::Missing(format!("the payload of {}", header.hash())))?,
      ),
    };
    self.state.state.set_spv(Rc::<StoreOracle>::clone(oracle));
    let state = &mut self.state.state;
    let refused = |error| match oracle.doubt() {
      Some(doubt) => NodeError::Store(doubt),
      None => NodeError::Refused {
        header: Box::new(header.clone()),
        error,
      },
    };
    let started = Instant::now();
    let db_error = std::cell::RefCell::new(None);
    let store = &self.config.store;
    let in_block = |key: &PactHash| {
      if extra_seen.contains(key) {
        return true;
      }
      match store.locate_up_to(chain, key, max_height) {
        Ok(found) => found.is_some(),
        Err(e) => {
          *db_error.borrow_mut() = Some(e);
          true
        },
      }
    };
    let executed = match (payload, data) {
      (Some(payload), _) => self
        .executor
        .validate(state, &self.config.version, parent, header, &payload, in_block)
        .map(|_| None),
      (None, Some(data)) => self
        .executor
        .validate_data(state, &self.config.version, parent, header, data, in_block)
        .map(Some),
      (None, None) => return Err(NodeError::Missing(format!("the payload of {}", header.hash()))),
    };
    if let Some(e) = db_error.into_inner() {
      return Err(NodeError::Store(e));
    }
    let full = executed.map_err(refused)?;
    self.config.metrics.executed(chain, started.elapsed());
    Ok(full)
  }

  pub(crate) fn submit(&mut self, commands: &[Command]) -> Result<Vec<PactHash>, Submission> {
    let schemes = pactbox_chainweb_pact::sig_schemes(&self.config.version, self.chain);
    let txs = commands
      .iter()
      .map(|c| Transaction::of_command(c, schemes))
      .collect::<Result<Vec<_>, _>>()
      .map_err(Submission::Unreadable)?;
    let head = self.head()?;
    let mut in_blocks = BTreeSet::new();
    for tx in &txs {
      if self.config.store.locate(self.chain, &tx.hash())?.is_some() {
        in_blocks.insert(tx.hash());
      }
    }
    let now = (self.config.clock)();
    let block = BlockEnv {
      version: &self.config.version,
      chain: self.chain,
      parent: &head,
    };
    let (state, settings, miner) = (&mut self.state.state, &self.config.settings, &self.config.miner);
    let checked = self.mempool.insert_check(&txs, now, |tx| {
      pre_insert_check(state, &block, settings, miner, tx.command(), tx.payload(), |k| {
        in_blocks.contains(k)
      })
    });
    if let Some(rejected) = Rejected::of(checked) {
      return Err(Submission::Rejected(rejected));
    }
    let keys = txs.iter().map(Transaction::hash).collect();
    self.mempool.insert_unchecked(txs);
    Ok(keys)
  }

  fn with_pool<T>(&mut self, f: impl FnOnce(&mut dyn Pool) -> T) -> Result<T, NodeError> {
    let head = self.head()?;
    let block = BlockEnv {
      version: &self.config.version,
      chain: self.chain,
      parent: &head,
    };
    let store = &self.config.store;
    let chain = self.chain;
    let (state, settings, miner) = (&mut self.state.state, &self.config.settings, &self.config.miner);
    let mut local = sync::Local {
      pool: &mut self.mempool,
      now: (self.config.clock)(),
      check: |tx: &Transaction| {
        pre_insert_check(state, &block, settings, miner, tx.command(), tx.payload(), |k| {
          store.locate(chain, k).map_or(true, |found| found.is_some())
        })
      },
    };
    Ok(f(&mut local))
  }

  pub(crate) fn new_block(&mut self, miner: &Miner, start: &[Command]) -> Result<(BlockHeader, NewBlock), NodeError> {
    let chain = self.chain;
    let parent = self.head()?;
    let oracle = Rc::new(self.config.store.oracle(&parent));
    let now = (self.config.clock)();
    let block = BlockEnv {
      version: &self.config.version,
      chain,
      parent: &parent,
    };
    let store = &self.config.store;
    let in_blocks = |key: &PactHash| store.locate(chain, key).ok().flatten().is_some();
    let mut limits = BlockLimits::chainweb(self.config.limits.block_gas_limit);
    if let Some(t) = self.config.tx_time_limit {
      limits.tx_time = t;
    }
    let state = &mut self.state.state;
    state.set_spv(oracle);
    let storage = |e| NodeError::Store(StoreError::Db(e));
    state.db().begin_scope().map_err(storage)?;
    let built = self.executor.new_block(state, &block, miner, limits, start, |fill| {
      self.mempool.get_block(fill, now, |tx| {
        validate_raw(&block, tx.command(), tx.payload(), in_blocks).map(|()| tx.command().clone())
      })
    });
    state.db().discard_scope().map_err(storage)?;
    let built = built.map_err(|error| NodeError::Block {
      chain,
      height: parent.height() + 1,
      error,
    })?;
    if let Some(hash) = built.timed_out {
      tracing::warn!(target: "pact", "chain {chain}: newblock timeout: {hash}");
    }
    self.mempool.add_to_badlist(&built.invalid, now);
    Ok((parent, built))
  }

  pub(crate) fn compact(&mut self, target: u64) -> Result<u64, NodeError> {
    let end = self.config.store.clear_executed_below(self.chain, target)?;
    let dropped = self
      .state
      .state
      .db()
      .compact_before(end)
      .map_err(|e| NodeError::Store(StoreError::Db(e)))?;
    Ok(dropped)
  }
}

/// The Pact provider: the chain's Pact state runs the blocks of a fork,
/// rewinding first when the fork leaves the branch below its head. Blocks
/// to mine are built by the mining coordinator for the miner it asks for,
/// so it offers no payload of its own.
impl PayloadProvider for Runner {
  type Error = NodeError;

  fn sync_to(&mut self, fork: &ForkInfo) -> Result<ConsensusState, NodeError> {
    let chain = self.chain;
    let store = &self.config.store;
    let head = self.head()?;
    if head.hash() == fork.target.latest.hash {
      return Ok(fork.target);
    }
    let base = match store.known_header(&fork.base())? {
      Some(b) if store.on_branch(chain, b.height())?.map(|h| h.hash()) == Some(b.hash()) => b,
      _ => return crate::fork::state_at(store, &self.config.version, &head),
    };
    let new = fork
      .block_hashes()
      .iter()
      .map(|hash| {
        store
          .known_header(hash)?
          .ok_or_else(|| NodeError::Missing(format!("header {hash}")))
      })
      .collect::<Result<Vec<_>, _>>()?;
    if base.hash() == head.hash() {
      self.extend_branch(base, new)?;
    } else {
      self.reorg(&base, &new)?;
    }
    Ok(fork.target)
  }

  fn latest_payload(&self) -> Option<&NewPayload> {
    None
  }
}

impl Provider for Runner {
  fn sync_to(&mut self, _cx: &Context, fork: &ForkInfo) -> Result<ConsensusState, Failure> {
    PayloadProvider::sync_to(self, fork).map_err(Failure::Node)
  }

  /// A Pact block joins the branch with the state it leaves, in one
  /// write.
  fn moves_branch(&self) -> bool {
    true
  }

  fn pact(&mut self) -> Option<&mut Runner> {
    Some(self)
  }
}

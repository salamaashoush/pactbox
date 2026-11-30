//! One dedicated worker thread per running chain, owning that chain's
//! `!Send` Pact state (`SqliteDb` in WAL mode), `Executor`, and `Mempool`
//! thread-locally with zero locks. Every chain executes blocks, builds
//! primed mining payloads, validates mempool submissions, and compacts
//! online in parallel across CPU cores.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_mempool::sync::{self, Pool};
use kda_chainweb_mempool::{
  Config, HighwaterMark, Limits, LookupResult, Mempool, PendingTransactions, Rejected, Transaction,
};
use kda_chainweb_pact::{
  BlockEnv, BlockLimits, ExecSettings, Executor, LocalCommand, LocalRefusal, LocalResult, Miner, NewBlock,
  pre_insert_check, set_legacy_natives, validate_raw,
};
use kda_chainweb_payload::PayloadWithOutputs;
use kda_chainweb_store::{ChainState, ReplayError, Store, StoreError, StoreOracle};
use kda_chainweb_version::{ChainId, ChainwebVersion, Fork};
use kda_pact_api::{Command, LocalOptions};
use kda_pact_crypto::PactHash;

use crate::metrics::Metrics;
use crate::node::{Advanced, Local, NodeError, Submission};

/// Asynchronous reply handle returned by [`ChainWorker`] operations.
pub(crate) type Reply<T> = mpsc::Receiver<Result<T, NodeError>>;

/// A parent header paired with a newly built candidate block.
pub(crate) type BuiltBlock = (BlockHeader, NewBlock);

/// Shared immutable configuration cloned into every chain worker thread.
#[derive(Clone)]
pub(crate) struct WorkerConfig {
  pub store: Store,
  pub version: ChainwebVersion,
  pub settings: ExecSettings,
  pub miner: Miner,
  pub limits: Limits,
  pub reintroduce: bool,
  pub reorg_limit: u64,
  pub tx_time_limit: Option<Duration>,
  pub metrics: Arc<Metrics>,
  pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

enum ChainJob {
  Advance {
    target: BlockHeader,
    refused: BTreeSet<BlockHash>,
    reply: mpsc::SyncSender<Result<Advanced, NodeError>>,
  },
  Submit {
    commands: Vec<Command>,
    reply: mpsc::SyncSender<Result<Vec<PactHash>, Submission>>,
  },
  Local {
    command: Command,
    options: LocalOptions,
    reply: mpsc::SyncSender<Result<LocalResult, Local>>,
  },
  NewBlock {
    miner: Miner,
    start: Vec<Command>,
    reply: mpsc::SyncSender<Result<(BlockHeader, NewBlock), NodeError>>,
  },
  Compact {
    target: u64,
    reply: mpsc::SyncSender<Result<u64, NodeError>>,
  },
  PendingHashes {
    reply: mpsc::SyncSender<Vec<PactHash>>,
  },
  MempoolLen {
    reply: mpsc::SyncSender<usize>,
  },
  IsBadlisted {
    key: PactHash,
    reply: mpsc::SyncSender<bool>,
  },
  MempoolPending {
    since: Option<HighwaterMark>,
    reply: mpsc::SyncSender<PendingTransactions>,
  },
  MempoolMember {
    hashes: Vec<PactHash>,
    reply: mpsc::SyncSender<Vec<bool>>,
  },
  MempoolLookup {
    hashes: Vec<PactHash>,
    reply: mpsc::SyncSender<Vec<LookupResult<String>>>,
  },
  MempoolInsert {
    txs: Vec<Transaction>,
    reply: mpsc::SyncSender<Result<(), NodeError>>,
  },
  MempoolBatchesFor {
    remote: BTreeSet<PactHash>,
    reply: mpsc::SyncSender<Result<Vec<Vec<Transaction>>, NodeError>>,
  },
}

/// Handle to one chain's dedicated execution thread.
pub(crate) struct ChainWorker {
  chain: ChainId,
  tx: Option<mpsc::Sender<ChainJob>>,
  handle: Option<JoinHandle<()>>,
}

impl ChainWorker {
  /// Spawns a worker thread for `chain`, opening its Pact state from the
  /// store (and running `genesis_payload` first when provided).
  pub(crate) fn spawn(
    chain: ChainId,
    config: WorkerConfig,
    genesis: Option<PayloadWithOutputs>,
  ) -> Result<Self, NodeError> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), NodeError>>(1);
    let (tx, rx) = mpsc::channel::<ChainJob>();
    let handle = std::thread::Builder::new()
      .name(format!("chain-{chain}"))
      .spawn(move || {
        let mut executor = Executor::new();
        let mut state = match config.store.open_chain(chain) {
          Ok(s) => s,
          Err(e) => {
            let _ = ready_tx.send(Err(NodeError::Store(e)));
            return;
          },
        };
        if let Some(payload) = genesis
          && let Err(e) = config.store.init_genesis(&mut state, &mut executor, &payload)
        {
          let err = match e {
            ReplayError::Store(e) => NodeError::Store(e),
            e => NodeError::Genesis(chain, e.to_string()),
          };
          let _ = ready_tx.send(Err(err));
          return;
        }
        let mempool_config = Config::new(chain, config.version.name.clone(), config.limits.clone());
        let mempool = Mempool::new(mempool_config, (config.clock)());
        if ready_tx.send(Ok(())).is_err() {
          return;
        }
        let mut runner = Runner {
          chain,
          config,
          state,
          executor,
          mempool,
        };
        while let Ok(job) = rx.recv() {
          runner.handle(job);
        }
      })
      .map_err(|e| NodeError::Missing(format!("spawn chain {chain} worker: {e}")))?;
    ready_rx
      .recv()
      .map_err(|_| NodeError::Missing(format!("chain {chain} worker stopped before starting")))??;
    Ok(Self {
      chain,
      tx: Some(tx),
      handle: Some(handle),
    })
  }

  fn stopped(&self) -> NodeError {
    NodeError::NotRunning(self.chain)
  }

  fn send(&self, job: ChainJob) -> Result<(), NodeError> {
    self
      .tx
      .as_ref()
      .ok_or_else(|| self.stopped())?
      .send(job)
      .map_err(|_| self.stopped())
  }

  /// Dispatches an advance asynchronously so callers can fan out across all
  /// chains in parallel before awaiting replies.
  pub(crate) fn start_advance(
    &self,
    target: BlockHeader,
    refused: BTreeSet<BlockHash>,
  ) -> Result<Reply<Advanced>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::Advance { target, refused, reply })?;
    Ok(rx)
  }

  /// Dispatches mining block construction asynchronously for parallel
  /// priming across chains.
  pub(crate) fn start_new_block(&self, miner: Miner, start: Vec<Command>) -> Result<Reply<BuiltBlock>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::NewBlock { miner, start, reply })?;
    Ok(rx)
  }

  /// Dispatches live online compaction on this chain's open SQLite handle.
  pub(crate) fn start_compact(&self, target: u64) -> Result<Reply<u64>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::Compact { target, reply })?;
    Ok(rx)
  }

  pub(crate) fn submit(&self, commands: Vec<Command>) -> Result<Vec<PactHash>, Submission> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::Submit { commands, reply })?;
    rx.recv().map_err(|_| Submission::Node(self.stopped()))?
  }

  pub(crate) fn local(&self, command: Command, options: LocalOptions) -> Result<LocalResult, Local> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::Local {
      command,
      options,
      reply,
    })?;
    rx.recv().map_err(|_| Local::Node(self.stopped()))?
  }

  pub(crate) fn pending_hashes(&self) -> Result<Vec<PactHash>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::PendingHashes { reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn mempool_len(&self) -> Result<usize, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolLen { reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn is_badlisted(&self, key: PactHash) -> Result<bool, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::IsBadlisted { key, reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn mempool_pending(&self, since: Option<HighwaterMark>) -> Result<PendingTransactions, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolPending { since, reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn mempool_member(&self, hashes: Vec<PactHash>) -> Result<Vec<bool>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolMember { hashes, reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn mempool_lookup(&self, hashes: Vec<PactHash>) -> Result<Vec<LookupResult<String>>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolLookup { hashes, reply })?;
    rx.recv().map_err(|_| self.stopped())
  }

  pub(crate) fn mempool_insert(&self, txs: Vec<Transaction>) -> Result<(), NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolInsert { txs, reply })?;
    rx.recv().map_err(|_| self.stopped())?
  }

  pub(crate) fn mempool_batches_for(&self, remote: BTreeSet<PactHash>) -> Result<Vec<Vec<Transaction>>, NodeError> {
    let (reply, rx) = mpsc::sync_channel(1);
    self.send(ChainJob::MempoolBatchesFor { remote, reply })?;
    rx.recv().map_err(|_| self.stopped())?
  }
}

impl Drop for ChainWorker {
  fn drop(&mut self) {
    self.tx.take();
    if let Some(handle) = self.handle.take() {
      let _ = handle.join();
    }
  }
}

struct Runner {
  chain: ChainId,
  config: WorkerConfig,
  state: ChainState,
  executor: Executor,
  mempool: Mempool,
}

impl Runner {
  fn handle(&mut self, job: ChainJob) {
    match job {
      ChainJob::Advance { target, refused, reply } => {
        let _ = reply.send(self.advance(&target, &refused));
      },
      ChainJob::Submit { commands, reply } => {
        let _ = reply.send(self.submit(&commands));
      },
      ChainJob::Local {
        command,
        options,
        reply,
      } => {
        let _ = reply.send(self.local(&command, options));
      },
      ChainJob::NewBlock { miner, start, reply } => {
        let _ = reply.send(self.new_block(&miner, &start));
      },
      ChainJob::Compact { target, reply } => {
        let _ = reply.send(self.compact(target));
      },
      ChainJob::PendingHashes { reply } => {
        let _ = reply.send(self.mempool.pending_hashes());
      },
      ChainJob::MempoolLen { reply } => {
        let _ = reply.send(self.mempool.len());
      },
      ChainJob::IsBadlisted { key, reply } => {
        let _ = reply.send(self.mempool.is_badlisted(&key));
      },
      ChainJob::MempoolPending { since, reply } => {
        let _ = reply.send(self.mempool.get_pending(since));
      },
      ChainJob::MempoolMember { hashes, reply } => {
        let _ = reply.send(self.mempool.member(&hashes));
      },
      ChainJob::MempoolLookup { hashes, reply } => {
        let res = self
          .mempool
          .lookup(&hashes)
          .into_iter()
          .map(|r| r.map(Transaction::encode))
          .collect();
        let _ = reply.send(res);
      },
      ChainJob::MempoolInsert { txs, reply } => {
        let _ = reply.send(self.with_pool(|pool| pool.insert(txs)));
      },
      ChainJob::MempoolBatchesFor { remote, reply } => {
        let _ = reply.send(self.with_pool(|pool| pool.batches_for(&remote)));
      },
    }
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
        Transaction::decode(tx).map_err(|e| NodeError::Missing(format!("a transaction of {}: {e}", header.hash())))
      })
      .collect()
  }

  fn advance(&mut self, target: &BlockHeader, refused: &BTreeSet<BlockHash>) -> Result<Advanced, NodeError> {
    let chain = self.chain;
    let (head, _) = self.config.store.head(chain)?.ok_or(NodeError::NotRunning(chain))?;
    if head.hash() == target.hash() {
      return Ok(Advanced::default());
    }
    let mut new = Vec::new();
    let mut at = target.clone();
    let fork = loop {
      if self.config.store.on_branch(chain, at.height())?.map(|h| h.hash()) == Some(at.hash()) {
        break at;
      }
      let parent = self
        .config
        .store
        .header(&at.parent())?
        .ok_or_else(|| NodeError::Missing(format!("header {}", at.parent())))?;
      new.push(at);
      at = parent;
    };
    if let Some(bad) = new.iter().find(|h| refused.contains(&h.hash())) {
      return Err(NodeError::RefusedBefore(bad.hash()));
    }
    let depth = head.height().saturating_sub(fork.height());
    if depth > self.config.reorg_limit {
      return Err(NodeError::ReorgTooDeep {
        chain,
        depth,
        limit: self.config.reorg_limit,
      });
    }
    new.reverse();
    if fork.hash() != head.hash() {
      return self.reorg(&fork, &new);
    }
    let mut advanced = Advanced::default();
    let mut mined = Vec::new();
    let mut parent = fork;
    let mut failed = None;
    let no_extra = BTreeSet::new();
    for header in new {
      self.state.state.db().begin_scope().map_err(StoreError::from)?;
      let oracle = Rc::new(self.config.store.oracle(&parent));
      match self.validate_in_scope(&parent, &header, oracle, u64::MAX, &no_extra) {
        Ok(new_payload) => {
          self.state.state.db().commit_scope().map_err(StoreError::from)?;
          let end = self.state.state.db().tx_id();
          if let Some(full) = new_payload {
            self.config.store.insert_payload(&full)?;
          }
          self.config.store.extend(&header, end)?;
          mined.extend(self.transactions(&header)?);
          advanced.executed += 1;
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
      None => Ok(advanced),
      Some(e) => {
        if let NodeError::Refused { header, .. } = &e {
          self.config.metrics.refused(chain);
          self.config.store.mark_refused(&header.hash())?;
        }
        Err(e)
      },
    }
  }

  fn reorg(&mut self, fork: &BlockHeader, new: &[BlockHeader]) -> Result<Advanced, NodeError> {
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
      match self.validate_in_scope(&parent, header, oracle, fork.height(), &fork_seen) {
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
    Ok(Advanced {
      rewound: left.len() as u64,
      executed: executed.len() as u64,
    })
  }

  fn validate_in_scope(
    &mut self,
    parent: &BlockHeader,
    header: &BlockHeader,
    oracle: Rc<StoreOracle>,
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
    self.state.state.set_spv(oracle);
    let state = &mut self.state.state;
    let refused = |error| NodeError::Refused {
      header: Box::new(header.clone()),
      error,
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

  fn submit(&mut self, commands: &[Command]) -> Result<Vec<PactHash>, Submission> {
    let txs = commands
      .iter()
      .map(Transaction::of_command)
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

  /// Fallback `/local` execution on the chain worker (used for in-memory
  /// stores where file-backed WAL snapshots are unavailable).
  fn local(&mut self, command: &Command, options: LocalOptions) -> Result<LocalResult, Local> {
    let local = match LocalCommand::check(command, options) {
      Ok(local) => local,
      Err(LocalRefusal::Invalid(e)) => return Err(Local::Invalid(e)),
      Err(LocalRefusal::Metadata(failures)) => return Ok(LocalResult::MetadataFailure(failures)),
    };
    let head = self.head()?;
    let first = self
      .config
      .store
      .first_executed(self.chain)?
      .ok_or(NodeError::NotRunning(self.chain))?;
    let height = head.height().saturating_sub(options.rewind_depth).max(first);
    let (parent, end) = self
      .config
      .store
      .executed(self.chain, height)?
      .ok_or_else(|| NodeError::Missing(format!("chain {}'s block at {height}", self.chain)))?;
    let oracle = Rc::new(self.config.store.oracle(&parent));
    let block = BlockEnv {
      version: &self.config.version,
      chain: self.chain,
      parent: &parent,
    };
    let state = &mut self.state.state;
    set_legacy_natives(
      state,
      &self.config.version,
      self.chain,
      block.height(),
      block.fork_number(),
    )
    .map_err(|e| NodeError::Block {
      chain: self.chain,
      height: block.height(),
      error: e,
    })?;
    state
      .db()
      .begin_scope_at(end)
      .map_err(|e| NodeError::Store(StoreError::Db(e)))?;
    state.set_spv(oracle);
    state.begin_block(!block.active(Fork::Chainweb230Pact));
    let result = local.run(
      state,
      &block,
      &self.config.settings,
      &self.config.miner,
      self.config.limits.block_gas_limit,
    );
    state.end_block();
    state
      .db()
      .discard_scope()
      .map_err(|e| NodeError::Store(StoreError::Db(e)))?;
    Ok(result)
  }

  fn new_block(&mut self, miner: &Miner, start: &[Command]) -> Result<(BlockHeader, NewBlock), NodeError> {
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

  fn compact(&mut self, target: u64) -> Result<u64, NodeError> {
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

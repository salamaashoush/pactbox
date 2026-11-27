//! The validating side of a node: each chain's Pact state, brought to the
//! cut the node follows by running every new block on the Pact service
//! and checking its outputs, rewound to the fork point first when the cut
//! moved to another branch; and each chain's mempool, fed from `/send` and
//! checked against the executed head.
//!
//! A chain starts from its genesis block where the version runs it, or
//! from a chainweb-node's Pact database at a block after the `pact5` fork
//! ([`Node::import_snapshot`]). A chain with neither is not executed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use kda_chainweb_genesis::genesis_payload;
use kda_chainweb_header::{BlockHash, BlockHeader, Cut};
use kda_chainweb_mempool::sync::{self, Pool};
use kda_chainweb_mempool::{Config, Limits, Mempool, Rejected, Transaction, Unreadable, badlisted_result};
use kda_chainweb_pact::{
  BlockEnv, BlockError, BlockLimits, ExecSettings, Executor, Invalid, LocalCommand, LocalRefusal, LocalResult, Miner,
  NewBlock, executes, pre_insert_check, set_legacy_natives, validate_raw, with_block_metadata,
};
use kda_chainweb_payload::{BlockOutputs, BlockPayload, PayloadWithOutputs};
use kda_chainweb_spv::{OutputProof, ProofError, ProofSource, output_proof};
use kda_chainweb_store::{
  ChainState, Compacted, ImportError, Imported, ReplayError, Retention, Snapshot, Store, StoreError,
};
use kda_chainweb_sync::BlockSource;
use kda_chainweb_version::{ChainId, ChainwebVersion, Fork};
use kda_pact_api::{Command, CommandResult, LocalOptions};
use kda_pact_crypto::PactHash;

use crate::metrics::{Metrics, Scrape};

/// The node's clock, in microseconds since the POSIX epoch.
pub type Clock = Box<dyn Fn() -> i64>;

#[derive(Debug)]
pub enum NodeError {
  Store(StoreError),
  /// A chain the node runs no Pact state for.
  NotRunning(ChainId),
  /// A block whose header or payload the store does not have.
  Missing(String),
  /// A block the Pact service could not build or run on.
  Block {
    chain: ChainId,
    height: u64,
    error: BlockError,
  },
  /// A block of the cut the Pact service refused.
  Refused {
    header: Box<BlockHeader>,
    error: BlockError,
  },
  /// A block of the cut the Pact service refused before, not run again.
  RefusedBefore(BlockHash),
  /// The genesis block failed to run.
  Genesis(ChainId, String),
  /// The cut moved to a branch that leaves this chain's at a block whose
  /// Pact state the node does not hold.
  ForkBelowState {
    chain: ChainId,
    height: u64,
  },
  /// The cut moved to a branch that parts from this chain's deeper than
  /// the reorg limit (Chainweb's `RewindLimitExceeded`).
  ReorgTooDeep {
    chain: ChainId,
    depth: u64,
    limit: u64,
  },
}

impl fmt::Display for NodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Store(e) => write!(f, "{e}"),
      Self::NotRunning(c) => write!(f, "chain {c} has no Pact state"),
      Self::Missing(what) => write!(f, "the store does not have {what}"),
      Self::Block { chain, height, error } => write!(f, "chain {chain} block {height}: {error}"),
      Self::RefusedBefore(hash) => write!(f, "block {hash} was refused before"),
      Self::Refused { header, error } => write!(
        f,
        "chain {} block {} ({}) refused: {error}",
        header.chain(),
        header.height(),
        header.hash()
      ),
      Self::Genesis(c, e) => write!(f, "chain {c} genesis: {e}"),
      Self::ForkBelowState { chain, height } => write!(
        f,
        "chain {chain} forks at height {height}, below the Pact state the node holds"
      ),
      Self::ReorgTooDeep { chain, depth, limit } => write!(
        f,
        "chain {chain}: a reorganisation {depth} blocks deep, more than the reorg limit {limit}"
      ),
    }
  }
}

impl std::error::Error for NodeError {}

impl From<StoreError> for NodeError {
  fn from(e: StoreError) -> Self {
    Self::Store(e)
  }
}

/// What bringing one chain to a cut did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Advanced {
  /// Blocks run and added to the branch.
  pub executed: u64,
  /// Blocks taken off the branch by a reorganisation.
  pub rewound: u64,
}

/// One chain the node runs: its Pact state and its mempool.
struct Running {
  state: ChainState,
  mempool: Mempool,
}

/// What the node is configured with beyond its store.
#[derive(Clone, Debug)]
pub struct NodeConfig {
  /// The mempool's limits: the block gas limit and the least gas price.
  pub limits: Limits,
  /// Whether transactions of blocks a reorganisation orphans go back into
  /// the mempool (`--tx-reintro`).
  pub reintroduce: bool,
  /// The deepest reorganisation the node follows (`reorgLimit`).
  pub reorg_limit: u64,
  /// How long one command of a block being built may run (Chainweb's
  /// `psTxTimeLimit`); by default its time for the block gas limit
  /// ([`BlockLimits::chainweb`]).
  pub tx_time_limit: Option<std::time::Duration>,
  pub metrics: Arc<Metrics>,
}

impl Default for NodeConfig {
  fn default() -> Self {
    Self {
      limits: Limits::default(),
      reintroduce: true,
      reorg_limit: 480,
      tx_time_limit: None,
      metrics: Metrics::new(),
    }
  }
}

pub struct Node {
  store: Store,
  version: ChainwebVersion,
  executor: Executor,
  chains: BTreeMap<ChainId, Running>,
  settings: ExecSettings,
  /// The miner `/local`'s preflight and the mempool's gas purchase name,
  /// as a node that mines nothing does.
  miner: Miner,
  limits: Limits,
  reintroduce: bool,
  reorg_limit: u64,
  tx_time_limit: Option<std::time::Duration>,
  metrics: Arc<Metrics>,
  /// Blocks the Pact service refused, which are not run again.
  refused: BTreeSet<BlockHash>,
  clock: Clock,
}

impl Node {
  /// The node over `store`, running every chain whose branch has started.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn open(store: Store, clock: Clock) -> Result<Self, NodeError> {
    Self::open_with(store, clock, NodeConfig::default())
  }

  /// [`Node::open`] as `config` says.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn open_with(store: Store, clock: Clock, config: NodeConfig) -> Result<Self, NodeError> {
    let version = store.version().clone();
    let mut node = Self {
      store,
      version,
      executor: Executor::new(),
      chains: BTreeMap::new(),
      settings: ExecSettings::chainweb(),
      miner: Miner::none(),
      limits: config.limits,
      reintroduce: config.reintroduce,
      reorg_limit: config.reorg_limit,
      tx_time_limit: config.tx_time_limit,
      metrics: config.metrics,
      refused: BTreeSet::new(),
      clock,
    };
    for chain in node.version.graph.chains().collect::<Vec<_>>() {
      if node.store.head(chain)?.is_some() {
        node.run(chain)?;
      }
    }
    Ok(node)
  }

  fn run(&mut self, chain: ChainId) -> Result<(), NodeError> {
    let state = self.store.open_chain(chain)?;
    self.run_on(state);
    Ok(())
  }

  fn run_on(&mut self, state: ChainState) {
    let chain = state.chain;
    let config = Config::new(chain, self.version.name.clone(), self.limits.clone());
    self.chains.insert(
      chain,
      Running {
        state,
        mempool: Mempool::new(config, (self.clock)()),
      },
    );
  }

  /// Opens the chain's state again, as its head left it. A chain's
  /// database is held with an exclusive lock, so the old state goes
  /// first.
  fn reopen(&mut self, chain: ChainId) -> Result<(), NodeError> {
    let Running { state, mempool } = self.chains.remove(&chain).ok_or(NodeError::NotRunning(chain))?;
    drop(state);
    let state = self.store.open_chain(chain)?;
    self.chains.insert(chain, Running { state, mempool });
    Ok(())
  }

  /// Runs `f` on the store while `chain`'s state is closed, as copying or
  /// compacting its database needs, and opens it again after.
  fn closed<T>(&mut self, chain: ChainId, f: impl FnOnce(&Store) -> Result<T, StoreError>) -> Result<T, NodeError> {
    let Running { state, mempool } = self.chains.remove(&chain).ok_or(NodeError::NotRunning(chain))?;
    drop(state);
    let done = f(&self.store);
    let state = self.store.open_chain(chain)?;
    self.chains.insert(chain, Running { state, mempool });
    Ok(done?)
  }

  /// Copies `chain`'s Pact database into the backup at `to`
  /// ([`Store::backup_chain`]).
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn backup_chain(&mut self, chain: ChainId, to: &Path) -> Result<(), NodeError> {
    self.closed(chain, |store| store.backup_chain(chain, to))
  }

  /// Compacts the store as `retention` says, chain by chain; nothing when
  /// the heads are not yet `retention.depth` above every chain's first
  /// block with state.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn compact(&mut self, retention: Retention) -> Result<Option<Compacted>, NodeError> {
    let Some(target) = self.store.compaction_target(retention.depth)? else {
      return Ok(None);
    };
    let mut compacted = Compacted {
      target,
      ..Compacted::default()
    };
    if retention.pact {
      for chain in self.running().collect::<Vec<_>>() {
        compacted.rows += self.closed(chain, |store| store.compact_chain(chain, target))?;
      }
    }
    if retention.blocks || retention.transaction_index {
      let (payloads, headers, transactions) = self.store.compact_blocks(target, &retention)?;
      compacted.payloads = payloads;
      compacted.headers = headers;
      compacted.transactions = transactions;
    }
    Ok(Some(compacted))
  }

  #[must_use]
  pub fn store(&self) -> &Store {
    &self.store
  }

  #[must_use]
  pub fn metrics(&self) -> &Arc<Metrics> {
    &self.metrics
  }

  /// Each chain's executed height and pending transactions, for a scrape.
  pub(crate) fn scrape(&self) -> Scrape {
    let mut now = Scrape::default();
    for (chain, running) in &self.chains {
      if let Ok(Some((head, _))) = self.store.head(*chain) {
        now.executed.insert(*chain, head.height());
      }
      now.pending.insert(*chain, running.mempool.len());
    }
    now
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  /// The chains whose Pact state the node runs.
  pub fn running(&self) -> impl Iterator<Item = ChainId> + '_ {
    self.chains.keys().copied()
  }

  /// Starts every chain of the version with no branch whose genesis block
  /// Pact 5 runs, from that block.
  ///
  /// # Errors
  ///
  /// A genesis block that fails, or storage failing.
  pub fn start_from_genesis(&mut self) -> Result<Vec<ChainId>, NodeError> {
    let mut started = Vec::new();
    for chain in self.version.graph.chains().collect::<Vec<_>>() {
      let Some(height) = self.version.genesis_height(chain) else {
        continue;
      };
      if self.chains.contains_key(&chain) || !executes(&self.version, chain, height) {
        continue;
      }
      let payload = genesis_payload(&self.version, chain)
        .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis payload")))?
        .map_err(|e| NodeError::Genesis(chain, e.to_string()))?;
      let mut state = self.store.open_chain(chain)?;
      self
        .store
        .init_genesis(&mut state, &mut self.executor, &payload)
        .map_err(|e| match e {
          ReplayError::Store(e) => NodeError::Store(e),
          e => NodeError::Genesis(chain, e.to_string()),
        })?;
      self.run_on(state);
      started.push(chain);
    }
    Ok(started)
  }

  /// Starts the chain of each of `blocks` the node does not run yet from
  /// the chainweb-node Pact database `pact-v1-chain-<id>.sqlite` in
  /// `databases`, at that block, with `history` headers below it from
  /// `source`. A chain whose database is missing is left alone.
  ///
  /// # Errors
  ///
  /// An import that fails its checks, or storage failing.
  pub fn import_snapshot<'h, S: BlockSource>(
    &mut self,
    databases: &Path,
    blocks: impl IntoIterator<Item = &'h BlockHeader>,
    history: u64,
    source: &mut S,
  ) -> Result<Vec<Imported>, ImportError<S::Error>> {
    let mut imported = Vec::new();
    for header in blocks {
      let chain = header.chain();
      let database = databases.join(format!("pact-v1-chain-{chain}.sqlite"));
      if self.chains.contains_key(&chain) || !database.exists() {
        continue;
      }
      let snapshot = Snapshot {
        database: &database,
        chain,
        height: header.height(),
        hash: header.hash(),
        history,
      };
      imported.push(self.store.import_snapshot(&snapshot, source, PAGE)?);
      self.run(chain).map_err(|e| match e {
        NodeError::Store(e) => ImportError::Store(e),
        e => ImportError::Store(StoreError::Corrupt(e.to_string())),
      })?;
    }
    Ok(imported)
  }

  /// Brings every chain the node runs to its header in `cut`: the blocks
  /// between the chain's head and it are run and added to the branch,
  /// after rewinding to where the two branches meet if they part. Each
  /// chain's result is its own; a block that fails leaves its chain at the
  /// block before it, and a block Pact refuses is
  /// [`NodeError::Refused`], for the follower to take the cut back
  /// ([`crate::Follower::refuse`]).
  pub fn advance(&mut self, cut: &Cut) -> BTreeMap<ChainId, Result<Advanced, NodeError>> {
    let chains: Vec<ChainId> = self.chains.keys().copied().collect();
    chains
      .into_iter()
      .filter_map(|chain| Some((chain, self.advance_chain(cut.get(chain)?))))
      .collect()
  }

  fn advance_chain(&mut self, target: &BlockHeader) -> Result<Advanced, NodeError> {
    let chain = target.chain();
    let (head, _) = self.store.head(chain)?.ok_or(NodeError::NotRunning(chain))?;
    if head.hash() == target.hash() {
      return Ok(Advanced::default());
    }
    let mut new = Vec::new();
    let mut at = target.clone();
    let fork = loop {
      if self.store.on_branch(chain, at.height())?.map(|h| h.hash()) == Some(at.hash()) {
        break at;
      }
      let parent = self
        .store
        .header(&at.parent())?
        .ok_or_else(|| NodeError::Missing(format!("header {}", at.parent())))?;
      new.push(at);
      at = parent;
    };
    if let Some(bad) = new.iter().find(|h| self.refused.contains(&h.hash())) {
      return Err(NodeError::RefusedBefore(bad.hash()));
    }
    let mut advanced = Advanced::default();
    let mut orphaned = Vec::new();
    let depth = head.height().saturating_sub(fork.height());
    if depth > self.reorg_limit {
      return Err(NodeError::ReorgTooDeep {
        chain,
        depth,
        limit: self.reorg_limit,
      });
    }
    if fork.hash() != head.hash() {
      let left = self.store.rewind(chain, fork.height()).map_err(|e| match e {
        StoreError::NotExecuted { chain, height } => NodeError::ForkBelowState { chain, height },
        e => NodeError::Store(e),
      })?;
      advanced.rewound = left.len() as u64;
      for h in &left {
        orphaned.extend(self.transactions(h)?);
      }
      self.reopen(chain)?;
    }
    new.reverse();
    let mut mined = Vec::new();
    let mut parent = fork;
    let mut failed = None;
    for header in new {
      match self.execute(&parent, &header) {
        Ok(()) => {
          mined.extend(self.transactions(&header)?);
          advanced.executed += 1;
          parent = header;
        },
        Err(e) => {
          failed = Some(e);
          break;
        },
      }
    }
    let now = (self.clock)();
    if !self.reintroduce {
      orphaned.clear();
    }
    let running = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    if orphaned.is_empty() {
      running.mempool.mark_validated(&mined, now);
    } else {
      running.mempool.process_fork(orphaned, mined, now);
    }
    match failed {
      None => Ok(advanced),
      Some(e) => {
        if let NodeError::Refused { header, .. } = &e {
          self.metrics.refused(chain);
          self.refused.insert(header.hash());
        }
        self.reopen(chain)?;
        Err(e)
      },
    }
  }

  /// Runs `header`'s block on its parent's state and adds it to the
  /// branch. A payload stored without outputs gets them from the run.
  fn execute(&mut self, parent: &BlockHeader, header: &BlockHeader) -> Result<(), NodeError> {
    let chain = header.chain();
    let payload = self.store.payload(&header.payload_hash())?;
    let data = match payload {
      Some(_) => None,
      None => Some(
        self
          .store
          .payload_data(&header.payload_hash())?
          .ok_or_else(|| NodeError::Missing(format!("the payload of {}", header.hash())))?,
      ),
    };
    let oracle = Rc::new(self.store.oracle(parent));
    let running = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    running.state.state.set_spv(oracle);
    let state = &mut running.state.state;
    let refused = |error| NodeError::Refused {
      header: Box::new(header.clone()),
      error,
    };
    let started = std::time::Instant::now();
    match (payload, data) {
      (Some(payload), _) => {
        self
          .executor
          .validate(state, &self.version, parent, header, &payload)
          .map_err(refused)?;
      },
      (None, Some(data)) => {
        let full = self
          .executor
          .validate_data(state, &self.version, parent, header, data)
          .map_err(refused)?;
        self.store.insert_payload(&full)?;
      },
      (None, None) => return Err(NodeError::Missing(format!("the payload of {}", header.hash()))),
    }
    self.metrics.executed(chain, started.elapsed());
    let end = running.state.state.db().tx_id();
    self.store.extend(header, end)?;
    Ok(())
  }

  fn payload(&self, header: &BlockHeader) -> Result<PayloadWithOutputs, NodeError> {
    self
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

  /// The chain's head, whose state its Pact service reads.
  fn head(&self, chain: ChainId) -> Result<BlockHeader, NodeError> {
    Ok(self.store.head(chain)?.ok_or(NodeError::NotRunning(chain))?.0)
  }

  /// The pending transactions of `chain`'s mempool.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn pending(&self, chain: ChainId) -> Result<Vec<PactHash>, NodeError> {
    Ok(
      self
        .chains
        .get(&chain)
        .ok_or(NodeError::NotRunning(chain))?
        .mempool
        .pending_hashes(),
    )
  }

  /// `chain`'s mempool, for what peers ask of it.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool(&self, chain: ChainId) -> Result<&Mempool, NodeError> {
    Ok(&self.chains.get(&chain).ok_or(NodeError::NotRunning(chain))?.mempool)
  }

  /// Runs `f` on `chain`'s mempool as peers fill it: what they hand over
  /// passes the mempool's checks at the node's clock, then the Pact
  /// service's pre-insert check on the executed head's state.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn with_pool<T>(&mut self, chain: ChainId, f: impl FnOnce(&mut dyn Pool) -> T) -> Result<T, NodeError> {
    let head = self.head(chain)?;
    let block = BlockEnv {
      version: &self.version,
      chain,
      parent: &head,
    };
    let store = &self.store;
    let running = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    let (state, settings, miner) = (&mut running.state.state, &self.settings, &self.miner);
    let mut local = sync::Local {
      pool: &mut running.mempool,
      now: (self.clock)(),
      check: |tx: &Transaction| {
        // A store that cannot say counts the command as run, so it is not
        // taken twice.
        pre_insert_check(state, &block, settings, miner, tx.command(), tx.payload(), |k| {
          store.locate(chain, k).map_or(true, |found| found.is_some())
        })
      },
    };
    Ok(f(&mut local))
  }

  /// `/send`: the commands, all or none, into `chain`'s mempool after its
  /// own checks and the Pact service's pre-insert check on the executed
  /// head's state.
  ///
  /// # Errors
  ///
  /// A payload that does not decode, the commands the mempool refuses and
  /// why, or the node failing.
  pub fn submit(&mut self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Submission> {
    let txs = commands
      .iter()
      .map(Transaction::of_command)
      .collect::<Result<Vec<_>, _>>()
      .map_err(Submission::Unreadable)?;
    let head = self.head(chain)?;
    let mut in_blocks = BTreeSet::new();
    for tx in &txs {
      if self.store.locate(chain, &tx.hash())?.is_some() {
        in_blocks.insert(tx.hash());
      }
    }
    let now = (self.clock)();
    let block = BlockEnv {
      version: &self.version,
      chain,
      parent: &head,
    };
    let running = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    let (state, settings, miner) = (&mut running.state.state, &self.settings, &self.miner);
    let checked = running.mempool.insert_check(&txs, now, |tx| {
      pre_insert_check(state, &block, settings, miner, tx.command(), tx.payload(), |k| {
        in_blocks.contains(k)
      })
    });
    if let Some(rejected) = Rejected::of(checked) {
      return Err(Submission::Rejected(rejected));
    }
    let keys = txs.iter().map(Transaction::hash).collect();
    running.mempool.insert_unchecked(txs);
    Ok(keys)
  }

  /// `/local`: the command as the first of a new block on the executed
  /// head, or on the block `rewind_depth` below it, as Chainweb's
  /// `readFromNthParent` does (never below the first block whose state
  /// the node holds), keeping nothing.
  ///
  /// # Errors
  ///
  /// A command that cannot be validated, or the node failing.
  pub fn local(&mut self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Local> {
    let local = match LocalCommand::check(command, options) {
      Ok(local) => local,
      Err(LocalRefusal::Invalid(e)) => return Err(Local::Invalid(e)),
      Err(LocalRefusal::Metadata(failures)) => return Ok(LocalResult::MetadataFailure(failures)),
    };
    let head = self.head(chain)?;
    let first = self.store.first_executed(chain)?.ok_or(NodeError::NotRunning(chain))?;
    let height = head.height().saturating_sub(options.rewind_depth).max(first);
    let (parent, end) = self
      .store
      .executed(chain, height)?
      .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s block at {height}")))?;
    let oracle = Rc::new(self.store.oracle(&parent));
    let block = BlockEnv {
      version: &self.version,
      chain,
      parent: &parent,
    };
    let running = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    let state = &mut running.state.state;
    set_legacy_natives(state, &self.version, chain, block.height(), block.fork_number()).map_err(|e| {
      NodeError::Block {
        chain,
        height: block.height(),
        error: e,
      }
    })?;
    state
      .db()
      .begin_scope_at(end)
      .map_err(|e| NodeError::Store(StoreError::Db(e)))?;
    state.set_spv(oracle);
    state.begin_block(!block.active(Fork::Chainweb230Pact));
    let result = local.run(state, &block, &self.settings, &self.miner, self.limits.block_gas_limit);
    state.end_block();
    state
      .db()
      .discard_scope()
      .map_err(|e| NodeError::Store(StoreError::Db(e)))?;
    Ok(result)
  }

  /// `/poll`: the result of the command `key` in a block of `chain`'s
  /// branch at least `depth` below the head, with the block's metadata,
  /// or the failure reported for a command the mempool badlisted.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, NodeError> {
    let running = self.chains.get(&chain).ok_or(NodeError::NotRunning(chain))?;
    let Some((header, position)) = self.store.locate(chain, key)? else {
      return Ok(running.mempool.is_badlisted(key).then(|| badlisted_result(*key)));
    };
    if header.height().saturating_add(depth) > self.head(chain)?.height() {
      return Ok(None);
    }
    // Compaction may have dropped the block's payload.
    let Some(payload) = self.store.payload(&header.payload_hash())? else {
      return Ok(None);
    };
    let output = payload
      .outputs
      .outputs
      .get(position)
      .ok_or_else(|| NodeError::Missing(format!("output {position} of {}", header.hash())))?;
    let result = CommandResult::from_json(output)
      .map_err(|e| NodeError::Missing(format!("a readable output {position} of {}: {e}", header.hash())))?;
    Ok(Some(with_block_metadata(result, &header)))
  }
}

impl Node {
  /// A block to mine on `chain`'s executed head paying `miner`: the
  /// commands of `start` again, then what the mempool offers under the
  /// node's block gas limit and transaction time limit, each checked
  /// against the head first. The state is left as the head left it;
  /// commands that could not pay for their gas or ran out of time are
  /// badlisted.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, a block the Pact service cannot
  /// build, or storage failing.
  pub fn new_block(
    &mut self,
    chain: ChainId,
    miner: &Miner,
    start: &[Command],
  ) -> Result<(BlockHeader, NewBlock), NodeError> {
    let parent = self.head(chain)?;
    let oracle = Rc::new(self.store.oracle(&parent));
    let now = (self.clock)();
    let block = BlockEnv {
      version: &self.version,
      chain,
      parent: &parent,
    };
    let store = &self.store;
    let in_blocks = |key: &PactHash| store.locate(chain, key).ok().flatten().is_some();
    let mut limits = BlockLimits::chainweb(self.limits.block_gas_limit);
    if let Some(t) = self.tx_time_limit {
      limits.tx_time = t;
    }
    let Running { state, mempool } = self.chains.get_mut(&chain).ok_or(NodeError::NotRunning(chain))?;
    let state = &mut state.state;
    state.set_spv(oracle);
    let storage = |e| NodeError::Store(StoreError::Db(e));
    state.db().begin_scope().map_err(storage)?;
    let built = self.executor.new_block(state, &block, miner, limits, start, |fill| {
      mempool.get_block(fill, now, |tx| {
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
    mempool.add_to_badlist(&built.invalid, now);
    Ok((parent, built))
  }
}

impl Node {
  /// `/spv`: the proof of the output of the command `key` on `chain`'s
  /// branch, for redemption on `target`, rooted on `target`'s branch.
  ///
  /// # Errors
  ///
  /// No proof, or storage failing.
  pub fn spv_proof(&self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, Proof> {
    output_proof(self, &self.version.graph, chain, key, target)
      .map_err(Proof::Node)?
      .map_err(Proof::Proof)
  }
}

/// Why `/spv` has no proof.
#[derive(Debug)]
pub enum Proof {
  Proof(ProofError),
  Node(NodeError),
}

/// The branches' blocks, which proofs are built from.
impl ProofSource for Node {
  type Error = NodeError;

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<(BlockHeader, usize)>, NodeError> {
    Ok(self.store.locate(chain, key)?)
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, NodeError> {
    Ok(self.store.on_branch(chain, height)?)
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, NodeError> {
    Ok(self.store.header(hash)?.filter(|h| h.chain() == chain))
  }

  fn outputs(&self, header: &BlockHeader) -> Result<Option<(BlockPayload, BlockOutputs)>, NodeError> {
    Ok(
      self
        .store
        .payload(&header.payload_hash())?
        .map(|p| (p.payload, p.outputs)),
    )
  }
}

/// Why `/local` ran nothing.
#[derive(Debug)]
pub enum Local {
  Invalid(Invalid),
  Node(NodeError),
}

impl From<NodeError> for Local {
  fn from(e: NodeError) -> Self {
    Self::Node(e)
  }
}

impl From<StoreError> for Local {
  fn from(e: StoreError) -> Self {
    Self::Node(NodeError::Store(e))
  }
}

/// Why `/send` took nothing.
#[derive(Debug)]
pub enum Submission {
  Unreadable(Unreadable),
  Rejected(Rejected),
  Node(NodeError),
}

impl From<NodeError> for Submission {
  fn from(e: NodeError) -> Self {
    Self::Node(e)
  }
}

impl From<StoreError> for Submission {
  fn from(e: StoreError) -> Self {
    Self::Node(NodeError::Store(e))
  }
}

/// Blocks a snapshot import asks its source for at once.
const PAGE: usize = 50;

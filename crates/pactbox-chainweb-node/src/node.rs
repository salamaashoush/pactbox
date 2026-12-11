//! The validating side of a node: each chain runs on its own dedicated
//! worker thread ([`crate::worker::ChainWorker`]) owning its Pact state and
//! mempool, so block validation, atomic fork reorganisations, mining block
//! priming, mempool checks, and online compaction execute in parallel across
//! all chains. `/local` queries run lock-free in parallel across CPU cores
//! over shared `RocksDB` snapshots without blocking any chain worker.
//!
//! A chain starts from its genesis block where the version runs it, or
//! from a chainweb-node's Pact database at a block after the `pact5` fork
//! ([`Node::import_snapshot`]). A chain with neither is not executed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Instant;

use pactbox_api::{Command, CommandResult, LocalOptions};
use pactbox_chainweb_evm::{
  BlockNumberOrTag, EvmHeader, EvmPayload, EvmProvider, EvmProviderConfig, EvmStore, XEventId,
};
use pactbox_chainweb_genesis::{genesis_payload, genesis_payload_hash};
use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, CutError, Versions, genesis_header};
use pactbox_chainweb_mempool::{
  HighwaterMark, Limits, LookupResult, PendingTransactions, Rejected, Transaction, Unreadable, badlisted_result,
};
use pactbox_chainweb_pact::{
  BlockEnv, BlockError, ExecSettings, Invalid, LocalCommand, LocalRefusal, LocalResult, Miner, NewBlock, PactState,
  executes, set_legacy_natives, with_block_metadata, within,
};
use pactbox_chainweb_payload::{BlockOutputs, BlockPayload, MinimalPayload, PayloadHash};
use pactbox_chainweb_provider::{
  ConsensusState, Fault, ForkInfo, MinimalProvider, NewBlockCtx, PayloadProvider, SyncState,
};
use pactbox_chainweb_rest::{EventProofError, Internal};
use pactbox_chainweb_spv::{OutputProof, ProofError, ProofSource, output_proof};
use pactbox_chainweb_store::{Compacted, ImportError, Imported, Retention, Snapshot, Store, StoreError};
use pactbox_chainweb_sync::BlockSource;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, ProviderKind};
use pactbox_crypto::PactHash;

use crate::fork::{fork_from, fork_info};
use crate::metrics::{Metrics, Scrape};
use crate::provider::{
  ChainProvider, Configured, EvmChain, EvmPayloads, MinimalPayloads, Other, PactChainConfig, PayloadProviders, Resolved,
};
use crate::worker::{ChainWorker, WorkerConfig};

/// The node's clock, in microseconds since the POSIX epoch.
pub type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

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
  /// A block of the cut whose payload the chain's provider, other than
  /// Pact, refused.
  Invalid {
    header: Box<BlockHeader>,
    error: String,
  },
  /// A block whose payload is missing, or not the one its header commits
  /// to. Nothing is refused: another copy of the payload may be valid.
  Unavailable {
    header: Box<BlockHeader>,
    error: String,
  },
  /// A chain's provider, its engine or its store failed, which proves
  /// nothing about the blocks; the sync can be tried again.
  Provider {
    chain: ChainId,
    error: String,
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
      Self::Invalid { header, error } => write!(
        f,
        "chain {} block {} ({}) refused: {error}",
        header.chain(),
        header.height(),
        header.hash()
      ),
      Self::Unavailable { header, error } => write!(
        f,
        "chain {} block {} ({}): no valid copy of its payload yet: {error}",
        header.chain(),
        header.height(),
        header.hash()
      ),
      Self::Provider { chain, error } => write!(f, "chain {chain}'s provider: {error}"),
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

/// A block payload produced by a non-Pact provider (Minimal or EVM) for mining
/// on top of a chain's current head.
pub(crate) enum ProviderPayload {
  Minimal {
    hash: PayloadHash,
    payload: MinimalPayload,
  },
  Evm {
    hash: PayloadHash,
    rlp: Vec<u8>,
    transactions: usize,
  },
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
  /// How long a `/local` call may run (`enableLocalTimeout` and
  /// `localTimeout`); none by default.
  pub local_timeout: Option<std::time::Duration>,
  /// Per-chain payload provider configuration for Revolution networks.
  pub payload_providers: PayloadProviders,
  pub metrics: Arc<Metrics>,
}

impl Default for NodeConfig {
  fn default() -> Self {
    Self {
      limits: Limits::default(),
      reintroduce: true,
      reorg_limit: 480,
      tx_time_limit: None,
      local_timeout: None,
      payload_providers: PayloadProviders::default(),
      metrics: Metrics::new(),
    }
  }
}

/// Thread-safe validating Chainweb node backed by one parallel
/// [`ChainWorker`] thread per running chain.
pub struct Node {
  store: Store,
  version: ChainwebVersion,
  versions: Versions,
  chains: RwLock<BTreeMap<ChainId, ChainWorker>>,
  worker_config: WorkerConfig,
  payload_providers: PayloadProviders,
  /// What runs each chain, resolved once from the version and the
  /// configuration.
  providers: Resolved,
  /// Blocks the Pact service refused, persisted in the store.
  refused: Mutex<BTreeSet<BlockHash>>,
  /// The cut the node serves and mines on ([`Node::cut`]).
  current: RwLock<BTreeMap<ChainId, BlockHeader>>,
  /// The chains Pact does not run.
  others: RwLock<BTreeMap<ChainId, Other>>,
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
    let refused = store.refused()?;
    let worker_config = WorkerConfig {
      store: store.clone(),
      version: version.clone(),
      settings: ExecSettings::chainweb(),
      miner: Miner::none(),
      limits: config.limits.clone(),
      reintroduce: config.reintroduce,
      reorg_limit: config.reorg_limit,
      tx_time_limit: config.tx_time_limit,
      local_timeout: config.local_timeout,
      metrics: config.metrics,
      clock: Arc::from(clock),
    };
    let current = RwLock::new(store.cut()?);
    let pact = PactChainConfig {
      limits: config.limits,
      reintroduce: config.reintroduce,
      mempool_p2p: true,
      local_timeout: config.local_timeout,
    };
    let providers = config.payload_providers.resolve(&version, &pact);
    let node = Self {
      store,
      versions: Versions::new(vec![version.clone()]),
      version,
      chains: RwLock::new(BTreeMap::new()),
      worker_config,
      payload_providers: config.payload_providers,
      providers,
      refused: Mutex::new(refused),
      current,
      others: RwLock::new(BTreeMap::new()),
    };
    for chain in node.version.graph.chains() {
      match node.provider(chain) {
        ChainProvider::Pact if node.store.head(chain)?.is_some() => node.run(chain)?,
        ChainProvider::Pact => {},
        other => {
          if node.store.tip(chain)?.is_some() {
            node.run_other(chain, other)?;
          }
        },
      }
    }
    Ok(node)
  }

  /// The worker configuration of a Pact chain: the node's, with the
  /// chain's own limits, reintroduction and local timeout.
  fn worker_config(&self, chain: ChainId) -> WorkerConfig {
    let mut config = self.worker_config.clone();
    if let Configured::Pact(pact) = self.providers.get(chain) {
      config.limits = pact.limits.clone();
      config.reintroduce = pact.reintroduce;
      config.local_timeout = pact.local_timeout;
    }
    config
  }

  /// Starts `chain`, which Pact does not run, on its branch.
  fn run_other(&self, chain: ChainId, provider: ChainProvider) -> Result<(), NodeError> {
    let other = match provider {
      ChainProvider::Minimal => {
        let config = match self.providers.get(chain) {
          Configured::Minimal(m) => m.clone(),
          _ => self.payload_providers.minimal.clone(),
        };
        Other::Minimal(Box::new(Mutex::new(MinimalProvider::new(
          self.version.code,
          chain,
          config,
          MinimalPayloads(self.store.clone()),
        ))))
      },
      ChainProvider::Evm => {
        let Some(ProviderKind::Evm { chain_id: eth_chain_id }) = self.version.provider(chain) else {
          return Err(NodeError::Genesis(chain, "not an EVM chain".to_owned()));
        };
        let genesis = genesis_payload_hash(&self.version, chain)
          .and_then(|pin| genesis_header(&self.version, chain, pin))
          .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis header")))?;
        let engine = self
          .payload_providers
          .engine_for(chain)
          .map_err(|e| NodeError::Genesis(chain, e))?;
        let evm_cfg = match self.providers.get(chain) {
          Configured::Evm(c) => Some(c),
          _ => None,
        };
        let provider_cfg = EvmProviderConfig {
          miner_address: evm_cfg.and_then(|c| c.miner_address),
          validation: evm_cfg.map_or(pactbox_chainweb_evm::ValidationPolicy::Strict, |c| c.validation),
          ..EvmProviderConfig::default()
        };
        let mut evm = EvmProvider::new(
          self.version.clone(),
          chain,
          eth_chain_id,
          &genesis,
          provider_cfg,
          engine,
          EvmPayloads(self.store.clone()),
        )
        .map_err(|e| NodeError::Genesis(chain, e.to_string()))?;
        if let Some(tip) = self.store.tip(chain)?
          && tip.height() > genesis.height()
        {
          self.reconcile(&mut evm, &tip)?;
        }
        Other::Evm(Box::new(Mutex::new(evm)))
      },
      ChainProvider::Pact | ChainProvider::Disabled => Other::Disabled,
    };
    self
      .others
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(chain, other);
    Ok(())
  }

  /// Brings a restarted EVM chain's engine to the branch's tip. reth
  /// persists a block some time after accepting it, so an engine stopped
  /// abruptly can stand below the store: from the highest block of the
  /// branch it holds, the blocks above are handed to it again from the
  /// store, and if that fails the branch goes back to that block.
  fn reconcile(&self, evm: &mut EvmChain, tip: &BlockHeader) -> Result<(), NodeError> {
    let chain = tip.chain();
    let provider = |error: String| NodeError::Provider { chain, error };
    let ours = |h: &BlockHeader| -> Result<Option<EvmHeader>, NodeError> {
      Ok(
        EvmPayloads(self.store.clone())
          .payload(&h.payload_hash())?
          .map(|p| p.header),
      )
    };
    let engine_head = evm
      .engine()
      .block_by_number(BlockNumberOrTag::Latest)
      .map_err(|e| provider(e.to_string()))?
      .map_or(0, |h| h.number);
    let first = self.store.branch_start(chain)?.unwrap_or(0);
    let mut at = self
      .store
      .on_branch(chain, tip.height().min(first.max(engine_head)))?
      .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s branch below {}", tip.height())))?;
    let held = loop {
      if let Some(header) = ours(&at)? {
        let theirs = evm
          .engine()
          .block_by_number(BlockNumberOrTag::Number(header.number))
          .map_err(|e| provider(e.to_string()))?;
        if theirs.map(|h| h.block_hash()) == Some(header.block_hash()) {
          break at;
        }
      }
      if at.height() <= first {
        break at;
      }
      at = self
        .store
        .on_branch(chain, at.height() - 1)?
        .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s block at {}", at.height() - 1)))?;
    };
    evm.restore_state(fork_info(&self.store, &self.version, &held, false)?.target);
    if held.hash() == tip.hash() {
      return Ok(());
    }
    let replay = self.with_candidates(fork_from(&self.store, &self.version, &held, tip, false)?)?;
    match evm.replay(&replay) {
      Ok(reached) if reached == replay.target => {
        tracing::info!(
          target: "evm",
          "chain {chain}: gave the engine blocks {} to {} back",
          held.height() + 1,
          tip.height()
        );
      },
      reached => {
        tracing::warn!(
          target: "evm",
          "chain {chain}: the engine stands at block {} and could not be given the blocks to {} ({}); the branch goes back to it",
          held.height(),
          tip.height(),
          reached.map_or_else(|e| e.to_string(), |s| format!("it reached {}", s.latest.height)),
        );
        self.store.replace_synced(chain, held.height(), &[])?;
        evm.restore_state(fork_info(&self.store, &self.version, &held, false)?.target);
      },
    }
    Ok(())
  }

  fn run(&self, chain: ChainId) -> Result<(), NodeError> {
    let worker = ChainWorker::spawn(chain, self.worker_config(chain), None)?;
    self
      .chains
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(chain, worker);
    self.make_current();
    Ok(())
  }

  /// Copies `chain`'s Pact database into the backup at `to`
  /// ([`Store::backup_chain`]) without closing the chain or pausing
  /// execution.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn backup_chain(&self, chain: ChainId, to: &Path) -> Result<(), NodeError> {
    if !self
      .chains
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .contains_key(&chain)
    {
      return Err(NodeError::NotRunning(chain));
    }
    self.store.backup_chain(chain, to)?;
    Ok(())
  }

  /// Compacts the store online as `retention` says, fanning out across all
  /// running chains in parallel without closing any chain database; nothing
  /// when the heads are not yet `retention.depth` above every chain's first
  /// block with state.
  ///
  /// # Errors
  ///
  /// Storage failing.
  pub fn compact(&self, retention: Retention) -> Result<Option<Compacted>, NodeError> {
    let Some(target) = self.store.compaction_target(retention.depth)? else {
      return Ok(None);
    };
    let mut compacted = Compacted {
      target,
      ..Compacted::default()
    };
    if retention.pact {
      let pending: Vec<(ChainId, std::sync::mpsc::Receiver<Result<u64, NodeError>>)> = {
        let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
        chains
          .iter()
          .map(|(&chain, worker)| Ok((chain, worker.start_compact(target)?)))
          .collect::<Result<_, NodeError>>()?
      };
      for (chain, rx) in pending {
        let dropped = rx.recv().map_err(|_| NodeError::NotRunning(chain))??;
        compacted.rows += dropped;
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
    &self.worker_config.metrics
  }

  /// Each chain's executed height and pending transactions, for a scrape.
  pub(crate) fn scrape(&self) -> Scrape {
    let mut now = Scrape::default();
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    for (&chain, worker) in chains.iter() {
      if let Ok(Some((head, _))) = self.store.head(chain) {
        now.executed.insert(chain, head.height());
      }
      if let Ok(len) = worker.mempool_len() {
        now.pending.insert(chain, len);
      }
    }
    now
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  /// What runs `chain`'s blocks on this node.
  #[must_use]
  pub fn provider(&self, chain: ChainId) -> ChainProvider {
    self.providers.kind(chain)
  }

  /// What runs every chain on this node.
  #[must_use]
  pub fn providers(&self) -> &Resolved {
    &self.providers
  }

  /// Chains with an active EVM provider configured on this node.
  #[must_use]
  pub fn evm_chains(&self) -> BTreeSet<ChainId> {
    self.providers.chains(ChainProvider::Evm).collect()
  }

  /// The chains whose Pact state the node runs.
  #[must_use]
  pub fn running(&self) -> Vec<ChainId> {
    self
      .chains
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .keys()
      .copied()
      .collect()
  }

  /// Starts every chain of the version with no branch whose genesis block
  /// Pact 5 runs, running genesis in parallel across all chains, and every
  /// chain Pact does not run at its genesis header.
  ///
  /// # Errors
  ///
  /// A genesis block that fails, or storage failing.
  pub fn start_from_genesis(&self) -> Result<Vec<ChainId>, NodeError> {
    let mut started = self.start_others_from_genesis()?;
    let todo: Vec<(ChainId, pactbox_chainweb_payload::PayloadWithOutputs)> = {
      let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
      let mut list = Vec::new();
      for chain in self.version.graph.chains() {
        let Some(height) = self.version.genesis_height(chain) else {
          continue;
        };
        if chains.contains_key(&chain)
          || self.provider(chain) != ChainProvider::Pact
          || !executes(&self.version, chain, height)
        {
          continue;
        }
        let payload = genesis_payload(&self.version, chain)
          .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis payload")))?
          .map_err(|e| NodeError::Genesis(chain, e.to_string()))?;
        list.push((chain, payload));
      }
      list
    };
    if todo.is_empty() {
      self.make_current();
      return Ok(started);
    }
    let spawned: Vec<(ChainId, Result<ChainWorker, NodeError>)> = std::thread::scope(|s| {
      let handles: Vec<_> = todo
        .into_iter()
        .map(|(chain, payload)| {
          let cfg = self.worker_config(chain);
          s.spawn(move || (chain, ChainWorker::spawn(chain, cfg, Some(payload))))
        })
        .collect();
      handles
        .into_iter()
        .map(|h| {
          h.join().unwrap_or_else(|_| {
            (
              ChainId(0),
              Err(NodeError::Missing("genesis worker panicked".to_owned())),
            )
          })
        })
        .collect()
    });
    {
      let mut chains = self.chains.write().unwrap_or_else(PoisonError::into_inner);
      for (chain, res) in spawned {
        let worker = res?;
        chains.insert(chain, worker);
        started.push(chain);
      }
    }
    self.make_current();
    Ok(started)
  }

  /// Starts each chain Pact does not run that has no branch yet at its
  /// genesis header, which commits to the payload hash the version pins:
  /// a Minimal chain with its genesis payload, kept under that payload's
  /// own hash, as chainweb-node keeps it.
  fn start_others_from_genesis(&self) -> Result<Vec<ChainId>, NodeError> {
    let mut started = Vec::new();
    for chain in self.version.graph.chains() {
      let provider = self.provider(chain);
      if provider == ChainProvider::Pact || self.store.tip(chain)?.is_some() {
        continue;
      }
      let Some(height) = self.version.genesis_height(chain) else {
        continue;
      };
      let header = genesis_payload_hash(&self.version, chain)
        .and_then(|pin| genesis_header(&self.version, chain, pin))
        .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis header")))?;
      if provider == ChainProvider::Minimal {
        self
          .store
          .insert_minimal_payload(&MinimalPayload::genesis(self.version.code, chain, height))?;
      }
      self.run_other(chain, provider)?;
      self.store.start_synced(&header)?;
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
    &self,
    databases: &Path,
    blocks: impl IntoIterator<Item = &'h BlockHeader>,
    history: u64,
    source: &mut S,
  ) -> Result<Vec<Imported>, ImportError<S::Error>> {
    let mut imported = Vec::new();
    for header in blocks {
      let chain = header.chain();
      let database = databases.join(format!("pact-v1-chain-{chain}.sqlite"));
      let already = self
        .chains
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&chain);
      if already || !database.exists() || self.provider(chain) != ChainProvider::Pact {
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

  /// Brings every chain the node runs to its header in `cut` **in parallel
  /// across all chains**: each chain's provider is handed the fork from
  /// its branch to the cut's header ([`crate::fork::fork_info`]) and syncs
  /// to it on its dedicated worker thread, and only once every chain has
  /// synced do the heads they reached become the node's cut
  /// ([`Node::cut`]), as Chainweb makes a cut current only after its
  /// providers synced. Each chain's result is its own; a block Pact
  /// refuses is [`NodeError::Refused`] and is persisted so it stays refused
  /// across restarts.
  #[must_use]
  pub fn advance(&self, cut: &Cut) -> BTreeMap<ChainId, Result<Advanced, NodeError>> {
    let refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let pending: Vec<(ChainId, Result<crate::worker::Reply<Advanced>, NodeError>)> = {
      let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
      chains
        .iter()
        .filter_map(|(&chain, worker)| {
          let target = cut.get(chain)?;
          let dispatched = fork_info(&self.store, &self.version, target, true)
            .and_then(|fork| worker.start_sync(fork, refused.clone()));
          Some((chain, dispatched))
        })
        .collect()
    };
    let mut results = BTreeMap::new();
    {
      let others = self.others.read().unwrap_or_else(PoisonError::into_inner);
      for (&chain, other) in others.iter() {
        let Some(target) = cut.get(chain) else {
          continue;
        };
        let synced =
          fork_info(&self.store, &self.version, target, true).and_then(|fork| self.sync_other(other, &fork, &refused));
        results.insert(chain, synced);
      }
    }
    let mut newly_refused = Vec::new();
    for (chain, dispatched) in pending {
      let res = match dispatched {
        Ok(rx) => rx.recv().unwrap_or(Err(NodeError::NotRunning(chain))),
        Err(e) => Err(e),
      };
      results.insert(chain, res);
    }
    for res in results.values() {
      if let Err(NodeError::Refused { header, .. } | NodeError::Invalid { header, .. }) = res {
        newly_refused.push(header.hash());
      }
    }
    if !newly_refused.is_empty() {
      let mut guard = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
      guard.extend(newly_refused);
    }
    self.make_current();
    results
  }

  /// Brings a chain Pact does not run to `fork`'s target: each block's
  /// payload checked by the chain's provider, Chainweb validating a
  /// header's payload on its own before the cut moves, and the branch
  /// moved over the blocks accepted; with no provider, the branch alone.
  ///
  /// Only a block the provider proves invalid is refused, and only that
  /// block. A fork that leaves the branch replaces it whole or not at all,
  /// so a failed one leaves the chain, and its provider, on the branch it
  /// held; one that extends the branch keeps the blocks before a failure.
  fn sync_other(&self, other: &Other, fork: &ForkInfo, refused: &BTreeSet<BlockHash>) -> Result<Advanced, NodeError> {
    let hashes = fork.block_hashes();
    if let Some(bad) = hashes.iter().find(|h| refused.contains(*h)) {
      return Err(NodeError::RefusedBefore(*bad));
    }
    let base = self
      .store
      .header(&fork.base())?
      .ok_or_else(|| NodeError::Missing(format!("header {}", fork.base())))?;
    let chain = base.chain();
    let tip = self.store.tip(chain)?.ok_or(NodeError::NotRunning(chain))?;
    if tip.hash() == fork.target.latest.hash {
      return Ok(Advanced::default());
    }
    let headers = hashes
      .iter()
      .map(|hash| {
        self
          .store
          .header(hash)?
          .ok_or_else(|| NodeError::Missing(format!("header {hash}")))
      })
      .collect::<Result<Vec<_>, _>>()?;
    let extends = base.hash() == tip.hash();
    let (accepted, failed) = match other {
      Other::Minimal(provider) => self.sync_minimal(provider, fork, &headers),
      Other::Evm(provider) => self.sync_evm(provider, fork, &headers, &tip, extends),
      Other::Disabled => (headers.len(), None),
    };
    let accepted = if failed.is_some() && !extends { 0 } else { accepted };
    let left = if failed.is_none() || accepted > 0 {
      self.store.replace_synced(chain, base.height(), &headers[..accepted])?
    } else {
      Vec::new()
    };
    match failed {
      None => Ok(Advanced {
        executed: headers.len() as u64,
        rewound: left.len() as u64,
      }),
      Some(e) => {
        if let NodeError::Invalid { header, .. } = &e {
          self.worker_config.metrics.refused(chain);
          self.store.mark_refused(&header.hash())?;
        }
        Err(e)
      },
    }
  }

  /// Runs `fork` through a Minimal provider, a block at a time; how many
  /// blocks it accepted, and why it stopped short.
  fn sync_minimal(
    &self,
    provider: &Mutex<MinimalProvider<MinimalPayloads>>,
    fork: &ForkInfo,
    headers: &[BlockHeader],
  ) -> (usize, Option<NodeError>) {
    let mut provider = provider.lock().unwrap_or_else(PoisonError::into_inner);
    for (i, (ctx, header)) in fork.trace.iter().zip(headers).enumerate() {
      let mut ctx = ctx.clone();
      if ctx.payload.data.is_none() {
        match self.store.minimal_candidate(&ctx.payload.hash) {
          Ok(candidate) => ctx.payload.data = candidate.map(|p| p.encode()),
          Err(e) => {
            return (
              i,
              Some(NodeError::Provider {
                chain: header.chain(),
                error: e.to_string(),
              }),
            );
          },
        }
      }
      if let Err(e) = provider.accept(&ctx) {
        return (
          i,
          Some(failure(
            e.fault_at(ctx.height()),
            header.chain(),
            headers,
            e.to_string(),
          )),
        );
      }
    }
    if let Some(next) = fork.new_block {
      provider.offer(&fork.target.latest, next);
    }
    (headers.len(), None)
  }

  /// Runs `fork` through an EVM provider, which takes a fork whole; how
  /// many blocks of it the provider then stands on, and why it stopped
  /// short. On failure an extension keeps the blocks before the failing
  /// one, and otherwise the provider goes back to `tip`.
  fn sync_evm(
    &self,
    provider: &Mutex<EvmChain>,
    fork: &ForkInfo,
    headers: &[BlockHeader],
    tip: &BlockHeader,
    extends: bool,
  ) -> (usize, Option<NodeError>) {
    let chain = tip.chain();
    let mut provider = provider.lock().unwrap_or_else(PoisonError::into_inner);
    let synced = self.evm_sync(&mut provider, fork).and_then(|reached| {
      if reached == fork.target {
        Ok(())
      } else {
        self.evm_resolve(&mut provider, fork, reached)
      }
    });
    let Err((fault, error)) = synced else {
      return (headers.len(), None);
    };
    let failed = failure(fault, chain, headers, error);
    let before = match fault {
      Fault::Invalid { height } | Fault::Unavailable { height } => {
        headers.iter().position(|h| h.height() == height).unwrap_or(0)
      },
      Fault::Provider => 0,
    };
    if extends && before > 0 {
      let prefix = fork_info(&self.store, &self.version, &headers[before - 1], false)
        .map_err(|e| (Fault::Provider, e.to_string()))
        .and_then(|prefix| self.evm_sync(&mut provider, &prefix).map(|r| r == prefix.target));
      match prefix {
        Ok(true) => return (before, Some(failed)),
        Ok(false) => {},
        Err((_, e)) => tracing::warn!(target: "evm", "chain {chain}: syncing the blocks before a failed one: {e}"),
      }
    }
    if provider.state().latest.hash != tip.hash() {
      let back = fork_info(&self.store, &self.version, tip, false)
        .map_err(|e| (Fault::Provider, e.to_string()))
        .and_then(|back| self.evm_sync(&mut provider, &back));
      if let Err((_, e)) = back {
        tracing::warn!(target: "evm", "chain {chain}: taking the provider back to the branch: {e}");
      }
    }
    (0, Some(failed))
  }

  /// [`PayloadProvider::sync_to`] with each block's payload candidate
  /// handed along with it.
  fn evm_sync(&self, provider: &mut EvmChain, fork: &ForkInfo) -> Result<ConsensusState, (Fault, String)> {
    let fork = self
      .with_candidates(fork.clone())
      .map_err(|e| (Fault::Provider, e.to_string()))?;
    provider.sync_to(&fork).map_err(|e| (e.fault, e.error.to_string()))
  }

  /// `fork` with each block's EVM payload the store holds, validated or a
  /// candidate, handed along with it.
  fn with_candidates(&self, mut fork: ForkInfo) -> Result<ForkInfo, StoreError> {
    for ctx in &mut fork.trace {
      if ctx.payload.data.is_none() {
        ctx.payload.data = self.store.evm_candidate(&ctx.payload.hash)?;
      }
    }
    Ok(fork)
  }

  /// The provider stopped at `reached` rather than `fork`'s target, as one
  /// whose state is not the branch's does: the fork again from where it
  /// stands, as Chainweb resolves a fork against a provider's state.
  fn evm_resolve(
    &self,
    provider: &mut EvmChain,
    fork: &ForkInfo,
    reached: ConsensusState,
  ) -> Result<(), (Fault, String)> {
    let header = |hash: &BlockHash| -> Result<BlockHeader, (Fault, String)> {
      self
        .store
        .header(hash)
        .map_err(|e| (Fault::Provider, e.to_string()))?
        .ok_or_else(|| {
          (
            Fault::Provider,
            format!("the provider stands at {hash}, a block the store does not have"),
          )
        })
    };
    let at = header(&reached.latest.hash)?;
    let target = header(&fork.target.latest.hash)?;
    let again = fork_from(&self.store, &self.version, &at, &target, fork.new_block.is_some())
      .map_err(|e| (Fault::Provider, e.to_string()))?;
    let reached = self.evm_sync(provider, &again)?;
    if reached == fork.target {
      Ok(())
    } else {
      Err((
        Fault::Provider,
        format!(
          "the provider stays at block {} ({}) short of {} ({})",
          reached.latest.height, reached.latest.hash, fork.target.latest.height, fork.target.latest.hash
        ),
      ))
    }
  }

  /// Produces or refreshes the next block payload for a non-Pact chain
  /// (Minimal or EVM) on top of `parent`. Returns `Ok(None)` when the chain is
  /// disabled, has no miner configured, or its engine has not built a candidate
  /// yet.
  pub(crate) fn offer_provider_payload(
    &self,
    chain: ChainId,
    parent: &BlockHeader,
  ) -> Result<Option<ProviderPayload>, NodeError> {
    let others = self.others.read().unwrap_or_else(PoisonError::into_inner);
    let Some(other) = others.get(&chain) else {
      return Ok(None);
    };
    match other {
      Other::Minimal(provider) => {
        let mut provider = provider.lock().unwrap_or_else(PoisonError::into_inner);
        let fresh = provider
          .latest_payload()
          .is_some_and(|p| p.parent_hash == parent.hash());
        if !fresh {
          let next = NewBlockCtx::on(parent, crate::fork::reward(&self.version, parent.height() + 1));
          provider.offer(&SyncState::of(parent), next);
        }
        let Some(np) = provider.latest_payload() else {
          return Ok(None);
        };
        let Some(bytes) = &np.data else {
          return Ok(None);
        };
        let payload = MinimalPayload::decode(bytes)
          .map_err(|e| NodeError::Missing(format!("minimal payload on chain {chain}: {e}")))?;
        Ok(Some(ProviderPayload::Minimal {
          hash: np.payload_hash,
          payload,
        }))
      },
      Other::Evm(provider) => {
        let mut provider = provider.lock().unwrap_or_else(PoisonError::into_inner);
        if !provider.has_miner() {
          return Ok(None);
        }
        let started = if provider.active_parent() == Some(parent.hash()) {
          false
        } else {
          let fork = fork_info(&self.store, &self.version, parent, true)?;
          self
            .evm_sync(&mut provider, &fork)
            .map_err(|(_, error)| NodeError::Provider { chain, error })?;
          true
        };
        let already_built = started
          && provider
            .latest_payload()
            .is_some_and(|np| np.parent_hash == parent.hash() && np.data.is_some());
        let np = if already_built {
          provider.latest_payload()
        } else {
          provider.refresh_payload().map_err(|e| NodeError::Provider {
            chain,
            error: e.to_string(),
          })?
        };
        let Some(np) = np else {
          return Ok(None);
        };
        if np.parent_hash != parent.hash() {
          return Ok(None);
        }
        let Some(rlp) = &np.data else {
          return Ok(None);
        };
        Ok(Some(ProviderPayload::Evm {
          hash: np.payload_hash,
          rlp: rlp.clone(),
          transactions: usize::try_from(np.tx_count).unwrap_or(usize::MAX),
        }))
      },
      Other::Disabled => Ok(None),
    }
  }

  /// The node's cut: each chain's head as its provider last synced to it.
  /// It moves only once every chain of a cut has synced.
  #[must_use]
  pub fn cut(&self) -> BTreeMap<ChainId, BlockHeader> {
    self.current.read().unwrap_or_else(PoisonError::into_inner).clone()
  }

  /// Makes the branches' heads the node's cut. Where a chain stopped short
  /// of the cut the others reached, the heads need not braid, and the cut
  /// is the highest one below them that does: a cut the node serves and
  /// mines on must be one.
  fn make_current(&self) {
    let heads = match self.store.cut() {
      Ok(heads) => heads,
      Err(e) => {
        tracing::warn!(target: "cut", "the branches' heads: {e}");
        return;
      },
    };
    let braided = Cut::braid(&self.versions, heads.clone(), None, |h| {
      self
        .store
        .header(&h.parent())
        .ok()
        .flatten()
        .ok_or(CutError::MissingAncestor {
          chain: h.chain(),
          hash: h.parent(),
        })
    });
    let current = match braided {
      Ok(cut) => cut.headers().clone(),
      Err(_) => heads,
    };
    *self.current.write().unwrap_or_else(PoisonError::into_inner) = current;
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
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains.get(&chain).ok_or(NodeError::NotRunning(chain))?.pending_hashes()
  }

  /// `chain`'s mempool `getPending` for P2P mempool API.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool_pending(
    &self,
    chain: ChainId,
    since: Option<HighwaterMark>,
  ) -> Result<PendingTransactions, NodeError> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains
      .get(&chain)
      .ok_or(NodeError::NotRunning(chain))?
      .mempool_pending(since)
  }

  /// `chain`'s mempool `member` check.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool_member(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<bool>, NodeError> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains
      .get(&chain)
      .ok_or(NodeError::NotRunning(chain))?
      .mempool_member(hashes.to_vec())
  }

  /// `chain`'s mempool `lookup`.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool_lookup(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<LookupResult<String>>, NodeError> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains
      .get(&chain)
      .ok_or(NodeError::NotRunning(chain))?
      .mempool_lookup(hashes.to_vec())
  }

  /// `chain`'s mempool `insert` from a peer, validated against the executed head.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn mempool_insert(&self, chain: ChainId, txs: Vec<Transaction>) -> Result<(), NodeError> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains
      .get(&chain)
      .ok_or(NodeError::NotRunning(chain))?
      .mempool_insert(txs)
  }

  /// Batches of pending transactions on `chain` that a peer holding `remote`
  /// lacks.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn mempool_batches_for(
    &self,
    chain: ChainId,
    remote: BTreeSet<PactHash>,
  ) -> Result<Vec<Vec<Transaction>>, NodeError> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    chains
      .get(&chain)
      .ok_or(NodeError::NotRunning(chain))?
      .mempool_batches_for(remote)
  }

  /// `/send`: the commands, all or none, into `chain`'s mempool after its
  /// own checks and the Pact service's pre-insert check on the executed
  /// head's state.
  ///
  /// # Errors
  ///
  /// A payload that does not decode, the commands the mempool refuses and
  /// why, or the node failing.
  pub fn submit(&self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Submission> {
    let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
    let worker = chains.get(&chain).ok_or(NodeError::NotRunning(chain))?;
    worker.submit(commands.to_vec())
  }

  /// `/local`: the command as the first of a new block on the executed
  /// head, or on the block `rewind_depth` below it, as Chainweb's
  /// `readFromNthParent` does (never below the first block whose state
  /// the node holds), keeping nothing.
  ///
  /// On file-backed stores this runs lock-free on the calling thread over a
  /// pooled read-only WAL snapshot so many `/local` calls execute in parallel
  /// across CPU cores without blocking the chain worker.
  ///
  /// With a local timeout, a call still running when it passes, counted
  /// from the start as chainweb-node counts it, answers
  /// [`LocalResult::Timeout`].
  ///
  /// # Errors
  ///
  /// A command that cannot be validated, or the node failing.
  pub fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Local> {
    let started = Instant::now();
    let local = match LocalCommand::check(
      command,
      options,
      pactbox_chainweb_pact::sig_schemes(&self.version, chain),
    ) {
      Ok(local) => local,
      Err(LocalRefusal::Invalid(e)) => return Err(Local::Invalid(e)),
      Err(LocalRefusal::Metadata(failures)) => return Ok(LocalResult::MetadataFailure(failures)),
    };
    if !self
      .chains
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .contains_key(&chain)
    {
      return Err(NodeError::NotRunning(chain).into());
    }
    let head = self.head(chain)?;
    let first = self.store.first_executed(chain)?.ok_or(NodeError::NotRunning(chain))?;
    let height = head.height().saturating_sub(options.rewind_depth).max(first);
    let (parent, end) = self
      .store
      .executed(chain, height)?
      .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s block at {height}")))?;

    let at_tip = height == head.height();
    let db = self.store.local_snapshot(chain, end, at_tip)?;
    let oracle = Rc::new(self.store.oracle(&parent));
    let block = BlockEnv {
      version: &self.version,
      chain,
      parent: &parent,
    };
    let mut state = PactState::new(db);
    set_legacy_natives(&mut state, &self.version, chain, block.height(), block.fork_number()).map_err(|e| {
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
    let config = &self.worker_config;
    let Configured::Pact(pact) = self.providers.get(chain) else {
      return Err(NodeError::NotRunning(chain).into());
    };
    let run = |state: &mut PactState| {
      local.run(
        state,
        &block,
        &config.settings,
        &config.miner,
        pact.limits.block_gas_limit,
      )
    };
    let result = match pact.local_timeout {
      None => run(&mut state),
      Some(limit) => within(&mut state, started, limit, run).unwrap_or_else(|| {
        tracing::error!(target: "pact", "Local action timed out for cwtx: {}", command.hash);
        LocalResult::Timeout
      }),
    };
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
    let Some((header, position)) = self.store.locate(chain, key)? else {
      let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
      let worker = chains.get(&chain).ok_or(NodeError::NotRunning(chain))?;
      return Ok(worker.is_badlisted(*key)?.then(|| badlisted_result(*key)));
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

  /// A block to mine on `chain`'s executed head paying `miner`: the
  /// commands of `start` again, then what the mempool offers under the
  /// node's block gas limit and transaction time limit, each checked
  /// against the head first.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, a block the Pact service cannot
  /// build, or storage failing.
  pub fn new_block(
    &self,
    chain: ChainId,
    miner: &Miner,
    start: &[Command],
  ) -> Result<(BlockHeader, NewBlock), NodeError> {
    let rx = {
      let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
      let worker = chains.get(&chain).ok_or(NodeError::NotRunning(chain))?;
      worker.start_new_block(miner.clone(), start.to_vec())?
    };
    rx.recv().map_err(|_| NodeError::NotRunning(chain))?
  }

  /// Builds primed mining blocks across multiple chains **in parallel**,
  /// returning one result per input request in the same order.
  pub(crate) fn new_blocks_parallel(
    &self,
    requests: Vec<(usize, ChainId, Miner, Vec<Command>)>,
  ) -> Vec<(usize, ChainId, Result<crate::worker::BuiltBlock, NodeError>)> {
    let pending: Vec<_> = {
      let chains = self.chains.read().unwrap_or_else(PoisonError::into_inner);
      requests
        .into_iter()
        .map(|(miner_idx, chain, miner, start)| {
          let rx = chains
            .get(&chain)
            .ok_or(NodeError::NotRunning(chain))
            .and_then(|w| w.start_new_block(miner, start));
          (miner_idx, chain, rx)
        })
        .collect()
    };
    pending
      .into_iter()
      .map(|(miner_idx, chain, rx)| {
        let res = match rx {
          Ok(rx) => rx.recv().unwrap_or(Err(NodeError::NotRunning(chain))),
          Err(e) => Err(e),
        };
        (miner_idx, chain, res)
      })
      .collect()
  }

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

  /// A validated EVM payload of `chain` at `height` under `hash`, encoded
  /// as RLP (`binary = true`) or chainweb-node JSON (`binary = false`).
  ///
  /// # Errors
  ///
  /// Storage or RLP decode failure.
  pub fn evm_payload(
    &self,
    chain: ChainId,
    height: u64,
    hash: &PayloadHash,
    binary: bool,
  ) -> Result<Option<Vec<u8>>, NodeError> {
    if self.provider(chain) != ChainProvider::Evm {
      return Ok(None);
    }
    let Some(rlp) = self.store.evm_payload(hash)? else {
      return Ok(None);
    };
    let payload = EvmPayload::decode_rlp(&rlp)
      .map_err(|e| NodeError::Store(StoreError::Corrupt(format!("EVM payload {hash}: {e}"))))?;
    if payload.header.number != height {
      return Ok(None);
    }
    Ok(Some(if binary { rlp } else { payload.to_json().into_bytes() }))
  }

  /// A batch of validated EVM payloads of `chain` for `wanted`, encoded as an
  /// RLP list (`binary = true`) or JSON array (`binary = false`).
  ///
  /// # Errors
  ///
  /// Storage or RLP decode failure.
  pub fn evm_payload_batch(
    &self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
    binary: bool,
  ) -> Result<Vec<u8>, NodeError> {
    let mut found = Vec::new();
    if self.provider(chain) == ChainProvider::Evm {
      for &(height, hash) in wanted {
        if let Some(rlp) = self.store.evm_payload(&hash)? {
          let payload = EvmPayload::decode_rlp(&rlp)
            .map_err(|e| NodeError::Store(StoreError::Corrupt(format!("EVM payload {hash}: {e}"))))?;
          if payload.header.number == height {
            found.push(payload);
          }
        }
      }
    }
    Ok(if binary {
      EvmPayload::encode_batch_rlp(&found)
    } else {
      EvmPayload::encode_batch_json(&found).into_bytes()
    })
  }

  /// Revolution SPV event proof JSON for an event on `source` proved for
  /// `target`.
  ///
  /// # Errors
  ///
  /// Disabled provider, missing event, invalid event, or engine failure.
  pub fn event_proof(
    &self,
    target: ChainId,
    source: ChainId,
    height: u64,
    transaction: u64,
    event: u64,
  ) -> Result<String, EventProofError> {
    match self.provider(source) {
      ChainProvider::Disabled => Err(EventProofError::Disabled),
      ChainProvider::Pact | ChainProvider::Minimal => Err(EventProofError::Internal(Internal(
        "eventProof not supported on this provider".to_owned(),
      ))),
      ChainProvider::Evm => {
        let others = self.others.read().unwrap_or_else(PoisonError::into_inner);
        let Some(Other::Evm(provider)) = others.get(&source) else {
          return Err(EventProofError::Disabled);
        };
        let provider = provider.lock().unwrap_or_else(PoisonError::into_inner);
        provider
          .event_proof(
            target,
            XEventId {
              height,
              transaction_index: transaction,
              event_index: event,
            },
          )
          .map_err(|e| match e.http_status() {
            404 => EventProofError::NotFound(e.to_string()),
            422 => EventProofError::Unprocessable(e.to_string()),
            _ => EventProofError::Internal(Internal(e.to_string())),
          })
      },
    }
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
  /// A command whose payload does not decode.
  Unreadable(Unreadable),
  /// One or more commands failed validation.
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

/// Headers per page when importing a chain's history for SPV.
const PAGE: usize = 500;

/// The error a provider's `fault` makes of a sync over `headers`.
fn failure(fault: Fault, chain: ChainId, headers: &[BlockHeader], error: String) -> NodeError {
  let at = |height: u64| headers.iter().find(|h| h.height() == height).cloned().map(Box::new);
  match fault {
    Fault::Invalid { height } => match at(height) {
      Some(header) => NodeError::Invalid { header, error },
      None => NodeError::Provider { chain, error },
    },
    Fault::Unavailable { height } => match at(height) {
      Some(header) => NodeError::Unavailable { header, error },
      None => NodeError::Provider { chain, error },
    },
    Fault::Provider => NodeError::Provider { chain, error },
  }
}

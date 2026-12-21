//! The validating side of a node: each chain that runs a provider is a
//! driver ([`crate::driver`]) owning its provider's state, Pact's with its
//! mempool, so block validation, atomic fork reorganisations, mining block
//! priming, mempool checks, and online compaction execute in parallel across
//! all chains. `/local` queries run lock-free in parallel across CPU cores
//! over shared `RocksDB` snapshots without waiting on any driver.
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
use pactbox_chainweb_evm::{EvmPayload, EvmProvider, EvmProviderConfig, XEventId};
use pactbox_chainweb_genesis::{genesis_payload, genesis_payload_hash};
use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, CutError, Versions, genesis_header};
use pactbox_chainweb_mempool::{
  HighwaterMark, Limits, LookupResult, PendingTransactions, Rejected, Transaction, Unreadable, badlisted_result,
};
use pactbox_chainweb_pact::{
  BlockEnv, BlockError, ExecSettings, Invalid, LocalCommand, LocalRefusal, LocalResult, Miner, NewBlock, PactState,
  executes, set_legacy_natives, with_block_metadata, within,
};
use pactbox_chainweb_payload::{BlockOutputs, BlockPayload, MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_provider::MinimalProvider;
use pactbox_chainweb_rest::EventProofError;
use pactbox_chainweb_spv::{OutputProof, ProofError, ProofSource, output_proof};
use pactbox_chainweb_store::{
  Compacted, ImportError, Imported, Retention, Snapshot, Store, StoreError, headers_beside,
};
use pactbox_chainweb_sync::BlockSource;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, ProviderKind};
use pactbox_crypto::PactHash;

use crate::driver::{Context, Driver, Drivers, EvmDriver, MinimalChain, TRACE_CHUNK};
use crate::fork::fork_info;
use crate::metrics::{Metrics, Scrape};
use crate::provider::{
  ChainProvider, Configured, EvmPayloads, MinimalPayloads, PactChainConfig, PayloadProviders, Resolved,
};
use crate::worker::{Runner, WorkerConfig};

/// A chain's driver to start: what it runs and how it is made.
type Starting = (
  ChainId,
  ChainProvider,
  bool,
  Box<dyn FnOnce() -> Result<Driver, NodeError> + Send>,
);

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

/// Thread-safe validating Chainweb node: every chain it runs a provider
/// for is a driver on the node's shards ([`crate::driver`]).
pub struct Node {
  store: Store,
  version: ChainwebVersion,
  versions: Versions,
  cx: Arc<Context>,
  drivers: Drivers,
  worker_config: WorkerConfig,
  payload_providers: PayloadProviders,
  /// What runs each chain, resolved once from the version and the
  /// configuration.
  providers: Resolved,
  /// Blocks the Pact service refused, persisted in the store.
  refused: Mutex<BTreeSet<BlockHash>>,
  /// The cut the node serves and mines on ([`Node::cut`]).
  current: RwLock<BTreeMap<ChainId, BlockHeader>>,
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
      tx_time_limit: config.tx_time_limit,
      local_timeout: config.local_timeout,
      metrics: Arc::clone(&config.metrics),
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
    let cx = Arc::new(Context {
      store: store.clone(),
      version: Arc::new(version.clone()),
      reorg_limit: config.reorg_limit,
      chunk: TRACE_CHUNK,
      metrics: config.metrics,
    });
    let node = Self {
      store,
      versions: Versions::new(vec![version.clone()]),
      version,
      cx,
      drivers: Drivers::new()?,
      worker_config,
      payload_providers: config.payload_providers,
      providers,
      refused: Mutex::new(refused),
      current,
    };
    let mut starting = Vec::new();
    for chain in node.version.graph.chains() {
      let started = match node.provider(chain) {
        ChainProvider::Pact => node.store.head(chain)?.is_some(),
        ChainProvider::Verified | ChainProvider::Disabled => false,
        ChainProvider::Minimal | ChainProvider::Evm => node.store.tip(chain)?.is_some(),
      };
      if started {
        starting.push(node.driver(chain, None)?);
      }
    }
    node.start(starting)?;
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

  /// How to start `chain`'s driver: its provider made on the shard it
  /// lands on, a Pact chain running `genesis` first when given.
  fn driver(&self, chain: ChainId, genesis: Option<PayloadWithOutputs>) -> Result<Starting, NodeError> {
    let cx = Arc::clone(&self.cx);
    let kind = self.provider(chain);
    let make: Box<dyn FnOnce() -> Result<Driver, NodeError> + Send> = match self.providers.get(chain) {
      Configured::Pact(_) => {
        let config = self.worker_config(chain);
        Box::new(move || {
          let runner = Runner::open(chain, config, genesis)?;
          Ok(Driver::new(chain, cx, Box::new(runner)))
        })
      },
      Configured::Minimal(config) => {
        let provider = MinimalProvider::new(
          self.version.code,
          chain,
          config.clone(),
          MinimalPayloads(self.store.clone()),
        );
        Box::new(move || Ok(Driver::new(chain, cx, Box::new(MinimalChain(provider)))))
      },
      Configured::Evm(evm_cfg) => {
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
        let provider_cfg = EvmProviderConfig {
          miner_address: evm_cfg.miner_address,
          validation: evm_cfg.validation,
          ..EvmProviderConfig::default()
        };
        let version = self.version.clone();
        Box::new(move || {
          let evm = EvmProvider::new(
            version,
            chain,
            eth_chain_id,
            &genesis,
            provider_cfg,
            engine,
            EvmPayloads(cx.store.clone()),
          )
          .map_err(|e| NodeError::Genesis(chain, e.to_string()))?;
          let mut driver = EvmDriver(evm);
          if let Some(tip) = cx.store.tip(chain)?
            && tip.height() > genesis.height()
          {
            driver.reconcile(&cx, &tip)?;
          }
          Ok(Driver::new(chain, cx, Box::new(driver)))
        })
      },
      Configured::Disabled => return Err(NodeError::NotRunning(chain)),
    };
    Ok((chain, kind, kind == ChainProvider::Evm, make))
  }

  /// Starts the drivers of `chains` in parallel.
  fn start(&self, chains: Vec<Starting>) -> Result<Vec<ChainId>, NodeError> {
    let mut started = Vec::new();
    let mut failed = None;
    for (chain, result) in self.drivers.start(chains) {
      match result {
        Ok(()) => started.push(chain),
        Err(e) => {
          failed.get_or_insert(e);
        },
      }
    }
    self.make_current();
    failed.map_or(Ok(started), Err)
  }

  fn run(&self, chain: ChainId) -> Result<(), NodeError> {
    let driver = self.driver(chain, None)?;
    self.start(vec![driver]).map(drop)
  }

  /// Whether the node runs `chain`'s Pact service.
  fn runs_pact(&self, chain: ChainId) -> bool {
    self.drivers.chains().get(&chain) == Some(&ChainProvider::Pact)
  }

  /// Copies `chain`'s Pact database into the backup at `to`
  /// ([`Store::backup_chain`]) without closing the chain or pausing
  /// execution.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn backup_chain(&self, chain: ChainId, to: &Path) -> Result<(), NodeError> {
    if !self.runs_pact(chain) {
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
      let pending: Vec<_> = self
        .running()
        .into_iter()
        .map(|chain| (chain, self.drivers.send(chain, move |d| d.pact()?.compact(target))))
        .collect();
      for (chain, rx) in pending {
        compacted.rows += rx.recv().unwrap_or(Err(NodeError::NotRunning(chain)))?;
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

  /// Each chain's executed height and pending transactions, for a scrape,
  /// from what the drivers last reported rather than by asking them.
  pub(crate) fn scrape(&self) -> Scrape {
    let mut now = Scrape {
      pending: self.drivers.pending(),
      ..Scrape::default()
    };
    for &chain in now.pending.keys() {
      if let Ok(Some((head, _))) = self.store.head(chain) {
        now.executed.insert(chain, head.height());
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

  /// The Pact chains the node runs whose mempools sync with peers.
  #[must_use]
  pub(crate) fn mempool_p2p_chains(&self) -> Vec<ChainId> {
    self
      .running()
      .into_iter()
      .filter(|&c| matches!(self.providers.get(c), Configured::Pact(p) if p.mempool_p2p))
      .collect()
  }

  /// The chains whose Pact state the node runs.
  #[must_use]
  pub fn running(&self) -> Vec<ChainId> {
    self
      .drivers
      .chains()
      .into_iter()
      .filter(|(_, k)| *k == ChainProvider::Pact)
      .map(|(c, _)| c)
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
    let driven = self.drivers.chains();
    let mut starting = Vec::new();
    let mut headers_only = Vec::new();
    for chain in self.version.graph.chains() {
      let Some(height) = self.version.genesis_height(chain) else {
        continue;
      };
      if driven.contains_key(&chain) {
        continue;
      }
      match self.provider(chain) {
        ChainProvider::Pact => {
          if self.store.head(chain)?.is_some() || !executes(&self.version, chain, height) {
            continue;
          }
          let payload = genesis_payload(&self.version, chain)
            .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis payload")))?
            .map_err(|e| NodeError::Genesis(chain, e.to_string()))?;
          starting.push(self.driver(chain, Some(payload))?);
        },
        provider => {
          if self.store.tip(chain)?.is_some() {
            continue;
          }
          let header = genesis_payload_hash(&self.version, chain)
            .and_then(|pin| genesis_header(&self.version, chain, pin))
            .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s genesis header")))?;
          if provider == ChainProvider::Minimal {
            self
              .store
              .insert_minimal_payload(&MinimalPayload::genesis(self.version.code, chain, height))?;
          }
          self.store.start_synced(&header)?;
          if provider == ChainProvider::Disabled {
            headers_only.push(chain);
          } else {
            starting.push(self.driver(chain, None)?);
          }
        },
      }
    }
    let mut started = self.start(starting)?;
    started.extend(headers_only);
    started.sort_unstable();
    Ok(started)
  }

  /// Starts the chain of each of `blocks` the node does not run yet from
  /// the chainweb-node Pact database `pact-v1-chain-<id>.sqlite` in
  /// `databases`, at that block, with `history` blocks below it from
  /// `source` and the rest of the proof window's headers from the node's
  /// block database, when it is beside `databases`. A chain whose database is missing is left alone. A chain
  /// the node runs no provider for starts at that block, its headers
  /// followed from there.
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
    let headers = headers_beside(databases);
    for header in blocks {
      let chain = header.chain();
      if self.provider(chain) == ChainProvider::Disabled && self.store.tip(chain)?.is_none() {
        self.store.start_synced(header)?;
        continue;
      }
      let database = databases.join(format!("pact-v1-chain-{chain}.sqlite"));
      if self.drivers.runs(chain) || !database.exists() || self.provider(chain) != ChainProvider::Pact {
        continue;
      }
      let snapshot = Snapshot {
        database: &database,
        chain,
        height: header.height(),
        hash: header.hash(),
        history,
        headers: headers.as_deref(),
      };
      imported.push(self.store.import_snapshot(&snapshot, source, PAGE)?);
      self.run(chain).map_err(|e| match e {
        NodeError::Store(e) => ImportError::Store(e),
        e => ImportError::Store(StoreError::Corrupt(e.to_string())),
      })?;
    }
    Ok(imported)
  }

  /// Brings every chain the node runs to its header in `cut`, every
  /// chain's driver syncing at once ([`Driver::sync`]), and only once
  /// every chain has synced do the heads they reached become the node's
  /// cut ([`Node::cut`]), as Chainweb makes a cut current only after its
  /// providers synced. A chain with no provider follows the cut's headers
  /// alone. Each chain's result is its own; a block refused is persisted
  /// so it stays refused across restarts.
  #[must_use]
  pub fn advance(&self, cut: &Cut) -> BTreeMap<ChainId, Result<Advanced, NodeError>> {
    let refused = Arc::new(self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone());
    let driven = self.drivers.chains();
    let pending: Vec<_> = driven
      .keys()
      .filter_map(|&chain| {
        let target = cut.get(chain)?.clone();
        let refused = Arc::clone(&refused);
        Some((
          chain,
          self.drivers.send(chain, move |d| d.sync(&target, true, &refused)),
        ))
      })
      .collect();
    let mut results = BTreeMap::new();
    for (&chain, target) in cut.headers() {
      if self.provider(chain) != ChainProvider::Disabled || !matches!(self.store.tip(chain), Ok(Some(_))) {
        continue;
      }
      results.insert(chain, self.follow_headers(target));
    }
    for (chain, rx) in pending {
      results.insert(chain, rx.recv().unwrap_or(Err(NodeError::NotRunning(chain))));
    }
    let newly_refused: Vec<BlockHash> = results
      .values()
      .filter_map(|r| match r {
        Err(NodeError::Refused { header, .. } | NodeError::Invalid { header, .. }) => Some(header.hash()),
        _ => None,
      })
      .collect();
    if !newly_refused.is_empty() {
      let mut guard = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
      guard.extend(newly_refused);
    }
    self.make_current();
    results
  }

  /// Moves a chain the node runs no provider for to `target`: its branch
  /// over the headers alone, which were validated as headers.
  fn follow_headers(&self, target: &BlockHeader) -> Result<Advanced, NodeError> {
    let chain = target.chain();
    let fork = fork_info(&self.store, &self.version, target, false)?;
    let tip = self.store.tip(chain)?.ok_or(NodeError::NotRunning(chain))?;
    if tip.hash() == target.hash() {
      return Ok(Advanced::default());
    }
    let base = self
      .store
      .known_header(&fork.base())?
      .ok_or_else(|| NodeError::Missing(format!("header {}", fork.base())))?;
    let headers = fork
      .block_hashes()
      .iter()
      .map(|hash| {
        self
          .store
          .known_header(hash)?
          .ok_or_else(|| NodeError::Missing(format!("header {hash}")))
      })
      .collect::<Result<Vec<_>, _>>()?;
    let left = self.store.replace_synced(chain, base.height(), &headers)?;
    Ok(Advanced {
      executed: headers.len() as u64,
      rewound: left.len() as u64,
    })
  }

  /// Produces or refreshes the next block payload for the chain of each
  /// of `parents` whose provider makes its own (Minimal or EVM), every
  /// provider asked at once; `None` for a chain with no provider, one with
  /// no miner configured, or an engine that has not built a candidate yet.
  pub(crate) fn offer_provider_payloads(
    &self,
    parents: Vec<BlockHeader>,
  ) -> Vec<(BlockHeader, Result<Option<ProviderPayload>, NodeError>)> {
    let pending: Vec<_> = parents
      .into_iter()
      .map(|parent| {
        let p = parent.clone();
        (parent, self.drivers.send(p.chain(), move |d| d.offer(&p)))
      })
      .collect();
    pending
      .into_iter()
      .map(|(parent, rx)| {
        let result = match rx.recv().unwrap_or(Err(NodeError::NotRunning(parent.chain()))) {
          Err(NodeError::NotRunning(_)) => Ok(None),
          other => other,
        };
        (parent, result)
      })
      .collect()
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
    self.drivers.call(chain, |d| Ok(d.pact()?.pending_hashes()))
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
    self.drivers.call(chain, move |d| Ok(d.pact()?.mempool_pending(since)))
  }

  /// `chain`'s mempool `member` check.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool_member(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<bool>, NodeError> {
    let hashes = hashes.to_vec();
    self.drivers.call(chain, move |d| Ok(d.pact()?.mempool_member(&hashes)))
  }

  /// `chain`'s mempool `lookup`.
  ///
  /// # Errors
  ///
  /// A chain the node does not run.
  pub fn mempool_lookup(&self, chain: ChainId, hashes: &[PactHash]) -> Result<Vec<LookupResult<String>>, NodeError> {
    let hashes = hashes.to_vec();
    self.drivers.call(chain, move |d| Ok(d.pact()?.mempool_lookup(&hashes)))
  }

  /// `chain`'s mempool `insert` from a peer, validated against the executed head.
  ///
  /// # Errors
  ///
  /// A chain the node does not run, or storage failing.
  pub fn mempool_insert(&self, chain: ChainId, txs: Vec<Transaction>) -> Result<(), NodeError> {
    self.drivers.call(chain, move |d| d.pact()?.mempool_insert(txs))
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
    self
      .drivers
      .call(chain, move |d| d.pact()?.mempool_batches_for(&remote))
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
    let commands = commands.to_vec();
    self.drivers.call(chain, move |d| Ok(d.pact()?.submit(&commands)))?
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
    if !self.runs_pact(chain) {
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
      let key = *key;
      let badlisted = self.drivers.call(chain, move |d| Ok(d.pact()?.is_badlisted(key)))?;
      return Ok(badlisted.then(|| badlisted_result(key)));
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
    let (miner, start) = (miner.clone(), start.to_vec());
    self.drivers.call(chain, move |d| d.pact()?.new_block(&miner, &start))
  }

  /// Builds primed mining blocks across multiple chains **in parallel**,
  /// returning one result per input request in the same order.
  pub(crate) fn new_blocks_parallel(
    &self,
    requests: Vec<(usize, ChainId, Miner, Vec<Command>)>,
  ) -> Vec<(usize, ChainId, Result<crate::worker::BuiltBlock, NodeError>)> {
    let pending: Vec<_> = requests
      .into_iter()
      .map(|(miner_idx, chain, miner, start)| {
        let rx = self.drivers.send(chain, move |d| d.pact()?.new_block(&miner, &start));
        (miner_idx, chain, rx)
      })
      .collect();
    pending
      .into_iter()
      .map(|(miner_idx, chain, rx)| (miner_idx, chain, rx.recv().unwrap_or(Err(NodeError::NotRunning(chain)))))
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
    if self.provider(source) == ChainProvider::Disabled {
      return Err(EventProofError::Disabled);
    }
    let event = XEventId {
      height,
      transaction_index: transaction,
      event_index: event,
    };
    match self
      .drivers
      .call(source, move |d| Ok(d.provider().event_proof(target, event)))
    {
      Ok(proof) => proof,
      Err(_) => Err(EventProofError::Disabled),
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

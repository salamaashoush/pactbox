//! Every chain a node runs a provider for is a driver: the provider's
//! state, which only the driver touches, and the jobs sent to it, run one
//! at a time in the order sent. Above the driver nothing knows whether a
//! chain runs Pact, Minimal or an EVM engine: syncing to a cut's header,
//! refusing a block its provider proves invalid, keeping the blocks
//! before a failure on an extension, and the reorg limit are one
//! implementation over the seam ([`Provider`]).
//!
//! Drivers run on a fixed set of shard threads, one per core, each
//! owning the drivers placed on it; a chain's jobs always run on its
//! shard, so they stay ordered while chains on other shards run in
//! parallel, and the thread count does not grow with the chains. Pact's
//! state is not `Send`, which is why a chain stays on one shard rather
//! than moving between threads. A provider that waits on I/O (an EVM
//! engine over HTTP or the embedded reth runtime) gets a shard of its
//! own, so its waits never hold up a CPU shard.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, mpsc};
use std::thread::JoinHandle;

use pactbox_chainweb_evm::{BlockNumberOrTag, EvmHeader, EvmStore, XEventId};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::MinimalPayload;
use pactbox_chainweb_provider::{
  ConsensusState, Fault, ForkInfo, MinimalProvider, NewBlockCtx, PayloadProvider, SyncState,
};
use pactbox_chainweb_rest::{EventProofError, Internal};
use pactbox_chainweb_store::Store;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

use crate::fork::{fork_from, fork_info, reward};
use crate::metrics::Metrics;
use crate::node::{Advanced, NodeError, ProviderPayload};
use crate::provider::{ChainProvider, EvmChain, EvmPayloads, MinimalPayloads};
use crate::worker::Runner;

/// A reply to a job sent to a driver.
pub(crate) type Reply<T> = mpsc::Receiver<Result<T, NodeError>>;

/// What every driver shares: the store, the version and the limits that
/// apply to every provider.
pub(crate) struct Context {
  pub store: Store,
  pub version: Arc<ChainwebVersion>,
  pub reorg_limit: u64,
  /// The most blocks a provider is handed in one sync; a longer extension
  /// is run in parts, each kept before the next.
  pub chunk: u64,
  pub metrics: Arc<Metrics>,
}

/// Blocks per part of a long extension: the chunk size Chainweb defines
/// for a fork's trace (`_forkInfoChunkSize`) but never applies.
pub(crate) const TRACE_CHUNK: u64 = 1_000;

/// Why a provider stopped short of a fork's target.
pub(crate) enum Failure {
  /// What the failure proves about the fork's blocks; the driver keeps
  /// the blocks before an invalid one and refuses only that one.
  Fault(Fault, String),
  /// A failure the provider has already dealt with in full: Pact, whose
  /// branch moves with its state, keeps and refuses blocks itself.
  Node(NodeError),
}

impl From<NodeError> for Failure {
  fn from(e: NodeError) -> Self {
    Self::Fault(Fault::Provider, e.to_string())
  }
}

impl std::fmt::Display for Failure {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Fault(_, e) => f.write_str(e),
      Self::Node(e) => write!(f, "{e}"),
    }
  }
}

/// A chain's provider as its driver runs it: the seam's sync, with
/// whatever the provider offers beyond it.
pub(crate) trait Provider {
  /// [`PayloadProvider::sync_to`], with the payloads the store holds for
  /// the fork's blocks handed along.
  ///
  /// # Errors
  ///
  /// What the provider's failure proves.
  fn sync_to(&mut self, cx: &Context, fork: &ForkInfo) -> Result<ConsensusState, Failure>;

  /// Whether syncing moves the store's branch itself.
  fn moves_branch(&self) -> bool {
    false
  }

  /// The payload to mine on `parent`, made or refreshed.
  ///
  /// # Errors
  ///
  /// The provider failing.
  fn offer(&mut self, _cx: &Context, _parent: &BlockHeader) -> Result<Option<ProviderPayload>, NodeError> {
    Ok(None)
  }

  fn pact(&mut self) -> Option<&mut Runner> {
    None
  }

  /// A Revolution SPV event proof for an event on this chain.
  ///
  /// # Errors
  ///
  /// A provider that has none, or the proof failing.
  fn event_proof(&self, _target: ChainId, _event: XEventId) -> Result<String, EventProofError> {
    Err(EventProofError::Internal(Internal(
      "eventProof not supported on this provider".to_owned(),
    )))
  }
}

/// One chain's driver: its provider and what it reports.
pub(crate) struct Driver {
  chain: ChainId,
  cx: Arc<Context>,
  provider: Box<dyn Provider>,
  pending: Arc<AtomicU64>,
}

impl Driver {
  pub(crate) fn new(chain: ChainId, cx: Arc<Context>, provider: Box<dyn Provider>) -> Self {
    Self {
      chain,
      cx,
      provider,
      pending: Arc::new(AtomicU64::new(0)),
    }
  }

  fn report(&mut self) {
    if let Some(len) = self.provider.pact().map(|p| p.mempool_len()) {
      self
        .pending
        .store(u64::try_from(len).unwrap_or(u64::MAX), Ordering::Relaxed);
    }
  }

  pub(crate) fn provider(&mut self) -> &mut dyn Provider {
    self.provider.as_mut()
  }

  /// The chain's Pact service, if it runs one.
  pub(crate) fn pact(&mut self) -> Result<&mut Runner, NodeError> {
    let chain = self.chain;
    self.provider.pact().ok_or(NodeError::NotRunning(chain))
  }

  /// Brings the chain to `target`, as Chainweb's cut processing syncs a
  /// chain's provider to the cut's header: the fork from the branch to
  /// it handed to the provider, a provider that stops elsewhere given the
  /// fork from where it stands, and the branch moved over the blocks it
  /// accepted. Only a block the provider proves invalid is refused, and
  /// only that block. An extension keeps the blocks before a failure; a
  /// fork that leaves the branch replaces it whole or not at all, and one
  /// deeper than the reorg limit is not followed.
  ///
  /// # Errors
  ///
  /// A block refused now or before, a fork too deep, or the provider or
  /// the store failing.
  pub(crate) fn sync(
    &mut self,
    target: &BlockHeader,
    new_block: bool,
    refused: &BTreeSet<BlockHash>,
  ) -> Result<Advanced, NodeError> {
    let cx = Arc::clone(&self.cx);
    let (store, version, chain) = (&cx.store, cx.version.as_ref(), self.chain);
    let fork = fork_info(store, version, target, new_block)?;
    let hashes = fork.block_hashes();
    if let Some(bad) = hashes.iter().find(|h| refused.contains(*h)) {
      return Err(NodeError::RefusedBefore(*bad));
    }
    let tip = store.tip(chain)?.ok_or(NodeError::NotRunning(chain))?;
    if tip.hash() == fork.target.latest.hash {
      return Ok(Advanced::default());
    }
    if fork.base() != tip.hash() || hashes.len() as u64 <= cx.chunk {
      return self.sync_fork(&fork, &tip);
    }
    let mut done = Advanced::default();
    let ends = hashes
      .iter()
      .skip(usize::try_from(cx.chunk.saturating_sub(1)).unwrap_or(usize::MAX))
      .step_by(usize::try_from(cx.chunk.max(1)).unwrap_or(usize::MAX))
      .filter(|h| **h != target.hash());
    for end in ends {
      let end = store
        .known_header(end)?
        .ok_or_else(|| NodeError::Missing(format!("header {end}")))?;
      let at = store.tip(chain)?.ok_or(NodeError::NotRunning(chain))?;
      done.executed += self.sync_fork(&fork_info(store, version, &end, false)?, &at)?.executed;
    }
    let at = store.tip(chain)?.ok_or(NodeError::NotRunning(chain))?;
    done.executed += self
      .sync_fork(&fork_info(store, version, target, new_block)?, &at)?
      .executed;
    Ok(done)
  }

  /// [`Driver::sync`] over one fork from the branch's `tip`.
  fn sync_fork(&mut self, fork: &ForkInfo, tip: &BlockHeader) -> Result<Advanced, NodeError> {
    let cx = Arc::clone(&self.cx);
    let (store, chain) = (&cx.store, self.chain);
    let hashes = fork.block_hashes();
    let base = store
      .known_header(&fork.base())?
      .ok_or_else(|| NodeError::Missing(format!("header {}", fork.base())))?;
    let depth = tip.height().saturating_sub(base.height());
    if depth > cx.reorg_limit {
      return Err(NodeError::ReorgTooDeep {
        chain,
        depth,
        limit: cx.reorg_limit,
      });
    }
    let headers = hashes
      .iter()
      .map(|hash| {
        store
          .known_header(hash)?
          .ok_or_else(|| NodeError::Missing(format!("header {hash}")))
      })
      .collect::<Result<Vec<_>, _>>()?;
    let synced = match self.provider.sync_to(&cx, fork) {
      Ok(reached) if reached != fork.target => self.resolve(fork, reached),
      other => other,
    };
    let advanced = Advanced {
      executed: headers.len() as u64,
      rewound: depth,
    };
    match synced {
      Ok(_) => {
        if !self.provider.moves_branch() {
          store.replace_synced(chain, base.height(), &headers)?;
        }
        Ok(advanced)
      },
      Err(Failure::Node(e)) => Err(e),
      Err(Failure::Fault(fault, error)) => Err(self.fall_back(fault, error, &base, tip, &headers)?),
    }
  }

  /// After a failure: on an extension the provider is brought to the
  /// block before the failing one and the branch over the blocks before
  /// it, otherwise the provider goes back to the branch's tip; the error
  /// the failure makes, the block it proves invalid refused.
  fn fall_back(
    &mut self,
    fault: Fault,
    error: String,
    base: &BlockHeader,
    tip: &BlockHeader,
    headers: &[BlockHeader],
  ) -> Result<NodeError, NodeError> {
    let cx = Arc::clone(&self.cx);
    let (store, version, chain) = (&cx.store, cx.version.as_ref(), self.chain);
    let failed = failure(fault, chain, headers, error);
    let before = match fault {
      Fault::Invalid { height } | Fault::Unavailable { height } => {
        headers.iter().position(|h| h.height() == height).unwrap_or(0)
      },
      Fault::Provider => 0,
    };
    let mut kept = 0;
    if base.hash() == tip.hash() && before > 0 {
      let prefix = fork_info(store, version, &headers[before - 1], false)?;
      match self.provider.sync_to(&cx, &prefix) {
        Ok(reached) if reached == prefix.target => kept = before,
        Ok(_) => {},
        Err(e) => tracing::warn!("chain {chain}: syncing the blocks before a failed one: {e}"),
      }
    }
    if kept == 0 {
      let back = fork_info(store, version, tip, false)?;
      if let Err(e) = self.provider.sync_to(&cx, &back) {
        tracing::warn!("chain {chain}: taking the provider back to the branch: {e}");
      }
    } else if !self.provider.moves_branch() {
      store.replace_synced(chain, base.height(), &headers[..kept])?;
    }
    if let NodeError::Invalid { header, .. } = &failed {
      cx.metrics.refused(chain);
      store.mark_refused(&header.hash())?;
    }
    Ok(failed)
  }

  /// The provider stopped at `reached` rather than `fork`'s target, as
  /// one whose state is not the branch's does: the fork again from where
  /// it stands, as Chainweb resolves a fork against a provider's state.
  fn resolve(&mut self, fork: &ForkInfo, reached: ConsensusState) -> Result<ConsensusState, Failure> {
    let cx = Arc::clone(&self.cx);
    let header = |hash: &BlockHash| -> Result<BlockHeader, Failure> {
      cx.store.known_header(hash).map_err(NodeError::from)?.ok_or_else(|| {
        Failure::Fault(
          Fault::Provider,
          format!("the provider stands at {hash}, a block the store does not have"),
        )
      })
    };
    let at = header(&reached.latest.hash)?;
    let target = header(&fork.target.latest.hash)?;
    let again = fork_from(&cx.store, &cx.version, &at, &target, fork.new_block.is_some())?;
    let reached = self.provider.sync_to(&cx, &again)?;
    if reached == fork.target {
      Ok(reached)
    } else {
      Err(Failure::Fault(
        Fault::Provider,
        format!(
          "the provider stays at block {} ({}) short of {} ({})",
          reached.latest.height, reached.latest.hash, fork.target.latest.height, fork.target.latest.hash
        ),
      ))
    }
  }

  /// The payload to mine on `parent`; `None` for a provider that makes
  /// none or has none yet.
  ///
  /// # Errors
  ///
  /// The provider failing.
  pub(crate) fn offer(&mut self, parent: &BlockHeader) -> Result<Option<ProviderPayload>, NodeError> {
    let cx = Arc::clone(&self.cx);
    self.provider.offer(&cx, parent)
  }
}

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

/// A Minimal chain: its payloads checked against their blocks and kept,
/// the next one made for a miner.
pub(crate) struct MinimalChain(pub MinimalProvider<MinimalPayloads>);

impl Provider for MinimalChain {
  fn sync_to(&mut self, cx: &Context, fork: &ForkInfo) -> Result<ConsensusState, Failure> {
    let mut fork = fork.clone();
    for ctx in &mut fork.trace {
      if ctx.payload.data.is_none() {
        ctx.payload.data = cx
          .store
          .minimal_candidate(&ctx.payload.hash)
          .map_err(NodeError::from)?
          .map(|p| p.encode());
      }
    }
    self
      .0
      .sync(&fork)
      .map_err(|e| Failure::Fault(e.fault, e.error.to_string()))
  }

  fn offer(&mut self, cx: &Context, parent: &BlockHeader) -> Result<Option<ProviderPayload>, NodeError> {
    let chain = parent.chain();
    let fresh = self.0.latest_payload().is_some_and(|p| p.parent_hash == parent.hash());
    if !fresh {
      let next = NewBlockCtx::on(parent, reward(&cx.version, parent.height() + 1));
      self.0.offer(&SyncState::of(parent), next);
    }
    let Some(np) = self.0.latest_payload() else {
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
  }
}

/// An EVM chain: its engine driven over the Engine API.
pub(crate) struct EvmDriver(pub EvmChain);

impl EvmDriver {
  fn with_candidates(cx: &Context, fork: &ForkInfo) -> Result<ForkInfo, NodeError> {
    let mut fork = fork.clone();
    for ctx in &mut fork.trace {
      if ctx.payload.data.is_none() {
        ctx.payload.data = cx.store.evm_candidate(&ctx.payload.hash)?;
      }
    }
    Ok(fork)
  }

  /// Brings a restarted EVM chain's engine to the branch's tip. reth
  /// persists a block some time after accepting it, so an engine stopped
  /// abruptly can stand below the store: from the highest block of the
  /// branch it holds, the blocks above are handed to it again from the
  /// store, and if that fails the branch goes back to that block.
  ///
  /// # Errors
  ///
  /// The engine or the store failing.
  pub(crate) fn reconcile(&mut self, cx: &Context, tip: &BlockHeader) -> Result<(), NodeError> {
    let (store, version, evm) = (&cx.store, cx.version.as_ref(), &mut self.0);
    let chain = tip.chain();
    let provider = |error: String| NodeError::Provider { chain, error };
    let ours = |h: &BlockHeader| -> Result<Option<EvmHeader>, NodeError> {
      Ok(EvmPayloads(store.clone()).payload(&h.payload_hash())?.map(|p| p.header))
    };
    let engine_head = evm
      .engine()
      .block_by_number(BlockNumberOrTag::Latest)
      .map_err(|e| provider(e.to_string()))?
      .map_or(0, |h| h.number);
    let first = store.branch_start(chain)?.unwrap_or(0);
    let mut at = store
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
      at = store
        .on_branch(chain, at.height() - 1)?
        .ok_or_else(|| NodeError::Missing(format!("chain {chain}'s block at {}", at.height() - 1)))?;
    };
    evm.restore_state(fork_info(store, version, &held, false)?.target);
    if held.hash() == tip.hash() {
      return Ok(());
    }
    let replay = Self::with_candidates(cx, &fork_from(store, version, &held, tip, false)?)?;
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
        store.replace_synced(chain, held.height(), &[])?;
        evm.restore_state(fork_info(store, version, &held, false)?.target);
      },
    }
    Ok(())
  }
}

impl Provider for EvmDriver {
  fn sync_to(&mut self, cx: &Context, fork: &ForkInfo) -> Result<ConsensusState, Failure> {
    let fork = Self::with_candidates(cx, fork)?;
    self
      .0
      .sync_to(&fork)
      .map_err(|e| Failure::Fault(e.fault, e.error.to_string()))
  }

  fn offer(&mut self, cx: &Context, parent: &BlockHeader) -> Result<Option<ProviderPayload>, NodeError> {
    let chain = parent.chain();
    if !self.0.has_miner() {
      return Ok(None);
    }
    let started = if self.0.active_parent() == Some(parent.hash()) {
      false
    } else {
      let fork = fork_info(&cx.store, &cx.version, parent, true)?;
      self.sync_to(cx, &fork).map_err(|e| match e {
        Failure::Fault(_, error) => NodeError::Provider { chain, error },
        Failure::Node(e) => e,
      })?;
      true
    };
    let already_built = started
      && self
        .0
        .latest_payload()
        .is_some_and(|np| np.parent_hash == parent.hash() && np.data.is_some());
    let np = if already_built {
      self.0.latest_payload()
    } else {
      self.0.refresh_payload().map_err(|e| NodeError::Provider {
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
  }

  fn event_proof(&self, target: ChainId, event: XEventId) -> Result<String, EventProofError> {
    self.0.event_proof(target, event).map_err(|e| match e.http_status() {
      404 => EventProofError::NotFound(e.to_string()),
      422 => EventProofError::Unprocessable(e.to_string()),
      _ => EventProofError::Internal(Internal(e.to_string())),
    })
  }
}

type Job = Box<dyn FnOnce(Option<&mut Driver>) + Send>;
type Make = Box<dyn FnOnce() -> Result<Driver, NodeError> + Send>;

enum Task {
  Start {
    chain: ChainId,
    make: Make,
    reply: mpsc::SyncSender<Result<(), NodeError>>,
  },
  Run {
    chain: ChainId,
    job: Job,
  },
}

/// A thread owning the drivers placed on it.
struct Shard {
  tx: Option<mpsc::Sender<Task>>,
  handle: Option<JoinHandle<()>>,
}

impl Shard {
  fn spawn(name: &str) -> Result<Self, NodeError> {
    let (tx, rx) = mpsc::channel::<Task>();
    let handle = std::thread::Builder::new()
      .name(name.to_owned())
      .spawn(move || run_shard(&rx))
      .map_err(|e| NodeError::Missing(format!("thread {name}: {e}")))?;
    Ok(Self {
      tx: Some(tx),
      handle: Some(handle),
    })
  }

  fn sender(&self) -> Option<mpsc::Sender<Task>> {
    self.tx.clone()
  }
}

impl Drop for Shard {
  fn drop(&mut self) {
    self.tx.take();
    if let Some(handle) = self.handle.take() {
      let _ = handle.join();
    }
  }
}

fn run_shard(rx: &mpsc::Receiver<Task>) {
  let mut drivers: BTreeMap<ChainId, Driver> = BTreeMap::new();
  while let Ok(task) = rx.recv() {
    match task {
      Task::Start { chain, make, reply } => {
        let made = std::panic::catch_unwind(AssertUnwindSafe(make)).unwrap_or_else(|_| {
          Err(NodeError::Missing(format!(
            "chain {chain}'s provider panicked starting"
          )))
        });
        let started = made.map(|driver| {
          drivers.insert(chain, driver);
        });
        let _ = reply.send(started);
      },
      Task::Run { chain, job } => {
        let ran = std::panic::catch_unwind(AssertUnwindSafe(|| job(drivers.get_mut(&chain))));
        if ran.is_err() {
          tracing::error!("chain {chain}: its driver panicked and stopped");
          drivers.remove(&chain);
        }
      },
    }
  }
}

/// Where a chain's driver lives.
#[derive(Clone)]
struct Home {
  tx: mpsc::Sender<Task>,
  kind: ChainProvider,
  pending: Arc<AtomicU64>,
}

/// Every chain's driver, on shards sized to the machine.
pub(crate) struct Drivers {
  homes: RwLock<BTreeMap<ChainId, Home>>,
  shards: Vec<Shard>,
  load: Mutex<Vec<usize>>,
  own: Mutex<Vec<Shard>>,
}

impl Drivers {
  /// Drivers on as many shards as the machine has cores.
  ///
  /// # Errors
  ///
  /// A thread failing to start.
  pub(crate) fn new() -> Result<Self, NodeError> {
    let n = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
    let shards = (0..n)
      .map(|i| Shard::spawn(&format!("chains-{i}")))
      .collect::<Result<Vec<_>, _>>()?;
    Ok(Self {
      homes: RwLock::new(BTreeMap::new()),
      load: Mutex::new(vec![0; shards.len()]),
      shards,
      own: Mutex::new(Vec::new()),
    })
  }

  /// Starts each chain's driver, made on its shard by its `make`, all in
  /// parallel; each chain's result. A chain whose provider waits on I/O
  /// gets a shard of its own.
  pub(crate) fn start(
    &self,
    chains: Vec<(ChainId, ChainProvider, bool, Make)>,
  ) -> Vec<(ChainId, Result<(), NodeError>)> {
    let mut waiting = Vec::new();
    for (chain, kind, io, make) in chains {
      let placed = if io {
        Shard::spawn(&format!("chain-{chain}")).map(|shard| {
          let tx = shard.sender();
          self.own.lock().unwrap_or_else(PoisonError::into_inner).push(shard);
          tx
        })
      } else {
        let mut load = self.load.lock().unwrap_or_else(PoisonError::into_inner);
        let least = (0..load.len()).min_by_key(|&i| (load[i], i)).unwrap_or(0);
        load[least] += 1;
        Ok(self.shards[least].sender())
      };
      let tx = match placed {
        Ok(Some(tx)) => tx,
        Ok(None) => {
          waiting.push((chain, kind, None, Err(NodeError::NotRunning(chain))));
          continue;
        },
        Err(e) => {
          waiting.push((chain, kind, None, Err(e)));
          continue;
        },
      };
      let pending = Arc::new(AtomicU64::new(0));
      let shared = Arc::clone(&pending);
      let make: Make = Box::new(move || {
        make().map(|mut d| {
          d.pending = shared;
          d
        })
      });
      let (reply, rx) = mpsc::sync_channel(1);
      let sent = tx
        .send(Task::Start { chain, make, reply })
        .map_err(|_| NodeError::NotRunning(chain));
      waiting.push((chain, kind, Some((tx, rx, pending)), sent));
    }
    waiting
      .into_iter()
      .map(|(chain, kind, home, sent)| {
        let started = sent.and_then(|()| {
          let (tx, rx, pending) = home.ok_or(NodeError::NotRunning(chain))?;
          rx.recv().unwrap_or(Err(NodeError::NotRunning(chain)))?;
          Ok((tx, pending))
        });
        let result = started.map(|(tx, pending)| {
          self
            .homes
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(chain, Home { tx, kind, pending });
        });
        (chain, result)
      })
      .collect()
  }

  /// Sends `f` to `chain`'s driver; its result once it has run.
  pub(crate) fn send<T, F>(&self, chain: ChainId, f: F) -> Reply<T>
  where
    T: Send + 'static,
    F: FnOnce(&mut Driver) -> Result<T, NodeError> + Send + 'static,
  {
    let (reply, rx) = mpsc::sync_channel(1);
    let home = self
      .homes
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&chain)
      .map(|h| h.tx.clone());
    let job: Job = Box::new(move |driver| {
      let result = match driver {
        Some(d) => {
          let result = f(d);
          d.report();
          result
        },
        None => Err(NodeError::NotRunning(chain)),
      };
      let _ = reply.send(result);
    });
    if let Some(tx) = home {
      // A stopped shard drops the job and its reply, which the receiver
      // sees as the chain not running.
      let _ = tx.send(Task::Run { chain, job });
    } else {
      job(None);
    }
    rx
  }

  /// [`Drivers::send`], waiting for the result.
  ///
  /// # Errors
  ///
  /// A chain with no driver, or what `f` returns.
  pub(crate) fn call<T, F>(&self, chain: ChainId, f: F) -> Result<T, NodeError>
  where
    T: Send + 'static,
    F: FnOnce(&mut Driver) -> Result<T, NodeError> + Send + 'static,
  {
    self.send(chain, f).recv().unwrap_or(Err(NodeError::NotRunning(chain)))
  }

  /// The chains with a driver and the provider each runs.
  pub(crate) fn chains(&self) -> BTreeMap<ChainId, ChainProvider> {
    self
      .homes
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .map(|(&c, h)| (c, h.kind))
      .collect()
  }

  #[must_use]
  pub(crate) fn runs(&self, chain: ChainId) -> bool {
    self
      .homes
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .contains_key(&chain)
  }

  /// The pending transactions each chain's mempool last reported.
  pub(crate) fn pending(&self) -> BTreeMap<ChainId, usize> {
    self
      .homes
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .filter(|(_, h)| h.kind == ChainProvider::Pact)
      .map(|(&c, h)| {
        (
          c,
          usize::try_from(h.pending.load(Ordering::Relaxed)).unwrap_or(usize::MAX),
        )
      })
      .collect()
  }
}

impl Drop for Drivers {
  fn drop(&mut self) {
    self.homes.write().unwrap_or_else(PoisonError::into_inner).clear();
    self.own.lock().unwrap_or_else(PoisonError::into_inner).clear();
  }
}

#[cfg(test)]
mod tests {
  use pactbox_chainweb_header::{HeaderFields, genesis_header};
  use pactbox_chainweb_payload::PayloadHash;

  use super::*;

  const CHAIN: ChainId = ChainId(30);

  fn child(parent: &BlockHeader, nonce: u64) -> BlockHeader {
    let f = parent.fields();
    BlockHeader::new(HeaderFields {
      parent: parent.hash(),
      height: f.height + 1,
      creation_time: f.creation_time + 30_000_000,
      payload_hash: PayloadHash([u8::try_from(f.height % 251).unwrap_or(0); 32]),
      nonce,
      ..f.clone()
    })
  }

  /// A provider that accepts what it is handed unless told to fail at a
  /// height, or to report standing elsewhere once, recording the length
  /// of every trace.
  #[derive(Default)]
  struct Mock {
    traces: Arc<Mutex<Vec<usize>>>,
    fail: Option<(u64, Fault)>,
    stand: Option<ConsensusState>,
  }

  impl Provider for Mock {
    fn sync_to(&mut self, _: &Context, fork: &ForkInfo) -> Result<ConsensusState, Failure> {
      self
        .traces
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(fork.trace.len());
      if let Some((height, fault)) = self.fail
        && fork.trace.iter().any(|c| c.height() == height)
      {
        return Err(Failure::Fault(fault, "refused".to_owned()));
      }
      Ok(self.stand.take().unwrap_or(fork.target))
    }
  }

  struct Setup {
    store: Store,
    branch: Vec<BlockHeader>,
    traces: Arc<Mutex<Vec<usize>>>,
    driver: Driver,
  }

  /// A chain whose branch holds `length` blocks above genesis, with the
  /// driver over `mock`.
  fn setup(length: usize, reorg_limit: u64, chunk: u64, mock: Mock) -> Setup {
    let version = ChainwebVersion::evm_development();
    let store = Store::in_memory(version.clone()).expect("a store");
    let genesis = genesis_header(&version, CHAIN, PayloadHash([0; 32])).expect("a genesis header");
    store.start_synced(&genesis).expect("a branch");
    let mut branch = vec![genesis];
    while branch.len() <= length {
      let next = child(branch.last().expect("a block"), 0);
      branch.push(next);
    }
    store.replace_synced(CHAIN, 0, &branch[1..]).expect("the branch");
    let cx = Arc::new(Context {
      store: store.clone(),
      version: Arc::new(version),
      reorg_limit,
      chunk,
      metrics: Metrics::new(),
    });
    let traces = Arc::clone(&mock.traces);
    Setup {
      store,
      branch,
      traces,
      driver: Driver::new(CHAIN, cx, Box::new(mock)),
    }
  }

  /// `n` blocks on `parent`, held as candidates.
  fn candidates(store: &Store, parent: &BlockHeader, n: usize, nonce: u64) -> Vec<BlockHeader> {
    let mut out: Vec<BlockHeader> = Vec::new();
    for _ in 0..n {
      let next = child(out.last().unwrap_or(parent), nonce);
      store.insert_candidate_header(&next).expect("a candidate");
      out.push(next);
    }
    out
  }

  fn served(store: &Store, h: &BlockHeader) -> bool {
    store.header(&h.hash()).expect("the store").is_some()
  }

  #[test]
  fn a_long_extension_runs_in_bounded_parts_and_its_headers_join_once_accepted() {
    let mut s = setup(0, 480, 3, Mock::default());
    let new = candidates(&s.store, &s.branch[0], 10, 0);
    assert!(new.iter().all(|h| !served(&s.store, h)));
    let target = new.last().expect("a tip");
    let advanced = s.driver.sync(target, true, &BTreeSet::new()).expect("synced");
    assert_eq!(
      advanced,
      Advanced {
        executed: 10,
        rewound: 0
      }
    );
    assert_eq!(*s.traces.lock().expect("a lock"), vec![3, 3, 3, 1]);
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), Some(target));
    assert!(new.iter().all(|h| served(&s.store, h)));
  }

  #[test]
  fn a_provider_failing_refuses_nothing_and_leaves_the_branch() {
    let mut s = setup(
      2,
      480,
      1_000,
      Mock {
        fail: Some((4, Fault::Provider)),
        ..Mock::default()
      },
    );
    let new = candidates(&s.store, &s.branch[2], 3, 0);
    let result = s.driver.sync(new.last().expect("a tip"), true, &BTreeSet::new());
    assert!(matches!(result, Err(NodeError::Provider { .. })), "{result:?}");
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), s.branch.last());
    assert!(s.store.refused().expect("the store").is_empty());
    assert!(new.iter().all(|h| !served(&s.store, h)));
  }

  #[test]
  fn an_invalid_block_is_refused_alone_and_an_extension_keeps_the_blocks_before_it() {
    let mut s = setup(
      0,
      480,
      1_000,
      Mock {
        fail: Some((3, Fault::Invalid { height: 3 })),
        ..Mock::default()
      },
    );
    let new = candidates(&s.store, &s.branch[0], 5, 0);
    let result = s.driver.sync(new.last().expect("a tip"), true, &BTreeSet::new());
    match result {
      Err(NodeError::Invalid { header, .. }) => assert_eq!(header.hash(), new[2].hash()),
      other => panic!("{other:?}"),
    }
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), Some(&new[1]));
    assert_eq!(s.store.refused().expect("the store"), BTreeSet::from([new[2].hash()]));
    assert!(served(&s.store, &new[1]) && !served(&s.store, &new[2]));
    let again = s
      .driver
      .sync(new.last().expect("a tip"), true, &BTreeSet::from([new[2].hash()]));
    assert!(matches!(again, Err(NodeError::RefusedBefore(h)) if h == new[2].hash()));
  }

  #[test]
  fn a_fork_deeper_than_the_reorg_limit_is_not_followed_whatever_the_provider() {
    let mut s = setup(5, 2, 1_000, Mock::default());
    let fork = candidates(&s.store, &s.branch[1], 6, 1);
    let result = s.driver.sync(fork.last().expect("a tip"), true, &BTreeSet::new());
    assert!(
      matches!(result, Err(NodeError::ReorgTooDeep { depth: 4, limit: 2, .. })),
      "{result:?}"
    );
    assert!(s.traces.lock().expect("a lock").is_empty());
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), s.branch.last());
  }

  #[test]
  fn a_reorganisation_replaces_the_branch_and_keeps_the_old_headers_served() {
    let mut s = setup(5, 480, 1_000, Mock::default());
    let fork = candidates(&s.store, &s.branch[3], 4, 1);
    let advanced = s.driver.sync(fork.last().expect("a tip"), true, &BTreeSet::new());
    assert_eq!(
      advanced.expect("synced"),
      Advanced {
        executed: 4,
        rewound: 2
      }
    );
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), fork.last());
    assert!(served(&s.store, &s.branch[5]));
  }

  #[test]
  fn a_provider_standing_elsewhere_is_handed_the_fork_from_where_it_stands() {
    let version = ChainwebVersion::evm_development();
    let mut s = setup(4, 480, 1_000, Mock::default());
    let elsewhere = crate::fork::fork_info(&s.store, &version, &s.branch[2], false)
      .expect("a fork")
      .target;
    s.driver = Driver::new(
      CHAIN,
      Arc::clone(&s.driver.cx),
      Box::new(Mock {
        traces: Arc::clone(&s.traces),
        stand: Some(elsewhere),
        ..Mock::default()
      }),
    );
    let new = candidates(&s.store, &s.branch[4], 2, 0);
    s.driver
      .sync(new.last().expect("a tip"), true, &BTreeSet::new())
      .expect("synced");
    assert_eq!(*s.traces.lock().expect("a lock"), vec![2, 4]);
    assert_eq!(s.store.tip(CHAIN).expect("the store").as_ref(), new.last());
  }
}

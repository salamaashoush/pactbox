//! The network as a thread-safe backend of Chainweb's service API
//! (`NetworkBackend`). `Network` itself is `!Send`, so `NetworkBackend` owns
//! it on a dedicated writer thread for mutations (`/send`, mining, `/spv`)
//! and publishes an immutable [`ReadView`] snapshot after each state change
//! when backed by [`MemoryDb`](kda_pact_db::MemoryDb), allowing `/local`,
//! `/cut`, `/header`, `/payload`, `/poll` and `/locate` to execute
//! concurrently across all CPU cores without blocking the writer thread.

use std::ops::{Bound, RangeBounds};
use std::sync::{Arc, Mutex, PoisonError, RwLock, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_pact::{ExecSettings, LocalCommand, LocalRefusal, LocalResult, Miner};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_rest::{Backend, Internal, Refused, SpvFailure};
use kda_chainweb_spv::OutputProof;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult, LocalOptions};
use kda_pact_crypto::PactHash;

use crate::chain::{Chain, ChainSnapshot};
use crate::network::{Network, NetworkError, NetworkSnapshot};
use crate::snapshot::SnapshotId;

type Job = Box<dyn FnOnce(&mut Network) + Send>;

struct ReadView {
  version: ChainwebVersion,
  settings: ExecSettings,
  miner: Miner,
  block_gas_limit: u64,
  spv_window: Option<u64>,
  chains: Vec<ChainSnapshot>,
}

impl ReadView {
  fn capture(net: &Network) -> Option<Arc<Self>> {
    let chains = net.chains().iter().map(Chain::snapshot).collect::<Option<Vec<_>>>()?;
    Some(Arc::new(Self {
      version: net.version().clone(),
      settings: net.settings().clone(),
      miner: net.miner().clone(),
      block_gas_limit: net.block_gas_limit(),
      spv_window: net.spv_proof_window(),
      chains,
    }))
  }

  fn chain(&self, cid: ChainId) -> Option<&ChainSnapshot> {
    self.chains.get(cid.index())
  }
}

/// A `Send + Sync` Chainweb REST [`Backend`] backed by a [`Network`] running
/// on a dedicated thread, with lock-free parallel reads and `/local` over
/// lazily captured in-memory snapshots.
pub struct NetworkBackend {
  version: ChainwebVersion,
  header_stream: bool,
  supports_view: bool,
  view: Arc<RwLock<Option<Arc<ReadView>>>>,
  jobs: Mutex<Option<mpsc::Sender<Job>>>,
  thread: Mutex<Option<JoinHandle<()>>>,
}

impl NetworkBackend {
  /// Builds the [`Network`] on a dedicated thread using `init`.
  ///
  /// # Errors
  ///
  /// `init`'s error or failing to spawn the thread.
  pub fn spawn(init: impl FnOnce() -> Result<Network, String> + Send + 'static) -> Result<Self, String> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(ChainwebVersion, bool), String>>();
    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    let view: Arc<RwLock<Option<Arc<ReadView>>>> = Arc::new(RwLock::new(None));
    let view_writer = Arc::clone(&view);
    let thread = std::thread::Builder::new()
      .name("pact-network".to_owned())
      .spawn(move || {
        let mut net = match init() {
          Ok(net) => {
            let version = net.version().clone();
            let initial = ReadView::capture(&net);
            let supports_view = initial.is_some();
            *view_writer.write().unwrap_or_else(PoisonError::into_inner) = initial;
            if ready_tx.send(Ok((version, supports_view))).is_err() {
              return;
            }
            net
          },
          Err(e) => {
            let _ = ready_tx.send(Err(e));
            return;
          },
        };
        while let Ok(job) = jobs_rx.recv() {
          job(&mut net);
        }
      })
      .map_err(|e| e.to_string())?;
    let (version, supports_view) = ready_rx
      .recv()
      .map_err(|_| "the network thread stopped before starting".to_owned())??;
    Ok(Self {
      version,
      header_stream: false,
      supports_view,
      view,
      jobs: Mutex::new(Some(jobs_tx)),
      thread: Mutex::new(Some(thread)),
    })
  }

  /// Enables or disables the SSE `/header/updates` and `/block/updates` streams.
  #[must_use]
  pub fn with_header_stream(mut self, enabled: bool) -> Self {
    self.header_stream = enabled;
    self
  }

  /// Returns a cached immutable [`ReadView`], lazily capturing one on the
  /// writer thread only on the first read after a mutation.
  fn read_view(&self) -> Option<Arc<ReadView>> {
    if let Some(v) = self.view.read().unwrap_or_else(PoisonError::into_inner).clone() {
      return Some(v);
    }
    if !self.supports_view {
      return None;
    }
    let view = Arc::clone(&self.view);
    self
      .call(move |net| {
        if let Some(existing) = view.read().unwrap_or_else(PoisonError::into_inner).clone() {
          return Some(existing);
        }
        let fresh = ReadView::capture(net);
        (*view.write().unwrap_or_else(PoisonError::into_inner)).clone_from(&fresh);
        fresh
      })
      .ok()
      .flatten()
  }

  fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut Network) -> T + Send + 'static) -> Result<T, Internal> {
    let (tx, rx) = mpsc::sync_channel(1);
    let sent = {
      let guard = self.jobs.lock().unwrap_or_else(PoisonError::into_inner);
      guard
        .as_ref()
        .ok_or_else(|| Internal("the network thread has stopped".to_owned()))?
        .send(Box::new(move |net| {
          let _ = tx.send(f(net));
        }))
    };
    sent.map_err(|_| Internal("the network thread has stopped".to_owned()))?;
    rx.recv()
      .map_err(|_| Internal("the network thread has stopped".to_owned()))
  }

  /// Runs a mutation on the writer thread and invalidates any cached
  /// [`ReadView`] so mining bursts pay zero snapshot overhead.
  fn mutate<T: Send + 'static>(&self, f: impl FnOnce(&mut Network) -> T + Send + 'static) -> Result<T, Internal> {
    let view = Arc::clone(&self.view);
    self.call(move |net| {
      let out = f(net);
      *view.write().unwrap_or_else(PoisonError::into_inner) = None;
      out
    })
  }

  /// Takes a non-consuming snapshot on the underlying network.
  ///
  /// # Errors
  ///
  /// The network thread stopped, or snapshots are unsupported on the backend.
  pub fn take_snapshot(&self) -> Result<SnapshotId, NetworkError> {
    self
      .mutate(Network::take_snapshot)
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))?
  }

  /// Reverts the underlying network to `id` (supporting replay of kept branches).
  ///
  /// # Errors
  ///
  /// Unknown snapshot id, non-memory backend, or the network thread stopped.
  pub fn revert_snapshot(&self, id: SnapshotId) -> Result<(), NetworkError> {
    self
      .mutate(move |net| net.revert_snapshot(id))
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))?
  }

  /// Releases `id` (and any kept branches rooted at it).
  ///
  /// # Errors
  ///
  /// The network thread stopped.
  pub fn release_snapshot(&self, id: SnapshotId) -> Result<bool, NetworkError> {
    self
      .call(move |net| net.release_snapshot(id))
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))
  }

  /// Advances the network clock by `seconds` and seals a round.
  ///
  /// # Errors
  ///
  /// Mining or network thread failure.
  pub fn advance_time(&self, seconds: u64) -> Result<i64, NetworkError> {
    self
      .mutate(move |net| net.advance_time(seconds))
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))?
  }

  /// Sets the network clock to `time_micros` and seals a round.
  ///
  /// # Errors
  ///
  /// Time earlier than the latest block, or mining/thread failure.
  pub fn set_time(&self, time_micros: i64) -> Result<i64, NetworkError> {
    self
      .mutate(move |net| net.set_time(time_micros))
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))?
  }

  /// Current network clock time in microseconds since the POSIX epoch.
  ///
  /// # Errors
  ///
  /// The network thread stopped.
  pub fn now_micros(&self) -> Result<i64, NetworkError> {
    self
      .call(|net| net.now())
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))
  }

  /// Captures a full thread-safe [`NetworkSnapshot`] for forking into a worker.
  ///
  /// # Errors
  ///
  /// The network thread stopped.
  pub fn capture_snapshot(&self) -> Result<Option<NetworkSnapshot>, NetworkError> {
    self
      .call(|net| net.snapshot())
      .map_err(|e| NetworkError::Database(ChainId(0), e.0))
  }
}

impl Drop for NetworkBackend {
  fn drop(&mut self) {
    if let Ok(mut guard) = self.jobs.lock() {
      guard.take();
    }
    if let Ok(mut guard) = self.thread.lock()
      && let Some(handle) = guard.take()
    {
      let _ = handle.join();
    }
  }
}

impl Backend for NetworkBackend {
  fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  fn header_stream(&self) -> bool {
    self.header_stream
  }

  fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(v.chains.iter().map(|c| c.head().header.clone()).collect());
    }
    self.call(|net| net.chains().iter().map(|c| c.head().header.clone()).collect())
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(v.chain(chain).and_then(|c| c.block(height)).map(|b| b.header.clone()));
    }
    self.call(move |net| net.chain(chain).and_then(|c| c.block(height)).map(|b| b.header.clone()))
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(
        v.chain(chain)
          .and_then(|c| c.block_by_hash(hash))
          .map(|b| b.header.clone()),
      );
    }
    let hash = *hash;
    self.call(move |net| {
      net
        .chain(chain)
        .and_then(|c| c.block_by_hash(&hash))
        .map(|b| b.header.clone())
    })
  }

  fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, Internal> {
    if let Some(v) = self.read_view() {
      let Some(c) = v.chain(chain) else {
        return Ok(Vec::new());
      };
      return Ok(
        c.blocks
          .iter()
          .map(|b| &b.header)
          .filter(|h| (from, Bound::Unbounded).contains(&(h.height(), h.hash())))
          .take_while(|h| max.is_none_or(|m| h.height() <= m))
          .take(limit)
          .cloned()
          .collect(),
      );
    }
    self.call(move |net| {
      let Some(chain) = net.chain(chain) else {
        return Vec::new();
      };
      chain
        .blocks()
        .iter()
        .map(|b| &b.header)
        .filter(|h| (from, Bound::Unbounded).contains(&(h.height(), h.hash())))
        .take_while(|h| max.is_none_or(|m| h.height() <= m))
        .take(limit)
        .cloned()
        .collect()
    })
  }

  fn payload(&self, chain: ChainId, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(
        v.chain(chain)
          .and_then(|c| c.block_by_payload(hash))
          .map(|b| PayloadWithOutputs {
            transactions: b.transactions.clone(),
            outputs: b.outputs.clone(),
            payload: b.payload,
          }),
      );
    }
    let hash = *hash;
    self.call(move |net| {
      net
        .chain(chain)
        .and_then(|c| c.block_by_payload(&hash))
        .map(|b| PayloadWithOutputs {
          transactions: b.transactions.clone(),
          outputs: b.outputs.clone(),
          payload: b.payload,
        })
    })
  }

  fn send(&self, chain: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, Refused> {
    let commands = commands.to_vec();
    self
      .mutate(move |net| {
        net
          .submit_batch(chain, &commands)
          .map_err(|e| Refused::Bad(e.to_string()))
      })
      .map_err(Refused::Internal)?
  }

  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused> {
    if let Some(v) = self.read_view() {
      let Some(snap) = v.chain(chain) else {
        return Err(Refused::Bad(format!("Unknown chain id: {chain}")));
      };
      let local = match LocalCommand::check(command, options, kda_chainweb_pact::sig_schemes(&v.version, chain)) {
        Ok(local) => local,
        Err(LocalRefusal::Invalid(e)) => return Err(Refused::Bad(e.to_string())),
        Err(LocalRefusal::Metadata(failures)) => return Ok(LocalResult::MetadataFailure(failures)),
      };
      let mut local_chain = Chain::from_snapshot(chain, v.version.clone(), v.spv_window, snap);
      let height = local_chain.height().saturating_sub(options.rewind_depth);
      return local_chain
        .as_of(height, |c| {
          c.execute_local(local, &v.settings, &v.miner, v.block_gas_limit)
        })
        .map_err(|e| Refused::Bad(format!("chain {chain}: cannot open its database: {e:?}")));
    }
    let command = command.clone();
    self
      .call(move |net| Network::local(net, chain, &command, options).map_err(|e| Refused::Bad(e.to_string())))
      .map_err(Refused::Internal)?
  }

  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(v.chain(chain).and_then(|c| c.poll_confirmed(key, depth)));
    }
    let key = *key;
    self.call(move |net| net.poll_confirmed(chain, &key, depth))
  }

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
    if let Some(v) = self.read_view() {
      return Ok(v.chain(chain).and_then(|c| {
        let (height, _) = c.locate(key)?;
        Some(c.block(height)?.header.clone())
      }));
    }
    let key = *key;
    self.call(move |net| {
      net.chain(chain).and_then(|c| {
        let (height, _) = c.locate(&key)?;
        Some(c.block(height)?.header.clone())
      })
    })
  }

  fn spv(&self, chain: ChainId, key: &PactHash, target: ChainId) -> Result<OutputProof, SpvFailure> {
    let key = *key;
    self
      .call(move |net| net.spv_proof(chain, &key, target).map_err(SpvFailure::Proof))
      .map_err(SpvFailure::Internal)?
  }

  fn make_blocks(&self, rounds: u64) -> Option<Result<(), Internal>> {
    let r = self
      .mutate(move |net| {
        (0..rounds)
          .try_for_each(|_| net.mine())
          .map_err(|e| Internal(e.to_string()))
      })
      .and_then(|inner| inner);
    Some(r)
  }

  fn produce(&self) -> Option<Result<Option<Duration>, Internal>> {
    let r = self
      .mutate(|net| Network::produce(net).map_err(|e| Internal(e.to_string())))
      .and_then(|inner| inner);
    Some(r)
  }
}

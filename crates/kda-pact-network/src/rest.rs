//! The network as a thread-safe backend of Chainweb's service API
//! (`NetworkBackend`). `Network` itself is `!Send`, so `NetworkBackend` owns
//! it on a dedicated thread and answers [`Backend`] requests over a channel.
//! On demand ([`crate::Mining::OnDemand`]), each `/send` batch is a
//! transaction for the mining schedule, which seals what is due at once and
//! is asked again when it said ([`Backend::produce`]).

use std::ops::{Bound, RangeBounds};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_pact::LocalResult;
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_rest::{Backend, Internal, Refused, SpvFailure};
use kda_chainweb_spv::OutputProof;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult, LocalOptions};
use kda_pact_crypto::PactHash;

use crate::network::Network;

type Job = Box<dyn FnOnce(&mut Network) + Send>;

/// A `Send + Sync` Chainweb REST [`Backend`] backed by a [`Network`] running
/// on a dedicated thread.
pub struct NetworkBackend {
  version: ChainwebVersion,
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
    let (ready_tx, ready_rx) = mpsc::channel::<Result<ChainwebVersion, String>>();
    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    let thread = std::thread::Builder::new()
      .name("pact-network".to_owned())
      .spawn(move || {
        let mut net = match init() {
          Ok(net) => {
            let version = net.version().clone();
            if ready_tx.send(Ok(version)).is_err() {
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
    let version = ready_rx
      .recv()
      .map_err(|_| "the network thread stopped before starting".to_owned())??;
    Ok(Self {
      version,
      jobs: Mutex::new(Some(jobs_tx)),
      thread: Mutex::new(Some(thread)),
    })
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

  fn heads(&self) -> Result<Vec<BlockHeader>, Internal> {
    self.call(|net| net.chains().iter().map(|c| c.head().header.clone()).collect())
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Internal> {
    self.call(move |net| net.chain(chain).and_then(|c| c.block(height)).map(|b| b.header.clone()))
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Internal> {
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
    let hash = *hash;
    self.call(move |net| {
      net
        .chain(chain)
        .and_then(|c| c.blocks().iter().find(|b| b.payload.hash == hash))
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
      .call(move |net| {
        net
          .submit_batch(chain, &commands)
          .map_err(|e| Refused::Bad(e.to_string()))
      })
      .map_err(Refused::Internal)?
  }

  fn local(&self, chain: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, Refused> {
    let command = command.clone();
    self
      .call(move |net| Network::local(net, chain, &command, options).map_err(|e| Refused::Bad(e.to_string())))
      .map_err(Refused::Internal)?
  }

  fn poll(&self, chain: ChainId, key: &PactHash, depth: u64) -> Result<Option<CommandResult>, Internal> {
    let key = *key;
    self.call(move |net| net.poll_confirmed(chain, &key, depth))
  }

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<BlockHeader>, Internal> {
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
      .call(move |net| {
        (0..rounds)
          .try_for_each(|_| net.mine())
          .map_err(|e| Internal(e.to_string()))
      })
      .and_then(|inner| inner);
    Some(r)
  }

  fn produce(&self) -> Option<Result<Option<Duration>, Internal>> {
    let r = self
      .call(|net| Network::produce(net).map_err(|e| Internal(e.to_string())))
      .and_then(|inner| inner);
    Some(r)
  }
}

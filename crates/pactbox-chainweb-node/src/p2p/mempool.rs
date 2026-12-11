//! Mempool sync: sessions with peers on each chain's mempool network
//! (`Chainweb.Chainweb.MempoolSyncClient`), each running the mempool's
//! sync protocol ([`Session`]) over the peer's mempool P2P API. A session
//! starts by exchanging peers on that network as cut gossip does, then
//! makes the protocol's first exchange (every pending hash, the missing
//! transactions fetched, the peer's missing ones pushed) and asks for
//! what is new at every poll until its time is up.
//!
//! One scheduler serves every Pact chain the node runs with mempool sync
//! on, rather than a thread per chain: it hands a chain whose sessions are
//! due to one of a few I/O workers, which start its sessions or poll them
//! over blocking HTTP and give it back, so the chains sync in parallel up
//! to the workers while an idle chain costs nothing. A chain is with one
//! worker at a time. The node's mempools live with their chains' drivers;
//! the sessions reach them through work they hand them ([`NodePool`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use pactbox_api::SigSchemes;
use pactbox_chainweb_mempool::sync::{Peer as MempoolPeer, Pool, Session};
use pactbox_chainweb_mempool::{
  HighwaterMark, LookupResult, PendingTransactions, Transaction, hashes_json, parse_lookups, transactions_json,
};
use pactbox_chainweb_sync::{Dial, HostAddress, Method, NetworkId, NodeApi, PeerInfo, Peers, RestError, sync_peers};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;

use super::{Draw, NodeSlot, P2pConfig, SlotState, now};

/// How often the loop tends its sessions.
/// How long the scheduler waits at most before looking for due work, and
/// how soon a chain that could start no session tries again.
const TICK: Duration = Duration::from_secs(1);

/// I/O workers running sessions' requests: as many as a chain may hold
/// sessions at once, but no more than the machine has cores.
fn workers(sessions: usize) -> usize {
  let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
  sessions.min(cores).max(1)
}

/// A chain's mempool on a peer, through its P2P API.
struct Remote<'a> {
  api: &'a mut NodeApi,
  chain: ChainId,
  schemes: SigSchemes,
}

impl Remote<'_> {
  fn path(&self, endpoint: &str) -> String {
    format!("chain/{}/mempool/{endpoint}", self.chain)
  }

  fn malformed(&self, endpoint: &str, what: &str) -> RestError {
    RestError::Malformed {
      url: self.path(endpoint),
      what: what.to_owned(),
    }
  }
}

impl MempoolPeer for Remote<'_> {
  type Error = RestError;

  fn get_pending(&mut self, since: Option<HighwaterMark>) -> Result<PendingTransactions, RestError> {
    let path = match since {
      Some(mark) => format!("{}?nonce={}&since={}", self.path("getPending"), mark.nonce, mark.tx_id),
      None => self.path("getPending"),
    };
    let text = self.api.call(Method::Post, &path, None)?;
    PendingTransactions::from_json(&text).ok_or_else(|| self.malformed("getPending", "not pending transactions"))
  }

  fn lookup(&mut self, hashes: &[PactHash]) -> Result<Vec<LookupResult<Transaction>>, RestError> {
    let text = self
      .api
      .call(Method::Post, &self.path("lookup"), Some(&hashes_json(hashes)))?;
    let found = parse_lookups(&text).ok_or_else(|| self.malformed("lookup", "not lookup results"))?;
    found
      .into_iter()
      .map(|r| match r {
        LookupResult::Missing => Ok(LookupResult::Missing),
        LookupResult::Pending(t) => Transaction::decode(t.as_bytes(), self.schemes)
          .map(LookupResult::Pending)
          .map_err(|e| self.malformed("lookup", &e)),
      })
      .collect()
  }

  fn insert(&mut self, txs: Vec<Transaction>) -> Result<(), RestError> {
    self
      .api
      .call(Method::Put, &self.path("insert"), Some(&transactions_json(&txs)))
      .map(drop)
  }
}

/// A chain's mempool, accessed directly through its chain worker.
struct NodePool {
  chain: ChainId,
  slot: NodeSlot,
}

impl Pool for NodePool {
  fn member(&mut self, hashes: &[PactHash]) -> Vec<bool> {
    let n = hashes.len();
    // A pool that cannot be reached is taken to have everything, so
    // nothing is fetched for it.
    match self.slot.state() {
      SlotState::Live(node, _) => node
        .mempool_member(self.chain, hashes)
        .unwrap_or_else(|_| vec![true; n]),
      SlotState::Starting | SlotState::Stopped => vec![true; n],
    }
  }

  fn insert(&mut self, txs: Vec<Transaction>) {
    if let SlotState::Live(node, mining) = self.slot.state()
      && node.mempool_insert(self.chain, txs).is_ok()
      && let Some(mining) = mining
    {
      mining.inserted(self.chain);
    }
  }

  fn batches_for(&mut self, remote: &BTreeSet<PactHash>) -> Vec<Vec<Transaction>> {
    match self.slot.state() {
      SlotState::Live(node, _) => node.mempool_batches_for(self.chain, remote.clone()).unwrap_or_default(),
      SlotState::Starting | SlotState::Stopped => Vec::new(),
    }
  }
}

struct ChainSession {
  peer: HostAddress,
  session: Session,
  until: Instant,
  next: Instant,
}

/// One chain's mempool network: its sessions and the connections they use.
struct ChainSync {
  chain: ChainId,
  schemes: SigSchemes,
  open: BTreeMap<HostAddress, NodeApi>,
  sessions: Vec<ChainSession>,
  draw: Draw,
  /// When to try starting sessions again.
  retry: Instant,
}

impl ChainSync {
  /// When the chain next has work: a session to start, poll or end.
  fn due(&self, wanted: usize) -> Instant {
    let sessions = self.sessions.iter().map(|s| s.next.min(s.until)).min();
    if self.sessions.len() < wanted {
      sessions.map_or(self.retry, |s| s.min(self.retry))
    } else {
      sessions.unwrap_or_else(|| Instant::now() + TICK)
    }
  }
}

/// What every worker shares.
struct Shared<D> {
  sessions: usize,
  timeout: Duration,
  poll: Duration,
  me: Option<PeerInfo>,
  peers: Peers,
  slot: NodeSlot,
  dial: D,
}

/// The mempool sync of every chain.
pub(super) struct MempoolSync<D> {
  shared: Arc<Shared<D>>,
  version: pactbox_chainweb_version::ChainwebVersion,
}

impl<D> MempoolSync<D>
where
  D: Dial<Peer = NodeApi> + std::marker::Sync + Send + 'static,
{
  pub(super) fn new(
    config: &P2pConfig,
    version: pactbox_chainweb_version::ChainwebVersion,
    me: Option<PeerInfo>,
    peers: Peers,
    slot: NodeSlot,
    dial: D,
  ) -> Self {
    Self {
      shared: Arc::new(Shared {
        sessions: config.mempool_sessions,
        timeout: config.mempool_session_timeout,
        poll: config.mempool_poll,
        me,
        peers,
        slot,
        dial,
      }),
      version,
    }
  }

  /// Schedules every chain's sessions until the node stops.
  ///
  /// # Errors
  ///
  /// A worker thread failing to start.
  pub(super) fn run(self) -> std::io::Result<()> {
    let (done_tx, done) = mpsc::channel::<ChainSync>();
    let mut work = Vec::new();
    for i in 0..workers(self.shared.sessions) {
      let (tx, rx) = mpsc::channel::<ChainSync>();
      let shared = Arc::clone(&self.shared);
      let done_tx = done_tx.clone();
      std::thread::Builder::new()
        .name(format!("mempool-sync-{i}"))
        .spawn(move || {
          while let Ok(mut chain) = rx.recv() {
            shared.service(&mut chain);
            if done_tx.send(chain).is_err() {
              return;
            }
          }
        })?;
      work.push(tx);
    }
    drop(done_tx);
    let mut idle: BTreeMap<ChainId, ChainSync> = BTreeMap::new();
    let mut busy: BTreeSet<ChainId> = BTreeSet::new();
    let mut next_worker = 0;
    loop {
      let chains = match self.shared.slot.state() {
        SlotState::Stopped => return Ok(()),
        SlotState::Starting => Vec::new(),
        SlotState::Live(node, _) => node.mempool_p2p_chains(),
      };
      for chain in chains {
        if !busy.contains(&chain) && !idle.contains_key(&chain) {
          idle.insert(
            chain,
            ChainSync {
              chain,
              schemes: pactbox_chainweb_pact::sig_schemes(&self.version, chain),
              open: BTreeMap::new(),
              sessions: Vec::new(),
              draw: Draw::new(),
              retry: Instant::now(),
            },
          );
        }
      }
      let now = Instant::now();
      let due: Vec<ChainId> = idle
        .iter()
        .filter(|(_, c)| c.due(self.shared.sessions) <= now)
        .map(|(&c, _)| c)
        .collect();
      for chain in due {
        let Some(sync) = idle.remove(&chain) else { continue };
        busy.insert(chain);
        let _ = work[next_worker % work.len()].send(sync);
        next_worker = next_worker.wrapping_add(1);
      }
      let wake = idle
        .values()
        .map(|c| c.due(self.shared.sessions))
        .min()
        .map_or(TICK, |at| at.saturating_duration_since(Instant::now()))
        .min(TICK);
      if let Ok(back) = done.recv_timeout(wake) {
        busy.remove(&back.chain);
        idle.insert(back.chain, back);
        for back in done.try_iter() {
          busy.remove(&back.chain);
          idle.insert(back.chain, back);
        }
      }
    }
  }
}

impl<D> Shared<D>
where
  D: Dial<Peer = NodeApi> + std::marker::Sync,
{
  /// Starts the chain's sessions if it runs, then polls or ends the ones
  /// that are due.
  fn service(&self, sync: &mut ChainSync) {
    let chain = sync.chain;
    let running = match self.slot.state() {
      SlotState::Stopped | SlotState::Starting => false,
      SlotState::Live(node, _) => node.mempool_p2p_chains().contains(&chain),
    };
    if running && sync.sessions.len() < self.sessions && sync.retry <= Instant::now() {
      self.start_sessions(sync);
      sync.retry = Instant::now() + TICK;
    }
    let now_instant = Instant::now();
    let mut kept = Vec::with_capacity(sync.sessions.len());
    for mut s in std::mem::take(&mut sync.sessions) {
      if s.until <= now_instant {
        let mut db = self.peers.lock();
        db.succeeded(&s.peer, now());
        db.session_ended(&s.peer);
        continue;
      }
      if s.next > now_instant {
        kept.push(s);
        continue;
      }
      let Some(api) = sync.open.get_mut(&s.peer) else {
        self.peers.lock().session_ended(&s.peer);
        continue;
      };
      let mut pool = NodePool {
        chain,
        slot: self.slot.clone(),
      };
      let mut remote = Remote {
        api,
        chain,
        schemes: sync.schemes,
      };
      if s.session.poll(&mut pool, &mut remote).is_ok() {
        s.next = Instant::now() + self.poll;
        kept.push(s);
      } else {
        let mut db = self.peers.lock();
        db.failed(&s.peer);
        db.session_ended(&s.peer);
      }
    }
    sync.sessions = kept;
  }

  /// Starts sessions on the chain's mempool network until there are as
  /// many as configured, or no peer is left to try.
  fn start_sessions(&self, sync: &mut ChainSync) {
    let (chain, network) = (sync.chain, NetworkId::Mempool(sync.chain));
    let mut tried: BTreeSet<HostAddress> = sync.sessions.iter().map(|s| s.peer.clone()).collect();
    while sync.sessions.len() < self.sessions {
      let draw = &mut sync.draw;
      let Some(info) = self.peers.lock().next_peer(network, &tried, &mut || draw.next()) else {
        return;
      };
      tried.insert(info.address.clone());
      let Some(mut api) = sync.open.remove(&info.address).or_else(|| self.dial.dial(&info).ok()) else {
        self.peers.lock().failed(&info.address);
        continue;
      };
      let started = sync_peers(&self.dial, &self.peers, &mut api, network, self.me.as_ref(), now()).and_then(|_| {
        let mut pool = NodePool {
          chain,
          slot: self.slot.clone(),
        };
        let mut remote = Remote {
          api: &mut api,
          chain,
          schemes: sync.schemes,
        };
        Session::start(&mut pool, &mut remote).map(|(session, _)| session)
      });
      sync.open.insert(info.address.clone(), api);
      match started {
        Ok(session) => {
          tracing::debug!(target: "mempool", "chain {chain}: mempool session with {info}");
          self.peers.lock().session_started(&info.address);
          sync.sessions.push(ChainSession {
            peer: info.address,
            session,
            until: Instant::now() + sync.draw.jitter(self.timeout),
            next: Instant::now() + self.poll,
          });
        },
        Err(_) => self.peers.lock().failed(&info.address),
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::workers;

  #[test]
  fn workers_follow_sessions_up_to_the_cores() {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    assert_eq!(workers(0), 1);
    assert_eq!(workers(1), 1);
    assert_eq!(workers(6), 6.min(cores));
    assert_eq!(workers(10_000), cores);
  }
}

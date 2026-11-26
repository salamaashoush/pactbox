//! Mempool sync: sessions with peers on each chain's mempool network
//! (`Chainweb.Chainweb.MempoolSyncClient`), each running the mempool's
//! sync protocol ([`Session`]) over the peer's mempool P2P API. A session
//! starts by exchanging peers on that network as cut gossip does, then
//! makes the protocol's first exchange (every pending hash, the missing
//! transactions fetched, the peer's missing ones pushed) and asks for
//! what is new at every poll until its time is up.
//!
//! Each chain's network runs on a thread of its own, so the chains sync in
//! parallel, as Chainweb runs a P2P node per mempool network. The node's
//! mempools live on its thread; the sessions reach them through work they
//! hand it ([`NodePool`]).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use kda_chainweb_mempool::sync::{Peer as MempoolPeer, Pool, Session};
use kda_chainweb_mempool::{
  HighwaterMark, LookupResult, PendingTransactions, Transaction, hashes_json, parse_lookups, transactions_json,
};
use kda_chainweb_sync::{Dial, HostAddress, Method, NetworkId, NodeApi, PeerInfo, Peers, RestError, sync_peers};
use kda_chainweb_version::ChainId;
use kda_pact_crypto::PactHash;

use super::{Draw, NodeJobs, P2pConfig, now};

/// How often the loop tends its sessions.
const TICK: Duration = Duration::from_secs(1);

/// A chain's mempool on a peer, through its P2P API.
struct Remote<'a> {
  api: &'a mut NodeApi,
  chain: ChainId,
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
        LookupResult::Pending(t) => Transaction::decode(t.as_bytes())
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

/// A chain's mempool on the node's thread.
struct NodePool {
  chain: ChainId,
  jobs: NodeJobs,
}

impl Pool for NodePool {
  fn member(&mut self, hashes: &[PactHash]) -> Vec<bool> {
    let (chain, asked) = (self.chain, hashes.to_vec());
    let n = asked.len();
    // A pool that cannot be reached is taken to have everything, so
    // nothing is fetched for it.
    self
      .jobs
      .run(move |node| node.mempool(chain).map(|p| p.member(&asked)))
      .and_then(Result::ok)
      .unwrap_or_else(|| vec![true; n])
  }

  fn insert(&mut self, txs: Vec<Transaction>) {
    let chain = self.chain;
    self.jobs.run(move |node| {
      if node.with_pool(chain, |pool| pool.insert(txs)).is_ok() {
        crate::mining::inserted(chain);
      }
    });
  }

  fn batches_for(&mut self, remote: &BTreeSet<PactHash>) -> Vec<Vec<Transaction>> {
    let (chain, remote) = (self.chain, remote.clone());
    self
      .jobs
      .run(move |node| node.with_pool(chain, |pool| pool.batches_for(&remote)))
      .and_then(Result::ok)
      .unwrap_or_default()
  }
}

struct ChainSession {
  peer: HostAddress,
  session: Session,
  until: Instant,
  next: Instant,
}

/// Mempool sync on one chain's network, on a thread of its own.
pub(super) struct ChainSync<D> {
  chain: ChainId,
  sessions: usize,
  timeout: Duration,
  poll: Duration,
  me: Option<PeerInfo>,
  peers: Peers,
  jobs: NodeJobs,
  dial: D,
}

impl<D> ChainSync<D>
where
  D: Dial<Peer = NodeApi> + std::marker::Sync,
{
  pub(super) fn new(
    config: &P2pConfig,
    chain: ChainId,
    me: Option<PeerInfo>,
    peers: Peers,
    jobs: NodeJobs,
    dial: D,
  ) -> Self {
    Self {
      chain,
      sessions: config.mempool_sessions,
      timeout: config.mempool_session_timeout,
      poll: config.mempool_poll,
      me,
      peers,
      jobs,
      dial,
    }
  }

  /// Runs until the node's thread stops.
  pub(super) fn run(self) {
    let chain = self.chain;
    let mut open: BTreeMap<HostAddress, NodeApi> = BTreeMap::new();
    let mut sessions: Vec<ChainSession> = Vec::new();
    let mut draw = Draw::new();
    loop {
      let Some(running) = self.jobs.run(move |node| node.running().any(|c| c == chain)) else {
        return;
      };
      if running {
        self.start_sessions(&mut open, &mut sessions, &mut draw);
      }
      let now_instant = Instant::now();
      let mut kept = Vec::with_capacity(sessions.len());
      for mut s in sessions {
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
        let Some(api) = open.get_mut(&s.peer) else {
          self.peers.lock().session_ended(&s.peer);
          continue;
        };
        let mut pool = NodePool {
          chain,
          jobs: self.jobs.clone(),
        };
        let mut remote = Remote { api, chain };
        if s.session.poll(&mut pool, &mut remote).is_ok() {
          s.next = Instant::now() + self.poll;
          kept.push(s);
        } else {
          let mut db = self.peers.lock();
          db.failed(&s.peer);
          db.session_ended(&s.peer);
        }
      }
      sessions = kept;
      std::thread::sleep(TICK);
    }
  }

  /// Starts sessions on the chain's mempool network until there are as
  /// many as configured, or no peer is left to try.
  fn start_sessions(
    &self,
    open: &mut BTreeMap<HostAddress, NodeApi>,
    sessions: &mut Vec<ChainSession>,
    draw: &mut Draw,
  ) {
    let (chain, network) = (self.chain, NetworkId::Mempool(self.chain));
    let mut tried: BTreeSet<HostAddress> = sessions.iter().map(|s| s.peer.clone()).collect();
    while sessions.len() < self.sessions {
      let Some(info) = self.peers.lock().next_peer(network, &tried, &mut || draw.next()) else {
        return;
      };
      tried.insert(info.address.clone());
      let Some(mut api) = open.remove(&info.address).or_else(|| self.dial.dial(&info).ok()) else {
        self.peers.lock().failed(&info.address);
        continue;
      };
      let started = sync_peers(&self.dial, &self.peers, &mut api, network, self.me.as_ref(), now()).and_then(|_| {
        let mut pool = NodePool {
          chain,
          jobs: self.jobs.clone(),
        };
        Session::start(&mut pool, &mut Remote { api: &mut api, chain }).map(|(session, _)| session)
      });
      open.insert(info.address.clone(), api);
      match started {
        Ok(session) => {
          tracing::debug!(target: "mempool", "chain {chain}: mempool session with {info}");
          self.peers.lock().session_started(&info.address);
          sessions.push(ChainSession {
            peer: info.address,
            session,
            until: Instant::now() + draw.jitter(self.timeout),
            next: Instant::now() + self.poll,
          });
        },
        Err(_) => self.peers.lock().failed(&info.address),
      }
    }
  }
}

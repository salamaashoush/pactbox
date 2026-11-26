//! Mempool sync: sessions with peers on each chain's mempool network
//! (`Chainweb.Chainweb.MempoolSyncClient`), each running the mempool's
//! sync protocol ([`Session`]) over the peer's mempool P2P API. A session
//! starts by exchanging peers on that network as cut gossip does, then
//! makes the protocol's first exchange (every pending hash, the missing
//! transactions fetched, the peer's missing ones pushed) and asks for
//! what is new at every poll until its time is up.
//!
//! The node's mempools live on its thread; the sessions reach them through
//! work they hand it ([`NodePool`]).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use kda_chainweb_mempool::sync::{Peer as MempoolPeer, Pool, Session};
use kda_chainweb_mempool::{
  HighwaterMark, LookupResult, PendingTransactions, Transaction, hashes_json, parse_lookups, transactions_json,
};
use kda_chainweb_sync::{Dial, HostAddress, Method, NetworkId, NodeApi, PeerInfo, Peers, RestError, sync_peers};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_crypto::PactHash;

use super::{NodeJobs, P2pConfig, now};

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
      let _ = node.with_pool(chain, |pool| pool.insert(txs));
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
  chain: ChainId,
  peer: HostAddress,
  session: Session,
  until: Instant,
  next: Instant,
}

pub(super) struct Mempools<D> {
  chains: Vec<ChainId>,
  sessions: usize,
  timeout: Duration,
  poll: Duration,
  me: Option<PeerInfo>,
  peers: Peers,
  jobs: NodeJobs,
  dial: D,
}

impl<D> Mempools<D>
where
  D: Dial<Peer = NodeApi> + std::marker::Sync,
{
  pub(super) fn new(
    config: &P2pConfig,
    version: &ChainwebVersion,
    me: Option<PeerInfo>,
    peers: Peers,
    jobs: NodeJobs,
    dial: D,
  ) -> Self {
    Self {
      chains: version.graph.chains().collect(),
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
    let mut open: BTreeMap<HostAddress, NodeApi> = BTreeMap::new();
    let mut sessions: Vec<ChainSession> = Vec::new();
    loop {
      let Some(running) = self.jobs.run(|node| node.running().collect::<BTreeSet<ChainId>>()) else {
        return;
      };
      for &chain in self.chains.iter().filter(|c| running.contains(c)) {
        self.start_sessions(chain, &mut open, &mut sessions);
      }
      let now_instant = Instant::now();
      let mut kept = Vec::with_capacity(sessions.len());
      for mut s in sessions {
        if s.until <= now_instant {
          self.peers.lock().succeeded(&s.peer, now());
          continue;
        }
        if s.next > now_instant {
          kept.push(s);
          continue;
        }
        let Some(api) = open.get_mut(&s.peer) else {
          continue;
        };
        let mut pool = NodePool {
          chain: s.chain,
          jobs: self.jobs.clone(),
        };
        let mut remote = Remote { api, chain: s.chain };
        if s.session.poll(&mut pool, &mut remote).is_ok() {
          s.next = Instant::now() + self.poll;
          kept.push(s);
        } else {
          self.peers.lock().failed(&s.peer);
        }
      }
      sessions = kept;
      std::thread::sleep(TICK);
    }
  }

  /// Starts sessions on `chain`'s mempool network until there are as many
  /// as configured.
  fn start_sessions(
    &self,
    chain: ChainId,
    open: &mut BTreeMap<HostAddress, NodeApi>,
    sessions: &mut Vec<ChainSession>,
  ) {
    let on_chain = sessions.iter().filter(|s| s.chain == chain).count();
    let room = self.sessions.saturating_sub(on_chain);
    if room == 0 {
      return;
    }
    let network = NetworkId::Mempool(chain);
    let picked = self.peers.lock().pick(network, usize::MAX);
    let fresh: Vec<PeerInfo> = picked
      .into_iter()
      .filter(|p| sessions.iter().all(|s| s.chain != chain || s.peer != p.address))
      .take(room)
      .collect();
    for info in fresh {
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
        Ok(session) => sessions.push(ChainSession {
          chain,
          peer: info.address,
          session,
          until: Instant::now() + self.timeout,
          next: Instant::now() + self.poll,
        }),
        Err(_) => self.peers.lock().failed(&info.address),
      }
    }
  }
}

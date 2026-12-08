//! Cut gossip: sessions with peers on the cut network (`Chainweb.CutDB.Sync`
//! `syncSession` under `P2P.Node`). A session starts by exchanging peers
//! ([`sync_peers`]: the database pruned, the peer's new peers checked and
//! added, the node announced when it has an address to announce), then
//! puts every cut the node moves to to its peer until its time is up; a
//! session that ends on time counts as the peer's success, one whose peer
//! fails ends early and counts against it. Pulling peers' cuts is the
//! follower's.
//!
//! A cut names the node as its origin, which a peer must know to take it,
//! so a node with no address to announce puts none.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use pactbox_chainweb_sync::{CutHashes, Dial, HostAddress, NetworkId, NodeApi, PeerInfo, Peers, sync_peers};

use super::{Draw, P2pConfig, now, save};

/// How long the loop waits for a new cut before tending its sessions.
const TICK: Duration = Duration::from_secs(2);

struct Session {
  info: PeerInfo,
  api: NodeApi,
  until: Instant,
}

pub(super) struct Gossip<D> {
  sessions: usize,
  timeout: Duration,
  save_every: Duration,
  me: Option<PeerInfo>,
  peers: Peers,
  file: PathBuf,
  dial: D,
}

impl<D> Gossip<D>
where
  D: Dial<Peer = NodeApi> + Sync,
{
  pub(super) fn new(config: &P2pConfig, me: Option<PeerInfo>, peers: Peers, file: PathBuf, dial: D) -> Self {
    Self {
      sessions: config.cut_sessions,
      timeout: config.cut_session_timeout,
      save_every: config.save_every,
      me,
      peers,
      file,
      dial,
    }
  }

  /// Runs until the node stops publishing its cuts.
  pub(super) fn run(self, published: &Receiver<CutHashes>) {
    let mut sessions: Vec<Session> = Vec::new();
    let mut latest: Option<CutHashes> = None;
    let mut saved = Instant::now();
    let mut draw = Draw::new();
    save(&self.peers, &self.file);
    loop {
      self.start_sessions(&mut sessions, latest.as_ref(), &mut draw);
      match published.recv_timeout(TICK) {
        Ok(cut) => {
          let cut = published.try_iter().last().unwrap_or(cut);
          self.put(&mut sessions, &cut);
          latest = Some(cut);
        },
        Err(RecvTimeoutError::Timeout) => {},
        Err(RecvTimeoutError::Disconnected) => break,
      }
      let now_instant = Instant::now();
      let (ended, open): (Vec<Session>, Vec<Session>) = sessions.into_iter().partition(|s| s.until <= now_instant);
      sessions = open;
      for s in ended {
        let mut db = self.peers.lock();
        db.succeeded(&s.info.address, now());
        db.session_ended(&s.info.address);
      }
      if saved.elapsed() >= self.save_every {
        save(&self.peers, &self.file);
        saved = Instant::now();
      }
    }
    save(&self.peers, &self.file);
  }

  /// Starts sessions with peers on the cut network until there are as
  /// many as configured, or no peer is left to try, putting the node's
  /// latest cut to each.
  fn start_sessions(&self, sessions: &mut Vec<Session>, latest: Option<&CutHashes>, draw: &mut Draw) {
    let mut tried: BTreeSet<HostAddress> = sessions.iter().map(|s| s.info.address.clone()).collect();
    while sessions.len() < self.sessions {
      let Some(info) = self.peers.lock().next_peer(NetworkId::Cut, &tried, &mut || draw.next()) else {
        return;
      };
      tried.insert(info.address.clone());
      let Ok(mut api) = self.dial.dial(&info) else {
        self.peers.lock().failed(&info.address);
        continue;
      };
      let started = sync_peers(
        &self.dial,
        &self.peers,
        &mut api,
        NetworkId::Cut,
        self.me.as_ref(),
        now(),
      )
      .and_then(|_| match (latest, &self.me) {
        (Some(cut), Some(_)) => api.put_cut(cut),
        _ => Ok(()),
      });
      if started.is_ok() {
        tracing::debug!(target: "p2p", "cut session with {info}");
        self.peers.lock().session_started(&info.address);
        sessions.push(Session {
          info,
          api,
          until: Instant::now() + draw.jitter(self.timeout),
        });
      } else {
        self.peers.lock().failed(&info.address);
      }
    }
  }

  /// Puts `cut` to every session's peer at once; a session whose peer
  /// fails ends.
  fn put(&self, sessions: &mut Vec<Session>, cut: &CutHashes) {
    if self.me.is_none() {
      return;
    }
    let results: Vec<bool> = std::thread::scope(|s| {
      let handles: Vec<_> = sessions
        .iter_mut()
        .map(|session| s.spawn(move || session.api.put_cut(cut).is_ok()))
        .collect();
      handles
        .into_iter()
        .map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
        .collect()
    });
    let mut kept = Vec::with_capacity(sessions.len());
    for (session, ok) in sessions.drain(..).zip(results) {
      if ok {
        kept.push(session);
      } else {
        let mut db = self.peers.lock();
        db.failed(&session.info.address);
        db.session_ended(&session.info.address);
      }
    }
    *sessions = kept;
  }
}

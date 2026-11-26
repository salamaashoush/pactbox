//! The node on Chainweb's P2P network, as `P2P.Node` and the cut and
//! mempool networks run it.
//!
//! The node has an identity of its own ([`Identity`], kept beside its
//! data), its peer id the certificate's fingerprint, and serves the P2P API
//! over TLS with it, on its own thread where the backend lives
//! ([`Server`]). It keeps a peer database shared by everything that talks
//! to peers, read from disk at start and written back as it changes.
//!
//! Beside the server run two threads of sessions with peers ([`Network`]):
//! cut gossip ([`gossip`]), which keeps sessions with peers on the cut
//! network, exchanges peers when one starts and announces the node when it
//! has an address peers can reach, and puts each cut the node moves to to
//! every session's peer; and mempool sync ([`mempool`]), which keeps
//! sessions on each chain's mempool network and runs the mempool's sync
//! protocol over them. A cut a peer puts reaches the follower through
//! [`P2p::offered`].

mod gossip;
mod mempool;

use std::cell::RefCell;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use kda_chainweb_rest::Throttles;
use kda_chainweb_rest::p2p::{P2p as Routes, p2p_router, serve_tls};
use kda_chainweb_sync::tls::server_config;
use kda_chainweb_sync::{CutHashes, Dial, HostAddress, Https, Identity, PeerDb, PeerId, PeerInfo, Peers};
use kda_chainweb_version::ChainwebVersion;
use tokio::sync::{Notify, mpsc as channel};

use crate::node::Node;

const PEERS_FILE: &str = "peers.json";

/// Work for the node's thread, from a thread that does not hold the node.
type Job = Box<dyn FnOnce(&mut Node) + Send>;

/// How the node takes part in the P2P network, with Chainweb's defaults.
#[derive(Clone, Debug)]
pub struct P2pConfig {
  /// Where the P2P API listens.
  pub listen: SocketAddr,
  /// The host peers reach the node at, which it announces; without one
  /// the node announces nothing and puts no cuts, as peers could not
  /// reach it to fetch what a cut names.
  pub hostname: Option<String>,
  /// Where the identity and the peer database are kept.
  pub dir: PathBuf,
  /// Sessions on the cut network at once (`p2pConfigMaxSessionCount`).
  pub cut_sessions: usize,
  /// How long a session on the cut network lasts
  /// (`p2pConfigSessionTimeout`).
  pub cut_session_timeout: Duration,
  /// Sessions on each mempool network at once
  /// (`mempoolP2pConfigMaxSessionCount`).
  pub mempool_sessions: usize,
  /// How long a mempool session lasts (`mempoolP2pConfigSessionTimeout`).
  pub mempool_session_timeout: Duration,
  /// How often a mempool session asks for what is new, half the
  /// configured poll interval as `mempoolSyncP2pSession` uses it.
  pub mempool_poll: Duration,
  /// How often the peer database is written to disk.
  pub save_every: Duration,
}

impl P2pConfig {
  #[must_use]
  pub fn new(listen: SocketAddr, hostname: Option<String>, dir: PathBuf) -> Self {
    Self {
      listen,
      hostname,
      dir,
      cut_sessions: 10,
      cut_session_timeout: Duration::from_secs(240),
      mempool_sessions: 6,
      mempool_session_timeout: Duration::from_secs(300),
      mempool_poll: Duration::from_secs(15),
      save_every: Duration::from_secs(60),
    }
  }
}

/// The node's P2P side, set up before its thread starts.
pub struct P2p {
  config: P2pConfig,
  version: ChainwebVersion,
  identity: Identity,
  me: Option<PeerInfo>,
  peers: Peers,
  listener: std::net::TcpListener,
  offered: (Sender<CutHashes>, Option<Receiver<CutHashes>>),
}

impl P2p {
  /// The node's identity (made on first start), its peer database (the
  /// configured peers and what was written before) and the P2P API's
  /// listener.
  ///
  /// # Errors
  ///
  /// The identity, the database or the listener failing.
  pub fn open(config: P2pConfig, version: &ChainwebVersion, known: PeerDb, now: i64) -> io::Result<Self> {
    let listener = std::net::TcpListener::bind(config.listen)?;
    let port = listener.local_addr()?.port();
    let host = config.hostname.clone().unwrap_or_else(|| "0.0.0.0".to_owned());
    let identity = Identity::load_or_create(&config.dir, &host, now)?;
    let me = config.hostname.clone().map(|hostname| PeerInfo {
      id: Some(identity.peer_id()),
      address: HostAddress { hostname, port },
    });
    let mut db = known;
    if let Ok(text) = fs::read_to_string(config.dir.join(PEERS_FILE)) {
      db.restore(&text)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    }
    if let Some(me) = &me {
      db.set_local(me.clone());
    }
    let (sender, receiver) = mpsc::channel();
    Ok(Self {
      config,
      version: version.clone(),
      identity,
      me,
      peers: Peers::new(db),
      listener,
      offered: (sender, Some(receiver)),
    })
  }

  #[must_use]
  pub fn peer_id(&self) -> PeerId {
    self.identity.peer_id()
  }

  /// The node as peers know it, when it has an address to announce.
  #[must_use]
  pub fn me(&self) -> Option<&PeerInfo> {
    self.me.as_ref()
  }

  /// Where the P2P API listens.
  ///
  /// # Errors
  ///
  /// The listener's address being unavailable.
  pub fn address(&self) -> io::Result<SocketAddr> {
    self.listener.local_addr()
  }

  /// The peer database, for the follower and anything else that talks to
  /// peers.
  #[must_use]
  pub fn peers(&self) -> Peers {
    self.peers.clone()
  }

  /// The cuts peers put, for the follower; there is one receiver.
  pub fn offered(&mut self) -> Option<Receiver<CutHashes>> {
    self.offered.1.take()
  }

  /// Parts the P2P side into what runs on the node's thread and what runs
  /// beside it.
  ///
  /// # Errors
  ///
  /// The identity's key being one TLS cannot serve with.
  pub fn split(self) -> io::Result<(Server, Network)> {
    let tls = server_config(&self.identity).map_err(io::Error::other)?;
    let (jobs, job_queue) = channel::unbounded_channel();
    let (cuts, published) = mpsc::channel();
    let probe_dial = Https::new(&self.version.name);
    let routes = Routes {
      peers: self.peers.clone(),
      offered: self.offered.0,
      probe: Arc::new(move |peer, network| probe_dial.probe(peer, network)),
      throttles: Throttles::default(),
    };
    let server = Server {
      listener: self.listener,
      tls,
      routes,
      jobs: job_queue,
      cuts,
      instance: self.version.name.clone(),
      me: self.me.clone(),
    };
    let network = Network {
      config: self.config,
      version: self.version,
      me: self.me,
      peers: self.peers,
      jobs,
      published,
    };
    Ok((server, network))
  }
}

/// The P2P API and the node's side of the sessions, for the node's thread.
pub struct Server {
  listener: std::net::TcpListener,
  tls: Arc<rustls::ServerConfig>,
  routes: Routes,
  jobs: channel::UnboundedReceiver<Job>,
  cuts: Sender<CutHashes>,
  instance: String,
  me: Option<PeerInfo>,
}

impl Server {
  /// Serves the P2P API, runs the sessions' work on the node, and hands
  /// cut gossip the node's cut whenever `blocks` says blocks were added;
  /// from the node's thread, inside its task set.
  pub fn spawn(self, node: Rc<RefCell<Node>>, blocks: Arc<Notify>) {
    let Self {
      listener,
      tls,
      routes,
      mut jobs,
      cuts,
      instance,
      me,
    } = self;
    tokio::task::spawn_local(async move {
      if let Err(e) = serve_tls(listener, tls, p2p_router(routes)).await {
        eprintln!("the P2P API stopped: {e}");
      }
    });
    let worker = Rc::clone(&node);
    tokio::task::spawn_local(async move {
      while let Some(job) = jobs.recv().await {
        job(&mut worker.borrow_mut());
      }
    });
    tokio::task::spawn_local(async move {
      let mut last = None;
      loop {
        let added = blocks.notified();
        let Ok(heads) = node.borrow().store().cut() else {
          added.await;
          continue;
        };
        let cut = CutHashes::of(heads.values(), &instance, me.clone());
        if last != Some(cut.id) {
          last = Some(cut.id);
          if cuts.send(cut).is_err() {
            return;
          }
        }
        added.await;
      }
    });
  }
}

/// The sessions with peers, for threads beside the node's.
pub struct Network {
  config: P2pConfig,
  version: ChainwebVersion,
  me: Option<PeerInfo>,
  peers: Peers,
  jobs: channel::UnboundedSender<Job>,
  published: Receiver<CutHashes>,
}

impl Network {
  /// Starts cut gossip and mempool sync, each on a thread of its own,
  /// connecting through `dial`.
  ///
  /// # Errors
  ///
  /// A thread failing to start.
  pub fn start<D>(self, dial: D) -> io::Result<()>
  where
    D: Dial<Peer = kda_chainweb_sync::NodeApi> + Clone + Send + Sync + 'static,
  {
    let Self {
      config,
      version,
      me,
      peers,
      jobs,
      published,
    } = self;
    let file = config.dir.join(PEERS_FILE);
    let gossip = gossip::Gossip::new(&config, me.clone(), peers.clone(), file, dial.clone());
    std::thread::Builder::new()
      .name("cut-gossip".to_owned())
      .spawn(move || gossip.run(&published))?;
    let sync = mempool::Mempools::new(&config, &version, me, peers, NodeJobs(jobs), dial);
    std::thread::Builder::new()
      .name("mempool-sync".to_owned())
      .spawn(move || sync.run())?;
    Ok(())
  }
}

/// Runs work on the node's thread and waits for it.
#[derive(Clone)]
struct NodeJobs(channel::UnboundedSender<Job>);

impl NodeJobs {
  /// `f`'s answer, or `None` once the node's thread has stopped.
  fn run<T: Send + 'static>(&self, f: impl FnOnce(&mut Node) -> T + Send + 'static) -> Option<T> {
    let (reply, answer) = mpsc::sync_channel(1);
    let job: Job = Box::new(move |node| {
      let _ = reply.send(f(node));
    });
    self.0.send(job).ok()?;
    answer.recv().ok()
  }
}

fn save(peers: &Peers, file: &Path) {
  let text = peers.lock().to_json();
  let partial = file.with_extension("json.partial");
  // A failed write keeps the last one; the next tries again.
  if fs::write(&partial, text).is_ok() {
    let _ = fs::rename(&partial, file);
  }
}

/// The node's clock, in microseconds since the POSIX epoch.
fn now() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

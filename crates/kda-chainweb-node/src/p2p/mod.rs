//! The node on Chainweb's P2P network, as `P2P.Node` and the cut and
//! mempool networks run it.
//!
//! The node has an identity of its own ([`Identity`], kept beside its
//! data), its peer id the certificate's fingerprint, and serves the P2P API
//! over TLS with it ([`Server`]). It keeps a peer database shared by
//! everything that talks to peers, read from disk at start and written back
//! as it changes.
//!
//! Beside the server run cut gossip ([`gossip`]) and one mempool sync thread
//! per chain ([`mempool`]), each talking directly to its own chain's
//! [`crate::worker::ChainWorker`] in parallel through `Arc<Node>`.

mod gossip;
mod mempool;

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use kda_chainweb_rest::p2p::{P2p as Routes, p2p_router, serve_tls};
use kda_chainweb_rest::{Backend, Throttles};
use kda_chainweb_sync::tls::server_config;
use kda_chainweb_sync::{CutHashes, Dial, HostAddress, Https, Identity, PeerDb, PeerId, PeerInfo, Peers, detect_host};
use kda_chainweb_version::ChainwebVersion;
use tokio::sync::Notify;

use crate::mining::Mining;
use crate::node::Node;

const PEERS_FILE: &str = "peers.json";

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
  /// Requests a second each of Chainweb's throttles lets a client make:
  /// `PUT` to a network's `peer`, the mempool endpoints, and all.
  pub throttle_put_peer: u32,
  pub throttle_mempool: u32,
  pub throttle_all: u32,
  /// Without a hostname, ask the known peers which host they see the
  /// node's requests come from (`X-Peer-Addr`) and announce that, as
  /// Chainweb does when its hostname is `0.0.0.0`.
  pub detect_host: bool,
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
      throttle_put_peer: 11,
      throttle_mempool: 20,
      throttle_all: 50,
      detect_host: false,
    }
  }
}

/// Shared handle populated once `Server::spawn` attaches the live `Arc<Node>`
/// so each chain's mempool sync thread talks straight to its `ChainWorker`
/// in parallel, and stops cleanly when the node drops.
#[derive(Clone, Default)]
pub(super) struct NodeSlot(Arc<OnceLock<(Weak<Node>, Option<Mining>)>>);

pub(super) enum SlotState {
  /// The node has not attached yet.
  Starting,
  /// Attached and running.
  Live(Arc<Node>, Option<Mining>),
  /// The node has shut down.
  Stopped,
}

impl NodeSlot {
  fn attach(&self, node: &Arc<Node>, mining: Option<Mining>) {
    let _ = self.0.set((Arc::downgrade(node), mining));
  }

  pub(super) fn state(&self) -> SlotState {
    match self.0.get() {
      None => SlotState::Starting,
      Some((weak, mining)) => match weak.upgrade() {
        Some(node) => SlotState::Live(node, mining.clone()),
        None => SlotState::Stopped,
      },
    }
  }
}

/// The node's P2P side, set up before the server starts.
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
  pub fn open(mut config: P2pConfig, version: &ChainwebVersion, known: PeerDb, now: i64) -> io::Result<Self> {
    let listener = std::net::TcpListener::bind(config.listen)?;
    let port = listener.local_addr()?.port();
    if config.hostname.is_none() && config.detect_host {
      let infos: Vec<PeerInfo> = known.entries().iter().map(|e| e.info.clone()).collect();
      if infos.is_empty() {
        tracing::warn!(target: "p2p", "Unable to verify configured host 0.0.0.0: No peers are available.");
      } else {
        let host = detect_host(&Https::new(&version.name), &infos)
          .map_err(|e| io::Error::other(format!("withHost failed: {e}")))?;
        tracing::info!(target: "p2p", "detected the node's host {host} from its peers");
        config.hostname = Some(host);
      }
    }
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

  /// Parts the P2P side into the TLS server and the peer session threads.
  ///
  /// # Errors
  ///
  /// The identity's key being one TLS cannot serve with.
  pub fn split(self) -> io::Result<(Server, Network)> {
    let tls = server_config(&self.identity).map_err(io::Error::other)?;
    let (cuts, published) = mpsc::channel();
    let probe_dial = Https::new(&self.version.name);
    let slot = NodeSlot::default();
    let server = Server {
      listener: self.listener,
      tls,
      peers: self.peers.clone(),
      offered: self.offered.0,
      probe: Arc::new(move |peer, network| probe_dial.probe(peer, network)),
      throttles: Throttles::new(
        self.config.throttle_put_peer,
        self.config.throttle_mempool,
        self.config.throttle_all,
      ),
      slot: slot.clone(),
      cuts,
      instance: self.version.name.clone(),
      me: self.me.clone(),
    };
    let network = Network {
      config: self.config,
      version: self.version,
      me: self.me,
      peers: self.peers,
      slot,
      published,
    };
    Ok((server, network))
  }
}

/// The P2P API and cut-publisher side, attached to the live node when
/// serving starts.
pub struct Server {
  listener: std::net::TcpListener,
  tls: Arc<rustls::ServerConfig>,
  peers: Peers,
  offered: Sender<CutHashes>,
  probe: kda_chainweb_rest::p2p::Probe,
  throttles: Throttles,
  slot: NodeSlot,
  cuts: Sender<CutHashes>,
  instance: String,
  me: Option<PeerInfo>,
}

impl Server {
  /// Serves the P2P API over TLS on the multi-threaded runtime, attaches
  /// `node` for direct per-chain mempool sync, and publishes each new cut to
  /// cut gossip whenever `blocks` notifies.
  pub(crate) fn spawn(self, node: Arc<Node>, backend: Arc<dyn Backend>, mining: Option<Mining>, blocks: Arc<Notify>) {
    let Self {
      listener,
      tls,
      peers,
      offered,
      probe,
      throttles,
      slot,
      cuts,
      instance,
      me,
    } = self;
    slot.attach(&node, mining);
    let routes = Routes {
      backend,
      peers,
      offered,
      probe,
      throttles,
    };
    let app = crate::metrics::counted(p2p_router(routes), "p2p", Arc::clone(node.metrics()));
    tokio::spawn(async move {
      if let Err(e) = serve_tls(listener, tls, app).await {
        tracing::error!(target: "p2p", "the P2P API stopped: {e}");
      }
    });
    tokio::spawn(async move {
      let mut last = None;
      loop {
        let added = blocks.notified();
        let Ok(heads) = node.store().cut() else {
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

/// The sessions with peers, running on dedicated OS threads.
pub struct Network {
  config: P2pConfig,
  version: ChainwebVersion,
  me: Option<PeerInfo>,
  peers: Peers,
  slot: NodeSlot,
  published: Receiver<CutHashes>,
}

impl Network {
  /// Starts cut gossip and mempool sync, each on a thread of its own,
  /// connecting through `dial`.
  ///
  /// # Errors
  ///
  /// A thread failing to start.
  pub fn start<D>(self, dial: &D) -> io::Result<()>
  where
    D: Dial<Peer = kda_chainweb_sync::NodeApi> + Clone + Send + Sync + 'static,
  {
    let Self {
      config,
      version,
      me,
      peers,
      slot,
      published,
    } = self;
    let file = config.dir.join(PEERS_FILE);
    let gossip = gossip::Gossip::new(&config, me.clone(), peers.clone(), file, dial.clone());
    std::thread::Builder::new()
      .name("cut-gossip".to_owned())
      .spawn(move || gossip.run(&published))?;
    for chain in version.graph.chains() {
      let schemes = kda_chainweb_pact::sig_schemes(&version, chain);
      let sync = mempool::ChainSync::new(
        &config,
        chain,
        schemes,
        me.clone(),
        peers.clone(),
        slot.clone(),
        dial.clone(),
      );
      std::thread::Builder::new()
        .name(format!("mempool-sync-{chain}"))
        .spawn(move || sync.run())?;
    }
    Ok(())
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

/// Random numbers for picking peers and spreading session timeouts.
struct Draw {
  state: std::hash::RandomState,
  n: u64,
}

impl Draw {
  fn new() -> Self {
    Self {
      state: std::hash::RandomState::new(),
      n: 0,
    }
  }

  fn next(&mut self) -> u64 {
    use std::hash::BuildHasher;
    self.n = self.n.wrapping_add(1);
    self.state.hash_one(self.n)
  }

  /// `timeout` give or take a tenth, as Chainweb spreads sessions' ends.
  fn jitter(&mut self, timeout: Duration) -> Duration {
    let millis = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(millis.saturating_mul(900 + self.next() % 201) / 1000)
  }
}

/// The node's clock, in microseconds since the POSIX epoch.
fn now() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

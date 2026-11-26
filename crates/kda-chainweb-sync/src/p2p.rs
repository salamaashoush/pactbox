//! Peers' P2P APIs as a node uses them: their cut, the headers between it
//! and one's own, the payloads of those headers, the peers they know, and
//! what a node tells them: its cut and itself. [`Dial`] connects to a peer
//! and checks that a new one is a node worth adding; [`Https`] does so as
//! Chainweb does, over TLS verified by peer id, paced at the rate
//! Chainweb's throttle grants every client. [`sync_peers`] is the exchange
//! of peers that starts each of Chainweb's P2P sessions.

use std::collections::BTreeMap;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_version::ChainId;

use crate::cut::CutHashes;
use crate::pacer::Pacer;
use crate::peer::{NetworkId, PeerInfo, Peers};
use crate::rest::{NodeApi, Requests, RestError};
use crate::tls::peer_agent;

/// chainweb-node's P2P throttle: 50 requests a second per client address,
/// in bursts of 200 (`defaultThrottlingConfig`, `mkThrottler`).
pub const CHAINWEB_P2P_RATE: u32 = 50;
const TIMEOUT: Duration = Duration::from_secs(60);
/// How long a new peer has to answer the check that it is a node,
/// `requestTimeoutMicros`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(4);
/// The oldest Chainweb a node talks to since the fork of 2025-11-07
/// (`isAcceptedVersion`).
const OLDEST_ACCEPTED: [u64; 2] = [3, 0];
/// New peers checked at once (`ParN 16`).
const PROBES: usize = 16;

/// One peer's P2P API.
pub trait Peer {
  /// `GET cut`, limited to the cut height `max_height`.
  ///
  /// # Errors
  ///
  /// The peer failing.
  fn cut(&mut self, max_height: Option<u64>) -> Result<CutHashes, RestError>;

  /// The headers on `chain` that are ancestors of `upper` (inclusive) and
  /// not of `lower`, between `min` and `max`, ascending.
  ///
  /// # Errors
  ///
  /// The peer failing.
  fn branch(
    &mut self,
    chain: ChainId,
    lower: &[BlockHash],
    upper: BlockHash,
    min: Option<u64>,
    max: Option<u64>,
  ) -> Result<Vec<BlockHeader>, RestError>;

  /// The payloads with outputs it has of `wanted`, keyed by the hash
  /// their contents hash to.
  ///
  /// # Errors
  ///
  /// The peer failing.
  fn payloads(
    &mut self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, PayloadWithOutputs>, RestError>;

  /// The peers it knows on a P2P network.
  ///
  /// # Errors
  ///
  /// The peer failing.
  fn peers(&mut self, network: NetworkId) -> Result<Vec<PeerInfo>, RestError>;

  /// Tells the peer of a peer on a P2P network.
  ///
  /// # Errors
  ///
  /// The peer failing or refusing it.
  fn put_peer(&mut self, network: NetworkId, peer: &PeerInfo) -> Result<(), RestError>;

  /// Offers the peer a cut.
  ///
  /// # Errors
  ///
  /// The peer failing or refusing it.
  fn put_cut(&mut self, cut: &CutHashes) -> Result<(), RestError>;

  fn requests(&self) -> Requests;
}

/// Connects to peers.
pub trait Dial {
  /// Sent to a thread of its own to fetch alongside other peers.
  type Peer: Peer + Send;

  /// # Errors
  ///
  /// The connection failing to set up.
  fn dial(&self, peer: &PeerInfo) -> Result<Self::Peer, RestError>;

  /// Checks that a peer not known yet answers on `network` as a Chainweb
  /// node recent enough to talk to (`guardPeerDb`'s `canConnect`).
  ///
  /// # Errors
  ///
  /// Why it is not taken.
  fn probe(&self, peer: &PeerInfo, network: NetworkId) -> Result<(), String>;
}

/// Peers over HTTPS, as Chainweb's P2P network connects.
#[derive(Clone, Debug)]
pub struct Https {
  version: String,
}

impl Https {
  #[must_use]
  pub fn new(version: &str) -> Self {
    Self {
      version: version.to_owned(),
    }
  }
}

impl Dial for Https {
  type Peer = NodeApi;

  fn dial(&self, peer: &PeerInfo) -> Result<NodeApi, RestError> {
    let agent = peer_agent(peer, TIMEOUT).map_err(|e| RestError::Http(format!("{peer}: {e}")))?;
    Ok(NodeApi::with_agent(
      agent,
      &peer.address.url(),
      &self.version,
      Pacer::at_most(CHAINWEB_P2P_RATE),
    ))
  }

  fn probe(&self, peer: &PeerInfo, network: NetworkId) -> Result<(), String> {
    let agent = peer_agent(peer, PROBE_TIMEOUT).map_err(|e| e.to_string())?;
    probe(&agent, &peer.address.url(), &self.version, network)
  }
}

/// `GET <network>/peer` on a new peer: it must answer with success and a
/// Chainweb node version no older than [`OLDEST_ACCEPTED`].
fn probe(agent: &ureq::Agent, url: &str, version: &str, network: NetworkId) -> Result<(), String> {
  let url = format!("{url}/chainweb/0.0/{version}/{}/peer", network.path());
  let response = agent.get(&url).call().map_err(|e| format!("can't be reached: {e}"))?;
  if !response.status().is_success() {
    return Err(format!("can't be reached: {}", response.status()));
  }
  let header = response
    .headers()
    .get("x-chainweb-node-version")
    .and_then(|v| v.to_str().ok())
    .ok_or("can't be reached: missing X-Chainweb-Node-Version header")?;
  let node_version: Vec<u64> = header
    .split('.')
    .map(str::parse)
    .collect::<Result<_, _>>()
    .map_err(|_| format!("can't be reached: {header} is not a node version"))?;
  if node_version.as_slice() < &OLDEST_ACCEPTED[..] {
    return Err(format!("has a chainweb node version that is not acceptable: {header}"));
  }
  Ok(())
}

/// Chainweb's `syncFromPeer`, the start of a session on `network` with
/// `remote`: the database pruned, the peers `remote` lists that are new
/// and answer as nodes added, and the node's own address (`me`, if it
/// has one peers can reach) put to `remote`. The number of peers added.
///
/// # Errors
///
/// `remote` failing.
pub fn sync_peers<D: Dial + Sync>(
  dial: &D,
  peers: &Peers,
  remote: &mut D::Peer,
  network: NetworkId,
  me: Option<&PeerInfo>,
  now: i64,
) -> Result<usize, RestError> {
  peers.lock().prune(now);
  let listed = remote.peers(network)?;
  if let Some(me) = me {
    remote.put_peer(network, me)?;
  }
  let candidates = peers.lock().candidates(listed);
  let mut accepted = Vec::new();
  for batch in candidates.chunks(PROBES) {
    let checked: Vec<Option<PeerInfo>> = std::thread::scope(|s| {
      let handles: Vec<_> = batch
        .iter()
        .map(|c| s.spawn(move || dial.probe(c, network).ok().map(|()| c.clone())))
        .collect();
      handles
        .into_iter()
        .map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
        .collect()
    });
    accepted.extend(checked.into_iter().flatten());
  }
  let mut db = peers.lock();
  Ok(
    accepted
      .into_iter()
      .filter(|p| db.insert(network, p.clone(), now))
      .count(),
  )
}

/// Peers' service APIs over plain HTTP, as a node one runs oneself serves
/// its own, for a peer whose P2P port is not reachable. A service API
/// serves the cut, headers and payloads as the P2P API does.
#[derive(Clone, Debug)]
pub struct Http {
  version: String,
}

impl Http {
  #[must_use]
  pub fn new(version: &str) -> Self {
    Self {
      version: version.to_owned(),
    }
  }
}

impl Dial for Http {
  type Peer = NodeApi;

  fn dial(&self, peer: &PeerInfo) -> Result<NodeApi, RestError> {
    Ok(NodeApi::new(&format!("http://{}", peer.address), &self.version))
  }

  fn probe(&self, peer: &PeerInfo, network: NetworkId) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(PROBE_TIMEOUT))
      .build()
      .into();
    probe(&agent, &format!("http://{}", peer.address), &self.version, network)
  }
}

impl Peer for NodeApi {
  fn cut(&mut self, max_height: Option<u64>) -> Result<CutHashes, RestError> {
    NodeApi::cut(self, max_height)
  }

  fn branch(
    &mut self,
    chain: ChainId,
    lower: &[BlockHash],
    upper: BlockHash,
    min: Option<u64>,
    max: Option<u64>,
  ) -> Result<Vec<BlockHeader>, RestError> {
    NodeApi::branch(self, chain, lower, &[upper], min, max)
  }

  fn payloads(
    &mut self,
    chain: ChainId,
    wanted: &[(u64, PayloadHash)],
  ) -> Result<BTreeMap<PayloadHash, PayloadWithOutputs>, RestError> {
    NodeApi::payloads(self, chain, wanted)
  }

  fn peers(&mut self, network: NetworkId) -> Result<Vec<PeerInfo>, RestError> {
    NodeApi::peers(self, network)
  }

  fn put_peer(&mut self, network: NetworkId, peer: &PeerInfo) -> Result<(), RestError> {
    NodeApi::put_peer(self, network, peer)
  }

  fn put_cut(&mut self, cut: &CutHashes) -> Result<(), RestError> {
    NodeApi::put_cut(self, cut)
  }

  fn requests(&self) -> Requests {
    NodeApi::requests(self)
  }
}

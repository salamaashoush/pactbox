//! Peers' P2P APIs as a following node uses them: their cut, the headers
//! between it and one's own, the payloads of those headers, and the peers
//! they know. [`Dial`] connects to a peer; [`Https`] does so as Chainweb
//! does, over TLS verified by peer id, paced at the rate Chainweb's
//! throttle grants every client.

use std::collections::BTreeMap;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_version::ChainId;

use crate::cut::CutHashes;
use crate::pacer::Pacer;
use crate::peer::PeerInfo;
use crate::rest::{NodeApi, Requests, RestError};
use crate::tls::peer_agent;

/// chainweb-node's P2P throttle: 50 requests a second per client address,
/// in bursts of 200 (`defaultThrottlingConfig`, `mkThrottler`).
pub const CHAINWEB_P2P_RATE: u32 = 50;
const TIMEOUT: Duration = Duration::from_secs(60);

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

  /// The peers it knows on the cut network.
  ///
  /// # Errors
  ///
  /// The peer failing.
  fn peers(&mut self) -> Result<Vec<PeerInfo>, RestError>;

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
}

/// Peers over HTTPS, as Chainweb's P2P network connects.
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
}

/// Peers' service APIs over plain HTTP, as a node one runs oneself serves
/// its own, for a peer whose P2P port is not reachable. A service API
/// serves the cut, headers and payloads as the P2P API does.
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

  fn peers(&mut self) -> Result<Vec<PeerInfo>, RestError> {
    NodeApi::peers(self, "cut")
  }

  fn requests(&self) -> Requests {
    NodeApi::requests(self)
  }
}

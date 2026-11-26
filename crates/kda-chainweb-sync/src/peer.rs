//! Peers: who they are, where they are, and the database of the peers a
//! node knows.
//!
//! A peer is an address and, for a peer that is not a bootstrap node, the
//! SHA-256 fingerprint of its certificate, its peer id. Chainweb nodes
//! serve their P2P API over TLS with self-signed certificates, and a peer id
//! is what makes such a certificate trustworthy: a node connects to a peer
//! with an id only if the certificate it presents has that fingerprint, and
//! to a peer without one only if a public authority signed its certificate
//! for its name (`P2P.Peer`, `Network.X509.SelfSigned`).
//!
//! The database starts from the version's bootstrap peers, which stay in it,
//! and grows by what peers list (`GET /cut/peer`): at most
//! [`NEW_PEERS_PER_PAGE`] new ones from a page, at most [`MAX_PEERS`] in
//! all, as `P2P.Node.syncFromPeer` and `defaultP2pConfiguration` bound it.
//! A peer that keeps failing is dropped unless it is a bootstrap peer.

use std::fmt;

use kda_chainweb_version::ChainwebVersion;
use kda_pact_crypto::{decode_base64url, encode_base64url};
use kda_pact_value::json::Json;

/// `_p2pConfigMaxPeerCount`.
pub const MAX_PEERS: usize = 50;
/// How many unknown peers one page may add.
pub const NEW_PEERS_PER_PAGE: usize = 32;
/// Successive failures after which a discovered peer is forgotten.
const MAX_FAILURES: u32 = 3;

/// The SHA-256 fingerprint of a peer's certificate, unpadded base64url.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(pub [u8; 32]);

impl PeerId {
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    decode_base64url(text.as_bytes()).ok()?.try_into().ok().map(Self)
  }
}

impl fmt::Display for PeerId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&encode_base64url(&self.0))
  }
}

impl fmt::Debug for PeerId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "PeerId({self})")
  }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostAddress {
  pub hostname: String,
  pub port: u16,
}

impl HostAddress {
  /// `host:port`.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let (hostname, port) = text.rsplit_once(':')?;
    let hostname = hostname.trim_start_matches('[').trim_end_matches(']');
    let port = port.parse().ok()?;
    (!hostname.is_empty()).then(|| Self {
      hostname: hostname.to_owned(),
      port,
    })
  }

  /// The base URL of the host's HTTPS endpoint.
  #[must_use]
  pub fn url(&self) -> String {
    if self.hostname.contains(':') {
      format!("https://[{}]:{}", self.hostname, self.port)
    } else {
      format!("https://{}:{}", self.hostname, self.port)
    }
  }
}

impl fmt::Display for HostAddress {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}:{}", self.hostname, self.port)
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
  pub id: Option<PeerId>,
  pub address: HostAddress,
}

impl PeerInfo {
  /// Chainweb's JSON: `{"id": <peer id> | null, "address": {"hostname",
  /// "port"}}`.
  #[must_use]
  pub fn from_json(json: &Json) -> Option<Self> {
    let id = match json.get("id")? {
      Json::Null => None,
      id => Some(PeerId::parse(id.as_str()?)?),
    };
    let address = json.get("address")?;
    let Json::Number(port) = address.get("port")? else {
      return None;
    };
    Some(Self {
      id,
      address: HostAddress {
        hostname: address.get("hostname")?.as_str()?.to_owned(),
        port: port.parse().ok()?,
      },
    })
  }
}

impl fmt::Display for PeerInfo {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.id {
      Some(id) => write!(f, "{id}@{}", self.address),
      None => write!(f, "{}", self.address),
    }
  }
}

/// A page of `GET <network>/peer`.
#[must_use]
pub fn parse_peer_page(text: &str) -> Option<Vec<PeerInfo>> {
  Json::parse(text)?
    .get("items")?
    .as_array()?
    .iter()
    .map(PeerInfo::from_json)
    .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerEntry {
  pub info: PeerInfo,
  /// Failures since the last success.
  pub failures: u32,
  /// A bootstrap peer, never dropped.
  pub sticky: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PeerDb {
  entries: Vec<PeerEntry>,
  /// Where the next pick starts among equally good peers, so that work
  /// spreads over them.
  turn: usize,
}

impl PeerDb {
  /// The version's bootstrap peers.
  #[must_use]
  pub fn bootstrap(version: &ChainwebVersion) -> Self {
    let mut db = Self::default();
    for address in version.bootstrap_peers.iter().filter_map(|a| HostAddress::parse(a)) {
      db.entries.push(PeerEntry {
        info: PeerInfo { id: None, address },
        failures: 0,
        sticky: true,
      });
    }
    db
  }

  /// A database of exactly these peers, each kept however it fails.
  #[must_use]
  pub fn of(peers: impl IntoIterator<Item = PeerInfo>) -> Self {
    let mut db = Self::default();
    for info in peers {
      if db.get(&info.address).is_none() {
        db.entries.push(PeerEntry {
          info,
          failures: 0,
          sticky: true,
        });
      }
    }
    db
  }

  #[must_use]
  pub fn entries(&self) -> &[PeerEntry] {
    &self.entries
  }

  #[must_use]
  pub fn get(&self, address: &HostAddress) -> Option<&PeerEntry> {
    self.entries.iter().find(|e| e.info.address == *address)
  }

  /// Adds the peers of a page not known yet, as many as the bounds allow;
  /// the number added.
  pub fn discovered(&mut self, peers: impl IntoIterator<Item = PeerInfo>) -> usize {
    let mut added = 0;
    for info in peers {
      if added == NEW_PEERS_PER_PAGE || self.entries.len() >= MAX_PEERS {
        break;
      }
      if self.get(&info.address).is_none() {
        self.entries.push(PeerEntry {
          info,
          failures: 0,
          sticky: false,
        });
        added += 1;
      }
    }
    added
  }

  pub fn succeeded(&mut self, address: &HostAddress) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.failures = 0;
    }
  }

  pub fn failed(&mut self, address: &HostAddress) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.failures = e.failures.saturating_add(1);
    }
    self
      .entries
      .retain(|e| e.sticky || e.info.address != *address || e.failures < MAX_FAILURES);
  }

  /// Up to `n` peers to ask next: the fewest failures first, taking turns
  /// among peers that failed as often.
  pub fn pick(&mut self, n: usize) -> Vec<PeerInfo> {
    let len = self.entries.len();
    if len == 0 {
      return Vec::new();
    }
    let start = self.turn % len;
    self.turn = self.turn.wrapping_add(1);
    let mut order: Vec<&PeerEntry> = self.entries[start..].iter().chain(&self.entries[..start]).collect();
    order.sort_by_key(|e| e.failures);
    order.into_iter().take(n).map(|e| e.info.clone()).collect()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const PAGE: &str = r#"{"limit":3,"items":[{"id":"8eal2DlRznrCx3OBtDavkdUBxnnZ_NkrG0DrwVq6Fyg","address":{"hostname":"8.209.243.29","port":8443}},{"id":null,"address":{"hostname":"pl-1.chainweb-community.org","port":443}},{"id":"SCtJvfEZERlpWJCGF8H8t4gLtMbhaUvAoDATCei82x0","address":{"hostname":"45.84.138.87","port":1789}}],"next":null}"#;

  #[test]
  fn reads_a_page_of_peers() {
    let peers = parse_peer_page(PAGE).expect("a page");
    assert_eq!(peers.len(), 3);
    assert_eq!(
      peers[0].to_string(),
      "8eal2DlRznrCx3OBtDavkdUBxnnZ_NkrG0DrwVq6Fyg@8.209.243.29:8443"
    );
    assert_eq!(peers[1].id, None);
    assert_eq!(peers[1].address.url(), "https://pl-1.chainweb-community.org:443");
    assert_eq!(
      parse_peer_page(r#"{"items":[{"id":"short","address":{"hostname":"a","port":1}}]}"#),
      None
    );
  }

  #[test]
  fn the_database_starts_from_the_bootstrap_peers_and_keeps_them() {
    let v = ChainwebVersion::mainnet01();
    let mut db = PeerDb::bootstrap(&v);
    assert_eq!(db.entries().len(), v.bootstrap_peers.len());
    assert!(db.entries().iter().all(|e| e.sticky && e.info.id.is_none()));
    let added = db.discovered(parse_peer_page(PAGE).expect("a page"));
    // pl-1 is a bootstrap peer already.
    assert_eq!(added, 2);
    let bootstrap = db.entries()[0].info.address.clone();
    let discovered = HostAddress::parse("8.209.243.29:8443").expect("an address");
    for _ in 0..MAX_FAILURES {
      db.failed(&bootstrap);
      db.failed(&discovered);
    }
    assert!(db.get(&bootstrap).is_some());
    assert!(db.get(&discovered).is_none());
    assert_eq!(db.pick(1)[0].address.hostname, "nl-1.chainweb-community.org");
    db.succeeded(&bootstrap);
    assert_eq!(db.get(&bootstrap).map(|e| e.failures), Some(0));
  }

  #[test]
  fn picks_take_turns() {
    let mut db = PeerDb::bootstrap(&ChainwebVersion::mainnet01());
    let first = db.pick(1);
    let second = db.pick(1);
    assert_ne!(first, second);
  }
}

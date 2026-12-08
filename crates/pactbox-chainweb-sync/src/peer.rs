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
//! The database (`P2P.Node.PeerDB`) starts from the version's bootstrap
//! peers or the peers the operator names, which are sticky and known on
//! every P2P network, and grows by what peers list and announce: at most
//! [`NEW_PEERS_PER_PAGE`] unknown ones from a page, as
//! `P2P.Node.syncFromPeer` bounds it, and here at most a configured number
//! in all. Each entry records the networks it was learnt on (the cut network
//! and each chain's mempool network), its successive failures and its last
//! success. Failures only lower a peer's priority; a peer is pruned once it
//! failed more than five times in a row and last succeeded over twelve hours
//! ago, unless it is sticky, as `prunePeerDb` does. Unlike Chainweb, whose
//! database lives in memory, it is written to a file and read back.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_value::json::{Json, array, string};

/// `_p2pConfigMaxPeerCount`, the default bound on the database.
pub const MAX_PEERS: usize = 50;
/// How many unknown peers one page may add.
pub const NEW_PEERS_PER_PAGE: usize = 32;
/// `defaultPeerInfoLimit`: peers a page lists unless asked for fewer.
pub const PEER_PAGE_LIMIT: usize = 64;
/// `maxPeerInfoLimit`: the most peers a page lists.
pub const MAX_PEER_PAGE_LIMIT: usize = 512;
/// Pruning takes peers that failed more often than this in a row.
const PRUNE_FAILURES: u32 = 5;
/// ... and last succeeded longer ago than this, in microseconds.
const PRUNE_AGE: i64 = 12 * 60 * 60 * 1_000_000;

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

/// Maximum hostname length per RFC 1035.
const MAX_HOSTNAME_LEN: usize = 253;

impl HostAddress {
  /// Whether `host` is a syntactically safe IP literal or DNS hostname
  /// without URL delimiters, whitespace, or control characters.
  #[must_use]
  pub fn is_valid_hostname(host: &str) -> bool {
    if host.is_empty() || host.len() > MAX_HOSTNAME_LEN {
      return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
      return true;
    }
    !host.starts_with('.')
      && !host.ends_with('.')
      && !host.starts_with('-')
      && !host.ends_with('-')
      && host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
  }

  /// `host:port`.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let (hostname, port) = text.rsplit_once(':')?;
    let hostname = hostname.trim_start_matches('[').trim_end_matches(']');
    let port: u16 = port.parse().ok()?;
    (port > 0 && Self::is_valid_hostname(hostname)).then(|| Self {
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

  /// Chainweb's `isReservedHostAddress`: `localhost`, IPv4 addresses in the
  /// loopback, private, shared, link-local, documentation, multicast and
  /// reserved ranges, and non-global IPv6 addresses (including IPv4-mapped
  /// addresses).
  #[must_use]
  pub fn is_reserved(&self) -> bool {
    let name = self.hostname.to_ascii_lowercase();
    if name == "localhost" || name.ends_with(".localhost") {
      return true;
    }
    if let Ok(ip) = name.parse::<std::net::Ipv4Addr>() {
      return is_reserved_ipv4(ip);
    }
    if let Ok(ip) = name.parse::<std::net::Ipv6Addr>() {
      return is_reserved_ipv6(ip);
    }
    false
  }

  fn write_json(&self, out: &mut String) {
    out.push_str("{\"hostname\":");
    string(out, &self.hostname);
    out.push_str(",\"port\":");
    out.push_str(&self.port.to_string());
    out.push('}');
  }
}

fn is_reserved_ipv4(ip: std::net::Ipv4Addr) -> bool {
  let bits = u32::from(ip);
  let within = |base: [u8; 4], prefix: u32| {
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    bits & mask == u32::from(std::net::Ipv4Addr::from(base)) & mask
  };
  [
    ([127, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([172, 16, 0, 0], 12),
    ([192, 168, 0, 0], 16),
    ([0, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([169, 254, 0, 0], 16),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 88, 99, 0], 24),
    ([192, 168, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
    ([255, 255, 255, 255], 32),
  ]
  .into_iter()
  .any(|(base, prefix)| within(base, prefix))
}

fn is_reserved_ipv6(ip: std::net::Ipv6Addr) -> bool {
  if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
    return true;
  }
  if let Some(v4) = ip.to_ipv4_mapped() {
    return is_reserved_ipv4(v4);
  }
  let seg = ip.segments();
  // Unique-local (fc00::/7), link-local (fe80::/10), documentation (2001:db8::/32).
  (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 || (seg[0] == 0x2001 && seg[1] == 0x0db8)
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
  /// `[<peer id>@]<host>:<port>`, Chainweb's `peerInfoFromText`.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let (id, address) = match text.split_once('@') {
      Some((id, address)) => (Some(PeerId::parse(id)?), address),
      None => (None, text),
    };
    Some(Self {
      id,
      address: HostAddress::parse(address)?,
    })
  }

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
    let hostname = address.get("hostname")?.as_str()?;
    let port: u16 = port.parse().ok()?;
    if port == 0 || !HostAddress::is_valid_hostname(hostname) {
      return None;
    }
    Some(Self {
      id,
      address: HostAddress {
        hostname: hostname.to_owned(),
        port,
      },
    })
  }

  /// [`PeerInfo::from_json`] of text.
  #[must_use]
  pub fn parse_json(text: &str) -> Option<Self> {
    Self::from_json(&Json::parse(text)?)
  }

  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::new();
    self.write_json(&mut out);
    out
  }

  pub(crate) fn write_json(&self, out: &mut String) {
    out.push_str("{\"id\":");
    match &self.id {
      Some(id) => string(out, &id.to_string()),
      None => out.push_str("null"),
    }
    out.push_str(",\"address\":");
    self.address.write_json(out);
    out.push('}');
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

/// A P2P network: the cut network, one chain's mempool network, or on a
/// network only the Chainweb Revolution branch defines, one chain's
/// payload network. Each has its own `<network>/peer` endpoints; the cut
/// and mempool networks have their own sessions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NetworkId {
  Cut,
  Mempool(ChainId),
  Chain(ChainId),
}

impl NetworkId {
  /// The path of the network's endpoints below the version: `cut`,
  /// `chain/<id>/mempool` or `chain/<id>`.
  #[must_use]
  pub fn path(self) -> String {
    match self {
      Self::Cut => "cut".to_owned(),
      Self::Mempool(c) => format!("chain/{c}/mempool"),
      Self::Chain(c) => format!("chain/{c}"),
    }
  }

  #[must_use]
  pub fn parse(path: &str) -> Option<Self> {
    match path.split('/').collect::<Vec<_>>().as_slice() {
      ["cut"] => Some(Self::Cut),
      ["chain", c, "mempool"] => c.parse().ok().map(|c| Self::Mempool(ChainId(c))),
      ["chain", c] => c.parse().ok().map(|c| Self::Chain(ChainId(c))),
      _ => None,
    }
  }

  /// The cut network and every chain's mempool network of `version`.
  pub fn all(version: &ChainwebVersion) -> impl Iterator<Item = Self> + '_ {
    std::iter::once(Self::Cut).chain(version.graph.chains().map(Self::Mempool))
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

/// A page of `GET <network>/peer`: `{"limit": <items>, "items": [...],
/// "next": "inclusive:<index>" | null}`.
#[must_use]
pub fn peer_page_json(items: &[PeerInfo], next: Option<usize>) -> String {
  let mut out = String::from("{\"limit\":");
  out.push_str(&items.len().to_string());
  out.push_str(",\"items\":");
  array(&mut out, items, |out, p| p.write_json(out));
  out.push_str(",\"next\":");
  match next {
    Some(n) => string(&mut out, &format!("inclusive:{n}")),
    None => out.push_str("null"),
  }
  out.push('}');
  out
}

/// Where a page of peers starts, `inclusive:<index>` or
/// `exclusive:<index>` into the network's listing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerCursor {
  Inclusive(usize),
  Exclusive(usize),
}

impl PeerCursor {
  /// # Errors
  ///
  /// Chainweb's text for a cursor it cannot read.
  pub fn parse(text: &str) -> Result<Self, String> {
    let Some((kind, index)) = text.split_once(':') else {
      return Err(format!("missing ':' in next item: \"{text}\"."));
    };
    let index = index
      .parse()
      .map_err(|_| format!("unrecognized next item: \"{text}\"."))?;
    match kind {
      "inclusive" => Ok(Self::Inclusive(index)),
      "exclusive" => Ok(Self::Exclusive(index)),
      _ => Err(format!("unrecognized next item: \"{text}\".")),
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerEntry {
  pub info: PeerInfo,
  /// Failures since the last success.
  pub failures: u32,
  /// When the peer last answered, in microseconds since the POSIX epoch.
  pub last_success: Option<i64>,
  pub networks: BTreeSet<NetworkId>,
  /// A peer the node was configured with, never pruned.
  pub sticky: bool,
  /// Sessions open with it, on any network.
  pub active_sessions: u32,
}

#[derive(Clone, Debug)]
pub struct PeerDb {
  entries: Vec<PeerEntry>,
  /// Where the next pick starts among equally good peers, so that work
  /// spreads over them.
  turn: usize,
  /// The node itself, never an entry.
  local: Option<PeerInfo>,
  max: usize,
}

impl Default for PeerDb {
  fn default() -> Self {
    Self {
      entries: Vec::new(),
      turn: 0,
      local: None,
      max: MAX_PEERS,
    }
  }
}

impl PeerDb {
  /// The version's bootstrap peers.
  #[must_use]
  pub fn bootstrap(version: &ChainwebVersion) -> Self {
    let peers = version.bootstrap_peers.iter().filter_map(|a| HostAddress::parse(a));
    Self::of(version, peers.map(|address| PeerInfo { id: None, address }))
  }

  /// A database of exactly these peers, sticky and known on every network
  /// of `version`.
  #[must_use]
  pub fn of(version: &ChainwebVersion, peers: impl IntoIterator<Item = PeerInfo>) -> Self {
    let networks: BTreeSet<NetworkId> = NetworkId::all(version).collect();
    let mut db = Self::default();
    for info in peers {
      if db.get(&info.address).is_none() {
        db.entries.push(PeerEntry {
          info,
          failures: 0,
          last_success: None,
          networks: networks.clone(),
          sticky: true,
          active_sessions: 0,
        });
      }
    }
    db
  }

  /// Bounds how many peers the database grows to.
  #[must_use]
  pub fn with_max(mut self, max: usize) -> Self {
    self.max = max;
    self
  }

  /// The node itself: its entry goes, and it is never added.
  pub fn set_local(&mut self, info: PeerInfo) {
    self.entries.retain(|e| e.info.address != info.address);
    self.local = Some(info);
  }

  #[must_use]
  pub fn local(&self) -> Option<&PeerInfo> {
    self.local.as_ref()
  }

  fn is_local(&self, address: &HostAddress) -> bool {
    self.local.as_ref().is_some_and(|l| l.address == *address)
  }

  #[must_use]
  pub fn entries(&self) -> &[PeerEntry] {
    &self.entries
  }

  #[must_use]
  pub fn get(&self, address: &HostAddress) -> Option<&PeerEntry> {
    self.entries.iter().find(|e| e.info.address == *address)
  }

  /// The peers of a listing worth checking and adding: neither known nor
  /// the node itself, at most [`NEW_PEERS_PER_PAGE`].
  #[must_use]
  pub fn candidates(&self, listed: impl IntoIterator<Item = PeerInfo>) -> Vec<PeerInfo> {
    let local_id = self.local.as_ref().and_then(|l| l.id);
    listed
      .into_iter()
      .filter(|p| self.get(&p.address).is_none() && !self.is_local(&p.address))
      .filter(|p| local_id.is_none() || p.id != local_id)
      .take(NEW_PEERS_PER_PAGE)
      .collect()
  }

  /// Adds a peer learnt on `network` at `now`, as `peerDbInsert` does. A
  /// known address with the same id, or without one before, gains the
  /// network and loses its stickiness; one that now presents another id is
  /// replaced. A new peer is added while the database is below its bound.
  /// Whether the peer is in the database afterwards.
  pub fn insert(&mut self, network: NetworkId, info: PeerInfo, now: i64) -> bool {
    if self.is_local(&info.address) {
      return false;
    }
    let fresh = PeerEntry {
      networks: BTreeSet::from([network]),
      last_success: Some(now),
      failures: 0,
      sticky: false,
      active_sessions: 0,
      info,
    };
    let len = self.entries.len();
    match self.entries.iter_mut().find(|e| e.info.address == fresh.info.address) {
      Some(e) if e.info.id.is_some() && e.info.id != fresh.info.id => {
        *e = PeerEntry {
          active_sessions: e.active_sessions,
          ..fresh
        };
      },
      Some(e) => {
        e.last_success = e.last_success.max(fresh.last_success);
        e.networks.insert(network);
        e.sticky = false;
      },
      None if len < self.max => self.entries.push(fresh),
      None => return false,
    }
    true
  }

  pub fn succeeded(&mut self, address: &HostAddress, now: i64) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.failures = 0;
      e.last_success = Some(now);
    }
  }

  pub fn failed(&mut self, address: &HostAddress) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.failures = e.failures.saturating_add(1);
    }
  }

  /// Forgets a peer that is not sticky, as for one presenting a
  /// certificate other than its id's.
  pub fn remove(&mut self, address: &HostAddress) {
    self.entries.retain(|e| e.sticky || e.info.address != *address);
  }

  /// Drops the peers that keep failing and have not answered for twelve
  /// hours, sticky peers excepted; the addresses dropped.
  pub fn prune(&mut self, now: i64) -> Vec<HostAddress> {
    let cutoff = now.saturating_sub(PRUNE_AGE);
    let mut dropped = Vec::new();
    self.entries.retain(|e| {
      let stale = !e.sticky && e.failures > PRUNE_FAILURES && e.last_success.is_none_or(|t| t < cutoff);
      if stale {
        dropped.push(e.info.address.clone());
      }
      !stale
    });
    dropped
  }

  /// A session with the peer at `address` started, on any network.
  pub fn session_started(&mut self, address: &HostAddress) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.active_sessions = e.active_sessions.saturating_add(1);
    }
  }

  /// A session with the peer at `address` ended.
  pub fn session_ended(&mut self, address: &HostAddress) {
    if let Some(e) = self.entries.iter_mut().find(|e| e.info.address == *address) {
      e.active_sessions = e.active_sessions.saturating_sub(1);
    }
  }

  /// The peer a new session on `network` goes to, as `P2P.Node`'s
  /// `findNextPeer` samples it: among the peers on the network with no
  /// session on it yet (`in_session`), those with a session on another
  /// network and at most one failure come first, then the rest by their
  /// failures, fewest first. A category is drawn geometrically, the first
  /// 19 times in 20, then each next one with the same odds, never past the
  /// last non-empty one, and a peer at random within it. `draw` gives
  /// random numbers.
  pub fn next_peer(
    &self,
    network: NetworkId,
    in_session: &BTreeSet<HostAddress>,
    draw: &mut dyn FnMut() -> u64,
  ) -> Option<PeerInfo> {
    let mut candidates: Vec<&PeerEntry> = self
      .entries
      .iter()
      .filter(|e| e.networks.contains(&network) && !in_session.contains(&e.info.address))
      .filter(|e| !self.is_local(&e.info.address))
      .collect();
    candidates.sort_by_key(|e| e.failures);
    let (shared, rest): (Vec<&PeerEntry>, Vec<&PeerEntry>) = candidates
      .into_iter()
      .partition(|e| e.active_sessions > 0 && e.failures <= 1);
    let mut groups: Vec<Vec<&PeerEntry>> = vec![shared];
    for e in rest {
      let same = groups.len() > 1
        && groups
          .last()
          .and_then(|g| g.first())
          .is_some_and(|f| f.failures == e.failures);
      match groups.last_mut() {
        Some(g) if same => g.push(e),
        _ => groups.push(vec![e]),
      }
    }
    let mut n = 0;
    while draw().is_multiple_of(20) {
      n += 1;
    }
    let from = n.min(groups.len() - 1);
    let group = groups[from..].iter().find(|g| !g.is_empty())?;
    let n = u64::try_from(group.len()).unwrap_or(u64::MAX);
    let i = usize::try_from(draw() % n).unwrap_or(0);
    Some(group[i].info.clone())
  }

  /// Up to `n` peers on `network` to ask next: the fewest failures first,
  /// taking turns among peers that failed as often.
  pub fn pick(&mut self, network: NetworkId, n: usize) -> Vec<PeerInfo> {
    let on: Vec<&PeerEntry> = self.entries.iter().filter(|e| e.networks.contains(&network)).collect();
    let len = on.len();
    if len == 0 {
      return Vec::new();
    }
    let start = self.turn % len;
    self.turn = self.turn.wrapping_add(1);
    let mut order: Vec<&PeerEntry> = on[start..].iter().chain(&on[..start]).copied().collect();
    order.sort_by_key(|e| e.failures);
    order.into_iter().take(n).map(|e| e.info.clone()).collect()
  }

  /// `GET <network>/peer`: the peers on `network` whose last contact
  /// succeeded, from `next`, at most `limit` ([`PEER_PAGE_LIMIT`] by
  /// default, never above [`MAX_PEER_PAGE_LIMIT`]), and the index the next
  /// page starts at.
  #[must_use]
  pub fn page(
    &self,
    network: NetworkId,
    limit: Option<usize>,
    next: Option<PeerCursor>,
  ) -> (Vec<PeerInfo>, Option<usize>) {
    let listed = self
      .entries
      .iter()
      .filter(|e| e.networks.contains(&network) && e.failures == 0)
      .map(|e| e.info.clone())
      .enumerate();
    let from = match next {
      None => 0,
      Some(PeerCursor::Inclusive(i)) => i,
      Some(PeerCursor::Exclusive(i)) => i.saturating_add(1),
    };
    let limit = limit.unwrap_or(PEER_PAGE_LIMIT).min(MAX_PEER_PAGE_LIMIT);
    let mut rest = listed.skip_while(|(i, _)| *i < from);
    let items: Vec<PeerInfo> = rest.by_ref().take(limit).map(|(_, p)| p).collect();
    (items, rest.next().map(|(i, _)| i))
  }

  /// The database as it is written to disk.
  #[must_use]
  pub fn to_json(&self) -> String {
    let mut out = String::from("{\"peers\":");
    array(&mut out, &self.entries, |out, e| {
      out.push_str("{\"info\":");
      e.info.write_json(out);
      out.push_str(",\"failures\":");
      out.push_str(&e.failures.to_string());
      out.push_str(",\"lastSuccess\":");
      match e.last_success {
        Some(t) => out.push_str(&t.to_string()),
        None => out.push_str("null"),
      }
      out.push_str(",\"networks\":");
      array(out, &e.networks, |out, n| string(out, &n.path()));
      out.push('}');
    });
    out.push('}');
    out
  }

  /// Adds the peers [`PeerDb::to_json`] wrote that the database does not
  /// have, as discovered peers: whether a peer is sticky is the operator's
  /// configuration of this run. The number added.
  ///
  /// # Errors
  ///
  /// Text that is not a written database.
  pub fn restore(&mut self, text: &str) -> Result<usize, String> {
    let malformed = || "not a peer database".to_owned();
    let json = Json::parse(text).ok_or_else(malformed)?;
    let mut added = 0;
    for e in json.get("peers").and_then(Json::as_array).ok_or_else(malformed)? {
      let info = e.get("info").and_then(PeerInfo::from_json).ok_or_else(malformed)?;
      let number = |key: &str| match e.get(key) {
        Some(Json::Number(n)) => n.parse::<i64>().ok(),
        _ => None,
      };
      let networks = e
        .get("networks")
        .and_then(Json::as_array)
        .ok_or_else(malformed)?
        .iter()
        .map(|n| n.as_str().and_then(NetworkId::parse))
        .collect::<Option<BTreeSet<_>>>()
        .ok_or_else(malformed)?;
      let failures = number("failures")
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(malformed)?;
      if self.get(&info.address).is_some() || self.is_local(&info.address) || self.entries.len() >= self.max {
        continue;
      }
      self.entries.push(PeerEntry {
        info,
        failures,
        last_success: number("lastSuccess"),
        networks,
        sticky: false,
        active_sessions: 0,
      });
      added += 1;
    }
    Ok(added)
  }
}

/// The peer database as the node's threads share it: the follower, the P2P
/// server, cut gossip and mempool sync.
#[derive(Clone, Debug, Default)]
pub struct Peers(Arc<Mutex<PeerDb>>);

impl Peers {
  #[must_use]
  pub fn new(db: PeerDb) -> Self {
    Self(Arc::new(Mutex::new(db)))
  }

  /// The database, held until the guard drops. A thread that panicked
  /// while holding it left it consistent: every change is one assignment.
  pub fn lock(&self) -> MutexGuard<'_, PeerDb> {
    self.0.lock().unwrap_or_else(PoisonError::into_inner)
  }
}

impl From<PeerDb> for Peers {
  fn from(db: PeerDb) -> Self {
    Self::new(db)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const PAGE: &str = r#"{"limit":3,"items":[{"id":"8eal2DlRznrCx3OBtDavkdUBxnnZ_NkrG0DrwVq6Fyg","address":{"hostname":"198.51.100.29","port":8443}},{"id":null,"address":{"hostname":"pl-1.chainweb-community.org","port":443}},{"id":"SCtJvfEZERlpWJCGF8H8t4gLtMbhaUvAoDATCei82x0","address":{"hostname":"203.0.113.10","port":1789}}],"next":null}"#;

  #[test]
  fn reads_a_page_of_peers() {
    let peers = parse_peer_page(PAGE).expect("a page");
    assert_eq!(peers.len(), 3);
    assert_eq!(
      peers[0].to_string(),
      "8eal2DlRznrCx3OBtDavkdUBxnnZ_NkrG0DrwVq6Fyg@198.51.100.29:8443"
    );
    assert_eq!(peers[1].id, None);
    assert_eq!(peers[1].address.url(), "https://pl-1.chainweb-community.org:443");
    assert_eq!(
      parse_peer_page(r#"{"items":[{"id":"short","address":{"hostname":"a","port":1}}]}"#),
      None
    );
  }

  const HOUR: i64 = 60 * 60 * 1_000_000;

  #[test]
  fn the_database_starts_from_the_bootstrap_peers_and_keeps_them() {
    let v = ChainwebVersion::mainnet01();
    let mut db = PeerDb::bootstrap(&v);
    assert_eq!(db.entries().len(), v.bootstrap_peers.len());
    assert!(db.entries().iter().all(|e| e.sticky && e.info.id.is_none()));
    assert!(db.entries().iter().all(|e| e.networks.len() == 21));
    let candidates = db.candidates(parse_peer_page(PAGE).expect("a page"));
    // pl-1 is a bootstrap peer already.
    assert_eq!(candidates.len(), 2);
    for c in candidates {
      assert!(db.insert(NetworkId::Cut, c, 0));
    }
    let bootstrap = db.entries()[0].info.address.clone();
    let discovered = HostAddress::parse("198.51.100.29:8443").expect("an address");
    for _ in 0..=PRUNE_FAILURES {
      db.failed(&bootstrap);
      db.failed(&discovered);
    }
    // Failing only lowers a peer's priority until it has not answered for
    // twelve hours.
    assert_eq!(db.prune(11 * HOUR), Vec::<HostAddress>::new());
    assert_eq!(db.prune(13 * HOUR), vec![discovered.clone()]);
    assert!(db.get(&bootstrap).is_some());
    // The failing peer comes last, and a peer learnt on the cut network is
    // not asked for a mempool.
    let on_cut = db.pick(NetworkId::Cut, usize::MAX);
    assert_eq!(on_cut.len(), v.bootstrap_peers.len() + 1);
    assert_eq!(on_cut.last().map(|p| &p.address), Some(&bootstrap));
    let on_mempool = db.pick(NetworkId::Mempool(ChainId(3)), usize::MAX);
    assert_eq!(on_mempool.len(), v.bootstrap_peers.len());
    db.succeeded(&bootstrap, 14 * HOUR);
    assert_eq!(db.get(&bootstrap).map(|e| e.failures), Some(0));
  }

  #[test]
  fn an_announced_peer_joins_the_network_it_was_announced_on() {
    let v = ChainwebVersion::development();
    let known = PeerInfo::parse("a.example.com:1789").expect("a peer");
    let mut db = PeerDb::of(&v, [known.clone()]).with_max(2);
    let id = PeerId([7; 32]);
    let me = PeerInfo::parse(&format!("{id}@me.example.com:1789")).expect("a peer");
    db.set_local(me.clone());
    assert!(!db.insert(NetworkId::Cut, me.clone(), 0));
    assert_eq!(db.candidates([me]), Vec::<PeerInfo>::new());
    // A known address announcing itself merges into its entry, which keeps
    // its info and loses its stickiness, as Chainweb's merge of entries
    // does.
    let with_id = PeerInfo {
      id: Some(PeerId([1; 32])),
      address: known.address.clone(),
    };
    assert!(db.insert(NetworkId::Mempool(ChainId(0)), with_id.clone(), 5));
    let entry = db.get(&known.address).expect("known");
    assert!(!entry.sticky && entry.info.id.is_none() && entry.last_success == Some(5));
    // Once it has an id, another id replaces the entry.
    db.remove(&known.address);
    assert!(db.insert(NetworkId::Cut, with_id.clone(), 6));
    let other = PeerInfo {
      id: Some(PeerId([2; 32])),
      address: known.address.clone(),
    };
    assert!(db.insert(NetworkId::Cut, other.clone(), 7));
    assert_eq!(db.get(&known.address).map(|e| &e.info), Some(&other));
    assert!(db.insert(NetworkId::Cut, PeerInfo::parse("b.example.com:1").expect("a peer"), 8));
    assert!(!db.insert(NetworkId::Cut, PeerInfo::parse("c.example.com:1").expect("a peer"), 9));
  }

  #[test]
  fn pages_list_the_peers_that_answered() {
    let v = ChainwebVersion::development();
    let peers: Vec<PeerInfo> = (0..5)
      .map(|i| PeerInfo::parse(&format!("p{i}.example.com:1789")).expect("a peer"))
      .collect();
    let mut db = PeerDb::of(&v, peers.clone());
    db.failed(&peers[1].address);
    let (page, next) = db.page(NetworkId::Cut, Some(2), None);
    assert_eq!((page, next), (vec![peers[0].clone(), peers[2].clone()], Some(2)));
    let (page, next) = db.page(NetworkId::Cut, Some(2), Some(PeerCursor::Inclusive(2)));
    assert_eq!((page, next), (vec![peers[3].clone(), peers[4].clone()], None));
    let (page, _) = db.page(NetworkId::Cut, None, Some(PeerCursor::Exclusive(2)));
    assert_eq!(page, vec![peers[4].clone()]);
    assert_eq!(
      peer_page_json(&peers[..1], Some(1)),
      r#"{"limit":1,"items":[{"id":null,"address":{"hostname":"p0.example.com","port":1789}}],"next":"inclusive:1"}"#
    );
    assert_eq!(
      PeerCursor::parse("inclusive"),
      Err("missing ':' in next item: \"inclusive\".".to_owned())
    );
  }

  #[test]
  fn the_database_is_written_and_read_back() {
    let v = ChainwebVersion::development();
    let mut db = PeerDb::of(&v, [PeerInfo::parse("a.example.com:1789").expect("a peer")]);
    let found = PeerInfo::parse("SCtJvfEZERlpWJCGF8H8t4gLtMbhaUvAoDATCei82x0@203.0.113.10:1789").expect("a peer");
    db.insert(NetworkId::Mempool(ChainId(4)), found.clone(), 42);
    db.failed(&found.address);
    let text = db.to_json();
    let mut again = PeerDb::of(&v, [PeerInfo::parse("a.example.com:1789").expect("a peer")]);
    assert_eq!(again.restore(&text), Ok(1));
    let restored = again.get(&found.address).expect("restored");
    assert_eq!(
      (restored.failures, restored.last_success, restored.sticky),
      (1, Some(42), false)
    );
    assert_eq!(restored.networks, BTreeSet::from([NetworkId::Mempool(ChainId(4))]));
    assert!(again.restore("[]").is_err());
  }

  #[test]
  fn reserved_addresses_are_chainwebs() {
    for (host, reserved) in [
      ("localhost", true),
      ("sub.localhost", true),
      ("127.0.0.1", true),
      ("10.1.2.3", true),
      ("172.31.0.1", true),
      ("172.32.0.1", false),
      ("192.169.1.1", true),
      ("8.8.8.8", false),
      ("::", true),
      ("::1", true),
      ("fc00::1", true),
      ("fe80::1", true),
      ("ff02::1", true),
      ("2001:db8::1", true),
      ("::ffff:127.0.0.1", true),
      ("::ffff:169.254.169.254", true),
      ("2606:4700:4700::1111", false),
      ("node.example.com", false),
    ] {
      let address = HostAddress {
        hostname: host.to_owned(),
        port: 1,
      };
      assert_eq!(address.is_reserved(), reserved, "{host}");
    }
  }

  #[test]
  fn host_validation_rejects_url_injection_and_port_zero() {
    for bad in [
      "evil.com/path:1789",
      "user@example.com:1789",
      "evil.com?q=1:1789",
      "evil.com#frag:1789",
      "evil.com:0",
      ".leading.dot:1789",
      "-leading.dash:1789",
      ":1789",
    ] {
      assert!(HostAddress::parse(bad).is_none(), "expected rejection for {bad}");
    }
    let bad_json = r#"{"id":null,"address":{"hostname":"evil.com/ssrf#","port":1789}}"#;
    assert!(PeerInfo::parse_json(bad_json).is_none());
    let port_zero_json = r#"{"id":null,"address":{"hostname":"node.example.com","port":0}}"#;
    assert!(PeerInfo::parse_json(port_zero_json).is_none());
    let long_host = format!("{}:1789", "a".repeat(254));
    assert!(HostAddress::parse(&long_host).is_none());
  }

  /// A draw that answers `values` in turn, then zeros.
  fn draws(values: &[u64]) -> impl FnMut() -> u64 + '_ {
    let mut i = 0;
    move || {
      let v = values.get(i).copied().unwrap_or(0);
      i += 1;
      v
    }
  }

  #[test]
  fn a_new_session_prefers_peers_in_session_elsewhere_then_by_failures() {
    let v = ChainwebVersion::development();
    let infos: Vec<PeerInfo> = (0..5)
      .map(|i| PeerInfo::parse(&format!("p{i}.example.com:1789")).expect("a peer"))
      .collect();
    let mut db = PeerDb::of(&v, infos.clone());
    let me = PeerInfo::parse("me.example.com:1789").expect("a peer");
    db.set_local(me);
    // p0 has a session on another network; p1 too but failed twice; p2
    // failed once, p3 twice, p4 never.
    db.session_started(&infos[0].address);
    db.session_started(&infos[1].address);
    for (i, n) in [(1, 2), (2, 1), (3, 2)] {
      for _ in 0..n {
        db.failed(&infos[i].address);
      }
    }
    let none = BTreeSet::new();
    let pick = |db: &PeerDb, values: &[u64], busy: &BTreeSet<HostAddress>| {
      db.next_peer(NetworkId::Cut, busy, &mut draws(values))
        .map(|p| p.address.hostname)
    };
    // 19 times in 20 the first category: the peer already in session.
    assert_eq!(pick(&db, &[1, 0], &none).as_deref(), Some("p0.example.com"));
    // Once past it, the peers with the fewest failures, at random.
    assert_eq!(pick(&db, &[0, 1, 0], &none).as_deref(), Some("p4.example.com"));
    // Twice past it, the peers that failed once.
    assert_eq!(pick(&db, &[0, 0, 1, 0], &none).as_deref(), Some("p2.example.com"));
    // Never past the last category.
    let last = pick(&db, &[0, 0, 0, 0, 0, 0, 1, 1], &none);
    assert!(
      matches!(last.as_deref(), Some("p1.example.com" | "p3.example.com")),
      "{last:?}"
    );
    // A peer this network has a session with is not picked again.
    let busy = BTreeSet::from([infos[0].address.clone()]);
    assert_eq!(pick(&db, &[1, 0], &busy).as_deref(), Some("p4.example.com"));
    db.session_ended(&infos[0].address);
    assert_eq!(db.get(&infos[0].address).map(|e| e.active_sessions), Some(0));
    let all: BTreeSet<HostAddress> = infos.iter().map(|i| i.address.clone()).collect();
    assert_eq!(pick(&db, &[1, 0], &all), None);
  }

  #[test]
  fn picks_take_turns() {
    let mut db = PeerDb::bootstrap(&ChainwebVersion::mainnet01());
    let first = db.pick(NetworkId::Cut, 1);
    let second = db.pick(NetworkId::Cut, 1);
    assert_ne!(first, second);
  }
}

//! Getting blocks from other nodes. A [`BlockSource`] pages a chain's
//! blocks (header and payload with outputs) in height order, and a
//! [`BlockStream`] turns one into a checked chain of blocks for replay or
//! catch-up to validate. [`NodeApi`] is a node's REST API, the same API
//! Chainweb's peers sync through, paced by what the node's responses say
//! about its rate limit, and the Pact API (`send`, `local`, `poll`)
//! deploys and one-off requests use; [`RestSource`] reads blocks through
//! it.
//!
//! Peers: the database of the peers a node knows, seeded from its version's
//! bootstrap peers ([`PeerDb`]), the TLS Chainweb's P2P network verifies
//! peers with and serves its API over ([`tls`], [`Identity`]), and a peer's
//! P2P API as a node uses it ([`Peer`], [`Dial`], [`sync_peers`]).

mod certificate;
mod cut;
mod p2p;
mod pacer;
mod pact;
mod peer;
mod recorded;
mod rest;
mod stream;
pub mod tls;

pub use certificate::Identity;
pub use cut::CutHashes;
pub use p2p::{CHAINWEB_P2P_RATE, Dial, Http, Https, Peer, detect_host, sync_peers};
pub use pacer::{Observed, Pacer};
pub use peer::{
  HostAddress, MAX_PEER_PAGE_LIMIT, MAX_PEERS, NEW_PEERS_PER_PAGE, NetworkId, PEER_PAGE_LIMIT, PeerCursor, PeerDb,
  PeerEntry, PeerId, PeerInfo, Peers, parse_peer_page, peer_page_json,
};
pub use recorded::Recorded;
pub use rest::{Method, NodeApi, PAGE_LIMIT, Requests, RestError, RestSource, parse_header_page, parse_payload_batch};
pub use stream::{BlockSource, BlockStream, SourcedBlock, StreamError};

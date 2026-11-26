//! Getting blocks from other nodes. A [`BlockSource`] pages a chain's
//! blocks (header and payload with outputs) in height order, and a
//! [`BlockStream`] turns one into a checked chain of blocks for replay or
//! catch-up to validate. [`NodeApi`] is a node's REST API, the same API
//! Chainweb's peers sync through, paced by what the node's responses say
//! about its rate limit; [`RestSource`] reads blocks through it.
//!
//! Peers: the database of the peers a node knows, seeded from its version's
//! bootstrap peers ([`PeerDb`]), the TLS Chainweb's P2P network verifies
//! peers with ([`tls`]), and a peer's P2P API as a following node uses it
//! ([`Peer`], [`Dial`]).

mod cut;
mod p2p;
mod pacer;
mod peer;
mod recorded;
mod rest;
mod stream;
pub mod tls;

pub use cut::CutHashes;
pub use p2p::{CHAINWEB_P2P_RATE, Dial, Http, Https, Peer};
pub use pacer::{Observed, Pacer};
pub use peer::{HostAddress, MAX_PEERS, NEW_PEERS_PER_PAGE, PeerDb, PeerEntry, PeerId, PeerInfo, parse_peer_page};
pub use recorded::Recorded;
pub use rest::{NodeApi, PAGE_LIMIT, Requests, RestError, RestSource, parse_header_page, parse_payload_batch};
pub use stream::{BlockSource, BlockStream, SourcedBlock, StreamError};

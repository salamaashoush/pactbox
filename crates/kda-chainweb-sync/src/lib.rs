//! Getting blocks from other nodes. A [`BlockSource`] pages a chain's
//! blocks (header and payload with outputs) in height order, and a
//! [`BlockStream`] turns one into a checked chain of blocks for replay or
//! catch-up to validate. [`NodeApi`] is a node's REST API, the same API
//! Chainweb's peers sync through, paced by what the node's responses say
//! about its rate limit, and the Pact API (`send`, `local`, `poll`)
//! deploys and one-off requests use; [`RestSource`] reads blocks through
//! it. Each request is a [`Call`], a state machine without I/O over the
//! URLs [`Route`] builds, which `NodeApi` drives with ureq and a browser
//! with `fetch`; the `native` feature (on by default) holds `NodeApi`,
//! peers, P2P and TLS, so the rest builds for `wasm32-unknown-unknown`.
//!
//! Peers: the database of the peers a node knows, seeded from its version's
//! bootstrap peers ([`PeerDb`]), the TLS Chainweb's P2P network verifies
//! peers with and serves its API over ([`tls`], [`Identity`]), and a peer's
//! P2P API as a node uses it ([`Peer`], [`Dial`], [`sync_peers`]).

mod call;
#[cfg(feature = "native")]
mod certificate;
#[cfg(feature = "native")]
mod cut;
#[cfg(feature = "native")]
mod p2p;
mod pacer;
#[cfg(feature = "native")]
mod pact;
#[cfg(feature = "native")]
mod peer;
mod poll;
mod recorded;
#[cfg(feature = "native")]
mod rest;
mod route;
mod stream;
#[cfg(feature = "native")]
pub mod tls;

pub use call::{Call, Fetch, Method, Requests, RestError, Step};
#[cfg(feature = "native")]
pub use certificate::Identity;
#[cfg(feature = "native")]
pub use cut::CutHashes;
#[cfg(feature = "native")]
pub use p2p::{CHAINWEB_P2P_RATE, Dial, Http, Https, Peer, detect_host, sync_peers};
pub use pacer::{Observed, Pacer};
#[cfg(feature = "native")]
pub use pacer::{monotonic_ms, unix_seconds};
#[cfg(feature = "native")]
pub use peer::{
  HostAddress, MAX_PEER_PAGE_LIMIT, MAX_PEERS, NEW_PEERS_PER_PAGE, NetworkId, PEER_PAGE_LIMIT, PeerCursor, PeerDb,
  PeerEntry, PeerId, PeerInfo, Peers, parse_peer_page, peer_page_json,
};
pub use poll::PollSchedule;
pub use recorded::Recorded;
#[cfg(feature = "native")]
pub use rest::{NodeApi, PAGE_LIMIT, RestSource, parse_header_page, parse_payload_batch};
pub use route::{Route, api_url, info_url};
pub use stream::{BlockSource, BlockStream, SourcedBlock, StreamError};

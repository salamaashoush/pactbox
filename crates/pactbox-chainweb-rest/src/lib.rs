//! Chainweb's service API, once, over a [`Backend`]: a node, or the
//! in-process network of chains `pact server --chains` serves. The routes
//! ([`router`]) carry Chainweb's paths, bodies, status codes and error
//! texts; the backend answers for its chains, Pact services and mempools.
//! A node also serves Chainweb's P2P API ([`p2p`]) over the same backend,
//! through the same cut, header and payload handlers, over TLS and within
//! Chainweb's rate limits ([`Throttles`]).
//!
//! The servant semantics both this API and the single-chain `pact -s`
//! server share live here too: content negotiation ([`media`]), the CORS
//! policy, the access log ([`AccessLog`]) and the response helpers
//! ([`http`]).

mod backend;
mod cors;
pub mod headers;
pub mod http;
mod log;
pub mod media;
pub mod p2p;
mod proofs;
mod providers;
mod routes;
mod throttle;
mod updates;

pub use backend::{Backend, EventProofError, Internal, Refused, SpvFailure};
pub use log::AccessLog;
pub use routes::{Service, router};
pub use throttle::Throttles;

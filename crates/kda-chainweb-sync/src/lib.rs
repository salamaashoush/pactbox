//! Getting blocks from other nodes. A [`BlockSource`] pages a chain's
//! blocks (header and payload with outputs) in height order, and a
//! [`BlockStream`] turns one into a checked chain of blocks for replay or
//! catch-up to validate. [`RestSource`] reads them from a node's REST API,
//! the same API Chainweb's peers sync through, paced by what the node's
//! responses say about its rate limit.

mod pacer;
mod rest;
mod stream;

pub use pacer::{Observed, Pacer};
pub use rest::{PAGE_LIMIT, RestError, RestSource, parse_cut, parse_header_page, parse_payload_batch};
pub use stream::{BlockSource, BlockStream, SourcedBlock, StreamError};

//! A native indexer: an index of the canonical chain in SQLite, filled by
//! one writer from a [`Source`] (a host's backend in process, or a node's
//! REST API), and the queries explorers, wallets and dapps ask of it.
//!
//! Every row except the cached balances is derived from headers and
//! payloads with outputs, so an index can be dropped and rebuilt from any
//! node, and two indexes of the same chain hold the same rows. Orphans
//! are not kept: a reorganisation deletes above the fork point.

pub mod account;
mod decode;
pub mod explorer;
mod filter;
pub mod graphql;
mod index;
mod ingest;
pub mod metrics;
pub mod query;
mod read;
pub mod rest;
mod schema;
mod source;
pub mod supply;
pub mod ui;

pub use decode::DecodeError;
pub use filter::{FilterError, ParamsFilter};
pub use index::{ChainRow, IndexError};
pub use ingest::{Config, Indexed, Indexer, Writer};
pub use metrics::{ChainProgress, Metrics, Snapshot};
pub use read::{DEFAULT_PAGE, Key, MAX_PAGE, Page, Reader, Window};
pub use schema::SCHEMA;
pub use source::{
  BackendLink, BackendSource, BackendTask, ChainState, Heads, RemoteSource, RemoteState, Source, SourceError,
  backend_link, read_options,
};

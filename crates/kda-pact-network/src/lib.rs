//! A local Chainweb for developing and testing Pact: a network of chains,
//! each with its own Pact database, block height and time, sealing blocks
//! whose headers braid the chains together as Chainweb's do; and
//! cross-chain defpacts redeemed with Chainweb's own SPV proofs.
//!
//! A [`Network`] runs commands on a chain ([`Network::send`] for a [`Tx`]
//! whose signatures it trusts, [`Network::submit`] for a signed command)
//! with the chain data of the block being built, and seals blocks on every
//! chain at once ([`Network::mine`]). [`Network::spv_proof`] is Chainweb's
//! `/spv`: a transaction output proof from a command's result up through
//! its block and across adjacent headers to the target chain, encoded as
//! Chainweb encodes it. Each chain verifies such proofs for `verify-spv`
//! and for continuations, as Chainweb's Pact 5 SPV support does, against
//! its own header history.
//!
//! The Merkle trees, headers, payloads and proofs here are Chainweb's
//! formats byte for byte (a header hashes to the hash mainnet gave it), so
//! they can serve a Chainweb node later.

mod chain;
pub mod genesis;
pub mod graph;
pub mod header;
pub mod merkle;
mod network;
mod output;
pub mod payload;
pub mod spv;
mod tx;
pub mod version;

pub use chain::{Block, Chain, ChainSpv, ExecSettings};
pub use genesis::{Account, Genesis, GenesisTx};
pub use graph::{ChainGraph, ChainId};
pub use network::{Backend, Mining, Network, NetworkConfig, NetworkError};
pub use spv::{OutputProof, ProofError};
pub use tx::{Tx, cap};
pub use version::ChainwebVersion;

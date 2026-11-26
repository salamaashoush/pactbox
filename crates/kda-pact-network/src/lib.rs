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
//! With Chainweb's settings a command runs as Chainweb's `applyCmd` runs
//! it (gas bought and redeemed through `coin`, verifier plugins, a
//! coinbase opening each block), and [`Network::submit_batch`] and
//! [`Network::local`] check commands as its mempool and `/local` do.
//!
//! The Merkle trees, headers, payloads and proofs here are Chainweb's
//! formats byte for byte (a header hashes to the hash mainnet gave it), so
//! they can serve a Chainweb node later.

mod apply;
mod chain;
pub mod genesis;
pub mod graph;
pub mod header;
pub mod merkle;
pub mod miner;
mod network;
mod output;
pub mod payload;
pub mod rest;
pub mod spv;
mod tx;
pub mod validate;
mod verifier;
pub mod version;

pub use apply::GasPurchaseFailure;
pub use chain::{Block, Chain, ChainSpv, ExecSettings, Fees};
pub use genesis::{Account, GenesisTx};
pub use graph::{ChainGraph, ChainId};
pub use miner::Miner;
pub use network::{Backend, BlockTime, LocalOptions, LocalResult, Mining, Network, NetworkConfig, NetworkError};
pub use spv::{OutputProof, ProofError};
pub use tx::{Tx, cap};
pub use validate::{InsertError, Limits};
pub use version::{ChainwebVersion, Fork, ForkHeight, Forks, OnChains};

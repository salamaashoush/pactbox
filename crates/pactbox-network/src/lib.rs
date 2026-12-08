//! A local Chainweb for developing and testing Pact: a network of chains,
//! each with its own Pact database, block height and time, sealing blocks
//! whose headers braid the chains together as Chainweb's do; and
//! cross-chain defpacts redeemed with Chainweb's own SPV proofs.
//!
//! A [`Network`] runs commands on a chain ([`Network::send`] for a [`Tx`]
//! whose signatures it trusts, [`Network::submit`] for a signed command)
//! with the chain data of the block being built, and seals blocks on every
//! chain at once ([`Network::mine`]), when asked or as the mining schedule
//! Chainweb's development networks use decides ([`Mining::OnDemand`]). [`Network::spv_proof`] is Chainweb's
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
//! The network is built on the Chainweb crates: versions and chain graphs
//! (`pactbox-chainweb-version`), headers (`pactbox-chainweb-header`), payloads and
//! Merkle trees (`pactbox-chainweb-payload`), SPV (`pactbox-chainweb-spv`) and the
//! Pact service (`pactbox-chainweb-pact`), which runs every command, coinbase
//! and genesis transaction here. What is its own is the simulation: chains
//! that seal blocks together in one process, at a clock it controls, with
//! the mempool's checks; with the `rest` feature it is a backend of
//! Chainweb's service API.

mod chain;
pub mod genesis;
mod install;
mod lease;
mod network;
#[cfg(feature = "rest")]
mod rest;
mod snapshot;
mod tx;

pub use chain::{Block, Chain, ChainSnapshot, ChainSpv};
pub use genesis::{Account, GenesisTx};
pub use install::{LocalFile, LocalPackage, SeededAccount, prelude};
pub use lease::{Fork, Lease, Leased, Leases};
pub use network::{Backend, BlockTime, Mining, Network, NetworkConfig, NetworkError, NetworkSnapshot};
#[cfg(feature = "evm")]
pub use pactbox_chainweb_evm::{Address as EvmAddress, SimBlock, SimEvmChain, SpvEventError, XEventId};
pub use pactbox_chainweb_mempool::{InsertError, Limits, Rejected};
pub use pactbox_chainweb_pact::{ExecSettings, Fees, GasPurchaseFailure, LocalResult, Miner, MiningPolicy};
pub use pactbox_chainweb_spv::{OutputProof, ProofError};
pub use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion, ForkHeight, ProviderKind};
#[cfg(feature = "rest")]
pub use rest::NetworkBackend;
pub use snapshot::SnapshotId;
pub use tx::{Tx, cap};

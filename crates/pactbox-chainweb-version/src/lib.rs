//! What defines a Chainweb network: chain ids and the graphs that braid
//! the chains over time, the fork table, the upgrade schedule, difficulty
//! and genesis settings, and the rules that change with height. The
//! networks Chainweb runs (`development`, `mainnet01`, `testnet04`,
//! `testnet06`, `recap-development`) and the Chainweb Revolution branch's
//! (`evm-development`, `evm-testnet`) are defined here as data.
//!
//! This is the bottom of the Chainweb crates: it depends on nothing, does
//! no I/O and holds no payload bytes, so the browser build carries it.

mod chain;
mod fork;
mod graph;
pub mod hash_map;
mod version;
mod versions;

pub use chain::ChainId;
pub use fork::{Fork, ForkHeight, Forks, OnChains};
pub use graph::{ChainGraph, GraphError};
pub use version::{
  CLASSIC_SCHEMES, ChainwebVersion, Cheats, ED25519_SCHEMES, GasFeeQuirk, Genesis, HashTarget, InitialGasModel,
  MAX_TARGET, POST_QUANTUM_SCHEMES, ProviderKind, Rule, ScheduledUpgrade, Upgrade, UpgradeAt, VOTE_COUNTING_LENGTH,
  VOTE_STEP, max_target_div, revolution_network, target_from_hex,
};
pub use versions::{
  DEV_OPERATOR, DEVELOPMENT_TARGET, DevOperator, Faucet, Funding, SpvProofs, TESTNET06_FAUCET, XCHAIN_GAS_LIMIT,
  funding, service_api, spv_proofs, xchain_gas_station,
};

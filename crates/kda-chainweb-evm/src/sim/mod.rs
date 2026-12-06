//! Pure-Rust, wasm-capable in-memory EVM block executor and Ethereum JSON-RPC
//! subset for `kda-pact-network`, `pact devnet`, and the browser playground
//! (Decision D7).
//!
//! Built directly on `evm2`'s `EthBlockExecutor` (the same execution engine
//! `reth v2.11.0` runs) with Kadena's `0x420` SHA-512/256 precompile and
//! `alloy-trie` state roots, so simulated blocks match `kadena-reth` and
//! embedded `reth` field for field without linking `reth` or any C library.

mod chain;
mod rpc;
mod state;

pub use chain::{SimBlock, SimEvmChain, SimTxRecord};
pub use state::{SimAccount, SimState, kadena_precompiles};

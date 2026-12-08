//! Embedded stock `reth` execution engine for Chainweb Revolution EVM chains.
//!
//! Host-only crate, wired into `pactbox-chainweb-node` behind its `evm` feature so
//! Pact-only and wasm builds never link `reth`. Built from scratch on stock
//! `paradigmxyz/reth` (`v2.11.0`) with Kadena's `0x420` SHA-512/256 precompile
//! (backed by `pactbox-crypto`), persistent keep-alive payload jobs with
//! empty `extra_data`, and in-process `EngineApi` driving without HTTP/JWT.

mod engine_api;
mod evm;
mod node;
mod payload;

pub use evm::{KadenaEvmFactory, KadenaExecutorBuilder};
pub use node::{
  DEFAULT_CROSS_BLOCK_CACHE_MB, DEFAULT_ETH_PROOF_WINDOW, DEFAULT_MDBX_MAX_SIZE, EmbeddedReth, EmbeddedRethConfig,
  EmbeddedRethRuntime, LaunchError, NetworkMode,
};
pub use payload::KadenaPayloadServiceBuilder;

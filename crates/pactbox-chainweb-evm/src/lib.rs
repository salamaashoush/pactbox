//! Chainweb Revolution EVM payload provider:
//!
//! - [`EvmHeader`] and [`EvmPayload`]: 21-field Prague headers, Chainweb
//!   SHA-512/256 Merkle payload hashes, RLP wire encoding (`[0, hdr]` /
//!   `[1, hdr, data]` and RLP batches), and chainweb-node JSON.
//! - [`payload_attributes`], [`evm_timestamp`], [`reward_withdrawal`],
//!   [`beacon_block_root`]: Engine API `PayloadAttributesV3` derivation.
//! - [`chain_spec`]: `evm-development` and `evm-testnet` genesis specs and
//!   Kadena SHA-512/256 precompile constants (`0x0000...0420`).
//! - [`ExecutionEngine`] and [`EvmProvider`]: the provider state machine
//!   serving both the external HTTP+JWT client (`engine-client` feature) and
//!   the embedded reth engine (`pactbox-chainweb-reth`).
//! - [`parse_crosschain_log`] and [`format_fake_event_proof`]: cross-chain
//!   EVM SPV event proofs.

pub mod attributes;
pub mod engine;
pub mod genesis;
pub mod header;
pub mod payload;
#[cfg(feature = "precompile")]
pub mod precompile;
pub mod provider;
#[cfg(feature = "sim")]
pub mod sim;
pub mod spv;

pub use alloy_primitives::{Address, B256, Bytes};
pub use alloy_rpc_types_engine::{
  ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId,
  PayloadStatus, PayloadStatusEnum,
};
pub use attributes::{beacon_block_root, evm_timestamp, payload_attributes, reward_withdrawal};
#[cfg(feature = "engine-client")]
pub use engine::HttpEngineClient;
pub use engine::{
  BlockNumberOrTag, ETH_TIMEOUT, EngineError, ExecutionEngine, FCU_TIMEOUT, GET_PAYLOAD_TIMEOUT, JwtSecret,
  NEW_PAYLOAD_TIMEOUT, RpcLog,
};
pub use genesis::{
  CHAIN_ID_CONTRACT, CREATE2_FACTORY_CONTRACT, EIP2935_CONTRACT, EIP4788_CONTRACT, EVM_GAS_LIMIT,
  EVM_GENESIS_TIMESTAMP, SHA512_256_PRECOMPILE_ADDRESS, XCHAN_REDEEM_CONTRACT, chain_spec, sha512_256_precompile_gas,
};
pub use header::{
  EMPTY_OMMERS_HASH, EMPTY_ROOT_HASH, EvmHeader, HeaderError, requests_hash, transactions_root, withdrawals_root,
};
pub use payload::{EvmPayload, ExecutionPayloadData, PayloadError};
#[cfg(feature = "precompile")]
pub use precompile::kadena_precompiles;
pub use provider::{EvmError, EvmProvider, EvmProviderConfig, EvmStore, ValidationPolicy};
#[cfg(feature = "sim")]
pub use sim::{SimBlock, SimEvmChain, SimState, SimTxRecord};
pub use spv::{
  CROSSCHAIN_INITIALIZED_TOPIC, CrosschainEvent, FAKE_PROOF_OBJECT, SpvEventError, XEventId, format_fake_event_proof,
  parse_crosschain_log, to_address32,
};

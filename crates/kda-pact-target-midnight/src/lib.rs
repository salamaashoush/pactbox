//! Direct Pact 5 to Moonproof IR v3 backend for Midnight Network.
//!
//! Compiles Pact 5 modules directly into the canonical single-source-of-truth
//! zero-JS Moonproof/Midnight bundle format:
//! - `managed/<module>/compiler/contract.mpir` (Moonproof IR schema v3)
//! - `managed/<module>/compiler/contract-info.json`
//! - `managed/<module>/compiler/contract-manifest.json` (manifest v1, SHA-256)
//!
//! Downstream Moonproof tooling (`moonproof-runtime`, `moonproof-zkir-compiler`,
//! `moonproof-privacy-audit`, `moonproof-simulator`, and `moonproof-codegen`)
//! consumes `contract.mpir` directly to execute, prove, audit, and generate
//! typed SDK bindings.
//!
//! Pure Rust with zero filesystem, async runtime, or ledger-prover
//! dependencies so the crate compiles cleanly to `wasm32-unknown-unknown`.

pub mod backend;
pub mod lower;
pub mod manifest;
mod vm;

#[cfg(test)]
mod tests;

pub use backend::MidnightBackend;
pub use lower::{
  COMPILER_NAME, COMPILER_VERSION, LANGUAGE_VERSION, RUNTIME_VERSION, lower_to_moon_ir, lower_to_moon_ir_prevalidated,
  sanitize_ident,
};
pub use manifest::{ContractInfo, ContractManifest, emit_contract_info_json, emit_contract_manifest_json};

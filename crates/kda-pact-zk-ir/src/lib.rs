//! Deterministic SSA zero-knowledge circuit intermediate representation
//! (`CircuitIr`), non-forking path-guarded Pact lowerer, BN254/Groth16 R1CS
//! exporter, and Noir/`UltraHonk` ACIR JSON exporter.
//!
//! This crate is pure Rust with zero filesystem, async runtime, or proving
//! library dependencies and uses deterministic ordered collections throughout
//! so it compiles cleanly to `wasm32-unknown-unknown` and produces bit-identical
//! wire numbering and circuit hashes across platforms.

mod field;

pub mod acir;
pub mod ir;
pub mod lower;
pub mod r1cs;

#[cfg(test)]
mod tests;

pub use acir::export_acir_json;
pub use field::{BLS12_381_FR_MODULUS_DEC, BN254_FR_MODULUS_DEC};
pub use ir::{
  BoundedList, CircuitIr, FieldKind, Gate, PublicInput, SigKind, WireId, WitnessInput, ZkIrError, bls12_381_fr_modulus,
  bn254_fr_modulus,
};
pub use lower::{
  DEFAULT_MERKLE_DEPTH, lower_function, lower_zk_module, merkle_index_witness_name, merkle_sibling_witness_name,
};
pub use r1cs::{
  LinearCombination, R1csConstraint, R1csSystem, check_r1cs_satisfied, compute_r1cs_witness, export_r1cs,
  synthesize_r1cs_witness,
};

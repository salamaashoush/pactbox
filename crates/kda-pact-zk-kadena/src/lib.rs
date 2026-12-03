//! Kadena BN254 Groth16 proving bridge, hardened pure-Pact 5.4.1 verifier code
//! generator, standard shielded pool template, and compositional Picus SMT
//! uniqueness audit bridge.

pub mod audit;
pub mod backend;
pub mod codegen;
pub mod prover;
pub mod rng;
pub mod shielded_pool;

pub use audit::{
  audit_circuit, audit_witness_uniqueness, circuit_to_ff_system, circuit_to_witness_ff_system,
  emit_circuit_audit_smtlib,
};
pub use backend::KadenaZkBackend;
pub use codegen::{BN254_FQ_DEC, BN254_FR_DEC, emit_pact_groth16_verifier};
pub use prover::{
  G1Coords, G2Coords, Groth16Keys, Groth16ProofBundle, Groth16ProofBytes, ProofCoords, ProvingKeyBytes,
  R1csCircuitAdapter, VerifyingKeyBytes, VerifyingKeyCoords, ZkKadenaError, prove, setup, verify_native,
};
pub use rng::{DeterministicTestRng, Getrandom03Rng};
pub use shielded_pool::{
  ACTION_TRANSACT, ACTION_UNSHIELD, ACTION_XCHAIN, DEFAULT_ROOT_HISTORY_SIZE, emit_shielded_pool_module,
  emit_shielded_pool_module_with_governance,
};

//! Target profiles, `@model` target metadata, privacy taint analysis, and
//! zero-knowledge standard library for Pact.
//!
//! This crate is pure Rust with zero filesystem, async runtime, or proving
//! library dependencies so it compiles cleanly to `wasm32-unknown-unknown`.

#[cfg(feature = "emit-kadena")]
pub mod emit_kadena;
pub mod meta;
pub mod profile;
pub mod stdlib;
pub mod taint;
pub mod validate;

#[cfg(test)]
mod tests;

pub use meta::{
  CircuitBounds, FieldBits, MetaValue, ModuleMeta, SchemaMeta, TARGET_DIRECTIVE_HEADS, TableAdt, TableMeta, TableRole,
  ZkFnMeta, ZkSystem, is_target_directive, parse_module_meta,
};
pub use profile::{
  Artifact, ArtifactContent, CompileContext, CurveKind, DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_META_SYNTAX,
  DIAG_ZK_TAINT_LEAK, DIAG_ZK_UNBOUNDED, DIAG_ZK_UNSUPPORTED_BUILTIN, DiagnosticSeverity, NumericModel, StorageModel,
  TargetBackend, TargetDiagnostic, TargetId, TargetProfile, TargetRegistry, VerifyMode, kadena_profile,
  kadena_zk_profile, midnight_profile, zk_circuit_profile,
};
pub use stdlib::{ZK_MODULE_NAME, ZK_MODULE_SOURCE, ZK_VIRTUAL_URI, module_needs_zk_stdlib, module_uses_zk};
pub use taint::{ClosureKind, LambdaRef, PrivateOrigin, Taint, TaintVal, analyze_taint};
pub use validate::validate_module_for_target;

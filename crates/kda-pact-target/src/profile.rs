//! Target profiles, registry, backend trait, artifacts, and diagnostics.

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_ir::{Module, Span};
use serde::{Deserialize, Serialize};

use crate::meta::ModuleMeta;

/// Diagnostic code emitted when private witness data flows to a public sink
/// without an explicit `(zk.disclose ...)`.
pub const DIAG_ZK_TAINT_LEAK: &str = "zk-taint-leak";

/// Diagnostic code emitted when a ZK-targeted function relies on an unbounded
/// loop or table scan without a declared `circuit-bound`.
pub const DIAG_ZK_UNBOUNDED: &str = "zk-unbounded";

/// Diagnostic code emitted when a builtin is unsupported by a ZK circuit
/// backend.
pub const DIAG_ZK_UNSUPPORTED_BUILTIN: &str = "zk-unsupported-builtin";

/// Diagnostic code emitted when a target-related `@model` directive is
/// syntactically invalid or placed in an unsupported scope.
pub const DIAG_ZK_META_SYNTAX: &str = "zk-meta-syntax";

/// Diagnostic code emitted when a module or builtin is incompatible with the
/// selected compilation target.
pub const DIAG_TARGET_INCOMPATIBLE: &str = "target-incompatible";

/// Standard `zk.*` host intrinsics recognized by ZK-capable targets.
const ZK_HOST_INTRINSICS: &[&str] = &[
  "zk.witness",
  "zk.disclose",
  "zk.checkpoint",
  "zk.commit",
  "zk.persistent-hash",
  "zk.transient-hash",
  "zk.merkle-member",
  "zk.account-id",
  "zk.caller-contract",
  "zk.verify-secp256k1",
];

/// Builtins unsupported on the `midnight` (BLS12-381) target.
///
/// Includes both Pact's canonical `poseidon-hash-hack-a-chain` builtin name and
/// the `poseidon-hash-hackachain` alias alongside BN254-specific primitives.
const MIDNIGHT_UNSUPPORTED_BUILTINS: &[&str] = &[
  "hash-poseidon",
  "poseidon-hash-hack-a-chain",
  "poseidon-hash-hackachain",
  "pairing-check",
  "scalar-mult",
  "point-add",
];

/// Database builtins unsupported on the stateless `zk-circuit` target.
const ZK_CIRCUIT_UNSUPPORTED_BUILTINS: &[&str] = &[
  "create-table",
  "describe-table",
  "fold-db",
  "insert",
  "keys",
  "read",
  "read-with-fields",
  "select",
  "select-with-fields",
  "update",
  "with-default-read",
  "with-read",
  "write",
];

/// Open identifier for a Pact compilation or analysis target.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TargetId(String);

impl TargetId {
  /// Standard Kadena L1 Pact 5 target.
  pub const KADENA: &'static str = "kadena";

  /// Kadena L1 with BN254 zero-knowledge circuit support.
  pub const KADENA_ZK: &'static str = "kadena-zk";

  /// Midnight Compact / BLS12-381 target.
  pub const MIDNIGHT: &'static str = "midnight";

  /// Standalone stateless BN254 ZK circuit target.
  pub const ZK_CIRCUIT: &'static str = "zk-circuit";

  /// Creates a new `TargetId` from any string-like value.
  #[must_use]
  pub fn new(id: impl Into<String>) -> Self {
    Self(id.into())
  }

  /// Returns the canonical `"kadena"` target identifier.
  #[must_use]
  pub fn kadena() -> Self {
    Self(Self::KADENA.to_owned())
  }

  /// Returns the canonical `"kadena-zk"` target identifier.
  #[must_use]
  pub fn kadena_zk() -> Self {
    Self(Self::KADENA_ZK.to_owned())
  }

  /// Returns the canonical `"midnight"` target identifier.
  #[must_use]
  pub fn midnight() -> Self {
    Self(Self::MIDNIGHT.to_owned())
  }

  /// Returns the canonical `"zk-circuit"` target identifier.
  #[must_use]
  pub fn zk_circuit() -> Self {
    Self(Self::ZK_CIRCUIT.to_owned())
  }

  /// Returns the underlying string slice.
  #[must_use]
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

impl From<&str> for TargetId {
  fn from(value: &str) -> Self {
    Self(value.to_owned())
  }
}

impl From<String> for TargetId {
  fn from(value: String) -> Self {
    Self(value)
  }
}

impl AsRef<str> for TargetId {
  fn as_ref(&self) -> &str {
    &self.0
  }
}

impl fmt::Display for TargetId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// Elliptic curve defining a finite-field target's scalar field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum CurveKind {
  /// BN254 (`alt_bn128`), 254-bit scalar field.
  #[serde(rename = "bn254")]
  Bn254,
  /// BLS12-381, 255-bit scalar field.
  #[serde(rename = "bls12-381")]
  Bls12_381,
}

impl CurveKind {
  /// Bit width of the curve's scalar field modulus.
  #[must_use]
  pub const fn field_bits(self) -> u16 {
    match self {
      Self::Bn254 => 254,
      Self::Bls12_381 => 255,
    }
  }

  /// Canonical kebab-case name of the curve.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Bn254 => "bn254",
      Self::Bls12_381 => "bls12-381",
    }
  }
}

impl fmt::Display for CurveKind {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// Arithmetic model enforced by a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NumericModel {
  /// Arbitrary-precision integers and decimals (standard Pact).
  ArbitraryPrecision,
  /// Prime finite field arithmetic over a specific curve.
  FixedField { bits: u16, curve: CurveKind },
  /// Fixed-width integer arithmetic.
  FixedInt { bits: u16 },
}

/// Persistent state representation used by a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageModel {
  /// Standard Pact relational key-row tables.
  RelationalTables,
  /// Algebraic data-type ledger DAG (e.g., Midnight ledger ADTs).
  AdtDag,
  /// Flat key-value storage.
  KeyValue,
  /// Purely stateless execution with no persistent tables.
  Stateless,
}

/// Formal verification strategy used for a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VerifyMode {
  /// Complete symbolic verification over arbitrary-precision Pact semantics.
  CompleteSymbolic,
  /// Bounded unrolling up to a fixed iteration count.
  BoundedUnroll(u32),
  /// Finite-field SMT verification matching ZK circuit semantics.
  FiniteFieldSmt,
}

/// Declarative capability profile describing a compilation target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TargetProfile {
  pub id: TargetId,
  pub display_name: &'static str,
  pub numeric_model: NumericModel,
  pub storage_model: StorageModel,
  pub privacy_taint: bool,
  pub allow_recursion: bool,
  pub requires_bounded_loops: bool,
  pub verification_mode: VerifyMode,
  pub host_intrinsics: &'static [&'static str],
  pub unsupported_builtins: &'static [&'static str],
}

impl TargetProfile {
  /// Returns `true` if `name` is listed as unsupported on this target.
  #[must_use]
  pub fn is_builtin_unsupported(&self, name: &str) -> bool {
    self.unsupported_builtins.contains(&name)
  }

  /// Returns `true` if `name` is provided as a host intrinsic on this target.
  #[must_use]
  pub fn is_host_intrinsic(&self, name: &str) -> bool {
    self.host_intrinsics.contains(&name)
  }

  /// Returns `true` if this target enforces ZK privacy taint or finite-field
  /// arithmetic.
  #[must_use]
  pub fn supports_zk(&self) -> bool {
    self.privacy_taint || matches!(self.numeric_model, NumericModel::FixedField { .. })
  }
}

/// Built-in profile for standard Kadena L1 Pact 5 execution.
#[must_use]
pub fn kadena_profile() -> TargetProfile {
  TargetProfile {
    id: TargetId::kadena(),
    display_name: "Kadena (Pact 5)",
    numeric_model: NumericModel::ArbitraryPrecision,
    storage_model: StorageModel::RelationalTables,
    privacy_taint: false,
    allow_recursion: false,
    requires_bounded_loops: false,
    verification_mode: VerifyMode::CompleteSymbolic,
    host_intrinsics: &[],
    unsupported_builtins: &[],
  }
}

/// Built-in profile for Kadena L1 with BN254 ZK circuit compilation.
#[must_use]
pub fn kadena_zk_profile() -> TargetProfile {
  TargetProfile {
    id: TargetId::kadena_zk(),
    display_name: "Kadena ZK (BN254)",
    numeric_model: NumericModel::FixedField {
      bits: CurveKind::Bn254.field_bits(),
      curve: CurveKind::Bn254,
    },
    storage_model: StorageModel::RelationalTables,
    privacy_taint: true,
    allow_recursion: false,
    requires_bounded_loops: true,
    verification_mode: VerifyMode::FiniteFieldSmt,
    host_intrinsics: ZK_HOST_INTRINSICS,
    unsupported_builtins: &[],
  }
}

/// Built-in profile for the Midnight Compact / BLS12-381 target.
#[must_use]
pub fn midnight_profile() -> TargetProfile {
  TargetProfile {
    id: TargetId::midnight(),
    display_name: "Midnight (BLS12-381)",
    numeric_model: NumericModel::FixedField {
      bits: CurveKind::Bls12_381.field_bits(),
      curve: CurveKind::Bls12_381,
    },
    storage_model: StorageModel::AdtDag,
    privacy_taint: true,
    allow_recursion: false,
    requires_bounded_loops: true,
    verification_mode: VerifyMode::BoundedUnroll(64),
    host_intrinsics: ZK_HOST_INTRINSICS,
    unsupported_builtins: MIDNIGHT_UNSUPPORTED_BUILTINS,
  }
}

/// Built-in profile for standalone stateless BN254 ZK circuits.
#[must_use]
pub fn zk_circuit_profile() -> TargetProfile {
  TargetProfile {
    id: TargetId::zk_circuit(),
    display_name: "ZK Circuit (BN254)",
    numeric_model: NumericModel::FixedField {
      bits: CurveKind::Bn254.field_bits(),
      curve: CurveKind::Bn254,
    },
    storage_model: StorageModel::Stateless,
    privacy_taint: true,
    allow_recursion: false,
    requires_bounded_loops: true,
    verification_mode: VerifyMode::FiniteFieldSmt,
    host_intrinsics: ZK_HOST_INTRINSICS,
    unsupported_builtins: ZK_CIRCUIT_UNSUPPORTED_BUILTINS,
  }
}

/// Deterministic registry mapping [`TargetId`]s to [`TargetProfile`]s.
#[derive(Clone, Debug, Default)]
pub struct TargetRegistry {
  profiles: BTreeMap<TargetId, TargetProfile>,
}

impl TargetRegistry {
  /// Creates an empty registry.
  #[must_use]
  pub fn new() -> Self {
    Self {
      profiles: BTreeMap::new(),
    }
  }

  /// Creates a registry pre-populated with all built-in targets.
  #[must_use]
  pub fn with_builtins() -> Self {
    let mut reg = Self::new();
    reg.register(kadena_profile());
    reg.register(kadena_zk_profile());
    reg.register(midnight_profile());
    reg.register(zk_circuit_profile());
    reg
  }

  /// Registers or replaces a target profile.
  pub fn register(&mut self, profile: TargetProfile) {
    self.profiles.insert(profile.id.clone(), profile);
  }

  /// Looks up a registered profile by [`TargetId`].
  #[must_use]
  pub fn get(&self, id: &TargetId) -> Option<&TargetProfile> {
    self.profiles.get(id)
  }

  /// Returns an iterator over all registered target identifiers in
  /// deterministic sorted order.
  pub fn ids(&self) -> impl Iterator<Item = &TargetId> {
    self.profiles.keys()
  }

  /// Returns an iterator over all registered target profiles in deterministic
  /// sorted order.
  pub fn profiles(&self) -> impl Iterator<Item = &TargetProfile> {
    self.profiles.values()
  }

  /// Resolves a target profile by name (exact match first, then trimmed
  /// ASCII-lowercase fallback).
  #[must_use]
  pub fn resolve(&self, name: &str) -> Option<&TargetProfile> {
    let exact = TargetId::from(name);
    if let Some(profile) = self.profiles.get(&exact) {
      return Some(profile);
    }
    let normalized = TargetId::from(name.trim().to_ascii_lowercase());
    self.profiles.get(&normalized)
  }
}

/// Severity of a [`TargetDiagnostic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
  Error,
  Warning,
  Info,
}

impl fmt::Display for DiagnosticSeverity {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Error => f.write_str("error"),
      Self::Warning => f.write_str("warning"),
      Self::Info => f.write_str("info"),
    }
  }
}

/// A structured diagnostic produced by target metadata parsing, validation,
/// taint analysis, or backend compilation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetDiagnostic {
  pub code: &'static str,
  pub severity: DiagnosticSeverity,
  pub message: String,
  pub span: Option<Span>,
  pub hint: Option<String>,
  /// Whether `span` directly targets a value expression that an IDE quick-fix
  /// can safely wrap in `(zk.disclose ...)`.
  pub wrappable_value: bool,
}

impl TargetDiagnostic {
  /// Constructs an error diagnostic with the given code and message.
  #[must_use]
  pub fn error(code: &'static str, message: impl Into<String>) -> Self {
    Self {
      code,
      severity: DiagnosticSeverity::Error,
      message: message.into(),
      span: None,
      hint: None,
      wrappable_value: false,
    }
  }

  /// Constructs a warning diagnostic with the given code and message.
  #[must_use]
  pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
    Self {
      code,
      severity: DiagnosticSeverity::Warning,
      message: message.into(),
      span: None,
      hint: None,
      wrappable_value: false,
    }
  }

  /// Attaches a source [`Span`] to this diagnostic.
  #[must_use]
  pub fn with_span(mut self, span: Span) -> Self {
    self.span = Some(span);
    self
  }

  /// Attaches an optional source [`Span`] to this diagnostic.
  #[must_use]
  pub fn with_opt_span(mut self, span: Option<Span>) -> Self {
    self.span = span;
    self
  }

  /// Attaches an actionable remediation hint to this diagnostic.
  #[must_use]
  pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
    self.hint = Some(hint.into());
    self
  }

  /// Marks whether `span` directly pinpoints a value expression safe to wrap
  /// in `(zk.disclose ...)`.
  #[must_use]
  pub const fn with_wrappable_value(mut self, wrappable: bool) -> Self {
    self.wrappable_value = wrappable;
    self
  }

  /// Serializes this diagnostic to a JSON value suitable for CLI/LSP output.
  #[must_use]
  pub fn to_json(&self) -> serde_json::Value {
    let span = self.span.as_ref().map(|s| {
      serde_json::json!({
        "source": s.source.as_str(),
        "start": { "line": s.start.line, "col": s.start.col },
        "end": { "line": s.end.line, "col": s.end.col },
      })
    });
    serde_json::json!({
      "code": self.code,
      "severity": self.severity,
      "message": self.message,
      "span": span,
      "hint": self.hint,
    })
  }
}

impl fmt::Display for TargetDiagnostic {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    if let Some(span) = &self.span {
      write!(f, "{span}: ")?;
    }
    write!(f, "{}[{}]: {}", self.severity, self.code, self.message)?;
    if let Some(hint) = &self.hint {
      write!(f, " (hint: {hint})")?;
    }
    Ok(())
  }
}

/// Payload of a compiled [`Artifact`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "lowercase")]
pub enum ArtifactContent {
  Text(String),
  Binary(Vec<u8>),
}

/// Output artifact emitted by a [`TargetBackend`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
  pub path: String,
  pub content: ArtifactContent,
}

impl Artifact {
  /// Constructs a UTF-8 text artifact.
  #[must_use]
  pub fn text(path: impl Into<String>, content: impl Into<String>) -> Self {
    Self {
      path: path.into(),
      content: ArtifactContent::Text(content.into()),
    }
  }

  /// Constructs a binary artifact.
  #[must_use]
  pub fn binary(path: impl Into<String>, content: Vec<u8>) -> Self {
    Self {
      path: path.into(),
      content: ArtifactContent::Binary(content),
    }
  }
}

/// Configuration and options passed into [`TargetBackend::compile`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompileContext {
  pub options: BTreeMap<String, String>,
  pub optimize: bool,
  pub emit_debug_info: bool,
}

/// Interface implemented by concrete target compilation backends.
pub trait TargetBackend {
  /// Returns the static capability profile of this backend.
  fn profile(&self) -> &TargetProfile;

  /// Compiles a lowered Pact [`Module`] and its parsed [`ModuleMeta`] into one
  /// or more output [`Artifact`]s.
  ///
  /// # Errors
  ///
  /// Returns one or more [`TargetDiagnostic`]s if the module violates target
  /// constraints or fails backend code generation.
  fn compile(
    &self,
    module: &Module,
    meta: &ModuleMeta,
    ctx: &CompileContext,
  ) -> Result<Vec<Artifact>, Vec<TargetDiagnostic>>;
}

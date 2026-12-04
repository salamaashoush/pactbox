//! Pluggable multi-target runtime traits and options for the Pact REPL.
//!
//! This module intentionally carries zero proving, async runtime, or target
//! backend dependencies so `kda-pact-repl` stays lightweight and compiles
//! cleanly to `wasm32-unknown-unknown`. Target backends (such as Kadena ZK or
//! Midnight) implement [`ReplTargetFactory`] and [`ReplTargetRuntime`] in
//! downstream crates and inject them via [`crate::ReplConfig::with_target_factory`].

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_ir::LowerOptions;
use kda_pact_syntax::ParseOptions;
use kda_pact_target::TargetId;
use kda_pact_value::{FullyQualifiedName, ModuleName, PactValue, Text};
use kda_pact_vm::{ChainData, Machine};

/// Policy controlling automatic privacy/taint auditing during REPL execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AuditPolicy {
  /// Privacy audit disabled unless explicitly invoked via `zk-audit` / `expect-privacy-clean`.
  #[default]
  Off,
  /// Report privacy findings without failing execution.
  Report,
  /// Fail execution when privacy/taint violations are detected.
  Fail,
}

impl AuditPolicy {
  /// Parses a policy string (`"off"`, `"report"`, `"fail"`).
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    match s.trim() {
      "off" => Some(Self::Off),
      "report" => Some(Self::Report),
      "fail" => Some(Self::Fail),
      _ => None,
    }
  }

  /// Canonical string name of the policy.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Off => "off",
      Self::Report => "report",
      Self::Fail => "fail",
    }
  }
}

/// Execution mode for zero-knowledge circuit targets in the REPL.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZkExecMode {
  /// Fast constraint / witness satisfaction checking without full proof generation.
  #[default]
  Check,
  /// Generate and verify full ZK proofs locally.
  Prove,
  /// Generate proofs and verify them using on-chain verifier semantics.
  ProveOnchain,
}

impl ZkExecMode {
  /// Parses a ZK execution mode string (`"check"`, `"prove"`, `"prove-onchain"`).
  #[must_use]
  pub fn parse(s: &str) -> Option<Self> {
    match s.trim() {
      "check" => Some(Self::Check),
      "prove" => Some(Self::Prove),
      "prove-onchain" => Some(Self::ProveOnchain),
      _ => None,
    }
  }

  /// Canonical string name of the execution mode.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Check => "check",
      Self::Prove => "prove",
      Self::ProveOnchain => "prove-onchain",
    }
  }
}

/// Session-level options configuring a pluggable [`ReplTargetRuntime`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRuntimeOptions {
  pub target: TargetId,
  pub zk_prove: bool,
  pub verify_zkir: bool,
  pub privacy_audit: AuditPolicy,
  pub setup_seed: Option<String>,
  /// The extensions the session opted into. The host sets it from
  /// [`crate::ReplConfig::parse_options`]; a runtime that rewrites
  /// Pact 5 source leaves a session that opted into none untouched.
  pub language: ParseOptions,
}

impl Default for TargetRuntimeOptions {
  fn default() -> Self {
    Self {
      target: TargetId::kadena(),
      zk_prove: false,
      verify_zkir: false,
      privacy_audit: AuditPolicy::Off,
      setup_seed: None,
      language: ParseOptions::default(),
    }
  }
}

/// How the REPL should proceed after [`ReplTargetRuntime::on_load_pact`]
/// inspects a `.pact` file being loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadAction {
  /// Parse, lower, and evaluate the original `.pact` source normally.
  Standard,
  /// Parse, lower, and evaluate the rewritten source under `virtual_name`.
  RewriteSource { source: String, virtual_name: String },
  /// The target runtime handled compilation/loading itself. If `proxy_source`
  /// is `Some`, it is loaded into the Pact VM so calls resolve and can be
  /// intercepted by [`ReplTargetRuntime::invoke_module_fn`].
  Handled {
    proxy_source: Option<String>,
    message: String,
  },
}

/// Structured result returned by [`ReplTargetRuntime::audit_module`].
#[derive(Clone, Debug)]
pub struct AuditSummary {
  pub target: String,
  pub module: String,
  pub clean: bool,
  pub findings: Vec<String>,
  pub raw: PactValue,
}

/// Structured circuit metrics returned by [`ReplTargetRuntime::circuit_stats`].
#[derive(Clone, Debug)]
pub struct CircuitStats {
  pub target: String,
  pub module: String,
  pub circuit: String,
  pub constraint_or_instr_count: u64,
  pub raw: PactValue,
}

/// Classification of errors raised by a [`ReplTargetRuntime`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetErrorKind {
  TaintLeak,
  ConstraintFailed,
  ZkirVerifyFailed,
  PrivacyAuditFailed,
  DeployRequired,
  Unsupported,
  Execution,
}

/// Error returned by a [`ReplTargetRuntime`] operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetRuntimeError {
  pub kind: TargetErrorKind,
  pub message: String,
}

impl TargetRuntimeError {
  #[must_use]
  pub fn new(kind: TargetErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }

  #[must_use]
  pub fn unsupported(message: impl Into<String>) -> Self {
    Self::new(TargetErrorKind::Unsupported, message)
  }
}

impl fmt::Display for TargetRuntimeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for TargetRuntimeError {}

/// Factory that instantiates a [`ReplTargetRuntime`] for a REPL session or
/// when switching targets via `(env-target ...)`.
pub trait ReplTargetFactory: fmt::Debug + Send + Sync {
  fn create(&self, options: &TargetRuntimeOptions) -> Box<dyn ReplTargetRuntime>;
}

/// Pluggable per-session execution backend for multi-target Pact REPL testing.
pub trait ReplTargetRuntime {
  /// The target identifier this runtime executes for.
  fn target_id(&self) -> &TargetId;

  /// Syntax extensions required by this target runtime.
  fn parse_options(&self) -> ParseOptions {
    ParseOptions::default()
  }

  /// Lowering extensions required by this target runtime.
  fn lower_options(&self) -> LowerOptions {
    LowerOptions::default()
  }

  /// Invoked when the REPL loads a `.pact` file, before standard parsing.
  ///
  /// # Errors
  ///
  /// Any compilation, audit, or target compatibility failure.
  fn on_load_pact(&mut self, _m: &mut Machine, _path: &str, _source: &str) -> Result<LoadAction, TargetRuntimeError> {
    Ok(LoadAction::Standard)
  }

  /// Optional hook invoked when a module `defun` is called. Returning `Some`
  /// short-circuits Pact VM body execution and yields the backend's result.
  fn invoke_module_fn(
    &mut self,
    _m: &mut Machine,
    _fqn: &FullyQualifiedName,
    _args: &[PactValue],
  ) -> Option<Result<PactValue, TargetRuntimeError>> {
    None
  }

  /// Deploys a contract module with constructor arguments (`deploy-contract`).
  ///
  /// # Errors
  ///
  /// Target deployment or constructor failures, or `Unsupported`.
  fn deploy_contract(
    &mut self,
    _m: &mut Machine,
    _module: &ModuleName,
    _args: &[PactValue],
  ) -> Result<PactValue, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "deploy-contract is not supported by this target",
    ))
  }

  /// Sets private witness values (`env-witness`).
  ///
  /// # Errors
  ///
  /// Invalid witness values or unsupported witness type.
  fn set_witnesses(&mut self, _values: &BTreeMap<String, PactValue>) -> Result<(), TargetRuntimeError> {
    Ok(())
  }

  /// Clears all previously configured private witness values.
  fn clear_witnesses(&mut self) {}

  /// Synchronizes public chain metadata after `(env-chain-data ...)`.
  ///
  /// # Errors
  ///
  /// Target-specific metadata validation failures.
  fn on_env_chain_data(&mut self, _chain: &ChainData) -> Result<(), TargetRuntimeError> {
    Ok(())
  }

  /// Synchronizes transaction message data after `(env-data ...)`.
  fn on_env_data(&mut self, _data: &PactValue) {}

  /// Synchronizes transaction signer keys after `(env-keys ...)`.
  fn on_env_keys(&mut self, _keys: &[Text]) {}

  /// Sets the hex-encoded caller identity (`env-caller`).
  ///
  /// # Errors
  ///
  /// Invalid caller encoding or `Unsupported`.
  fn set_caller(&mut self, _caller_hex: &str) -> Result<(), TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-caller is not supported by this target",
    ))
  }

  /// Sets constructor initialization data (`env-init`).
  ///
  /// # Errors
  ///
  /// Invalid initialization data or `Unsupported`.
  fn set_init_data(&mut self, _data: &PactValue) -> Result<(), TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-init is not supported by this target",
    ))
  }

  /// Called when `(begin-tx ...)` opens a new transaction.
  fn begin_tx(&mut self) {}

  /// Called when `(commit-tx)` commits the active transaction.
  fn commit_tx(&mut self) {}

  /// Called when `(rollback-tx)` rolls back the active transaction.
  fn rollback_tx(&mut self) {}

  /// Captures an opaque snapshot handle for atomic `expect` / `expect-failure`
  /// rollback.
  fn snapshot(&self) -> u64 {
    0
  }

  /// Reverts target runtime state to a snapshot previously returned by
  /// [`snapshot`](Self::snapshot).
  fn revert_to(&mut self, _snap: u64) {}

  /// Resets all target runtime state (e.g., on `(load f true)`).
  fn reset(&mut self) {}

  /// Updates the ZK execution mode (`env-zk-mode`).
  ///
  /// # Errors
  ///
  /// `Unsupported` or invalid mode configuration.
  fn set_zk_mode(&mut self, _mode: ZkExecMode) -> Result<(), TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-zk-mode is not supported by this target",
    ))
  }

  /// Enables or disables ZKIR verification (`env-zk-verify`).
  ///
  /// # Errors
  ///
  /// `Unsupported` or configuration failure.
  fn set_verify_zkir(&mut self, _enabled: bool) -> Result<(), TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-zk-verify is not supported by this target",
    ))
  }

  /// Updates the privacy audit policy (`env-privacy-audit`).
  ///
  /// # Errors
  ///
  /// `Unsupported` or configuration failure.
  fn set_privacy_audit(&mut self, _policy: AuditPolicy) -> Result<(), TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-privacy-audit is not supported by this target",
    ))
  }

  /// Reads the contract's target ledger state (`env-ledger-state`).
  ///
  /// # Errors
  ///
  /// `DeployRequired`, missing field, or `Unsupported`.
  fn read_ledger_state(&self, _module: &ModuleName, _field: Option<&str>) -> Result<PactValue, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "env-ledger-state is not supported by this target",
    ))
  }

  /// Computes a Merkle inclusion path for a ledger tree (`zk-merkle-path`).
  ///
  /// # Errors
  ///
  /// `DeployRequired`, missing leaf/field, or `Unsupported`.
  fn merkle_path(
    &self,
    _module: &ModuleName,
    _field: &str,
    _leaf: &PactValue,
    _index: Option<u64>,
  ) -> Result<PactValue, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "zk-merkle-path is not supported by this target",
    ))
  }

  /// Runs a privacy/taint audit on `module` (optionally scoped to `fn_name`).
  ///
  /// # Errors
  ///
  /// Missing module/function or `Unsupported`.
  fn audit_module(&self, _module: &ModuleName, _fn_name: Option<&str>) -> Result<AuditSummary, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "zk-audit is not supported by this target",
    ))
  }

  /// Queries circuit constraint / instruction statistics (`zk-stats`).
  ///
  /// # Errors
  ///
  /// Missing module/function or `Unsupported`.
  fn circuit_stats(&self, _module: &ModuleName, _fn_name: &str) -> Result<CircuitStats, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(
      "zk-stats is not supported by this target",
    ))
  }
}

//! What a transaction runs with: signers, message data, chain data, flags
//! and the gas limit.

use std::collections::BTreeMap;

use pactbox_db::ExecutionMode;
use pactbox_num::Decimal;
use pactbox_value::{Hash, PactValue, QualifiedName, Text};

use crate::state::{DefPactStep, QualCap};

/// The reference's execution flags, in its order; Chainweb sets them per
/// fork.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flag {
  /// Accepted and recorded; the Pact 5 evaluator never reads it.
  DisableModuleInstall,
  DisableHistoryInTransactionalMode,
  AllowReadInLocal,
  DisablePactEvents,
  EnforceKeyFormats,
  /// `read-keyset` also checks its predicate (pact-5 #33, unreleased).
  EnforcePredicatesFormats,
  RequireKeysetNs,
  DisableRuntimeRtc,
  EnableLegacyEventHashes,
  DisablePact51,
  DisablePact52,
  DisablePact53,
  DisablePact54,
  DisableReentrancyCheck,
  /// Times may overflow as in Pact 5.4.1 (pact-5 #12, unreleased).
  DisableSafeTime,
  DisablePact54Fix,
  /// No SLH-DSA: no `q` keys in keysets, no `q:` and `x:` principals, no
  /// `q`-prefixed signer keys (pact-5's `post_quantum` branch,
  /// unreleased).
  DisableSlhDsaSignatures,
  /// No Ed448: do not digest Ed448 signer public keys with Blake2b-256
  /// (pact-5 #34, unreleased).
  DisableEd448Signatures,
}

impl Flag {
  pub const ALL: [Self; 18] = [
    Self::DisableModuleInstall,
    Self::DisableHistoryInTransactionalMode,
    Self::AllowReadInLocal,
    Self::DisablePactEvents,
    Self::EnforceKeyFormats,
    Self::EnforcePredicatesFormats,
    Self::RequireKeysetNs,
    Self::DisableRuntimeRtc,
    Self::EnableLegacyEventHashes,
    Self::DisablePact51,
    Self::DisablePact52,
    Self::DisablePact53,
    Self::DisablePact54,
    Self::DisableReentrancyCheck,
    Self::DisableSafeTime,
    Self::DisablePact54Fix,
    Self::DisableSlhDsaSignatures,
    Self::DisableEd448Signatures,
  ];

  /// The reference's `flagRep`: its constructor name without `Flag`, as
  /// `env-exec-config` reads and returns it.
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::DisableModuleInstall => "DisableModuleInstall",
      Self::DisableHistoryInTransactionalMode => "DisableHistoryInTransactionalMode",
      Self::AllowReadInLocal => "AllowReadInLocal",
      Self::DisablePactEvents => "DisablePactEvents",
      Self::EnforceKeyFormats => "EnforceKeyFormats",
      Self::EnforcePredicatesFormats => "EnforcePredicatesFormats",
      Self::RequireKeysetNs => "RequireKeysetNs",
      Self::DisableRuntimeRtc => "DisableRuntimeRTC",
      Self::EnableLegacyEventHashes => "EnableLegacyEventHashes",
      Self::DisablePact51 => "DisablePact51",
      Self::DisablePact52 => "DisablePact52",
      Self::DisablePact53 => "DisablePact53",
      Self::DisablePact54 => "DisablePact54",
      Self::DisableReentrancyCheck => "DisableReentrancyCheck",
      Self::DisableSafeTime => "DisableSafeTime",
      Self::DisablePact54Fix => "DisablePact54Fix",
      Self::DisableSlhDsaSignatures => "DisableSlhDsaSignatures",
      Self::DisableEd448Signatures => "DisableEd448Signatures",
    }
  }

  #[must_use]
  pub fn from_name(name: &str) -> Option<Self> {
    Self::ALL.into_iter().find(|f| f.name() == name)
  }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags(u32);

impl Flags {
  #[must_use]
  pub fn with(self, flag: Flag) -> Self {
    Self(self.0 | (1 << flag as u32))
  }

  #[must_use]
  pub fn has(self, flag: Flag) -> bool {
    self.0 & (1 << flag as u32) != 0
  }

  #[must_use]
  pub fn without(self, flag: Flag) -> Self {
    Self(self.0 & !(1 << flag as u32))
  }

  /// The flags a REPL session or a Pact server starts with: those that
  /// turn off the changes upstream has made since Pact 5.4.1 and not
  /// released (`DisableSafeTime`, `DisableSlhDsaSignatures`), so that
  /// behaviour is Pact 5.4.1's. `env-exec-config` replaces them with the
  /// flags it lists, as the reference's does, so a script that sets flags
  /// without these turns those changes on.
  #[must_use]
  pub fn session() -> Self {
    Self::default()
      .with(Flag::DisableSafeTime)
      .with(Flag::DisableSlhDsaSignatures)
      .with(Flag::DisableEd448Signatures)
  }

  /// The flags Chainweb sets for every transaction on the current fork.
  #[must_use]
  pub fn chainweb() -> Self {
    Self::default()
      .with(Flag::DisableRuntimeRtc)
      .with(Flag::DisableHistoryInTransactionalMode)
      .with(Flag::EnforceKeyFormats)
      .with(Flag::RequireKeysetNs)
  }
}

#[derive(Clone, Debug)]
pub struct ChainData {
  pub chain_id: Text,
  pub block_height: u64,
  /// Microseconds since the POSIX epoch.
  pub block_time: i64,
  pub prev_block_hash: Text,
  pub sender: Text,
  pub gas_limit: u64,
  pub gas_price: Decimal,
}

impl Default for ChainData {
  fn default() -> Self {
    Self {
      chain_id: "".into(),
      block_height: 0,
      block_time: 0,
      prev_block_hash: "".into(),
      sender: "".into(),
      gas_limit: 0,
      gas_price: Decimal::default(),
    }
  }
}

#[derive(Clone, Debug)]
pub enum NamespacePolicy {
  /// Root deployment allowed; any new namespace may be defined.
  Simple,
  /// Chainweb's: whether root deployment is allowed, and the defun that
  /// decides whether a new namespace may be defined.
  Smart { allow_root: bool, manager: QualifiedName },
}

/// How the reference's types size stored definitions, which prices module
/// installation: the chain records each location as a line, the REPL as a
/// span, and the REPL wraps every native reference in its own builtin type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeSizes {
  #[default]
  Chain,
  Repl,
}

impl CodeSizes {
  pub(crate) fn info_bytes(self) -> u64 {
    match self {
      Self::Chain => 5,
      Self::Repl => 21,
    }
  }

  pub(crate) fn builtin_bytes(self) -> u64 {
    match self {
      Self::Chain => 2,
      Self::Repl => 4,
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GasModel {
  /// Nothing is charged.
  Free,
  /// The on-chain table model.
  Table,
}

/// Default maximum call stack depth enforced when recursion is enabled.
#[cfg(not(target_family = "wasm"))]
pub const DEFAULT_MAX_CALL_DEPTH: u32 = 256;
/// Default maximum call stack depth enforced when recursion is enabled on WASM.
#[cfg(target_family = "wasm")]
pub const DEFAULT_MAX_CALL_DEPTH: u32 = 128;

#[derive(Clone, Debug)]
pub struct TxEnv {
  /// Each signer's public key and the capabilities its signature is scoped
  /// to (empty: unscoped).
  pub signers: BTreeMap<Text, Vec<QualCap>>,
  pub verifiers: BTreeMap<Text, Vec<QualCap>>,
  pub data: PactValue,
  pub hash: Hash,
  pub chain: ChainData,
  pub mode: ExecutionMode,
  pub flags: Flags,
  pub namespace_policy: NamespacePolicy,
  pub gas_model: GasModel,
  /// In milligas; no limit records no gas at all, as in the reference.
  pub gas_limit: Option<u64>,
  /// Milligas charged before the transaction's code runs, toward its
  /// limit: Chainweb's purchase of the gas and the command's initial gas,
  /// which share the payload's meter.
  pub gas_charged: u64,
  /// The step a continuation transaction runs.
  pub defpact_step: Option<DefPactStep>,
  pub code_sizes: CodeSizes,
  /// Opt-in recursion for `defun` calls; `false` by default to preserve
  /// standard Pact 5.4.1 non-recursive semantics.
  pub allow_recursion: bool,
  /// Maximum call stack depth enforced when [`allow_recursion`](Self::allow_recursion)
  /// is enabled.
  pub max_call_depth: u32,
}

impl TxEnv {
  /// The REPL's defaults: no signers, empty data, the hash of the empty
  /// string, transactional, [`Flags::session`], simple namespace policy,
  /// free gas.
  #[must_use]
  pub fn new(hash: Hash) -> Self {
    Self {
      signers: BTreeMap::new(),
      verifiers: BTreeMap::new(),
      data: PactValue::Object(std::sync::Arc::default()),
      hash,
      chain: ChainData::default(),
      mode: ExecutionMode::Transactional,
      flags: Flags::session(),
      namespace_policy: NamespacePolicy::Simple,
      gas_model: GasModel::Free,
      gas_limit: None,
      gas_charged: 0,
      defpact_step: None,
      code_sizes: CodeSizes::Chain,
      allow_recursion: false,
      max_call_depth: DEFAULT_MAX_CALL_DEPTH,
    }
  }
}

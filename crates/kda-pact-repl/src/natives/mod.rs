//! The REPL-only natives: their names, arities and implementations.
//!
//! The order is the reference's `ReplOnlyBuiltin` declaration, then the
//! natives the reference lacks: those of multi-chain sessions, then the
//! testing extensions. A native's [`HostNativeId`] is its position in it,
//! which a module's hash encodes, so new natives go at the end.

mod chains;
mod defpact;
mod env;
mod gas;
mod script;
mod target;
mod test;
mod tx;
mod typecheck;
pub(crate) mod verify;

use kda_pact_ir::{HostApply, HostNativeId, Span};
use kda_pact_value::{PactValue, Text};
use kda_pact_vm::error::{ArgKind, Result};
use kda_pact_vm::{EvalError, Machine, PactError, UserError, Value};

use crate::host::Host;

macro_rules! natives {
  ($($variant:ident = $name:literal / $arity:literal $(overload of $source:literal)?,)*) => {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum ReplNative {
      $($variant,)*
    }

    impl ReplNative {
      pub const ALL: &[Self] = &[$(Self::$variant,)*];

      /// The internal name, which type errors report.
      #[must_use]
      pub fn name(self) -> &'static str {
        match self {
          $(Self::$variant => $name,)*
        }
      }

      #[must_use]
      pub fn arity(self) -> usize {
        match self {
          $(Self::$variant => $arity,)*
        }
      }

      /// The name source code calls an overload by; `None` for a native
      /// called by its own name.
      #[must_use]
      pub fn overload_of(self) -> Option<&'static str> {
        match self {
          $($(Self::$variant => Some($source),)?)*
          _ => None,
        }
      }
    }
  };
}

natives! {
  Expect = "expect" / 3,
  ExpectFailure = "expect-failure" / 2,
  ExpectFailureMatch = "expect-failure-match" / 3 overload of "expect-failure",
  ExpectThat = "expect-that" / 3,
  Print = "print" / 1,
  EnvStackFrame = "env-stackframe" / 0,
  EnvChainData = "env-chain-data" / 1,
  EnvData = "env-data" / 1,
  EnvEvents = "env-events" / 1,
  EnvHash = "env-hash" / 1,
  EnvKeys = "env-keys" / 1,
  EnvSigs = "env-sigs" / 1,
  BeginTx = "begin-tx" / 0,
  BeginNamedTx = "begin-named-tx" / 1 overload of "begin-tx",
  CommitTx = "commit-tx" / 0,
  RollbackTx = "rollback-tx" / 0,
  SigKeyset = "sig-keyset" / 0,
  TestCapability = "test-capability" / 1,
  EnvExecConfig = "env-exec-config" / 1,
  EnvNamespacePolicy = "env-namespace-policy" / 2,
  EnvGas = "env-gas" / 0,
  EnvSetGas = "env-set-gas" / 1 overload of "env-gas",
  EnvMilliGas = "env-milligas" / 0,
  EnvSetMilliGas = "env-set-milligas" / 1,
  EnvGasLimit = "env-gaslimit" / 1,
  EnvGasLog = "env-gaslog" / 0,
  EnvGasModel = "env-gasmodel" / 1,
  EnvAskGasModel = "env-ask-gasmodel" / 0 overload of "env-gasmodel",
  ContinuePact = "continue-pact" / 1,
  ContinuePactWithRollback = "continue-pact-with-rollback" / 2 overload of "continue-pact",
  ContinuePactRollbackYield = "continue-pact-rollback-yield" / 3 overload of "continue-pact",
  ContinuePactRollbackYieldObject = "continue-pact-rollback-yield-object" / 4 overload of "continue-pact",
  PactState = "pact-state" / 0,
  ResetPactState = "reset-pact-state" / 1 overload of "pact-state",
  PactVersion = "pact-version" / 0,
  EnforcePactVersion = "enforce-pact-version" / 1,
  EnforcePactVersionRange = "enforce-pact-version-range" / 2 overload of "enforce-pact-version",
  EnvEnableReplNatives = "env-enable-repl-natives" / 1,
  EnvModuleAdmin = "env-module-admin" / 1,
  EnvVerifiers = "env-verifiers" / 1,
  EnvSetDebugFlag = "env-set-debug-flag" / 1,
  Load = "load" / 1,
  LoadWithEnv = "load-with-env" / 2 overload of "load",
  Typecheck = "typecheck" / 1,
  Verify = "verify" / 1,
  VerifyWithDump = "verify-with-dump" / 2 overload of "verify",
  EnvChains = "env-chains" / 1,
  EnvChainsGenesis = "env-chains-genesis" / 2 overload of "env-chains",
  EnvMine = "env-mine" / 0,
  EnvMineBlocks = "env-mine-blocks" / 1 overload of "env-mine",
  EnvAutoMine = "env-auto-mine" / 1,
  EnvChainwebMode = "env-chainweb-mode" / 1,
  SpvProof = "spv-proof" / 2,
  ContinuePactWithProof = "continue-pact-with-proof" / 2,
  ExpectEmitted = "expect-emitted" / 2,
  ExpectEmittedParams = "expect-emitted-params" / 3 overload of "expect-emitted",
  EnvTarget = "env-target" / 0,
  EnvSetTarget = "env-set-target" / 1 overload of "env-target",
  EnvWitness = "env-witness" / 1,
  EnvCaller = "env-caller" / 1,
  EnvInit = "env-init" / 1,
  DeployContract = "deploy-contract" / 2,
  EnvZkMode = "env-zk-mode" / 1,
  EnvZkVerify = "env-zk-verify" / 1,
  EnvPrivacyAudit = "env-privacy-audit" / 1,
  EnvLedgerState = "env-ledger-state" / 1,
  EnvLedgerStateField = "env-ledger-state-field" / 2 overload of "env-ledger-state",
  ZkMerklePath = "zk-merkle-path" / 3,
  ZkMerklePathIndex = "zk-merkle-path-index" / 4 overload of "zk-merkle-path",
  ZkAudit = "zk-audit" / 1,
  ZkAuditFn = "zk-audit-fn" / 2 overload of "zk-audit",
  ZkStats = "zk-stats" / 2,
  ExpectPrivacyClean = "expect-privacy-clean" / 1,
  ExpectPrivacyCleanFn = "expect-privacy-clean-fn" / 2 overload of "expect-privacy-clean",
  ExpectTaintError = "expect-taint-error" / 2,
  ExpectTaintErrorMatch = "expect-taint-error-match" / 3 overload of "expect-taint-error",
  ExpectZkConstraints = "expect-zk-constraints" / 4,
}

impl ReplNative {
  /// A native source code can call by name; overloads are reached only by
  /// argument count.
  #[must_use]
  pub fn by_name(name: &str) -> Option<Self> {
    Self::ALL
      .iter()
      .copied()
      .find(|n| n.overload_of().is_none() && n.name() == name)
  }

  /// A native the reference lacks.
  #[must_use]
  pub fn extension(self) -> bool {
    self >= Self::EnvChains
  }

  /// A native only a multi-chain session resolves; `env-chains`, which
  /// starts one, resolves in every session.
  #[must_use]
  pub fn multi_chain_only(self) -> bool {
    (Self::EnvMine..=Self::ContinuePactWithProof).contains(&self)
  }

  /// Every overload of the family `self` heads, `self` included, in
  /// declaration order.
  pub fn family(self) -> impl Iterator<Item = Self> {
    Self::ALL
      .iter()
      .copied()
      .filter(move |n| *n == self || n.overload_of() == Some(self.name()))
  }

  /// How a call of `self` with `argc` arguments is lowered, the
  /// reference's `desugarAppArity`: the overload whose arity is `argc`,
  /// or `self` when none is, which then fails on the count. The
  /// expectations suspend what they guard; `(expect-failure name msg
  /// expr)` cancels on a nullary `msg`, not `expr`, as the reference does.
  #[must_use]
  pub fn application(self, argc: usize) -> HostApply {
    let native = self.family().find(|n| n.arity() == argc).unwrap_or(self);
    let (suspend, unless_nullary) = match native {
      _ if native.arity() != argc => (vec![], None),
      Self::Expect => (vec![1, 2], Some(2)),
      Self::ExpectFailure | Self::ExpectTaintError => (vec![1], Some(1)),
      Self::ExpectFailureMatch | Self::ExpectTaintErrorMatch => (vec![2], Some(1)),
      _ => (vec![], None),
    };
    HostApply {
      native: native.id(),
      suspend,
      unless_nullary,
    }
  }

  #[must_use]
  pub fn id(self) -> HostNativeId {
    let ordinal = Self::ALL.iter().position(|n| *n == self).unwrap_or_default();
    HostNativeId(u16::try_from(ordinal).unwrap_or(u16::MAX))
  }

  #[must_use]
  pub fn from_id(id: HostNativeId) -> Option<Self> {
    Self::ALL.get(usize::from(id.0)).copied()
  }
}

/// One application of a REPL native.
pub(crate) struct Call<'a> {
  pub host: &'a Host,
  pub native: ReplNative,
  pub span: &'a Span,
}

impl Call<'_> {
  /// Forces a thunk the desugarer made of an argument, or takes an
  /// argument that was already evaluated.
  pub(crate) fn force(&self, m: &mut Machine, v: &Value) -> Result<Value> {
    match v {
      Value::Pact(_) => Ok(v.clone()),
      Value::Closure(_) => m.apply_value_at(self.span, v, Vec::new()),
    }
  }

  pub(crate) fn error(&self, m: &Machine, kind: kda_pact_vm::ErrorKind) -> Box<PactError> {
    Box::new(PactError::new(kind, m.state().stack.clone(), self.span.clone()))
  }

  /// A recoverable failure with the reference's `UserEnforceError` text.
  pub(crate) fn user_error<T>(&self, m: &Machine, text: impl Into<Text>) -> Result<T> {
    Err(self.error(m, kda_pact_vm::ErrorKind::User(UserError::Enforce(text.into()))))
  }

  pub(crate) fn eval_error<T>(&self, m: &Machine, e: EvalError) -> Result<T> {
    Err(self.error(m, kda_pact_vm::ErrorKind::Eval(e)))
  }

  /// `throwNativeExecutionError`.
  pub(crate) fn native_failure<T>(&self, m: &Machine, message: impl Into<Text>) -> Result<T> {
    self.eval_error(
      m,
      EvalError::NativeExecution {
        native: self.native.name(),
        message: message.into(),
      },
    )
  }

  /// `argsError`: the arguments did not match any form the native takes.
  pub(crate) fn args_error<T>(&self, m: &Machine, args: &[Value]) -> Result<T> {
    self.eval_error(
      m,
      EvalError::NativeArguments {
        native: self.native.name(),
        kinds: args.iter().map(arg_kind).collect(),
      },
    )
  }

  /// What a native raises when the evaluator lacks what it needs (a type
  /// checker, a gas log); scripts cannot catch it.
  pub(crate) fn unsupported<T>(&self, m: &Machine) -> Result<T> {
    self.eval_error(m, EvalError::Unsupported(self.native.name()))
  }
}

pub(crate) fn arg_kind(v: &Value) -> ArgKind {
  match v {
    Value::Pact(p) => ArgKind::of(p),
    Value::Closure(_) => ArgKind::Closure,
  }
}

pub(crate) fn string(s: impl Into<Text>) -> Value {
  Value::Pact(PactValue::String(s.into()))
}

/// Dispatches one REPL native.
pub(crate) fn call(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  use ReplNative as N;
  match call.native {
    N::Expect => test::expect(call, m, args),
    N::ExpectFailure | N::ExpectFailureMatch => test::expect_failure(call, m, args),
    N::ExpectThat => test::expect_that(call, m, args),
    N::Print => script::print(call, m, args),
    N::EnvStackFrame => env::stack_frame(call, m, args),
    N::EnvChainData => env::chain_data(call, m, args),
    N::EnvData => env::data(call, m, args),
    N::EnvEvents => env::events(call, m, args),
    N::EnvHash => env::hash(call, m, args),
    N::EnvKeys => env::keys(call, m, args),
    N::EnvSigs => env::sigs(call, m, args),
    N::EnvVerifiers => env::verifiers(call, m, args),
    N::EnvExecConfig => env::exec_config(call, m, args),
    N::EnvNamespacePolicy => env::namespace_policy(call, m, args),
    N::EnvEnableReplNatives => env::enable_repl_natives(call, m, args),
    N::EnvModuleAdmin => env::module_admin(call, m, args),
    N::EnvSetDebugFlag => env::set_debug_flag(call, m, args),
    N::SigKeyset => env::sig_keyset(call, m, args),
    N::TestCapability => env::test_capability(call, m, args),
    N::BeginTx | N::BeginNamedTx => tx::begin(call, m, args),
    N::CommitTx => tx::commit(call, m, args),
    N::RollbackTx => tx::rollback(call, m, args),
    N::EnvGas | N::EnvSetGas => gas::gas(call, m, args),
    N::EnvMilliGas | N::EnvSetMilliGas => gas::milligas(call, m, args),
    N::EnvGasLimit => gas::limit(call, m, args),
    N::EnvGasLog => gas::log(call, m, args),
    N::EnvGasModel | N::EnvAskGasModel => gas::model(call, m, args),
    N::ContinuePact
    | N::ContinuePactWithRollback
    | N::ContinuePactRollbackYield
    | N::ContinuePactRollbackYieldObject => defpact::continue_pact(call, m, args),
    N::PactState | N::ResetPactState => defpact::pact_state(call, m, args),
    N::PactVersion => env::pact_version(call, m, args),
    N::EnforcePactVersion | N::EnforcePactVersionRange => env::enforce_pact_version(call, m, args),
    N::Load | N::LoadWithEnv => script::load(call, m, args),
    N::Typecheck => typecheck::typecheck(call, m, args),
    N::Verify | N::VerifyWithDump => verify::verify(call, m, args),
    N::EnvChains | N::EnvChainsGenesis => chains::env_chains(call, m, args),
    N::EnvMine | N::EnvMineBlocks => chains::env_mine(call, m, args),
    N::EnvAutoMine => chains::env_auto_mine(call, m, args),
    N::EnvChainwebMode => chains::env_chainweb_mode(call, m, args),
    N::SpvProof => chains::spv_proof(call, m, args),
    N::ContinuePactWithProof => chains::continue_pact_with_proof(call, m, args),
    N::ExpectEmitted | N::ExpectEmittedParams => test::expect_emitted(call, m, args),
    N::EnvTarget | N::EnvSetTarget => target::env_target(call, m, args),
    N::EnvWitness => target::env_witness(call, m, args),
    N::EnvCaller => target::env_caller(call, m, args),
    N::EnvInit => target::env_init(call, m, args),
    N::DeployContract => target::deploy_contract(call, m, args),
    N::EnvZkMode => target::env_zk_mode(call, m, args),
    N::EnvZkVerify => target::env_zk_verify(call, m, args),
    N::EnvPrivacyAudit => target::env_privacy_audit(call, m, args),
    N::EnvLedgerState | N::EnvLedgerStateField => target::env_ledger_state(call, m, args),
    N::ZkMerklePath | N::ZkMerklePathIndex => target::zk_merkle_path(call, m, args),
    N::ZkAudit | N::ZkAuditFn => target::zk_audit(call, m, args),
    N::ZkStats => target::zk_stats(call, m, args),
    N::ExpectPrivacyClean | N::ExpectPrivacyCleanFn => target::expect_privacy_clean(call, m, args),
    N::ExpectTaintError | N::ExpectTaintErrorMatch => target::expect_taint_error(call, m, args),
    N::ExpectZkConstraints => target::expect_zk_constraints(call, m, args),
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_ir::HostApply;

  use super::ReplNative as N;

  fn apply(native: N, suspend: Vec<usize>, unless_nullary: Option<usize>) -> HostApply {
    HostApply {
      native: native.id(),
      suspend,
      unless_nullary,
    }
  }

  #[test]
  fn overloads_are_chosen_by_argument_count() {
    let cases = [
      (N::Load, 2, N::LoadWithEnv),
      (N::PactState, 1, N::ResetPactState),
      (N::ContinuePact, 2, N::ContinuePactWithRollback),
      (N::ContinuePact, 3, N::ContinuePactRollbackYield),
      (N::ContinuePact, 4, N::ContinuePactRollbackYieldObject),
      (N::EnvGas, 1, N::EnvSetGas),
      (N::EnvGasModel, 0, N::EnvAskGasModel),
      (N::BeginTx, 1, N::BeginNamedTx),
      (N::EnforcePactVersion, 2, N::EnforcePactVersionRange),
      (N::BeginTx, 2, N::BeginTx),
      (N::Print, 1, N::Print),
      (N::ExpectEmitted, 3, N::ExpectEmittedParams),
      (N::ExpectEmitted, 2, N::ExpectEmitted),
      (N::EnvTarget, 0, N::EnvTarget),
      (N::EnvTarget, 1, N::EnvSetTarget),
      (N::EnvLedgerState, 1, N::EnvLedgerState),
      (N::EnvLedgerState, 2, N::EnvLedgerStateField),
      (N::ZkMerklePath, 3, N::ZkMerklePath),
      (N::ZkMerklePath, 4, N::ZkMerklePathIndex),
      (N::ZkAudit, 1, N::ZkAudit),
      (N::ZkAudit, 2, N::ZkAuditFn),
      (N::ExpectPrivacyClean, 1, N::ExpectPrivacyClean),
      (N::ExpectPrivacyClean, 2, N::ExpectPrivacyCleanFn),
    ];
    for (head, argc, native) in cases {
      assert_eq!(head.application(argc), apply(native, vec![], None), "{head:?}/{argc}");
    }
  }

  #[test]
  fn expectations_suspend_what_they_guard() {
    assert_eq!(N::Expect.application(3), apply(N::Expect, vec![1, 2], Some(2)));
    assert_eq!(
      N::ExpectFailure.application(2),
      apply(N::ExpectFailure, vec![1], Some(1))
    );
    assert_eq!(
      N::ExpectFailure.application(3),
      apply(N::ExpectFailureMatch, vec![2], Some(1))
    );
    assert_eq!(
      N::ExpectTaintError.application(2),
      apply(N::ExpectTaintError, vec![1], Some(1))
    );
    assert_eq!(
      N::ExpectTaintError.application(3),
      apply(N::ExpectTaintErrorMatch, vec![2], Some(1))
    );
    assert_eq!(N::Expect.application(2), apply(N::Expect, vec![], None));
    assert_eq!(N::ExpectThat.application(3), apply(N::ExpectThat, vec![], None));
  }
}

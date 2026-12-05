//! The REPL's rendering of errors (the reference's `Pretty` instances),
//! which differs in wording from the bounded on-chain text and prints
//! values where the chain prints only their types.

use std::fmt;

use kda_pact_db::{DbError, render_table_name};
use kda_pact_value::{FullyQualifiedName, KeySetName, ModuleHash, Object, PactValue, Schema, text_and_list};

use crate::error::{
  Callee, ErrorKind, EvalError, HyperlaneDecodeError, HyperlaneError, Invariant, PactError, UserError, def_kind_text,
  predicate_text,
};
use crate::state::QualCap;

fn hash(h: &ModuleHash) -> String {
  kda_pact_crypto::encode_base64url(&h.0.0)
}

fn fqn(f: &FullyQualifiedName) -> String {
  format!("{f}.{{{}}}", hash(&f.hash))
}

fn keyset_name(k: &KeySetName) -> String {
  format!("'{k}")
}

/// A token as a Lisp application: `(m.C 1 "a")`.
fn token(q: &QualCap) -> String {
  let mut out = format!("({}", q.name);
  for a in &q.args {
    out.push(' ');
    out.push_str(&a.to_string());
  }
  out.push(')');
  out
}

fn object(o: &Object) -> String {
  PactValue::Object(std::sync::Arc::new(o.clone())).to_string()
}

/// A schema printed as an object of its field types.
fn schema(sc: &Schema) -> String {
  let fields: Vec<String> = sc.fields.iter().map(|(k, t)| format!("\"{}\": {t}", k.0)).collect();
  format!("{{{}}}", fields.join(","))
}

impl fmt::Display for PactError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.kind {
      ErrorKind::Eval(e) => e.fmt(f),
      ErrorKind::User(e) => e.fmt(f),
      ErrorKind::Lower(e) => e.fmt(f),
      ErrorKind::Syntax(t) => f.write_str(t),
    }
  }
}

impl fmt::Display for UserError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Enforce(t) => f.write_str(t),
      Self::OneShotCapAlreadyUsed => f.write_str("One-shot managed capability used more than once"),
      Self::CapabilityNotGranted(q) => write!(f, "require-capability: not granted: {}", token(q)),
      Self::NoSuchObjectInDb(t, k) => write!(f, "No value found in table {} for key: {k}", render_table_name(t)),
      Self::KeysetPredicateFailure(p, keys) => {
        let keys: Vec<String> = keys
          .iter()
          .map(|k| format!("{}...", k.chars().take(8).collect::<String>()))
          .collect();
        f.write_str(&text_and_list(
          &format!("Keyset failure ({}): ", predicate_text(p)),
          &keys,
        ))
      },
      Self::CapabilityPactGuardInvalidPactId { current, expected } => write!(
        f,
        "Capability pact guard failed: invalid pact id, expected {} got {}",
        expected.0, current.0
      ),
      Self::EnvReadFunctionFailure(n) => write!(f, "{n} failure"),
      Self::VerifierFailure(v, m) => write!(f, "Verifier failure {v}: {m}"),
      Self::CapabilityGuardNotAcquired(g) => write!(
        f,
        "Capability not acquired: {}",
        PactValue::Guard(std::sync::Arc::new(kda_pact_value::Guard::Capability(g.clone())))
      ),
    }
  }
}

impl fmt::Display for Invariant {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidDefKind(k, t) => write!(f, "Invalid def kind, received {} {t}", def_kind_text(k)),
      Self::DefConstNotEvaluated(q) => write!(f, "Defconst was not evaluated prior to execution: {}", fqn(q)),
      Self::ExpectedDefCap(q) => write!(f, "Expected a defcap for free variable {}", fqn(q)),
      Self::ExpectedDefun(q) => write!(f, "Expected a defun for free variable {}", fqn(q)),
      Self::ExpectedDefPact(q) => write!(f, "Expected a defpact for free variable {}", fqn(q)),
      Self::UnboundFreeVariable(q) => write!(f, "Unbound free variable {}", fqn(q)),
      Self::InvalidBoundVariable(v) => write!(f, "Invalid bound or free variable: {v}"),
      Self::MalformedDefun(q) => write!(f, "Malformed defun: Body is not a lambda {}", fqn(q)),
      Self::PactExecNotInEnv => f.write_str("No pact exec found "),
      Self::PactStepNotInEnv => f.write_str("No pact stepfound "),
      Self::InvalidManagedCapIndex(i, q) => write!(f, "Invalid managed cap argument index {i} for function {}", fqn(q)),
      Self::ArgLengthMismatch(q, e, g) => write!(f, "Argument length mismatch for {}, expected {e}, got {g}", fqn(q)),
      Self::InvalidManagedCapKind(m) => write!(f, "Invalid managed cap kind {m}"),
      Self::NoSuchKeyInTable(t, k) => write!(f, "No such key {k} in table {}", render_table_name(t)),
      Self::EmptyCapStack => f.write_str("Attempted to pop or manipulate the capstack, but it was found to be empty"),
    }
  }
}

fn db(e: &DbError) -> String {
  match e {
    DbError::WriteError => "Error found while writing value".into(),
    DbError::RowReadDecodeFailure(k) => format!("Failed to deserialize but found value at key:{k}"),
    DbError::RowFound(t, k) => format!(
      "Value already found while in Insert mode in table {} at key \"{k}\"",
      render_table_name(t)
    ),
    DbError::NoRowFound(t, k) => format!(
      "No row found during update in table {} at key {k}",
      render_table_name(t)
    ),
    DbError::NoSuchTable(t) => format!("Table {} not found", render_table_name(t)),
    DbError::TableAlreadyExists(t) => format!("Table {} already exists", render_table_name(t)),
    DbError::TxAlreadyBegun(tx) => format!("Attempted to begin tx \"{tx}\", but a tx already has been initiated"),
    DbError::NotInTx(c) => format!("No Transaction currently in progress, cannot execute \"{c}\""),
    DbError::OpDisallowed => "Operation disallowed in read-only or sys-only mode".into(),
    DbError::MultipleRowsReturnedFromSingleWrite => "Multiple rows returned from single write".into(),
    DbError::Backend(t) => t.to_string(),
  }
}

impl fmt::Display for EvalError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use EvalError as E;
    if let Some(t) = self.defpact_text().or_else(|| self.module_text()) {
      return f.write_str(&t);
    }
    match self {
      E::ArrayOutOfBounds { len, index } => {
        write!(f, "Array index out of bounds. Length ({len}), Index ({index})")
      },
      E::Arithmetic(t) => write!(f, "Arithmetic exception: {t}"),
      E::Enumeration(t) => write!(f, "Enumeration error: {t}"),
      E::Decode(t) => write!(f, "Decoding error: {t}"),
      E::FloatingPoint(t) => write!(f, "Floating point error: {t}"),
      E::GasExceeded { limit, used } => write!(f, "Gas limit \"{limit}\"exceeded: {used}"),
      E::Interrupted => f.write_str("Interrupted by the host"),
      E::Invariant(i) => write!(f, "Fatal execution error, invariant violated: {i}"),
      E::NativeArguments { native, kinds } => {
        let kinds: Vec<&str> = kinds.iter().map(|k| k.name()).collect();
        write!(
          f,
          "Type error: failed to call native function {native} with argument(s) of type(s): {}",
          kinds.join(", ")
        )
      },
      E::Unhandled(t) => write!(f, "Program encountered an unhandled raised error: {t}"),
      E::CannotApplyPartialClosure => f.write_str("Attempted to apply a closure outside of native callsite"),
      E::ClosureAppliedToTooManyArgs => f.write_str("Attempted to apply a closure to too many arguments"),
      E::FormIllegalWithinDefcap(form) => write!(f, "Form illegal within defcap {form}"),
      E::RunTimeTypecheckFailure { got, expected } => write!(
        f,
        "Runtime typecheck failure, argument is {} , but expected type {expected}",
        got.name()
      ),
      E::NativeIsTopLevelOnly(n) => write!(f, "Top-level call used in module {n}"),
      E::ExpectedPactValue => f.write_str("Expected Pact Value, got closure or table reference"),
      E::PointNotOnCurve => f.write_str("Point lies outside of elliptic curve"),
      E::RuntimeRecursionDetected(q) => write!(f, "Recursion detected by the runtime. Recursing in function: {q}"),
      E::MaxCallDepthExceeded { limit } => write!(f, "Maximum call depth ({limit}) exceeded"),
      E::SpvVerification(t) => write!(f, "SPV verification failure: {t}"),
      E::Continuation(t) => write!(f, "Continuation Error: {t}"),
      E::ExpectedBoolValue(v) => write!(f, "expected bool value, got {v}"),
      E::ExpectedStringValue(v) => write!(f, "expected string value, got: {v}"),
      E::ExpectedCapToken(v) => write!(f, "expected capability token value, got: {v}"),
      E::ObjectIsMissingField(field, o) => write!(f, "Key \"{field}\" not found in object: {}", object(o)),
      E::NativeExecution { native, message } => {
        write!(f, "native execution failure, {native} failed with message: {message}")
      },
      E::OperationIsLocalOnly(n) => write!(f, "Operation only permitted in local execution mode: {n}"),
      E::CannotApplyValueToNonClosure => f.write_str("Cannot apply value to non-closure"),
      E::UnknownException(t) => write!(f, "Unknown exception: {t}"),
      E::InvalidNumArgs {
        callee,
        expected,
        actual,
      } => {
        let c = match callee {
          Callee::Lambda => "lambda".to_owned(),
          Callee::Defun(q) => format!("function {}", fqn(q)),
          Callee::Native(n) => format!("native function {n}"),
        };
        write!(
          f,
          "Incorrect number of arguments ({actual}) for {c} supplied; expected ({expected})"
        )
      },
      E::Keccak256(e) => write!(f, "Base64URL decode failed: {e}"),
      E::TimeOverflow => f.write_str("Time overflow : too far in the past or in the future"),
      E::Hyperlane(h) => write!(f, "Hyperlane native error: {h}"),
      E::HyperlaneDecode(h) => write!(f, "Hyperlane decode error: {h}"),
      E::Unsupported(n) => write!(f, "Native not supported by this evaluator: {n}"),
      _ => f.write_str(&self.message()),
    }
  }
}

impl EvalError {
  fn module_text(&self) -> Option<String> {
    use EvalError as E;
    Some(match self {
      E::InvalidManagedCap(q) => {
        format!("Install capability error: capability is not managed and cannot be installed: {q}")
      },
      E::CapNotInstalled(q) => format!("Managed capability not installed: {}", token(q)),
      E::CapAlreadyInstalled(q) => format!("Capability already installed: {}", token(q)),
      E::ModuleMemberDoesNotExist(q) => format!("Module member does not exist {}", fqn(q)),
      E::NoSuchKeySet(k) => format!("Cannot find keyset in database: {}", keyset_name(k)),
      E::CannotUpgradeInterface(m) => format!("Interface cannot be upgraded: {m}"),
      E::Db(e) => format!("Error during database operation: {}", db(e)),
      E::DynNameIsNotModRef(n) => format!("Attempted to use {n} as dynamic name, but it is not a modref"),
      E::ModuleDoesNotExist(m) => format!("Cannot find module: {m}"),
      E::ExpectedModule(m) => format!("Expected module, found interface: {m}"),
      E::HashNotBlessed(m, h) => format!("Execution aborted, hash not blessed for module {m}: {}", hash(h)),
      E::EventDoesNotMatchModule(m) => format!("Emitted event does not match module: {m}"),
      E::InvalidEventCap(q) => format!("Invalid event capability {}", fqn(q)),
      E::RootNamespaceInstall => "Namespace installation error: cannot install in root namespace".to_owned(),
      E::MismatchingKeysetNamespace(ns) => format!("Error defining keyset, namespace mismatch, expected {}", ns.0),
      E::UserGuardMustBeADefun(q, k) => format!("User guard closure {q} must be defun, got{}", def_kind_text(k)),
      E::WriteValueDidNotMatchSchema(sc, row) => format!(
        "Attempted insert failed due to schema mismatch. Expected: {}, received {}",
        schema(sc),
        object(row)
      ),
      E::InvalidKeysetFormat(ks) => format!(
        "Invalid keyset format: {}",
        PactValue::Guard(std::sync::Arc::new(kda_pact_value::Guard::KeySet(ks.clone())))
      ),
      E::InvalidKeysetNameFormat(n) => format!("Invalid keyset name format: {n}"),
      E::CannotDefineKeysetOutsideNamespace => "Cannot define keyset outside of a namespace".to_owned(),
      E::NamespaceNotFound(n) => format!("Namespace not found: {n}"),
      E::InvalidCustomKeysetPredicate(t) => format!("Invalid custom predicate for keyset {t}"),
      E::ModuleAdminNotAcquired(m) => {
        format!("Module admin necessary for operation but has not been acquired:{m}")
      },
      _ => return None,
    })
  }

  fn defpact_text(&self) -> Option<String> {
    use EvalError as E;
    Some(match self {
      E::YieldOutsideDefPact => "Try to yield a value outside a running defpact execution".into(),
      E::NoActiveDefPactExec => "No active defpact execution in the environment".into(),
      E::NoYieldInDefPactStep(st) => format!(
        "No yield value found from previous pact step. Current step: {} defpact Id: {}",
        st.step, st.id.0
      ),
      E::InvalidDefPactStepSupplied { step, count } => format!(
        "DefPactStep does not match defpact properties: requested: {} step count:{count}",
        step.step
      ),
      E::DefPactIdMismatch { requested, current } => format!(
        "Requested defpact id: {} does not match context defpact id: {}",
        requested.0, current.0
      ),
      E::CCDefPactContinuation(st) => format!("Crosschain defpact continuation error: defpact id:{}", st.step),
      E::NestedDefPactParentRollbackMismatch { id, rollback, parent } => format!(
        "Nested defpact execution failed, parameter mismatch: defpact id: {} Rollback: {} Parent rollback:{}",
        id.0,
        haskell_bool(*rollback),
        haskell_bool(*parent)
      ),
      E::NestedDefPactParentStepCountMismatch { id, count, parent } => format!(
        "Nested defpact execution failed, parameter mismatch: PactId: {} step count: {count} Parent step count: {parent}",
        id.0
      ),
      E::NoPreviousDefPactExecutionFound(st) => {
        format!("No previous defpact execution found for defpact id:  {}", st.id.0)
      },
      E::DefPactAlreadyCompleted(st) => format!("Requested defpact already completed:  defpact id:{}", st.id.0),
      E::NestedDefPactNeverStarted(st) => {
        format!("Requested nested defpact never started: defpact id: {}", st.id.0)
      },
      E::NestedDefPactDoubleExecution(st) => {
        format!("Requested nested defpact double execution: defpact id: {}", st.id.0)
      },
      E::MultipleOrNestedDefPactExecFound(id) => {
        format!(
          "defpact execution context already in the environment:  defpact id: {}",
          id.0
        )
      },
      E::DefPactStepHasNoRollback(st) => format!("Step has no rollback: defpact id: {}", st.id.0),
      E::DefPactStepNotInEnvironment => "No DefPactStep in the environment".into(),
      E::NoDefPactIdAndExecEnvSupplied => "No defpact id or execution environment supplied".into(),
      E::EnforcePactVersionFailure { min, max } => format!(
        "Enforce pact-version failed: Current Version: {} Minimum Version: {min} {}",
        crate::error::PACT_VERSION,
        max
          .as_ref()
          .map_or_else(String::new, |v| format!("Maximum Version: {v}"))
      ),
      E::EnforcePactVersionParseFailure(t) => {
        format!("Enforce pact-version failed: Could not parse {t}, expect list of dot-separated integers")
      },
      E::DefPactRollbackMismatch { step, exec_rollback } => format!(
        "Rollback mismatch in DefPactStep and defpact execution environment: defpact id: {} step rollback: {} DefPactExec rollback: {}",
        step.id.0,
        haskell_bool(step.rollback),
        haskell_bool(*exec_rollback)
      ),
      E::DefPactStepMismatch { step, exec_step } => format!(
        "Step mismatch in DefPactStep and defpact execution environment: defpact id: {} step: {} DefPactExec step: {}",
        step.id.0,
        step.step,
        u64::from(*exec_step) + 1
      ),
      E::NestedDefpactsNotAdvanced(id) => format!("Nested defpact not advanced {}", id.0),
      E::NotInDefPactExecution => "Attempted to fetch defpact data, but currently not within defpact execution".into(),
      E::YieldProvenanceDoesNotMatch { got, expected } => {
        let prov = |(c, h): &(kda_pact_value::Text, ModuleHash)| format!("(Provenance {c} {})", hash(h));
        let expected: Vec<String> = expected.iter().map(prov).collect();
        text_and_list(
          &format!("Yield provenance does not match, received {}, expected ", prov(got)),
          &expected,
        )
      },
      E::EntityNotAllowedInDefPact(q) => format!(
        "Pact 5 does not support entity expressions in defpact {q}. Please ensure your defpact steps have the correct number of expressions"
      ),
      E::TypecheckingFailure(m, details) => format!("static typechecking failed for {m}\n{details}"),
      _ => return None,
    })
  }
}

fn haskell_bool(b: bool) -> &'static str {
  if b { "True" } else { "False" }
}

impl fmt::Display for HyperlaneError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::FailedToFindKey(k) => write!(f, "Failed to find key in object: {k}"),
      Self::NumberOutOfBounds(k) => write!(f, "Object key {k} was out of bounds"),
      Self::InvalidBase64(k) => write!(f, "Invalid base64 encoding on field {k}"),
      Self::IncorrectSize(k, e, g) => write!(f, "Incorrect binary data size {k}. Expected: {e}, but got {g}"),
      Self::InvalidChainId(m) => write!(f, "Failed to decode chainId: {m}"),
    }
  }
}

impl fmt::Display for HyperlaneDecodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::Base64 => "Failed to base64-decode token message",
      Self::Binary => "Decoding error: binary decoding failed",
      Self::ParseRecipient => "Could not parse recipient into a guard",
    })
  }
}

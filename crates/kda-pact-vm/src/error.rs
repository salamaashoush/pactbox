//! Runtime errors and their on-chain text.

use kda_pact_db::DbError;
use kda_pact_ir::Span;
use kda_pact_ir::def::DefKind;
use kda_pact_ir::error::{LowerError, abbrev, comma_separated, thsep};
use std::sync::Arc;

use kda_pact_value::{
  CapabilityGuard, DefPactId, FullyQualifiedName, KeySet, KeySetName, KeySetPredicate, ModuleHash, ModuleName,
  NamespaceName, Object, PactValue, QualifiedName, Schema, TableName, Text, Type,
};

use crate::state::{QualCap, StackFrame};

pub type Result<T> = std::result::Result<T, Box<PactError>>;

/// An error with the call stack and location it was raised at.
#[derive(Clone, Debug)]
pub struct PactError {
  pub kind: ErrorKind,
  /// Innermost last.
  pub stack: Vec<StackFrame>,
  /// Where the chain reports the error. An error in applying a function
  /// (its arity, argument and return types, its charge) is reported at the
  /// function there.
  pub span: Span,
  /// The call site of a function whose application raised the error,
  /// which is where the REPL reports it.
  pub call_site: Option<Span>,
}

#[derive(Clone, Debug)]
pub enum ErrorKind {
  /// Aborts the transaction; nothing catches it.
  Eval(EvalError),
  /// Caught by `try` and `enforce-one`.
  User(UserError),
  Lower(LowerError),
  /// A lexer or parser error, already rendered.
  Syntax(Text),
}

impl PactError {
  #[must_use]
  pub fn new(kind: ErrorKind, stack: Vec<StackFrame>, span: Span) -> Self {
    Self {
      kind,
      stack,
      span,
      call_site: None,
    }
  }

  /// Where the REPL reports the error.
  #[must_use]
  pub fn repl_span(&self) -> &Span {
    self.call_site.as_ref().unwrap_or(&self.span)
  }

  #[must_use]
  pub fn is_recoverable(&self) -> bool {
    matches!(self.kind, ErrorKind::User(_))
  }

  /// The result's `type` field.
  #[must_use]
  pub fn on_chain_type(&self) -> &'static str {
    match self.kind {
      ErrorKind::Eval(_) | ErrorKind::Lower(_) => "EvalError",
      ErrorKind::User(_) => "TxFailure",
      ErrorKind::Syntax(_) => "SyntaxError",
    }
  }

  /// The result's `message` field.
  #[must_use]
  pub fn on_chain_message(&self) -> String {
    match &self.kind {
      ErrorKind::Eval(e) => e.message(),
      ErrorKind::User(e) => e.message(),
      ErrorKind::Lower(e) => e.message(),
      ErrorKind::Syntax(t) => t.chars().take(256).collect(),
    }
  }

  /// The result's `info` field: the innermost frame's name with its hash,
  /// or `<toplevel>`, then the 0-based line.
  #[must_use]
  pub fn on_chain_info(&self) -> String {
    let origin = match self.stack.last() {
      Some(f) => render_fqn_hash(&f.name),
      None => "<toplevel>".to_owned(),
    };
    format!("{origin}:{}", self.span.start.line)
  }
}

/// The kind of a value as error messages name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
  Integer,
  Decimal,
  Bool,
  String,
  Guard,
  Time,
  Unit,
  List,
  Object,
  Table,
  Closure,
  ModRef,
  CapToken,
}

impl ArgKind {
  #[must_use]
  pub fn of(v: &PactValue) -> Self {
    match v {
      PactValue::String(_) => Self::String,
      PactValue::Integer(_) => Self::Integer,
      PactValue::Decimal(_) => Self::Decimal,
      PactValue::Bool(_) => Self::Bool,
      PactValue::Unit => Self::Unit,
      PactValue::Time(_) => Self::Time,
      PactValue::List(_) => Self::List,
      PactValue::Object(_) => Self::Object,
      PactValue::Guard(_) => Self::Guard,
      PactValue::ModRef(_) => Self::ModRef,
      // The reference renders a capability token's kind as a closure.
      PactValue::CapToken(_) => Self::Closure,
      PactValue::Table(_) => Self::Table,
    }
  }

  /// The kind an expected type reports; `any` reports `object`.
  #[must_use]
  pub fn of_type(t: &Type) -> Self {
    use kda_pact_value::PrimType as P;
    match t {
      Type::Prim(P::Integer) => Self::Integer,
      Type::Prim(P::Decimal) => Self::Decimal,
      Type::Prim(P::Bool) => Self::Bool,
      Type::Prim(P::String) => Self::String,
      Type::Prim(P::Guard) => Self::Guard,
      Type::Prim(P::Time) => Self::Time,
      Type::Prim(P::Unit) => Self::Unit,
      Type::List(_) | Type::AnyList => Self::List,
      Type::ModRef(_) => Self::ModRef,
      Type::Object(_) | Type::AnyObject | Type::Any => Self::Object,
      Type::Table(_) => Self::Table,
      Type::CapToken => Self::CapToken,
    }
  }

  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Integer => "integer",
      Self::Decimal => "decimal",
      Self::Bool => "bool",
      Self::String => "string",
      Self::Guard => "guard",
      Self::Time => "time",
      Self::Unit => "unit",
      Self::List => "list",
      Self::Object => "object",
      Self::Table => "table",
      Self::Closure => "closure",
      Self::ModRef => "modref",
      Self::CapToken => "cap-token",
    }
  }
}

/// A Pact version: dot-separated integers, compared component-wise.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub Vec<i64>);

/// The version this evaluator reproduces, as text.
pub const PACT_VERSION: &str = "5.4.1";

impl Version {
  /// [`PACT_VERSION`].
  #[must_use]
  pub fn current() -> Self {
    Self(vec![5, 4, 1])
  }

  /// The reference's version parser: decimal components separated by `.`,
  /// each accumulated in a wrapping 64-bit `Int`; the empty text is the
  /// empty version.
  #[must_use]
  pub fn parse(t: &str) -> Option<Self> {
    if t.is_empty() {
      return Some(Self(Vec::new()));
    }
    t.split('.')
      .map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| {
          part
            .bytes()
            .fold(0i64, |n, b| n.wrapping_mul(10).wrapping_add(i64::from(b - b'0')))
        })
      })
      .collect::<Option<Vec<_>>>()
      .map(Self)
  }
}

impl std::fmt::Display for Version {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    for (i, n) in self.0.iter().enumerate() {
      if i > 0 {
        f.write_str(".")?;
      }
      write!(f, "{n}")?;
    }
    Ok(())
  }
}

/// A defpact step as the defpact errors report it.
/// A database failure as the evaluator raises it: the reference's
/// `DbOpError`, or an unknown exception for a failure of the storage engine.
impl From<DbError> for EvalError {
  fn from(e: DbError) -> Self {
    match e {
      DbError::Backend(t) => Self::UnknownException(t),
      e => Self::Db(e),
    }
  }
}

#[derive(Clone, Debug)]
pub struct StepInfo {
  pub id: DefPactId,
  pub step: i64,
  pub rollback: bool,
}

#[derive(Clone, Debug)]
pub enum EvalError {
  ArrayOutOfBounds {
    len: usize,
    index: kda_pact_num::Integer,
  },
  Arithmetic(Text),
  Enumeration(Text),
  Decode(Text),
  FloatingPoint(Text),
  /// The limit and the new total, in gas.
  GasExceeded {
    limit: u64,
    used: u64,
  },
  /// The host stopped the transaction ([`crate::Machine::set_interrupt`]).
  /// A host that interrupts discards the transaction, so this never
  /// reaches a command's result.
  Interrupted,
  Invariant(Invariant),
  NativeArguments {
    native: &'static str,
    kinds: Vec<ArgKind>,
  },
  Unhandled(Text),
  YieldOutsideDefPact,
  NoActiveDefPactExec,
  NoYieldInDefPactStep(StepInfo),
  InvalidDefPactStepSupplied {
    step: StepInfo,
    count: u32,
  },
  DefPactIdMismatch {
    requested: DefPactId,
    current: DefPactId,
  },
  CCDefPactContinuation(StepInfo),
  NestedDefPactParentRollbackMismatch {
    id: DefPactId,
    rollback: bool,
    parent: bool,
  },
  NestedDefPactParentStepCountMismatch {
    id: DefPactId,
    count: u32,
    parent: u32,
  },
  NoPreviousDefPactExecutionFound(StepInfo),
  DefPactAlreadyCompleted(StepInfo),
  NestedDefPactNeverStarted(StepInfo),
  NestedDefPactDoubleExecution(StepInfo),
  MultipleOrNestedDefPactExecFound(DefPactId),
  DefPactStepHasNoRollback(StepInfo),
  DefPactStepNotInEnvironment,
  NoDefPactIdAndExecEnvSupplied,
  DefPactRollbackMismatch {
    step: StepInfo,
    exec_rollback: bool,
  },
  DefPactStepMismatch {
    step: StepInfo,
    exec_step: u32,
  },
  InvalidManagedCap(FullyQualifiedName),
  CapNotInstalled(QualCap),
  CapAlreadyInstalled(QualCap),
  ModuleMemberDoesNotExist(FullyQualifiedName),
  NoSuchKeySet(KeySetName),
  CannotUpgradeInterface(ModuleName),
  Db(DbError),
  DynNameIsNotModRef(Text),
  ModuleDoesNotExist(ModuleName),
  ExpectedModule(ModuleName),
  HashNotBlessed(ModuleName, ModuleHash),
  CannotApplyPartialClosure,
  ClosureAppliedToTooManyArgs,
  FormIllegalWithinDefcap(&'static str),
  RunTimeTypecheckFailure {
    got: ArgKind,
    expected: Type,
  },
  NativeIsTopLevelOnly(&'static str),
  EventDoesNotMatchModule(ModuleName),
  InvalidEventCap(FullyQualifiedName),
  NestedDefpactsNotAdvanced(DefPactId),
  ExpectedPactValue,
  NotInDefPactExecution,
  RootNamespaceInstall,
  PointNotOnCurve,
  YieldProvenanceDoesNotMatch {
    got: (Text, ModuleHash),
    expected: Vec<(Text, ModuleHash)>,
  },
  MismatchingKeysetNamespace(NamespaceName),
  /// The running version is outside `min..=max`.
  EnforcePactVersionFailure {
    min: Version,
    max: Option<Version>,
  },
  EnforcePactVersionParseFailure(Text),
  RuntimeRecursionDetected(QualifiedName),
  /// Call stack depth exceeded `limit` during recursive evaluation.
  MaxCallDepthExceeded {
    limit: u32,
  },
  SpvVerification(Text),
  Continuation(Text),
  UserGuardMustBeADefun(QualifiedName, DefKind),
  ExpectedBoolValue(PactValue),
  ExpectedStringValue(PactValue),
  ExpectedCapToken(PactValue),
  WriteValueDidNotMatchSchema(Schema, Arc<Object>),
  ObjectIsMissingField(Text, Arc<Object>),
  InvalidKeysetFormat(KeySet),
  InvalidKeysetNameFormat(Text),
  CannotDefineKeysetOutsideNamespace,
  NamespaceNotFound(Text),
  NativeExecution {
    native: &'static str,
    message: Text,
  },
  OperationIsLocalOnly(&'static str),
  CannotApplyValueToNonClosure,
  InvalidCustomKeysetPredicate(&'static str),
  ModuleAdminNotAcquired(ModuleName),
  /// A Haskell exception escaping evaluation; its text is not recorded.
  UnknownException(Text),
  InvalidNumArgs {
    callee: Callee,
    expected: usize,
    actual: usize,
  },
  EntityNotAllowedInDefPact(QualifiedName),
  /// The REPL's `typecheck` found errors in the module: their rendering.
  TypecheckingFailure(ModuleName, Text),
  /// An argument of `hash-keccak256` that is not unpadded base64url; the
  /// decoder's reason reaches the REPL's text, not the chain's.
  Keccak256(kda_pact_crypto::Base64Error),
  /// A time outside the range pact-5 #12 allows, unless `DisableSafeTime`.
  TimeOverflow,
  Hyperlane(HyperlaneError),
  HyperlaneDecode(HyperlaneDecodeError),
  /// A native this evaluator does not implement.
  Unsupported(&'static str),
}

#[derive(Clone, Debug)]
pub enum HyperlaneError {
  FailedToFindKey(Text),
  NumberOutOfBounds(Text),
  InvalidBase64(Text),
  IncorrectSize(Text, usize, usize),
  InvalidChainId(Text),
}

#[derive(Clone, Debug)]
pub enum HyperlaneDecodeError {
  Base64,
  Binary,
  ParseRecipient,
}

/// What `InvalidNumArgs` reports was under-applied.
#[derive(Clone, Debug)]
pub enum Callee {
  Lambda,
  Defun(FullyQualifiedName),
  Native(&'static str),
}

#[derive(Clone, Debug)]
pub enum Invariant {
  InvalidDefKind(DefKind, &'static str),
  DefConstNotEvaluated(FullyQualifiedName),
  ExpectedDefCap(FullyQualifiedName),
  ExpectedDefun(FullyQualifiedName),
  ExpectedDefPact(FullyQualifiedName),
  UnboundFreeVariable(FullyQualifiedName),
  InvalidBoundVariable(Text),
  MalformedDefun(FullyQualifiedName),
  PactExecNotInEnv,
  PactStepNotInEnv,
  InvalidManagedCapIndex(usize, FullyQualifiedName),
  ArgLengthMismatch(FullyQualifiedName, usize, usize),
  InvalidManagedCapKind(&'static str),
  NoSuchKeyInTable(TableName, Text),
  EmptyCapStack,
}

#[derive(Clone, Debug)]
pub enum UserError {
  Enforce(Text),
  OneShotCapAlreadyUsed,
  CapabilityNotGranted(QualCap),
  NoSuchObjectInDb(TableName, Text),
  KeysetPredicateFailure(KeySetPredicate, Vec<Text>),
  CapabilityPactGuardInvalidPactId { current: DefPactId, expected: DefPactId },
  EnvReadFunctionFailure(&'static str),
  VerifierFailure(Text, Text),
  CapabilityGuardNotAcquired(CapabilityGuard),
}

fn s(t: &str) -> String {
  t.to_owned()
}

fn dpid(id: &DefPactId) -> String {
  abbrev(&id.0, 20)
}

fn bool_text(b: bool) -> String {
  s(if b { "True" } else { "False" })
}

/// `ns.module.name.{hash}`.
#[must_use]
pub fn render_fqn_hash(f: &FullyQualifiedName) -> String {
  format!("{f}.{{{}}}", f.hash)
}

fn table_text(t: &TableName) -> String {
  kda_pact_db::render_table_name(t).to_string()
}

pub(crate) fn def_kind_text(k: &DefKind) -> &'static str {
  match k {
    DefKind::Defun => "defun",
    DefKind::Const => "defconst",
    DefKind::Cap => "defcap",
    DefKind::Pact => "defpact",
    DefKind::Table => "deftable",
    DefKind::Schema(_) => "defschema",
  }
}

pub(crate) fn predicate_text(p: &KeySetPredicate) -> String {
  match p {
    KeySetPredicate::KeysAll => s("keys-all"),
    KeySetPredicate::Keys2 => s("keys-2"),
    KeySetPredicate::KeysAny => s("keys-any"),
    KeySetPredicate::Custom(q) => q.to_string(),
    KeySetPredicate::CustomBare(b) => b.to_string(),
  }
}

impl EvalError {
  #[must_use]
  pub fn message(&self) -> String {
    let pieces = self
      .defpact_pieces()
      .or_else(|| self.module_pieces())
      .or_else(|| self.other_pieces())
      .or_else(|| self.native_pieces())
      .unwrap_or_default();
    thsep(&pieces)
  }

  fn defpact_pieces(&self) -> Option<Vec<String>> {
    use EvalError as E;
    Some(match self {
      E::YieldOutsideDefPact => vec![s("Failed to yield a value outside of a running defpact execution.")],
      E::NoActiveDefPactExec => vec![s("No active defpact execution found in the environment.")],
      E::NoYieldInDefPactStep(st) => vec![
        s("No yield value found from the previous defpact step. Current step:"),
        st.step.to_string(),
        s("defpact id:"),
        st.id.0.to_string(),
      ],
      E::InvalidDefPactStepSupplied { step, count } => vec![
        s("Step does not match defpact properties: Requested:"),
        step.step.to_string(),
        s("Step count:"),
        count.to_string(),
      ],
      E::DefPactIdMismatch { requested, current } => vec![
        s("Requested defpact id:"),
        dpid(requested),
        s("does not match context defpact id:"),
        dpid(current),
      ],
      E::CCDefPactContinuation(st) => vec![s("Cross-chain defpact continuation error: defpact id:"), dpid(&st.id)],
      E::NestedDefPactParentRollbackMismatch { id, rollback, parent } => vec![
        s("Nested defpact execution failed for defpact id:"),
        dpid(id),
        s("Parameter mismatch. Rollback:"),
        bool_text(*rollback),
        s("Parent rollback:"),
        bool_text(*parent),
      ],
      E::NestedDefPactParentStepCountMismatch { id, count, parent } => vec![
        s("Nested defpact execution failed for defpact id:"),
        dpid(id),
        s("Parameter mismatch. Step count:"),
        count.to_string(),
        s("Parent step count:"),
        parent.to_string(),
      ],
      E::NoPreviousDefPactExecutionFound(st) => {
        vec![s("No previous defpact execution found for defpact id: "), dpid(&st.id)]
      },
      E::DefPactAlreadyCompleted(st) => vec![
        s("Requested defpact execution already completed for defpact id:"),
        dpid(&st.id),
      ],
      E::NestedDefPactNeverStarted(st) => vec![
        s("Requested nested defpact execution never started for defpact id:"),
        dpid(&st.id),
      ],
      E::NestedDefPactDoubleExecution(st) => vec![
        s("Requested nested defpact double execution failed for defpact id:"),
        dpid(&st.id),
      ],
      E::MultipleOrNestedDefPactExecFound(id) => vec![
        s("Another defpact execution context is already running in the environment for defpact id:"),
        dpid(id),
      ],
      E::DefPactStepHasNoRollback(st) => vec![s("Step has no rollback in defpact id:"), dpid(&st.id)],
      E::DefPactStepNotInEnvironment => vec![s("No defpact step found in the environment.")],
      E::NoDefPactIdAndExecEnvSupplied => vec![s("No defpact id or execution environment supplied.")],
      E::DefPactRollbackMismatch { step, exec_rollback } => vec![
        s("Rollback mismatch in defpact step and defpact execution environment for defpact id:"),
        dpid(&step.id),
        s("Step rollback:"),
        bool_text(step.rollback),
        s("Execution environment rollback:"),
        bool_text(*exec_rollback),
      ],
      E::DefPactStepMismatch { step, exec_step } => vec![
        s("Step mismatch in DefPactStep and defpact execution environment for defpact id:"),
        dpid(&step.id),
        s("Step:"),
        step.step.to_string(),
        s("Execution environment step:"),
        (u64::from(*exec_step) + 1).to_string(),
      ],
      E::NestedDefpactsNotAdvanced(id) => {
        vec![
          s("Nested defpact execution failed to advanced for defpact id:"),
          dpid(id),
        ]
      },
      E::NotInDefPactExecution => vec![s(
        "Attempt to fetch defpact data failed because there's no defpact currently being executed.",
      )],
      _ => return None,
    })
  }

  fn module_pieces(&self) -> Option<Vec<String>> {
    use EvalError as E;
    Some(match self {
      E::YieldProvenanceDoesNotMatch { got, expected } => {
        let prov = |(c, h): &(Text, ModuleHash)| thsep(&[s("Provenance"), abbrev(c, 10), abbrev(&h.to_string(), 20)]);
        let mut p = vec![
          s("Yield provenance does not match, received:"),
          prov(got),
          s(", expected:"),
        ];
        p.extend(expected.iter().map(prov));
        p
      },
      E::EntityNotAllowedInDefPact(q) => vec![
        s("Pact 5 does not support entity expressions in defpact"),
        format!("{q}."),
        s(" Please ensure your defpact steps have the correct number of expressions"),
      ],
      E::TypecheckingFailure(m, details) => {
        vec![
          s("static typechecking failed for"),
          m.to_string(),
          format!("\n{details}"),
        ]
      },
      E::InvalidManagedCap(f) => vec![
        s("Install capability failed. Capability is not declared as a managed capability and cannot be installed."),
        f.to_string(),
      ],
      E::CapNotInstalled(q) => vec![
        s("Managed capability"),
        q.name.to_string(),
        s(
          "was not installed. Check the sigs field or the arguments to verify that the capability is specified correctly.",
        ),
      ],
      E::CapAlreadyInstalled(q) => vec![s("Capability"), q.name.to_string(), s("already installed.")],
      E::ModuleMemberDoesNotExist(f) => vec![s("Module member does not exist:"), f.to_string()],
      E::NoSuchKeySet(k) => vec![s("Cannot find keyset in the database:"), k.to_string()],
      E::CannotUpgradeInterface(m) => vec![s("Interface cannot be upgraded:"), m.to_string()],
      E::Db(e) => {
        let mut p = vec![s("Error during database operation:")];
        p.extend(db_pieces(e));
        p
      },
      E::DynNameIsNotModRef(n) => vec![
        s("Attempt to use"),
        abbrev(n, 25),
        s("as a dynamic name failed because it is not a valid modref."),
      ],
      E::ModuleDoesNotExist(m) => vec![s("Cannot find module:"), m.to_string()],
      E::ExpectedModule(m) => vec![s("Expected module, found interface:"), m.to_string()],
      E::HashNotBlessed(m, h) => vec![
        s("Execution aborted, hash not blessed for module:"),
        m.to_string(),
        s("with hash"),
        h.to_string(),
      ],
      E::FormIllegalWithinDefcap(f) => vec![s("Form not allowed within a defcap declaration."), s(f)],
      E::EventDoesNotMatchModule(m) => vec![s("Emitted event does not match module:"), m.to_string()],
      E::InvalidEventCap(f) => vec![s("Invalid event capability:"), f.to_string()],
      E::RootNamespaceInstall => {
        vec![s(
          "Namespace installation failed. Cannot install modules in the root namespace.",
        )]
      },
      E::MismatchingKeysetNamespace(ns) => vec![
        s("Defining keyset failed because of a namespace mismatch. Expected namespace:"),
        abbrev(&ns.0, 10),
      ],
      E::UserGuardMustBeADefun(q, k) => vec![
        s("User guard closure"),
        q.to_string(),
        s("must be in a defun declaration, but got:"),
        s(def_kind_text(k)),
      ],
      E::WriteValueDidNotMatchSchema(sc, _) => {
        vec![
          s("Insert failed because of a schema mismatch with"),
          sc.name.to_string(),
        ]
      },
      E::InvalidKeysetFormat(_) => {
        vec![s(
          "Invalid keyset format. Check that keys have the right length and signature scheme.",
        )]
      },
      E::InvalidKeysetNameFormat(n) => vec![s("Invalid keyset name format:"), abbrev(n, 20)],
      E::CannotDefineKeysetOutsideNamespace => vec![s("Cannot define keyset outside of a namespace.")],
      E::NamespaceNotFound(n) => vec![s("Namespace not found:"), abbrev(n, 10)],
      E::InvalidCustomKeysetPredicate(t) => vec![s("Invalid custom predicate for keyset:"), abbrev(t, 20)],
      E::ModuleAdminNotAcquired(m) => vec![
        s("Module admin is necessary for operation but has not been acquired:"),
        m.to_string(),
      ],
      _ => return None,
    })
  }

  fn other_pieces(&self) -> Option<Vec<String>> {
    use EvalError as E;
    Some(match self {
      E::ArrayOutOfBounds { len, index } => {
        vec![format!("Array index out of bounds. Length: {len}, Index: {index}")]
      },
      E::Arithmetic(t) => vec![s("Arithmetic exception:"), t.to_string()],
      E::Enumeration(t) => vec![s("Enumeration error:"), t.to_string()],
      E::Decode(t) => vec![s("Decoding error:"), t.to_string()],
      E::FloatingPoint(t) => vec![s("Floating point error:"), t.to_string()],
      E::GasExceeded { limit, used } => vec![format!("Gas limit \"{limit}\"exceeded: {used}")],
      E::Interrupted => vec![s("Interrupted by the host")],
      E::Invariant(i) => vec![
        s("Execution Invariant error, please report this to the Pact team @kadena:"),
        i.message(),
      ],
      E::NativeArguments { native, kinds } => {
        let mut p = vec![
          s("Type error: failed to call native function"),
          format!("{native},"),
          s("with argument(s) of type(s):"),
        ];
        p.extend(comma_separated(kinds.iter().map(|k| k.name().to_owned())));
        p
      },
      E::Unhandled(t) => vec![s("Program encountered an unhandled error:"), t.to_string()],
      E::CannotApplyPartialClosure => vec![s("Failed to apply a partial closure outside of the native callsite.")],
      E::ClosureAppliedToTooManyArgs => {
        vec![s(
          "Failed to apply a function or closure because there were too many arguments.",
        )]
      },
      E::RunTimeTypecheckFailure { got, expected } => vec![
        s("Type check failed. The argument is "),
        s(got.name()),
        s("but the expected type is "),
        s(ArgKind::of_type(expected).name()),
      ],
      E::NativeIsTopLevelOnly(n) => vec![s("Top-level call used in module:"), s(n)],
      E::ExpectedPactValue => vec![s("Expected a Pact value, but got a closure or table reference.")],
      E::PointNotOnCurve => vec![s("Point lies outside of the elliptic curve.")],
      E::RuntimeRecursionDetected(q) => vec![s("Recursion detected by the runtime in function:"), q.to_string()],
      E::MaxCallDepthExceeded { limit } => vec![format!("Maximum call depth ({limit}) exceeded.")],
      E::SpvVerification(t) => vec![s("SPV verification failure:"), t.to_string()],
      E::Continuation(t) => vec![s("Continuation error:"), t.to_string()],
      E::ExpectedBoolValue(v) => vec![s("Expected Boolean value, but got:"), s(ArgKind::of(v).name())],
      E::ExpectedStringValue(v) => vec![s("Expected string value, but got:"), s(ArgKind::of(v).name())],
      E::ExpectedCapToken(v) => vec![s("Expected capability token value, but got:"), s(ArgKind::of(v).name())],
      E::ObjectIsMissingField(f, _) => vec![s("Key"), abbrev(f, 10), s("not found in object.")],
      E::NativeExecution { native, message } => vec![
        s("Native execution failed for"),
        s(native),
        s("with the message:"),
        message.to_string(),
      ],
      E::OperationIsLocalOnly(n) => vec![s("Operation only permitted in local execution mode:"), s(n)],
      E::CannotApplyValueToNonClosure => vec![s("Cannot apply value to a non-closure.")],
      E::UnknownException(_) => vec![s("Unknown exception")],
      E::InvalidNumArgs {
        callee,
        expected,
        actual,
      } => {
        let c = match callee {
          Callee::Lambda => s("lambda"),
          Callee::Defun(q) => format!("user function {q}"),
          Callee::Native(n) => format!("native function {n}"),
        };
        vec![format!(
          "Incorrect number of arguments ({actual}) for {c} supplied; expected {expected}"
        )]
      },
      E::Keccak256(_) => vec![s("Keccak256 Hashing failure: Base64URL decode failed")],
      E::TimeOverflow => vec![s("Time overflow")],
      E::Unsupported(n) => vec![s("Native not supported by this evaluator:"), s(n)],
      _ => return None,
    })
  }

  fn native_pieces(&self) -> Option<Vec<String>> {
    use EvalError as E;
    Some(match self {
      E::Hyperlane(h) => {
        let detail = match h {
          HyperlaneError::FailedToFindKey(k) => thsep(&[s("Failed to find key in object:"), k.to_string()]),
          HyperlaneError::NumberOutOfBounds(k) => thsep(&[s("Object key"), k.to_string(), s("was out of bounds.")]),
          HyperlaneError::InvalidBase64(k) => thsep(&[s("Invalid base64 encoding on field:"), k.to_string()]),
          HyperlaneError::IncorrectSize(k, e, g) => thsep(&[
            s("Incorrect binary data size."),
            format!("{k}. Expected:"),
            format!("{e}, but got:"),
            g.to_string(),
          ]),
          HyperlaneError::InvalidChainId(_) => s("Failed to decode chainId."),
        };
        vec![s("Hyperlane native error:"), detail]
      },
      E::HyperlaneDecode(h) => vec![
        s("Hyperlane decode error:"),
        s(match h {
          HyperlaneDecodeError::Base64 => "Failed to base64-decode token message.",
          HyperlaneDecodeError::Binary => "Decoding error: binary decoding failed.",
          HyperlaneDecodeError::ParseRecipient => "Could not parse recipient into a guard",
        }),
      ],
      E::EnforcePactVersionFailure { min, max } => vec![
        s("Enforcement of Pact version failed. Current version:"),
        s(PACT_VERSION),
        s("Minimum version:"),
        min.to_string(),
        max
          .as_ref()
          .map_or_else(String::new, |v| format!("Maximum version: {v}")),
      ],
      E::EnforcePactVersionParseFailure(t) => vec![
        s("Enforcement of Pact version failed: Could not parse"),
        t.to_string(),
        s(", expect a list of dot-separated integers."),
      ],
      _ => return None,
    })
  }
}

fn db_pieces(e: &DbError) -> Vec<String> {
  match e {
    DbError::WriteError => vec![s("Database error: Writing failed because of an error.")],
    DbError::RowReadDecodeFailure(k) => vec![s("Deserialization failed for the value at key:"), abbrev(k, 10)],
    DbError::RowFound(t, k) => vec![
      s("Insert failed because the value already exists in the table:"),
      table_text(t),
      s("at key"),
      format!("\"{}\"", abbrev(k, 10)),
    ],
    DbError::NoRowFound(t, k) => vec![
      s("Update failed because no row was found in table:"),
      table_text(t),
      s("at key"),
      format!("\"{}\"", abbrev(k, 10)),
    ],
    DbError::NoSuchTable(t) => vec![
      s("Table access failed because table"),
      table_text(t),
      s("was not found."),
    ],
    DbError::TableAlreadyExists(t) => vec![
      s("Creation of user table"),
      table_text(t),
      s("failed because the table already exists."),
    ],
    DbError::TxAlreadyBegun(_) => {
      vec![s(
        "Starting a new transaction failed because a transaction has already been initiated.",
      )]
    },
    DbError::NotInTx(c) => vec![
      s("Cannot execute"),
      s(c),
      s("because no transaction is currently in progress."),
    ],
    DbError::OpDisallowed => vec![s("Operation is not allowed in read-only or system-only mode.")],
    DbError::MultipleRowsReturnedFromSingleWrite => vec![s("Multiple rows were returned from a single write.")],
    DbError::Backend(t) => vec![t.to_string()],
  }
}

impl Invariant {
  fn message(&self) -> String {
    use Invariant as I;
    let f = render_fqn_hash;
    match self {
      I::InvalidDefKind(k, t) => format!("Invalid def kind, received {} {t}", def_kind_text(k)),
      I::DefConstNotEvaluated(q) => format!("Defconst was not evaluated prior to execution: {}", f(q)),
      I::ExpectedDefCap(q) => format!("Expected a defcap for free variable {}", f(q)),
      I::ExpectedDefun(q) => format!("Expected a defun for free variable {}", f(q)),
      I::ExpectedDefPact(q) => format!("Expected a defpact for free variable {}", f(q)),
      I::UnboundFreeVariable(q) => format!("Unbound free variable {}", f(q)),
      I::InvalidBoundVariable(v) => format!("Invalid bound or free variable: {v}"),
      I::MalformedDefun(q) => format!("Malformed defun: Body is not a lambda {}", f(q)),
      I::PactExecNotInEnv => s("No pact exec found in env"),
      I::PactStepNotInEnv => s("No pact step found in env"),
      I::InvalidManagedCapIndex(i, q) => format!("Invalid managed cap argument index {i} for function {q}"),
      I::ArgLengthMismatch(q, e, g) => format!("Argument length mismatch for {} , expected {e}, got {g}", f(q)),
      I::InvalidManagedCapKind(m) => format!("Invalid managed cap kind {m}"),
      I::NoSuchKeyInTable(t, k) => format!("No such key {k} in table {}", table_text(t)),
      I::EmptyCapStack => s("Attempted to pop or manipulate the capstack, but it was found to be empty"),
    }
  }
}

impl UserError {
  #[must_use]
  pub fn message(&self) -> String {
    use UserError as U;
    let pieces: Vec<String> = match self {
      U::Enforce(t) => return t.chars().take(256).collect(),
      U::OneShotCapAlreadyUsed => vec![s("Managed capabilities can only be used once.")],
      U::CapabilityNotGranted(q) => vec![s("The required capability has not been granted:"), q.name.to_string()],
      U::NoSuchObjectInDb(t, k) => vec![
        s("No value found in table"),
        table_text(t),
        s("for key:"),
        abbrev(k, 10),
      ],
      U::KeysetPredicateFailure(p, keys) => {
        let mut out = vec![s("Keyset failure ("), predicate_text(p), s("): ")];
        out.extend(comma_separated(keys.iter().map(|k| abbrev(k, 10))));
        out
      },
      U::CapabilityPactGuardInvalidPactId { current, expected } => vec![
        s("Pact guard failed because of an invalid pact id. Expected:"),
        format!("{},", dpid(expected)),
        s("but got:"),
        dpid(current),
      ],
      U::EnvReadFunctionFailure(n) => vec![s(n), s("failed. Invalid format or missing key.")],
      U::VerifierFailure(v, m) => vec![
        s("Verifier"),
        v.to_string(),
        s("failed with the message:"),
        m.to_string(),
      ],
      U::CapabilityGuardNotAcquired(g) => vec![s("Capability not acquired:"), g.name.to_string()],
    };
    thsep(&pieces)
  }
}

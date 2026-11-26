//! The mutable state of one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_db::{DefPactExec, DefRef, Namespace, StoredModule, Yield};
use kda_pact_ir::Span;
use kda_pact_ir::def::DefKind;
use kda_pact_value::{DefPactId, FullyQualifiedName, ModuleHash, ModuleName, PactValue, QualifiedName, Text};

/// A capability token named without its module hash, the form signatures
/// scope to and the granted set holds.
#[derive(Clone, Debug)]
pub struct QualCap {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
}

impl PartialEq for QualCap {
  fn eq(&self, other: &Self) -> bool {
    self.name == other.name && crate::compare::values_eq(&self.args, &other.args)
  }
}

#[derive(Clone, Debug)]
pub struct CapSlot {
  pub cap: QualCap,
  /// Capabilities composed into this one, which live as long as it does.
  pub composed: Vec<QualCap>,
}

#[derive(Clone, Debug)]
pub enum Managed {
  /// `@managed` alone: a one-shot capability.
  Auto { used: bool },
  /// `@managed param manager`.
  Param {
    manager: FullyQualifiedName,
    value: PactValue,
    index: usize,
  },
}

#[derive(Clone, Debug)]
pub struct ManagedCap {
  /// The token without its managed argument; installed caps are unique by
  /// it.
  pub cap: QualCap,
  /// The token as installed.
  pub original: QualCap,
  pub managed: Managed,
}

#[derive(Clone, Debug, Default)]
pub struct CapState {
  /// Innermost last.
  pub slots: Vec<CapSlot>,
  pub managed: Vec<ManagedCap>,
  pub module_admin: BTreeSet<ModuleName>,
  /// Caps installed by `install-capability` rather than by a signature.
  pub autonomous: Vec<QualCap>,
  /// Caps whose defcap body is running.
  pub being_evaluated: Vec<QualCap>,
}

impl CapState {
  /// Every granted capability: each slot's cap and its composed caps.
  pub fn granted(&self) -> impl Iterator<Item = &QualCap> {
    self
      .slots
      .iter()
      .flat_map(|s| std::iter::once(&s.cap).chain(s.composed.iter()))
  }

  #[must_use]
  pub fn is_granted(&self, cap: &QualCap) -> bool {
    self.granted().any(|c| c == cap)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
  Defun,
  Defcap,
  DefPact,
}

#[derive(Clone, Debug)]
pub struct StackFrame {
  pub name: FullyQualifiedName,
  pub args: Vec<PactValue>,
  pub kind: FrameKind,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct PactEvent {
  pub name: Text,
  pub args: Vec<PactValue>,
  pub module: ModuleName,
  pub module_hash: ModuleHash,
}

/// The step a continuation, or a running defpact, is at.
#[derive(Clone, Debug)]
pub struct DefPactStep {
  pub step: i64,
  pub rollback: bool,
  pub id: DefPactId,
  pub resume: Option<Yield>,
}

/// Definitions and modules loaded so far in the transaction.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
  pub defs: BTreeMap<FullyQualifiedName, DefRef>,
  pub modules: BTreeMap<ModuleName, Arc<StoredModule>>,
  /// Bare names in scope at top level: deployed modules' members and
  /// imports.
  pub top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  pub namespace: Option<Namespace>,
}

/// What `try` and `enforce-one` restore when they handle an error.
#[derive(Clone, Debug)]
pub struct Saved {
  pub caps: CapState,
  pub stack_len: usize,
}

#[derive(Clone, Debug, Default)]
pub struct State {
  pub caps: CapState,
  /// Innermost last.
  pub stack: Vec<StackFrame>,
  /// In emission order.
  pub events: Vec<PactEvent>,
  pub loaded: Loaded,
  pub defpact: Option<DefPactExec>,
  pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug)]
pub struct Warning {
  pub span: Span,
  pub text: Text,
}

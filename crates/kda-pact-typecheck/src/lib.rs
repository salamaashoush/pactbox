//! Static type checking of Pact modules.
//!
//! The checker infers a type for every definition of a lowered module and
//! reports each place where the code cannot be well typed, without
//! stopping at the first. It is Hindley-Milner inference with three
//! extensions Pact needs:
//!
//! - Objects and tables are typed by rows: a schema type or object literal
//!   is a closed row, a field access on an unknown object opens a row with
//!   that field, so functions over "any object with a `balance`" infer and
//!   generalise. The partial object `update` writes is a subset
//!   constraint on rows.
//! - Natives whose typing depends on their operands (`+` on numbers,
//!   strings, lists and objects; mixed integer and decimal arithmetic;
//!   `contains`, `at` with a computed key, `take`) are constraints solved
//!   once the operand types are known, and stay in a function's scheme
//!   while they are not.
//! - `*` is the type of values only known at run time: the `*`, `list`
//!   and `object` annotations, list literals and `if` branches whose
//!   types disagree, and calls through a module reference whose interface
//!   is unknown. Every type is consistent with `*`, so code whose types
//!   only the runtime knows is not reported.
//!
//! Module references are typed by the interfaces they implement; a module
//! named in the code must implement what the context requires, while a
//! reference of a weaker static type may be passed on, as the runtime
//! checks it at the boundary. References to different modules, as the
//! branches of an `if` or the elements of a list, have the interfaces all
//! of them implement. A call through a reference has the type its
//! interfaces declare: lowering holds every implementation to the
//! declaration exactly, and interfaces cannot be upgraded.

mod defs;
mod expr;
mod interface;
mod natives;
mod solve;
mod ty;
mod unify;

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{Interface, Module, ModuleData, Span};
use kda_pact_value::{ModuleHash, ModuleName, Text, Type};

pub use crate::interface::{Callable, CapabilityMeta, Member, MemberKind, ModuleInterface, Param, Typed};
use crate::ty::{Constraint, Scheme, Ty};
use crate::unify::Vars;

/// Where the checker finds the modules and interfaces a module refers to.
pub trait ModuleSource {
  fn module(&self, name: &ModuleName) -> Option<ModuleData>;
}

/// A type error at a place in the source.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
  pub span: Span,
  pub message: String,
  /// The declarations the error is measured against, such as the
  /// interface member a call through a module reference must match.
  pub related: Vec<Related>,
}

/// A place elsewhere that explains a diagnostic.
#[derive(Clone, Debug, PartialEq)]
pub struct Related {
  pub span: Span,
  pub message: String,
}

/// The inferred type of one definition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
  pub name: Text,
  pub ty: String,
  /// A function's, capability's or defpact's parameter types, each where
  /// inference fixed it completely (no variable, `*` or open row); empty
  /// for other definitions.
  pub params: Vec<Option<Type>>,
  /// The definition's result type (a constant's or table's own type), where
  /// inference fixed it completely. Objects of an inferred row type are
  /// unnamed schemas.
  pub result: Option<Type>,
}

/// The inferred type of a local binder (`let`/`let*`), keyed by its name
/// and the span of its initializer expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalType {
  pub name: Text,
  pub value_span: Span,
  pub ty: String,
  pub fixed: Option<Type>,
}

#[derive(Clone, Debug)]
pub struct Report {
  pub module: ModuleName,
  /// In definition order, and in source order within a definition.
  pub diagnostics: Vec<Diagnostic>,
  /// Every definition that has a type, in definition order.
  pub signatures: Vec<Signature>,
  /// Inferred types for unannotated `let`/`let*` bindings in the module.
  pub locals: Vec<LocalType>,
}

impl Report {
  #[must_use]
  pub fn is_ok(&self) -> bool {
    self.diagnostics.is_empty()
  }
}

/// A constraint waiting for its types, with the native it came from and
/// where it was applied.
#[derive(Clone, Debug)]
struct Pending {
  native: &'static str,
  constraint: Constraint,
  span: Span,
}

#[derive(Clone, Debug)]
enum Entry {
  InProgress,
  /// A recursive `defun` currently being inferred in its SCC, bound
  /// monomorphically until the whole SCC is generalised.
  Rec(Ty),
  Done(Arc<Scheme>),
}

/// Checks modules against one source of dependencies. Definition types are
/// cached by module hash, so checking several modules with one checker
/// infers each dependency once.
pub struct Checker<'s> {
  source: &'s dyn ModuleSource,
  vars: Vars,
  pending: Vec<Pending>,
  diagnostics: Vec<Diagnostic>,
  /// Pending `(name, value_span, ty)` recorded for unannotated `let` binders while reporting.
  pending_locals: Vec<(Text, Span, Ty)>,
  /// Finalized inferred local types for the target module.
  locals: Vec<LocalType>,
  /// Whether diagnostics are kept: only for the module being checked, not
  /// for dependencies inferred on the way.
  reporting: bool,
  schemes: BTreeMap<(ModuleName, ModuleHash, Text), Entry>,
  /// Each module's groups of mutually recursive `defun`s, by definition
  /// index.
  defun_cycles: BTreeMap<(ModuleName, ModuleHash), Arc<Vec<Vec<usize>>>>,
  target: Option<Arc<Module>>,
}

impl<'s> Checker<'s> {
  #[must_use]
  pub fn new(source: &'s dyn ModuleSource) -> Self {
    Self {
      source,
      vars: Vars::default(),
      pending: Vec::new(),
      diagnostics: Vec::new(),
      pending_locals: Vec::new(),
      locals: Vec::new(),
      reporting: false,
      schemes: BTreeMap::new(),
      defun_cycles: BTreeMap::new(),
      target: None,
    }
  }

  fn report(&mut self, span: Span, message: String) {
    self.report_related(span, message, Vec::new());
  }

  fn report_related(&mut self, span: Span, message: String, related: Vec<Related>) {
    if self.reporting {
      self.diagnostics.push(Diagnostic { span, message, related });
    }
  }

  /// The module or interface `name`: the module being checked, or one from
  /// the source.
  fn module_data(&self, name: &ModuleName) -> Option<ModuleData> {
    match &self.target {
      Some(m) if &m.name == name => Some(ModuleData::Module(m.clone())),
      _ => self.source.module(name),
    }
  }
}

/// Checks `module`, taking its dependencies from `source`.
#[must_use]
pub fn check_module(module: &Arc<Module>, source: &dyn ModuleSource) -> Report {
  Checker::new(source).check_module(module)
}

/// Checks the constants of `interface`, taking dependencies from `source`.
#[must_use]
pub fn check_interface(interface: &Interface, source: &dyn ModuleSource) -> Report {
  Checker::new(source).check_interface(interface)
}

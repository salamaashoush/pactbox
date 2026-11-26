//! Expressions after lowering: names resolved, special forms recognised,
//! sugar removed. This is the language the module hash encodes, so its
//! shape follows the reference's term language; spans never affect the hash.

use kda_pact_value::{Field, ModuleHash, ModuleName, PactValue, Text, Type};

use crate::builtin::Builtin;

/// Where an expression came from: a byte range in its source text and the
/// zero-based line, which is all a module loaded from storage still has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
  pub start: u32,
  pub end: u32,
  pub line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExprId(pub u32);

/// A native the host adds on top of the core ones, such as the REPL's
/// `expect`. Such natives never reach a module stored on chain. The number
/// is the native's position in the reference's `ReplOnlyBuiltin`, which a
/// REPL module's hash encodes after the core natives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HostNativeId(pub u16);

/// A parameter or binder, with its optional annotation.
#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
  pub name: Text,
  pub ty: Option<Type>,
  pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NameKind {
  /// A local, as a de Bruijn index: 0 is the innermost binder.
  Bound(u32),
  /// A module member, pinned to the module's hash.
  TopLevel(ModuleName, ModuleHash),
  /// A module used as a value: the module and the interfaces it implements.
  ModRef(ModuleName, Vec<ModuleName>),
  /// `local::member`, a call through a module reference held in a local.
  Dynamic { member: Text, index: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Name {
  pub text: Text,
  pub kind: NameKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
  String(Text),
  Integer(kda_pact_num::Integer),
  Decimal(kda_pact_num::Decimal),
  Unit,
  Bool(bool),
}

/// Forms evaluated specially rather than as applications.
#[derive(Clone, Debug, PartialEq)]
pub enum Form {
  And(ExprId, ExprId),
  Or(ExprId, ExprId),
  If(ExprId, ExprId, ExprId),
  EnforceOne(ExprId, ExprId),
  Enforce(ExprId, ExprId),
  WithCapability(ExprId, ExprId),
  Try(ExprId, ExprId),
  CreateUserGuard(ExprId),
  Error(ExprId),
  Pure(ExprId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
  Var(Name),
  Lam {
    args: Vec<Arg>,
    body: ExprId,
  },
  Let {
    arg: Arg,
    value: ExprId,
    body: ExprId,
  },
  App {
    func: ExprId,
    args: Vec<ExprId>,
  },
  Sequence(ExprId, ExprId),
  /// A zero-argument lambda.
  Nullary(ExprId),
  Form(Form),
  Builtin(Builtin),
  HostNative(HostNativeId),
  Const(Literal),
  List(Vec<ExprId>),
  /// Fields in source order, duplicates kept.
  Object(Vec<(Field, ExprId)>),
}

/// The expressions of one definition or top-level term, in an arena.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Body {
  exprs: Vec<Expr>,
  spans: Vec<Span>,
  root: u32,
}

impl Body {
  pub fn alloc(&mut self, expr: Expr, span: Span) -> ExprId {
    let id = ExprId(u32::try_from(self.exprs.len()).unwrap_or(u32::MAX));
    self.exprs.push(expr);
    self.spans.push(span);
    id
  }

  pub fn set_root(&mut self, root: ExprId) {
    self.root = root.0;
  }

  #[must_use]
  pub fn root(&self) -> ExprId {
    ExprId(self.root)
  }

  #[must_use]
  pub fn expr(&self, id: ExprId) -> &Expr {
    &self.exprs[id.0 as usize]
  }

  #[must_use]
  pub fn span(&self, id: ExprId) -> Span {
    self.spans[id.0 as usize]
  }

  pub fn exprs_mut(&mut self) -> impl Iterator<Item = &mut Expr> {
    self.exprs.iter_mut()
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.exprs.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.exprs.is_empty()
  }
}

/// A defconst's value: the lowered term until constant evaluation replaces
/// it with the value the module hash and storage use.
#[derive(Clone, Debug)]
pub enum ConstValue {
  Term(Body),
  Value(PactValue),
}

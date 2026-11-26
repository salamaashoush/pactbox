//! Runtime values: Pact values plus the closures that exist only while a
//! transaction runs.

use std::collections::BTreeSet;
use std::rc::Rc;

use kda_pact_db::{DefRef, DefView};
use kda_pact_ir::{Arg, Body, Builtin, ConstValue, ExprId, HostNativeId, Span, Step};
use kda_pact_value::{FullyQualifiedName, ModuleName, PactValue, Type};

use crate::state::DefPactStep;

#[derive(Clone, Debug)]
pub enum Value {
  Pact(PactValue),
  Closure(Rc<Closure>),
}

impl From<PactValue> for Value {
  fn from(v: PactValue) -> Self {
    Self::Pact(v)
  }
}

/// A function value. Every closure keeps the context it was created in, so
/// a narrowed database purity or an enclosing defcap follows it.
#[derive(Debug)]
pub enum Closure {
  Defun(DefunClosure),
  Lambda(LambdaClosure),
  Partial(PartialClosure),
  Native(NativeClosure),
  DefPact(DefPactClosure),
  CapToken(CapTokenClosure),
}

#[derive(Debug)]
pub struct DefunClosure {
  pub fqn: FullyQualifiedName,
  pub def: DefRef,
  pub ctx: Rc<Ctx>,
}

#[derive(Debug)]
pub struct LambdaClosure {
  pub code: Code,
  /// The lambda expression itself; its parameters and body come from it.
  pub lam: ExprId,
  pub locals: Locals,
  pub ctx: Rc<Ctx>,
}

/// A user function or lambda applied to some of its arguments.
#[derive(Debug)]
pub struct PartialClosure {
  /// Set for a defun, whose frame is pushed once the call saturates.
  pub frame: Option<FullyQualifiedName>,
  pub code: Code,
  pub body: ExprId,
  /// The parameters still to be supplied.
  pub remaining: Vec<Arg>,
  pub applied: usize,
  pub ret: Option<Type>,
  pub locals: Locals,
  pub ctx: Rc<Ctx>,
  pub span: Span,
  /// Where the function was first partially applied, which the frame of a
  /// defun reports once the call saturates.
  pub site: Span,
}

#[derive(Debug)]
pub enum NativeFn {
  Core(Builtin),
  Host(HostNativeId),
}

#[derive(Debug)]
pub struct NativeClosure {
  pub native: NativeFn,
  /// The parameters still to be supplied.
  pub arity: usize,
  /// Arguments supplied so far, in order.
  pub args: Vec<Value>,
  pub ctx: Rc<Ctx>,
  pub span: Span,
}

#[derive(Debug)]
pub struct DefPactClosure {
  pub fqn: FullyQualifiedName,
  pub def: DefRef,
  pub ctx: Rc<Ctx>,
  /// Where the name was referenced, which its errors report.
  pub span: Span,
}

#[derive(Debug)]
pub struct CapTokenClosure {
  pub fqn: FullyQualifiedName,
  pub def: DefRef,
  /// Where the name was referenced, which its errors report.
  pub span: Span,
}

impl Closure {
  /// Partial applications may only be consumed by natives that apply
  /// closures, never applied in operator position.
  pub(crate) fn is_partial(&self) -> bool {
    matches!(self, Self::Partial(_)) || matches!(self, Self::Native(n) if !n.args.is_empty())
  }
}

/// How much of the database the code running in a context may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Purity {
  /// User-table reads are refused too; constant evaluation runs here.
  SysOnly,
  ReadOnly,
  Impure,
}

/// The part of the environment closures capture besides locals.
#[derive(Clone, Debug)]
pub struct Ctx {
  pub purity: Purity,
  /// Set while a defcap body runs.
  pub in_cap: bool,
  /// Modules whose code, called back through a module reference, may not
  /// write.
  pub reentrant: BTreeSet<ModuleName>,
  pub defpact_step: Option<Rc<DefPactStep>>,
}

impl Ctx {
  pub(crate) fn top(purity: Purity, defpact_step: Option<Rc<DefPactStep>>) -> Rc<Self> {
    Rc::new(Self {
      purity,
      in_cap: false,
      reentrant: BTreeSet::new(),
      defpact_step,
    })
  }

  /// This context narrowed to at most `purity`. Narrowing never widens.
  pub(crate) fn narrowed(self: &Rc<Self>, purity: Purity) -> Rc<Self> {
    if self.purity <= purity {
      return self.clone();
    }
    Rc::new(Self {
      purity,
      ..(**self).clone()
    })
  }

  pub(crate) fn with(self: &Rc<Self>, f: impl FnOnce(&mut Self)) -> Rc<Self> {
    let mut c = (**self).clone();
    f(&mut c);
    Rc::new(c)
  }
}

/// Locals as a persistent list: index 0 is the innermost binder, so
/// capturing an environment is a pointer copy.
#[derive(Clone, Debug, Default)]
pub struct Locals(Option<Rc<LocalCell>>);

#[derive(Debug)]
struct LocalCell {
  value: Value,
  next: Locals,
}

impl Locals {
  #[must_use]
  pub fn push(&self, value: Value) -> Self {
    Self(Some(Rc::new(LocalCell {
      value,
      next: self.clone(),
    })))
  }

  #[must_use]
  pub fn get(&self, index: u32) -> Option<&Value> {
    let mut cur = self.0.as_deref()?;
    for _ in 0..index {
      cur = cur.next.0.as_deref()?;
    }
    Some(&cur.value)
  }

  /// Binds `values` in order, so the last one ends up innermost.
  #[must_use]
  pub fn extend(&self, values: impl IntoIterator<Item = Value>) -> Self {
    values.into_iter().fold(self.clone(), |l, v| l.push(v))
  }
}

/// The expression arena some code lives in, kept alive by the closure or
/// frame that runs it.
#[derive(Clone, Debug)]
pub enum Code {
  Def(DefRef, BodySel),
  Term(Rc<Body>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodySel {
  /// A defun's, defcap's or defconst's body.
  Main,
  Step(usize),
  Rollback(usize),
}

impl Code {
  #[must_use]
  pub fn body(&self) -> &Body {
    match self {
      Self::Term(b) => b,
      Self::Def(d, sel) => match (d.view(), sel) {
        (DefView::Defun(d), _) => &d.body,
        (DefView::Cap(d), _) => &d.body,
        (DefView::Const(d), _) => match &d.value {
          ConstValue::Term(b) => b,
          ConstValue::Value(_) => unreachable!("an evaluated constant has no code"),
        },
        (DefView::Pact(p), BodySel::Step(i)) => match &p.steps[*i] {
          Step::Plain(b) | Step::WithRollback(b, _) => b,
          Step::LegacyEntity { body, .. } | Step::LegacyEntityWithRollback { body, .. } => body,
        },
        (DefView::Pact(p), BodySel::Rollback(i)) => match &p.steps[*i] {
          Step::Plain(b) | Step::WithRollback(_, b) => b,
          Step::LegacyEntity { body, .. } => body,
          Step::LegacyEntityWithRollback { rollback, .. } => rollback,
        },
        _ => unreachable!("code is only made for the definition kinds above"),
      },
    }
  }
}

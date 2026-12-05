//! Runtime values: Pact values plus the closures that exist only while a
//! transaction runs.

use std::collections::BTreeSet;
use std::rc::Rc;

use kda_pact_db::DefRef;
use kda_pact_ir::{Arg, Builtin, HostNativeId, Span};
use kda_pact_value::{FullyQualifiedName, ModuleName, PactValue, Type};

use crate::compile::{Code, Function};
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

impl DefunClosure {
  pub(crate) fn target(&self) -> DefunTarget<'_> {
    DefunTarget {
      fqn: &self.fqn,
      def: &self.def,
      ctx: &self.ctx,
    }
  }
}

/// A defun to apply: its name, its definition, and the context it runs in.
#[derive(Clone, Copy)]
pub(crate) struct DefunTarget<'a> {
  pub(crate) fqn: &'a FullyQualifiedName,
  pub(crate) def: &'a DefRef,
  pub(crate) ctx: &'a Rc<Ctx>,
}

#[derive(Debug)]
pub struct LambdaClosure {
  pub(crate) code: Rc<Code>,
  pub(crate) function: u32,
  /// The values of the variables it captures, in the order of its
  /// function's captures.
  pub(crate) captured: Box<[Value]>,
  pub ctx: Rc<Ctx>,
}

/// Which function of a body a partial application runs.
#[derive(Clone, Copy, Debug)]
pub(crate) enum FunctionRef {
  Entry,
  Lambda(u32),
}

impl Code {
  pub(crate) fn function(&self, f: FunctionRef) -> &Function {
    match f {
      FunctionRef::Entry => &self.entry,
      FunctionRef::Lambda(i) => self.lambda(i),
    }
  }
}

/// A user function or lambda applied to some of its arguments.
#[derive(Debug)]
pub struct PartialClosure {
  /// Set for a defun, whose frame is pushed once the call saturates.
  pub frame: Option<FullyQualifiedName>,
  pub(crate) code: Rc<Code>,
  pub(crate) function: FunctionRef,
  pub(crate) captured: Box<[Value]>,
  /// The arguments supplied so far, in order.
  pub(crate) applied: Vec<Value>,
  /// The parameters still to be supplied.
  pub remaining: Vec<Arg>,
  pub ret: Option<Type>,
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
  pub args: Args,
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

/// Arguments on their way to a function, inline while they are few.
pub type Args = smallvec::SmallVec<[Value; 4]>;

/// Which body of a definition runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BodySel {
  /// A defun's, defcap's or defconst's body.
  Main,
  Step(usize),
  Rollback(usize),
}

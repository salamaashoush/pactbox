//! Typed views over the syntax tree.
//!
//! A view is a `Copy` handle (source, parse, node) that answers questions
//! about one node kind. Views never allocate and never fail on malformed
//! input: a missing piece is `None` or an empty iterator, because the tree
//! of broken code is still a tree.

use crate::kind::SyntaxKind as K;
use crate::lexer::string_value;
use crate::parser::Parse;
use crate::tree::{Child, NodeId, Tree};

#[derive(Clone, Copy)]
pub struct SyntaxNode<'a> {
  pub src: &'a str,
  pub parse: &'a Parse,
  pub id: NodeId,
}

#[derive(Clone, Copy)]
pub struct SyntaxToken<'a> {
  pub src: &'a str,
  pub parse: &'a Parse,
  pub index: u32,
}

impl std::fmt::Debug for SyntaxNode<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{:?}@{:?}", self.kind(), self.byte_range())
  }
}

impl std::fmt::Debug for SyntaxToken<'_> {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{:?} {:?}", self.kind(), self.text())
  }
}

impl<'a> SyntaxToken<'a> {
  #[must_use]
  pub fn kind(self) -> K {
    self.parse.tokens.kinds[self.index as usize]
  }

  #[must_use]
  pub fn text(self) -> &'a str {
    self.parse.tokens.text(self.src, self.index as usize)
  }

  #[must_use]
  pub fn offset(self) -> u32 {
    self.parse.tokens.starts[self.index as usize]
  }

  /// The value of a string literal, or of a single-tick symbol without its
  /// quote. `None` for a malformed string or any other token.
  #[must_use]
  pub fn string_value(self) -> Option<String> {
    match self.kind() {
      K::String => string_value(self.text()),
      K::Tick => Some(self.text().chars().skip(1).collect()),
      _ => None,
    }
  }
}

impl<'a> SyntaxNode<'a> {
  #[must_use]
  pub fn root(src: &'a str, parse: &'a Parse) -> Self {
    Self {
      src,
      parse,
      id: Tree::ROOT,
    }
  }

  #[must_use]
  pub fn kind(self) -> K {
    self.parse.tree.kind(self.id)
  }

  /// Byte range from the first to the end of the last covered token.
  #[must_use]
  pub fn byte_range(self) -> std::ops::Range<u32> {
    let t = self.parse.tree.token_range(self.id);
    let starts = &self.parse.tokens.starts;
    starts[t.start as usize]..starts[t.end as usize]
  }

  #[must_use]
  pub fn text(self) -> &'a str {
    let r = self.byte_range();
    &self.src[r.start as usize..r.end as usize]
  }

  pub fn child_nodes(self) -> impl Iterator<Item = SyntaxNode<'a>> {
    let Self { src, parse, id } = self;
    parse.tree.child_nodes(id).map(move |id| Self { src, parse, id })
  }

  /// The node's own significant tokens, outside any child node.
  pub fn tokens(self) -> impl Iterator<Item = SyntaxToken<'a>> {
    let Self { src, parse, id } = self;
    parse.tree.children(id).filter_map(move |c| match c {
      Child::Token(index) if !parse.tokens.kinds[index as usize].is_trivia() => Some(SyntaxToken { src, parse, index }),
      _ => None,
    })
  }

  #[must_use]
  pub fn token(self, kind: K) -> Option<SyntaxToken<'a>> {
    self.tokens().find(|t| t.kind() == kind)
  }

  #[must_use]
  pub fn child(self, kind: K) -> Option<SyntaxNode<'a>> {
    self.child_nodes().find(|n| n.kind() == kind)
  }

  pub fn children_of(self, kind: K) -> impl Iterator<Item = SyntaxNode<'a>> {
    self.child_nodes().filter(move |n| n.kind() == kind)
  }

  pub fn exprs(self) -> impl Iterator<Item = Expr<'a>> {
    self.child_nodes().filter_map(Expr::cast)
  }
}

macro_rules! views {
  ($($name:ident),* $(,)?) => {$(
    #[derive(Clone, Copy, Debug)]
    pub struct $name<'a>(pub SyntaxNode<'a>);

    impl<'a> $name<'a> {
      #[must_use]
      pub fn cast(node: SyntaxNode<'a>) -> Option<Self> {
        (node.kind() == K::$name).then_some(Self(node))
      }

      #[must_use]
      pub fn syntax(self) -> SyntaxNode<'a> {
        self.0
      }
    }
  )*};
}

views!(
  SourceFile,
  Module,
  Interface,
  Use,
  ImportList,
  Implements,
  Bless,
  Defun,
  Defcap,
  Defconst,
  Defschema,
  Deftable,
  Defpact,
  Step,
  StepWithRollback,
  ParamList,
  Param,
  TypeAnn,
  ModuleRef,
  Name,
  DocAnnotation,
  DocString,
  ModelAnnotation,
  Managed,
  Event,
  LambdaExpr,
  LetExpr,
  Binder,
  App,
  List,
  Object,
  Field,
  Binding,
  BindPair,
  Var,
  Integer,
  Decimal,
  StringLit,
  Bool,
  Unit,
  TypeApp,
  WitnessParamGroup,
  Defcircuit,
  Defledger,
  Definit,
  Defenum,
  MatchExpr,
  MatchArm,
  PunnedField,
);

/// A top-level form.
#[derive(Clone, Copy, Debug)]
pub enum Item<'a> {
  Module(Module<'a>),
  Interface(Interface<'a>),
  Use(Use<'a>),
  /// Only in REPL scripts.
  Defun(Defun<'a>),
  /// Only in REPL scripts.
  Defconst(Defconst<'a>),
  Expr(Expr<'a>),
}

/// A form inside a module or interface body.
#[derive(Clone, Copy, Debug)]
pub enum ModuleItem<'a> {
  Use(Use<'a>),
  Implements(Implements<'a>),
  Bless(Bless<'a>),
  Defun(Defun<'a>),
  Defcap(Defcap<'a>),
  Defconst(Defconst<'a>),
  Defschema(Defschema<'a>),
  Deftable(Deftable<'a>),
  Defpact(Defpact<'a>),
  Defcircuit(Defcircuit<'a>),
  Defledger(Defledger<'a>),
  Definit(Definit<'a>),
  Defenum(Defenum<'a>),
}

#[derive(Clone, Copy, Debug)]
pub enum Expr<'a> {
  Var(Var<'a>),
  Integer(Integer<'a>),
  Decimal(Decimal<'a>),
  String(StringLit<'a>),
  Bool(Bool<'a>),
  Unit(Unit<'a>),
  List(List<'a>),
  Object(Object<'a>),
  App(App<'a>),
  Let(LetExpr<'a>),
  Lambda(LambdaExpr<'a>),
  /// Only as an application argument; it scopes over the arguments after it.
  Binding(Binding<'a>),
  Match(MatchExpr<'a>),
}

#[derive(Clone, Copy, Debug)]
pub enum Type<'a> {
  /// `integer`, `string`, `keyset`, ...
  Named(SyntaxToken<'a>),
  List(SyntaxNode<'a>),
  ModRef(SyntaxNode<'a>),
  /// `object{schema}` or `table{schema}`.
  Schema {
    head: SyntaxToken<'a>,
    schema: Name<'a>,
  },
  /// Parameterized extended type, e.g. `(bytes 32)`, `(map pubkey u128)`.
  App(TypeApp<'a>),
}

/// One argument of a [`TypeApp`]: either a numeric parameter or a nested type.
#[derive(Clone, Copy, Debug)]
pub enum TypeArg<'a> {
  Int(Integer<'a>),
  Type(Type<'a>),
}

/// One entry in an object literal: either `'k: expr` or punned `'k`.
#[derive(Clone, Copy, Debug)]
pub enum ObjectEntry<'a> {
  Field(Field<'a>),
  Punned(PunnedField<'a>),
}

impl<'a> Expr<'a> {
  #[must_use]
  pub fn cast(node: SyntaxNode<'a>) -> Option<Self> {
    Some(match node.kind() {
      K::Var => Self::Var(Var(node)),
      K::Integer => Self::Integer(Integer(node)),
      K::Decimal => Self::Decimal(Decimal(node)),
      K::StringLit => Self::String(StringLit(node)),
      K::Bool => Self::Bool(Bool(node)),
      K::Unit => Self::Unit(Unit(node)),
      K::List => Self::List(List(node)),
      K::Object => Self::Object(Object(node)),
      K::App => Self::App(App(node)),
      K::LetExpr => Self::Let(LetExpr(node)),
      K::LambdaExpr => Self::Lambda(LambdaExpr(node)),
      K::Binding => Self::Binding(Binding(node)),
      K::MatchExpr => Self::Match(MatchExpr(node)),
      _ => return None,
    })
  }

  #[must_use]
  pub fn syntax(self) -> SyntaxNode<'a> {
    match self {
      Self::Var(n) => n.0,
      Self::Integer(n) => n.0,
      Self::Decimal(n) => n.0,
      Self::String(n) => n.0,
      Self::Bool(n) => n.0,
      Self::Unit(n) => n.0,
      Self::List(n) => n.0,
      Self::Object(n) => n.0,
      Self::App(n) => n.0,
      Self::Let(n) => n.0,
      Self::Lambda(n) => n.0,
      Self::Binding(n) => n.0,
      Self::Match(n) => n.0,
    }
  }
}

impl<'a> Item<'a> {
  #[must_use]
  pub fn syntax(self) -> SyntaxNode<'a> {
    match self {
      Self::Module(n) => n.0,
      Self::Interface(n) => n.0,
      Self::Use(n) => n.0,
      Self::Defun(n) => n.0,
      Self::Defconst(n) => n.0,
      Self::Expr(e) => e.syntax(),
    }
  }
}

impl<'a> SourceFile<'a> {
  #[must_use]
  pub fn new(src: &'a str, parse: &'a Parse) -> Self {
    Self(SyntaxNode::root(src, parse))
  }

  pub fn items(self) -> impl Iterator<Item = Item<'a>> {
    self.0.child_nodes().filter_map(|n| {
      Some(match n.kind() {
        K::Module => Item::Module(Module(n)),
        K::Interface => Item::Interface(Interface(n)),
        K::Use => Item::Use(Use(n)),
        K::Defun => Item::Defun(Defun(n)),
        K::Defconst => Item::Defconst(Defconst(n)),
        _ => Item::Expr(Expr::cast(n)?),
      })
    })
  }
}

fn module_items(node: SyntaxNode<'_>) -> impl Iterator<Item = ModuleItem<'_>> {
  node.child_nodes().filter_map(|n| {
    Some(match n.kind() {
      K::Use => ModuleItem::Use(Use(n)),
      K::Implements => ModuleItem::Implements(Implements(n)),
      K::Bless => ModuleItem::Bless(Bless(n)),
      K::Defun => ModuleItem::Defun(Defun(n)),
      K::Defcap => ModuleItem::Defcap(Defcap(n)),
      K::Defconst => ModuleItem::Defconst(Defconst(n)),
      K::Defschema => ModuleItem::Defschema(Defschema(n)),
      K::Deftable => ModuleItem::Deftable(Deftable(n)),
      K::Defpact => ModuleItem::Defpact(Defpact(n)),
      K::Defcircuit => ModuleItem::Defcircuit(Defcircuit(n)),
      K::Defledger => ModuleItem::Defledger(Defledger(n)),
      K::Definit => ModuleItem::Definit(Definit(n)),
      K::Defenum => ModuleItem::Defenum(Defenum(n)),
      _ => return None,
    })
  })
}

/// Documentation from `@doc "..."` or a bare docstring.
fn docs(node: SyntaxNode<'_>) -> Option<SyntaxToken<'_>> {
  node.child_nodes().find_map(|n| match n.kind() {
    K::DocAnnotation | K::DocString => n.token(K::String),
    _ => None,
  })
}

impl<'a> Module<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  /// A keyset name (string or symbol) or a capability name (identifier).
  #[must_use]
  pub fn governance(self) -> Option<SyntaxToken<'a>> {
    self.0.child(K::Governance).and_then(|g| g.tokens().next())
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  #[must_use]
  pub fn model(self) -> Option<ModelAnnotation<'a>> {
    self.0.child(K::ModelAnnotation).map(ModelAnnotation)
  }

  pub fn items(self) -> impl Iterator<Item = ModuleItem<'a>> {
    module_items(self.0)
  }
}

impl<'a> Interface<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  /// Interface items are signatures: functions, capabilities and pacts
  /// have no body.
  pub fn items(self) -> impl Iterator<Item = ModuleItem<'a>> {
    module_items(self.0)
  }
}

impl<'a> ModuleRef<'a> {
  /// `(namespace, name)`.
  #[must_use]
  pub fn parts(self) -> (Option<SyntaxToken<'a>>, Option<SyntaxToken<'a>>) {
    let mut idents = self.0.tokens().filter(|t| t.kind() == K::Ident);
    match (idents.next(), idents.next()) {
      (Some(a), Some(b)) => (Some(a), Some(b)),
      (a, _) => (None, a),
    }
  }
}

impl<'a> Use<'a> {
  #[must_use]
  pub fn module(self) -> Option<ModuleRef<'a>> {
    self.0.child(K::ModuleRef).map(ModuleRef)
  }

  /// The pinned module hash, `(use mod "hash")`.
  #[must_use]
  pub fn hash(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::String)
  }

  /// `None` imports everything; `Some` lists the names, possibly none.
  #[must_use]
  pub fn imports(self) -> Option<impl Iterator<Item = SyntaxToken<'a>>> {
    self
      .0
      .child(K::ImportList)
      .map(|l| l.tokens().filter(|t| t.kind() == K::Ident))
  }
}

impl<'a> Implements<'a> {
  #[must_use]
  pub fn interface(self) -> Option<ModuleRef<'a>> {
    self.0.child(K::ModuleRef).map(ModuleRef)
  }
}

impl<'a> Bless<'a> {
  #[must_use]
  pub fn hash(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().find(|t| matches!(t.kind(), K::String | K::Tick))
  }
}

/// What `defun`, `defcap` and `defpact` share.
macro_rules! function_like {
  ($($name:ident),*) => {$(
    impl<'a> $name<'a> {
      #[must_use]
      pub fn name(self) -> Option<SyntaxToken<'a>> {
        self.0.token(K::Ident)
      }

      #[must_use]
      pub fn return_type(self) -> Option<Type<'a>> {
        self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
      }

      pub fn params(self) -> impl Iterator<Item = Param<'a>> {
        self.0.child(K::ParamList).into_iter().flat_map(|l| l.children_of(K::Param).map(Param))
      }

      #[must_use]
      pub fn docs(self) -> Option<SyntaxToken<'a>> {
        docs(self.0)
      }

      #[must_use]
      pub fn model(self) -> Option<ModelAnnotation<'a>> {
        self.0.child(K::ModelAnnotation).map(ModelAnnotation)
      }
    }
  )*};
}

function_like!(Defun, Defcap, Defpact);

impl<'a> Defun<'a> {
  /// Empty for an interface signature.
  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

#[derive(Clone, Copy, Debug)]
pub enum CapMeta<'a> {
  Event,
  /// `@managed` alone (automatic) or `@managed param manager-fn`.
  Managed {
    param: Option<SyntaxToken<'a>>,
    manager: Option<Name<'a>>,
  },
}

impl<'a> Defcap<'a> {
  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }

  #[must_use]
  pub fn meta(self) -> Option<CapMeta<'a>> {
    self.0.child_nodes().find_map(|n| match n.kind() {
      K::Event => Some(CapMeta::Event),
      K::Managed => Some(CapMeta::Managed {
        param: n.token(K::Ident),
        manager: n.child(K::Name).map(Name),
      }),
      _ => None,
    })
  }
}

#[derive(Clone, Copy, Debug)]
pub enum PactStep<'a> {
  Step(Step<'a>),
  WithRollback(StepWithRollback<'a>),
}

impl<'a> Defpact<'a> {
  pub fn steps(self) -> impl Iterator<Item = PactStep<'a>> {
    self.0.child_nodes().filter_map(|n| match n.kind() {
      K::Step => Some(PactStep::Step(Step(n))),
      K::StepWithRollback => Some(PactStep::WithRollback(StepWithRollback(n))),
      _ => None,
    })
  }
}

impl<'a> Step<'a> {
  /// One expression, or two with the legacy entity first.
  pub fn exprs(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> StepWithRollback<'a> {
  /// Two expressions (step, rollback), or three with the legacy entity
  /// first.
  pub fn exprs(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> Defconst<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  #[must_use]
  pub fn ty(self) -> Option<Type<'a>> {
    self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
  }

  #[must_use]
  pub fn value(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }
}

impl<'a> Defschema<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  pub fn fields(self) -> impl Iterator<Item = Param<'a>> {
    self.0.children_of(K::Param).map(Param)
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }
}

impl<'a> Deftable<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  #[must_use]
  pub fn schema(self) -> Option<Name<'a>> {
    self.0.child(K::Name).map(Name)
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }
}

impl<'a> Param<'a> {
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  #[must_use]
  pub fn ty(self) -> Option<Type<'a>> {
    self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
  }
}

impl<'a> TypeAnn<'a> {
  #[must_use]
  pub fn ty(self) -> Option<Type<'a>> {
    self.0.child_nodes().find_map(Type::cast)
  }
}

impl<'a> Type<'a> {
  #[must_use]
  pub fn cast(node: SyntaxNode<'a>) -> Option<Self> {
    Some(match node.kind() {
      K::TypeName => Self::Named(node.token(K::Ident)?),
      K::TypeList => Self::List(node),
      K::TypeModRef => Self::ModRef(node),
      K::TypeObject => Self::Schema {
        head: node.token(K::Ident)?,
        schema: Name(node.child(K::Name)?),
      },
      K::TypeApp => Self::App(TypeApp(node)),
      _ => return None,
    })
  }

  /// The element type of a list type.
  #[must_use]
  pub fn element(self) -> Option<Type<'a>> {
    match self {
      Self::List(n) => n.child_nodes().find_map(Type::cast),
      _ => None,
    }
  }

  /// The interfaces of a module-reference type.
  pub fn interfaces(self) -> impl Iterator<Item = ModuleRef<'a>> {
    let node = match self {
      Self::ModRef(n) => Some(n),
      _ => None,
    };
    node
      .into_iter()
      .flat_map(|n| n.children_of(K::ModuleRef).map(ModuleRef))
  }
}

/// A possibly qualified name as written: `name`, `module.name`,
/// `namespace.module.name`, or `ref::name`.
#[derive(Clone, Copy, Debug)]
pub enum NameParts<'a> {
  Bare(SyntaxToken<'a>),
  Qualified {
    namespace: Option<SyntaxToken<'a>>,
    module: SyntaxToken<'a>,
    name: SyntaxToken<'a>,
  },
  Dynamic {
    reference: SyntaxToken<'a>,
    name: SyntaxToken<'a>,
  },
}

fn name_parts(node: SyntaxNode<'_>) -> Option<NameParts<'_>> {
  let mut idents = node.tokens().filter(|t| t.kind() == K::Ident);
  let first = idents.next()?;
  let dynamic = node.token(K::DynAcc).is_some();
  Some(match (idents.next(), idents.next()) {
    (None, _) => NameParts::Bare(first),
    (Some(second), None) if dynamic => NameParts::Dynamic {
      reference: first,
      name: second,
    },
    (Some(second), None) => NameParts::Qualified {
      namespace: None,
      module: first,
      name: second,
    },
    (Some(second), Some(third)) => NameParts::Qualified {
      namespace: Some(first),
      module: second,
      name: third,
    },
  })
}

impl<'a> Name<'a> {
  #[must_use]
  pub fn parts(self) -> Option<NameParts<'a>> {
    name_parts(self.0)
  }
}

impl<'a> Var<'a> {
  #[must_use]
  pub fn parts(self) -> Option<NameParts<'a>> {
    name_parts(self.0)
  }
}

impl<'a> App<'a> {
  #[must_use]
  pub fn head(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }

  pub fn args(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs().skip(1)
  }
}

impl<'a> LetExpr<'a> {
  /// `let*`, where each binder sees the ones before it.
  #[must_use]
  pub fn is_sequential(self) -> bool {
    self.0.token(K::LetStar).is_some()
  }

  pub fn binders(self) -> impl Iterator<Item = Binder<'a>> {
    self
      .0
      .child(K::BinderList)
      .into_iter()
      .flat_map(|l| l.children_of(K::Binder).map(Binder))
  }

  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> Binder<'a> {
  #[must_use]
  pub fn param(self) -> Option<Param<'a>> {
    self.0.child(K::Param).map(Param)
  }

  #[must_use]
  pub fn value(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }
}

impl<'a> LambdaExpr<'a> {
  pub fn params(self) -> impl Iterator<Item = Param<'a>> {
    self
      .0
      .child(K::ParamList)
      .into_iter()
      .flat_map(|l| l.children_of(K::Param).map(Param))
  }

  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> List<'a> {
  pub fn items(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> Object<'a> {
  pub fn fields(self) -> impl Iterator<Item = Field<'a>> {
    self.0.children_of(K::Field).map(Field)
  }

  /// All object entries (both `Field` and `PunnedField`) in source order.
  pub fn entries(self) -> impl Iterator<Item = ObjectEntry<'a>> {
    self.0.child_nodes().filter_map(|n| match n.kind() {
      K::Field => Some(ObjectEntry::Field(Field(n))),
      K::PunnedField => Some(ObjectEntry::Punned(PunnedField(n))),
      _ => None,
    })
  }
}

impl<'a> Field<'a> {
  #[must_use]
  pub fn key(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().find(|t| matches!(t.kind(), K::String | K::Tick))
  }

  #[must_use]
  pub fn value(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }
}

impl<'a> Binding<'a> {
  /// In source order. The reference binds them in reverse.
  pub fn pairs(self) -> impl Iterator<Item = BindPair<'a>> {
    self.0.children_of(K::BindPair).map(BindPair)
  }
}

impl<'a> BindPair<'a> {
  #[must_use]
  pub fn key(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().find(|t| matches!(t.kind(), K::String | K::Tick))
  }

  #[must_use]
  pub fn param(self) -> Option<Param<'a>> {
    self.0.child(K::Param).map(Param)
  }
}

impl<'a> Integer<'a> {
  #[must_use]
  pub fn token(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Number)
  }
}

impl<'a> Decimal<'a> {
  /// `(whole, fraction)`.
  #[must_use]
  pub fn parts(self) -> Option<(SyntaxToken<'a>, SyntaxToken<'a>)> {
    let mut nums = self.0.tokens().filter(|t| t.kind() == K::Number);
    Some((nums.next()?, nums.next()?))
  }
}

impl<'a> StringLit<'a> {
  #[must_use]
  pub fn token(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().next()
  }
}

impl Bool<'_> {
  #[must_use]
  pub fn value(self) -> bool {
    self.0.token(K::True).is_some()
  }
}

impl<'a> DocString<'a> {
  #[must_use]
  pub fn token(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::String)
  }
}

impl<'a> DocAnnotation<'a> {
  #[must_use]
  pub fn token(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::String)
  }
}

impl<'a> TypeApp<'a> {
  #[must_use]
  pub fn head(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Ident)
  }

  pub fn args(self) -> impl Iterator<Item = TypeArg<'a>> {
    self.0.child_nodes().filter_map(|n| match n.kind() {
      K::Integer => Some(TypeArg::Int(Integer(n))),
      _ => Type::cast(n).map(TypeArg::Type),
    })
  }
}

impl<'a> WitnessParamGroup<'a> {
  pub fn params(self) -> impl Iterator<Item = Param<'a>> {
    self.0.children_of(K::Param).map(Param)
  }
}

impl<'a> Defcircuit<'a> {
  /// The circuit name (skipping the contextual `defcircuit` head token).
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().filter(|t| t.kind() == K::Ident).nth(1)
  }

  #[must_use]
  pub fn return_type(self) -> Option<Type<'a>> {
    self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
  }

  /// Public parameters directly in the parameter list.
  pub fn public_params(self) -> impl Iterator<Item = Param<'a>> {
    self
      .0
      .child(K::ParamList)
      .into_iter()
      .flat_map(|l| l.children_of(K::Param).map(Param))
  }

  /// Witness parameters inside `(witness ...)` groups.
  pub fn witness_params(self) -> impl Iterator<Item = Param<'a>> {
    self.0.child(K::ParamList).into_iter().flat_map(|l| {
      l.children_of(K::WitnessParamGroup)
        .flat_map(|g| WitnessParamGroup(g).params())
    })
  }

  /// All parameters (public and witness) in source order.
  pub fn params(self) -> impl Iterator<Item = Param<'a>> {
    self.0.child(K::ParamList).into_iter().flat_map(|l| {
      l.child_nodes().flat_map(|n| match n.kind() {
        K::Param => vec![Param(n)],
        K::WitnessParamGroup => WitnessParamGroup(n).params().collect(),
        _ => Vec::new(),
      })
    })
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  #[must_use]
  pub fn model(self) -> Option<ModelAnnotation<'a>> {
    self.0.child(K::ModelAnnotation).map(ModelAnnotation)
  }

  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> Definit<'a> {
  #[must_use]
  pub fn return_type(self) -> Option<Type<'a>> {
    self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
  }

  pub fn params(self) -> impl Iterator<Item = Param<'a>> {
    self
      .0
      .child(K::ParamList)
      .into_iter()
      .flat_map(|l| l.children_of(K::Param).map(Param))
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  #[must_use]
  pub fn model(self) -> Option<ModelAnnotation<'a>> {
    self.0.child(K::ModelAnnotation).map(ModelAnnotation)
  }

  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs()
  }
}

impl<'a> Defledger<'a> {
  /// The ledger declaration name (skipping the contextual `defledger` head token).
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().filter(|t| t.kind() == K::Ident).nth(1)
  }

  #[must_use]
  pub fn ty(self) -> Option<Type<'a>> {
    self.0.child(K::TypeAnn).and_then(|t| TypeAnn(t).ty())
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  #[must_use]
  pub fn model(self) -> Option<ModelAnnotation<'a>> {
    self.0.child(K::ModelAnnotation).map(ModelAnnotation)
  }
}

impl<'a> Defenum<'a> {
  /// The enum name (skipping the contextual `defenum` head token).
  #[must_use]
  pub fn name(self) -> Option<SyntaxToken<'a>> {
    self.0.tokens().filter(|t| t.kind() == K::Ident).nth(1)
  }

  /// Variant identifiers in declaration order.
  pub fn variants(self) -> impl Iterator<Item = SyntaxToken<'a>> {
    self.0.tokens().filter(|t| t.kind() == K::Ident).skip(2)
  }

  #[must_use]
  pub fn docs(self) -> Option<SyntaxToken<'a>> {
    docs(self.0)
  }

  #[must_use]
  pub fn model(self) -> Option<ModelAnnotation<'a>> {
    self.0.child(K::ModelAnnotation).map(ModelAnnotation)
  }
}

impl<'a> MatchExpr<'a> {
  #[must_use]
  pub fn scrutinee(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }

  pub fn arms(self) -> impl Iterator<Item = MatchArm<'a>> {
    self.0.children_of(K::MatchArm).map(MatchArm)
  }
}

impl<'a> MatchArm<'a> {
  #[must_use]
  pub fn pattern(self) -> Option<Expr<'a>> {
    self.0.exprs().next()
  }

  pub fn body(self) -> impl Iterator<Item = Expr<'a>> {
    self.0.exprs().skip(1)
  }
}

impl<'a> PunnedField<'a> {
  #[must_use]
  pub fn key(self) -> Option<SyntaxToken<'a>> {
    self.0.token(K::Tick)
  }
}

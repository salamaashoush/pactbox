//! The property language of `@model` annotations: its surface form, read
//! from the IR's model trees, and its typed form after elaboration.

pub(crate) mod elab;
pub(crate) mod parse;

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_ir::Span;
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::Text;

/// A property type.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Ty {
  Int,
  Dec,
  Str,
  Bool,
  Time,
  Guard,
  List(Box<Ty>),
  /// Fields by name.
  Obj(BTreeMap<Text, Ty>),
  /// A module reference to a module implementing these interfaces.
  ModRef(std::collections::BTreeSet<kda_pact_value::ModuleName>),
}

impl fmt::Display for Ty {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Int => f.write_str("integer"),
      Self::Dec => f.write_str("decimal"),
      Self::Str => f.write_str("string"),
      Self::Bool => f.write_str("bool"),
      Self::Time => f.write_str("time"),
      Self::Guard => f.write_str("guard"),
      Self::List(t) => write!(f, "[{t}]"),
      Self::Obj(fields) => {
        f.write_str("object{")?;
        for (i, (k, t)) in fields.iter().enumerate() {
          if i > 0 {
            f.write_str(", ")?;
          }
          write!(f, "{k}: {t}")?;
        }
        f.write_str("}")
      },
      Self::ModRef(ifaces) => {
        let names: Vec<String> = ifaces.iter().map(ToString::to_string).collect();
        write!(f, "module{{{}}}", names.join(", "))
      },
    }
  }
}

/// A property as written: literals, names and applications, before names
/// are resolved and types inferred.
#[derive(Clone, Debug)]
pub(crate) struct Pre {
  pub(crate) kind: PreKind,
  pub(crate) span: Span,
}

#[derive(Clone, Debug)]
pub(crate) enum PreKind {
  Int(Integer),
  Dec(Decimal),
  Str(Text),
  Bool(bool),
  List(Vec<Pre>),
  Object(Vec<(Text, Pre)>),
  Name(Text),
  App(Text, Vec<Pre>),
  Quant {
    forall: bool,
    binders: Vec<Binder>,
    body: Box<Pre>,
  },
}

#[derive(Clone, Debug)]
pub(crate) struct Binder {
  pub(crate) name: Text,
  pub(crate) ty: QTy,
}

/// A binder's type: a value type, or a table or column to expand over.
#[derive(Clone, Debug)]
pub(crate) enum QTy {
  Ty(Ty),
  Table,
  ColumnOf(Text),
}

impl fmt::Display for QTy {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ty(t) => write!(f, "{t}"),
      Self::Table => f.write_str("table"),
      Self::ColumnOf(t) => write!(f, "(column-of {t})"),
    }
  }
}

/// Rendered the way Pact source writes it, for error messages.
impl fmt::Display for Pre {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.kind {
      PreKind::Int(i) => write!(f, "{i}"),
      PreKind::Dec(d) => f.write_str(&d.to_pact_string()),
      PreKind::Str(s) => write!(f, "{s:?}"),
      PreKind::Bool(b) => write!(f, "{b}"),
      PreKind::Name(n) => f.write_str(n),
      PreKind::List(items) => {
        f.write_str("[")?;
        for (i, x) in items.iter().enumerate() {
          if i > 0 {
            f.write_str(" ")?;
          }
          write!(f, "{x}")?;
        }
        f.write_str("]")
      },
      PreKind::Object(fields) => {
        f.write_str("{")?;
        for (i, (k, v)) in fields.iter().enumerate() {
          if i > 0 {
            f.write_str(", ")?;
          }
          write!(f, "{k:?}: {v}")?;
        }
        f.write_str("}")
      },
      PreKind::App(head, args) => {
        write!(f, "({head}")?;
        for a in args {
          write!(f, " {a}")?;
        }
        f.write_str(")")
      },
      PreKind::Quant { forall, binders, body } => {
        write!(f, "({} (", if *forall { "forall" } else { "exists" })?;
        for (i, b) in binders.iter().enumerate() {
          if i > 0 {
            f.write_str(" ")?;
          }
          write!(f, "{}:{}", b.name, b.ty)?;
        }
        write!(f, ") {body})")
      },
    }
  }
}

/// What a check asserts about a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CheckKind {
  /// `success => P`.
  Property,
  /// `P => success`.
  SucceedsWhen,
  /// `P => not success`.
  FailsWhen,
}

impl CheckKind {
  pub(crate) fn from_name(name: &str) -> Option<Self> {
    match name {
      "property" => Some(Self::Property),
      "succeeds-when" => Some(Self::SucceedsWhen),
      "fails-when" => Some(Self::FailsWhen),
      _ => None,
    }
  }
}

/// Where a module-level check applies.
#[derive(Clone, Debug)]
pub(crate) enum Scope {
  Everywhere,
  Except(Vec<Text>),
  Only(Vec<Text>),
}

impl Scope {
  pub(crate) fn applies(&self, name: &str) -> bool {
    match self {
      Self::Everywhere => true,
      Self::Except(names) => !names.iter().any(|n| &**n == name),
      Self::Only(names) => names.iter().any(|n| &**n == name),
    }
  }
}

/// A `defproperty`.
#[derive(Clone, Debug)]
pub(crate) struct DefProperty {
  pub(crate) params: Vec<Binder>,
  pub(crate) body: Pre,
}

#[derive(Clone, Debug)]
pub(crate) struct ModuleCheck {
  pub(crate) kind: CheckKind,
  pub(crate) body: Pre,
  pub(crate) scope: Scope,
}

/// A literal in a typed property.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lit {
  Int(Integer),
  Dec(Decimal),
  Str(Text),
  Bool(bool),
  /// Microseconds since the Pact epoch.
  Time(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Arith {
  Add,
  Sub,
  Mul,
  Div,
  Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmp {
  Lt,
  Le,
  Gt,
  Ge,
  Eq,
  Neq,
}

impl Cmp {
  pub(crate) fn from_name(name: &str) -> Option<Self> {
    Some(match name {
      "<" => Self::Lt,
      "<=" => Self::Le,
      ">" => Self::Gt,
      ">=" => Self::Ge,
      "=" => Self::Eq,
      "!=" => Self::Neq,
      _ => return None,
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rounding {
  Round,
  Ceiling,
  Floor,
}

/// A table named in a property, by its name in the module.
pub(crate) type TableRef = Text;

/// The operator of a typed property node; its arguments are the node's
/// children.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Op {
  Lit(Lit),
  /// The function argument at this position.
  Arg(u32),
  Result,
  /// A variable bound by `forall` / `exists`.
  Var(u32),
  /// A column of the row an invariant is about.
  Column(Text),
  Success,
  Abort,
  GovPasses,
  List,
  /// Fields in this order.
  Object(Vec<Text>),
  /// Integer arithmetic when the node is an integer; otherwise decimal,
  /// with integer operands widened.
  Arith(Arith),
  Neg,
  Abs,
  /// Integer to decimal.
  ToDec,
  /// Decimal to integer.
  Round(Rounding),
  /// Decimal to decimal at a number of places.
  RoundTo(Rounding),
  Cmp(Cmp),
  And,
  Or,
  Not,
  Implies,
  /// List index.
  ListAt,
  /// Object field.
  Field(Text),
  StrLength,
  ListLength,
  /// `contains`: substring, list element or object field.
  StrContains,
  ListContains,
  StrConcat,
  ListConcat,
  /// `+` on objects, left-biased.
  ObjMerge,
  StrTake,
  StrDrop,
  ListTake,
  ListDrop,
  ListReverse,
  ListSort,
  ListDistinct,
  StrToInt,
  AddTime,
  DiffTime,
  Quant {
    forall: bool,
    vars: Vec<(u32, Ty)>,
  },
  TableWritten(TableRef),
  TableRead(TableRef),
  ColumnWritten(TableRef, Text),
  ColumnRead(TableRef, Text),
  RowRead(TableRef),
  RowWritten(TableRef),
  RowReadCount(TableRef),
  RowWriteCount(TableRef),
  RowExists(TableRef, bool),
  /// The row at the key, before (`false`) or after (`true`).
  ReadRow(TableRef, bool),
  CellDelta(TableRef, Text),
  ColumnDelta(TableRef, Text),
  AuthorizedBy,
  RowEnforced(TableRef, Text),
}

impl Op {
  /// Whether an invariant may use the operator: pure functions of the
  /// row's columns and constants.
  pub(crate) fn in_invariants(&self) -> bool {
    !matches!(
      self,
      Self::Arg(_)
        | Self::Result
        | Self::Var(_)
        | Self::Success
        | Self::Abort
        | Self::GovPasses
        | Self::DiffTime
        | Self::Quant { .. }
        | Self::TableWritten(_)
        | Self::TableRead(_)
        | Self::ColumnWritten(..)
        | Self::ColumnRead(..)
        | Self::RowRead(_)
        | Self::RowWritten(_)
        | Self::RowReadCount(_)
        | Self::RowWriteCount(_)
        | Self::RowExists(..)
        | Self::ReadRow(..)
        | Self::CellDelta(..)
        | Self::ColumnDelta(..)
        | Self::AuthorizedBy
        | Self::RowEnforced(..)
    )
  }
}

/// A typed property.
#[derive(Clone, Debug)]
pub(crate) struct Prop {
  pub(crate) op: Op,
  pub(crate) args: Vec<Prop>,
  pub(crate) ty: Ty,
  pub(crate) span: Span,
}

impl Prop {
  /// Calls `f` on every node, children first.
  pub(crate) fn visit(&self, f: &mut impl FnMut(&Prop)) {
    for a in &self.args {
      a.visit(f);
    }
    f(self);
  }
}

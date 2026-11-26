//! Symbolic values: SMT terms tagged with the Pact type they encode, and
//! the values that stay on the Rust side (objects, closures, capability
//! tokens, tables).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::{ExprId, Module, Span};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::{ModuleName, PactValue, Text};

use crate::prop::Ty;
use crate::smt::{Sort, TermId, Terms};

/// Decimals are integers scaled by 10^255, Pact's precision, so `+` and
/// `-` are exact and `*` and `/` round half to even at 255 places as the VM
/// does.
pub(crate) const DEC_PLACES: u32 = 255;

pub(crate) fn dec_scale() -> Integer {
  Integer::ten_pow(DEC_PLACES)
}

/// A decimal literal as its scaled integer.
pub(crate) fn dec_scaled(d: &Decimal) -> Integer {
  d.mantissa() * &Integer::ten_pow(DEC_PLACES - u32::from(d.places()))
}

/// The decimal a scaled integer stands for.
pub(crate) fn dec_unscaled(i: &Integer) -> Decimal {
  Decimal::new(u8::try_from(DEC_PLACES).unwrap_or(u8::MAX), i.clone()).normalize()
}

pub(crate) fn sort_of(t: &Ty) -> Option<Sort> {
  Some(match t {
    Ty::Int | Ty::Dec | Ty::Time => Sort::Int,
    Ty::Str | Ty::ModRef(_) => Sort::Str,
    Ty::Bool => Sort::Bool,
    Ty::Guard => Sort::Guard,
    Ty::List(e) => Sort::Seq(Box::new(sort_of(e)?)),
    Ty::Obj(fields) => Sort::Rec(
      fields
        .iter()
        .map(|(k, t)| Some((k.clone(), sort_of(t)?)))
        .collect::<Option<_>>()?,
    ),
  })
}

/// A value as one term: an object as the record of its fields.
pub(crate) fn pack(terms: &mut Terms, v: &Val) -> Option<TermId> {
  match v {
    Val::Obj(fields) => {
      let sort = sort_of(&v.ty()?)?;
      let parts: Vec<TermId> = fields.values().map(|f| pack(terms, f)).collect::<Option<_>>()?;
      Some(terms.mk(sort, parts))
    },
    _ => v.term(),
  }
}

/// An object held as one record term, as its fields.
pub(crate) fn unpack(terms: &mut Terms, v: Val) -> Val {
  match v {
    Val::Rec(fields, r) => Val::Obj(
      fields
        .iter()
        .enumerate()
        .map(|(i, (k, ty))| {
          let f = terms.field(r, i);
          (k.clone(), unpack(terms, Val::of(ty, f)))
        })
        .collect(),
    ),
    Val::Obj(fields) => Val::Obj(fields.into_iter().map(|(k, v)| (k, unpack(terms, v))).collect()),
    other => other,
  }
}

/// Separates a column from its fields in the path of a stored leaf: an
/// object column is stored as one array per field.
pub(crate) const LEAF: char = '\u{1f}';

/// The leaves a value of the type is stored in: itself, or each field of
/// an object, recursively.
pub(crate) fn leaves(path: &str, ty: &Ty, out: &mut Vec<(Text, Ty)>) {
  match ty {
    Ty::Obj(fields) => {
      for (k, t) in fields {
        leaves(&format!("{path}{LEAF}{k}"), t, out);
      }
    },
    _ => out.push((Text::from(path), ty.clone())),
  }
}

/// A value of the type from the terms of its leaves.
pub(crate) fn assemble(path: &str, ty: &Ty, leaf: &mut dyn FnMut(&str) -> TermId) -> Val {
  match ty {
    Ty::Obj(fields) => Val::Obj(
      fields
        .iter()
        .map(|(k, t)| (k.clone(), assemble(&format!("{path}{LEAF}{k}"), t, leaf)))
        .collect(),
    ),
    _ => Val::of(ty, leaf(path)),
  }
}

/// The terms of a value's leaves; `false` when the value does not have the
/// type's shape.
pub(crate) fn scatter(path: &str, ty: &Ty, v: &Val, out: &mut Vec<(Text, TermId)>) -> bool {
  match (ty, v) {
    (Ty::Obj(fields), Val::Obj(values)) => {
      fields.len() == values.len()
        && fields.iter().all(|(k, t)| {
          values
            .get(k)
            .is_some_and(|x| scatter(&format!("{path}{LEAF}{k}"), t, x, out))
        })
    },
    (Ty::Obj(_), _) => false,
    _ => match (v.ty(), v.term()) {
      (Some(vt), Some(x)) if vt == *ty => {
        out.push((Text::from(path), x));
        true
      },
      _ => false,
    },
  }
}

/// Where a guard value came from, for `row-enforced`: read from a table
/// cell, under a condition, while the cell was or was not written by this
/// transaction already.
#[derive(Clone, Debug)]
pub(crate) struct Provenance {
  pub(crate) table: Text,
  pub(crate) column: Text,
  pub(crate) key: TermId,
  /// When the value came from this cell.
  pub(crate) cond: TermId,
  /// The cell had not been written by the transaction when it was read.
  pub(crate) clean: TermId,
}

#[derive(Clone, Debug)]
pub(crate) enum GuardKind {
  /// Only its identity is known: an argument, a cell, a keyset.
  Opaque,
  /// A keyset reference by name.
  KeysetRef(TermId),
  /// `create-user-guard`: the function and its arguments.
  User {
    module: ModuleName,
    name: Text,
    args: Vec<Val>,
  },
  /// `create-capability-guard`.
  Capability(CapVal),
  /// `create-module-guard`: the module's.
  Module(ModuleName),
}

#[derive(Clone, Debug)]
pub(crate) struct GuardVal {
  pub(crate) term: TermId,
  pub(crate) kind: GuardKind,
  pub(crate) prov: Vec<Provenance>,
}

/// A capability token: the defcap and its arguments.
#[derive(Clone, Debug)]
pub(crate) struct CapVal {
  pub(crate) module: ModuleName,
  pub(crate) name: Text,
  pub(crate) args: Vec<Val>,
}

/// Where code lives: a definition's body (or a defpact step's, or its
/// rollback's) in a module.
#[derive(Clone)]
pub(crate) struct Code {
  pub(crate) module: Arc<Module>,
  pub(crate) def: usize,
  pub(crate) part: Part,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
  Main,
  Step(usize),
  Rollback(usize),
}

impl std::fmt::Debug for Code {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}#{}:{:?}", self.module.name, self.def, self.part)
  }
}

impl Code {
  pub(crate) fn body(&self) -> &kda_pact_ir::Body {
    use kda_pact_ir::{Def, Step};
    match (&self.module.defs[self.def], self.part) {
      (Def::Defun(d), _) => &d.body,
      (Def::Cap(c), _) => &c.body,
      (Def::Const(c), _) => match &c.value {
        kda_pact_ir::ConstValue::Term(b) => b,
        kda_pact_ir::ConstValue::Value(_) => unreachable!("an evaluated constant has no code"),
      },
      (Def::Pact(p), Part::Step(_) | Part::Main) => {
        let i = if let Part::Step(i) = self.part { i } else { 0 };
        match &p.steps[i] {
          Step::Plain(b) | Step::WithRollback(b, _) => b,
          Step::LegacyEntity { body, .. } | Step::LegacyEntityWithRollback { body, .. } => body,
        }
      },
      (Def::Pact(p), Part::Rollback(i)) => match &p.steps[i] {
        Step::WithRollback(_, r) | Step::LegacyEntityWithRollback { rollback: r, .. } => r,
        Step::Plain(b) | Step::LegacyEntity { body: b, .. } => b,
      },
      (Def::Schema(_) | Def::Table(_), _) => unreachable!("schemas and tables have no code"),
    }
  }

  pub(crate) fn span(&self, e: ExprId) -> &Span {
    self.body().span(e)
  }
}

#[derive(Clone, Debug)]
pub(crate) enum Closure {
  Lambda {
    code: Code,
    params: usize,
    body: ExprId,
    env: Locals,
  },
  /// A member of a module a module reference not known statically names.
  Dynamic {
    ifaces: std::collections::BTreeSet<ModuleName>,
    module: TermId,
    member: Text,
    args: Vec<Val>,
  },
  /// A module function, partially applied.
  User {
    module: ModuleName,
    name: Text,
    args: Vec<Val>,
  },
  /// A native, partially applied.
  Native {
    builtin: kda_pact_ir::Builtin,
    args: Vec<Val>,
  },
}

/// A user table: its key in the symbolic database (`module.table`) and
/// its schema.
#[derive(Clone, Debug)]
pub(crate) struct TableRef {
  pub(crate) key: Text,
  pub(crate) module: ModuleName,
  pub(crate) name: Text,
  /// Column types where properties can express them; `None` for a column
  /// of a type the encoding does not support.
  pub(crate) columns: BTreeMap<Text, Option<Ty>>,
}

#[derive(Clone, Debug)]
pub(crate) enum Val {
  Unit,
  Bool(TermId),
  Int(TermId),
  /// Scaled by 10^255.
  Dec(TermId),
  Str(TermId),
  /// Microseconds since 1858-11-17, as `kda_pact_value::Time`.
  Time(TermId),
  Guard(GuardVal),
  List(Ty, TermId),
  /// A list literal whose elements have different types, or are objects:
  /// kept element by element.
  Tuple(Vec<Val>),
  Obj(BTreeMap<Text, Val>),
  /// An object as one record term (an element of a list of objects).
  Rec(BTreeMap<Text, Ty>, TermId),
  /// A module reference not known statically: the module's name, and the
  /// interfaces its type requires.
  ModName(std::collections::BTreeSet<ModuleName>, TermId),
  Closure(Rc<Closure>),
  Cap(CapVal),
  ModRef(ModuleName),
  Table(Rc<TableRef>),
  /// A `read-msg` value whose type the code has not fixed yet.
  Msg {
    key: TermId,
  },
}

impl Val {
  pub(crate) fn ty(&self) -> Option<Ty> {
    Some(match self {
      Self::Bool(_) => Ty::Bool,
      Self::Int(_) => Ty::Int,
      Self::Dec(_) => Ty::Dec,
      Self::Str(_) => Ty::Str,
      Self::Time(_) => Ty::Time,
      Self::Guard(_) => Ty::Guard,
      Self::List(e, _) => Ty::List(Box::new(e.clone())),
      Self::Obj(fields) => Ty::Obj(
        fields
          .iter()
          .map(|(k, v)| Some((k.clone(), v.ty()?)))
          .collect::<Option<_>>()?,
      ),
      Self::Rec(fields, _) => Ty::Obj(fields.clone()),
      Self::ModName(ifaces, _) => Ty::ModRef(ifaces.clone()),
      Self::Unit
      | Self::Tuple(_)
      | Self::Closure(_)
      | Self::Cap(_)
      | Self::ModRef(_)
      | Self::Table(_)
      | Self::Msg { .. } => {
        return None;
      },
    })
  }

  /// The term of a value with a sort.
  pub(crate) fn term(&self) -> Option<TermId> {
    match self {
      Self::Bool(t)
      | Self::Int(t)
      | Self::Dec(t)
      | Self::Str(t)
      | Self::Time(t)
      | Self::List(_, t)
      | Self::Rec(_, t)
      | Self::ModName(_, t) => Some(*t),
      Self::Guard(g) => Some(g.term),
      _ => None,
    }
  }

  /// A value of type `ty` from its term.
  pub(crate) fn of(ty: &Ty, t: TermId) -> Self {
    match ty {
      Ty::Bool => Self::Bool(t),
      Ty::Int => Self::Int(t),
      Ty::Dec => Self::Dec(t),
      Ty::Str => Self::Str(t),
      Ty::Time => Self::Time(t),
      Ty::Guard => Self::Guard(GuardVal {
        term: t,
        kind: GuardKind::Opaque,
        prov: Vec::new(),
      }),
      Ty::List(e) => Self::List((**e).clone(), t),
      Ty::Obj(fields) => Self::Rec(fields.clone(), t),
      Ty::ModRef(ifaces) => Self::ModName(ifaces.clone(), t),
    }
  }

  /// A literal value.
  pub(crate) fn literal(terms: &mut Terms, v: &PactValue) -> Option<Self> {
    Some(match v {
      PactValue::Integer(i) => Self::Int(terms.int(i.clone())),
      PactValue::Decimal(d) => Self::Dec(terms.int(dec_scaled(d))),
      PactValue::String(s) => Self::Str(terms.str(s)),
      PactValue::Bool(b) => Self::Bool(terms.bool(*b)),
      PactValue::Unit => Self::Unit,
      PactValue::Time(t) => Self::Time(terms.small(t.micros())),
      PactValue::List(items) => {
        let vals: Vec<Self> = items.iter().map(|i| Self::literal(terms, i)).collect::<Option<_>>()?;
        let elem = vals.first().and_then(Self::ty);
        let homogeneous = elem
          .as_ref()
          .filter(|e| sort_of(e).is_some() && vals.iter().all(|v| v.ty().as_ref() == Some(*e)));
        match homogeneous {
          Some(elem) => {
            let sort = sort_of(elem)?;
            let ts: Vec<TermId> = vals.iter().map(|v| pack(terms, v)).collect::<Option<_>>()?;
            Self::List(elem.clone(), terms.seq_of(sort, &ts))
          },
          None => Self::Tuple(vals),
        }
      },
      PactValue::Object(o) => Self::Obj(
        o.iter()
          .map(|(k, v)| Some((k.0.clone(), Self::literal(terms, v)?)))
          .collect::<Option<_>>()?,
      ),
      PactValue::ModRef(m) => Self::ModRef(m.module.clone()),
      PactValue::Guard(_) | PactValue::CapToken(_) | PactValue::Table(_) => return None,
    })
  }

  /// A fresh, unconstrained value of a type.
  pub(crate) fn fresh(terms: &mut Terms, name: &str, ty: &Ty) -> Option<Self> {
    if let Ty::Obj(fields) = ty {
      return Some(Self::Obj(
        fields
          .iter()
          .map(|(k, t)| Some((k.clone(), Self::fresh(terms, &format!("{name}.{k}"), t)?)))
          .collect::<Option<_>>()?,
      ));
    }
    let sort = sort_of(ty)?;
    let t = terms.fresh(name, sort);
    Some(Self::of(ty, t))
  }
}

/// Locals, innermost last: de Bruijn index 0 is the last element.
#[derive(Clone, Debug, Default)]
pub(crate) struct Locals(Rc<Vec<Val>>);

impl Locals {
  pub(crate) fn extend(&self, vals: impl IntoIterator<Item = Val>) -> Self {
    let mut v = (*self.0).clone();
    v.extend(vals);
    Self(Rc::new(v))
  }

  pub(crate) fn get(&self, index: u32) -> Option<&Val> {
    let i = self.0.len().checked_sub(1 + index as usize)?;
    self.0.get(i)
  }
}

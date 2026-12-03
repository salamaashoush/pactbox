//! Sound field-sensitive, closure-aware, PC-taint static analyzer.
//!
//! Tracks private witness data from `zk.witness`, `@model [(witness ...)]`
//! parameters, private tables, and private schema fields through expressions,
//! control-flow (`if`, `and`, `or`, `try`, `enforce`, `enforce-one`), objects,
//! lists, closures, higher-order combinators (`compose`, `where`, `and?`,
//! `or?`, `not?`, `select`, `select-with-fields`, `fold-db`), `defcap` bodies,
//! `defpact` `yield`/`resume` steps, and intra-module function calls (via
//! reverse-topological SCC Kleene fixed-point iteration with conservative
//! widening to `Top` on non-convergence).
//!
//! Cryptographic primitives (`hash-poseidon`, `zk.commit`,
//! `zk.persistent-hash`, `zk.transient-hash`) are **taint-preserving**: they do
//! not automatically declassify private data. Only an explicit `(zk.disclose x)`
//! discharges `Private` taint to `Public`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_ir::{
  Arg, Body, Builtin, CapMeta, ConstValue, Def, DefCap, DefPact, DefTable, Defun, Expr, ExprId, Form, Literal, Module,
  Name, NameKind, Span, Step,
};
use kda_pact_value::{ModuleName, Type};

use crate::meta::{ModuleMeta, SchemaMeta};
use crate::profile::{DIAG_ZK_TAINT_LEAK, TargetDiagnostic, TargetProfile};
use crate::stdlib::ZK_MODULE_NAME;

/// Maximum Kleene fixed-point iterations for a cyclic SCC of intra-module
/// functions/capabilities before conservatively widening to `Top`.
const MAX_FIXPOINT_ITERS: usize = 16;

/// Maximum iterations when converging `fold` accumulator taint before
/// conservatively widening to `Top`.
const MAX_FOLD_ITERS: usize = 4;

const HINT_DIRECT_DISCLOSE: &str =
  "wrap intentionally public values in `(zk.disclose ...)` before flowing them to a public sink";

const HINT_IMPLICIT_FLOW: &str =
  "avoid branching on private data before public effects or explicitly `(zk.disclose ...)` the branch condition";

/// Origin metadata describing where a `Private` taint value entered the program.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PrivateOrigin {
  pub label: String,
  pub span: Option<Span>,
}

impl PartialOrd for PrivateOrigin {
  fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
    Some(self.cmp(other))
  }
}

impl Ord for PrivateOrigin {
  fn cmp(&self, other: &Self) -> std::cmp::Ordering {
    self.label.cmp(&other.label).then_with(|| {
      let a = self.span.as_ref().map(|s| (s.source.as_str(), s.start, s.end));
      let b = other.span.as_ref().map(|s| (s.source.as_str(), s.start, s.end));
      a.cmp(&b)
    })
  }
}

impl PrivateOrigin {
  /// Constructs a [`PrivateOrigin`] with a descriptive label and optional span.
  #[must_use]
  pub fn new(label: impl Into<String>, span: Option<Span>) -> Self {
    Self {
      label: label.into(),
      span,
    }
  }
}

/// Two-point privacy lattice: `Public < Private`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taint {
  Public,
  Private(PrivateOrigin),
}

impl Taint {
  /// Returns `true` if this taint level is [`Taint::Private`].
  #[must_use]
  pub const fn is_private(&self) -> bool {
    matches!(self, Self::Private(_))
  }

  /// Least upper bound in the `Public < Private` lattice.
  #[must_use]
  pub fn join(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Public, x) | (x, Self::Public) => x.clone(),
      (Self::Private(a), Self::Private(_)) => Self::Private(a.clone()),
    }
  }

  /// Returns the [`PrivateOrigin`] if private.
  #[must_use]
  pub const fn origin(&self) -> Option<&PrivateOrigin> {
    match self {
      Self::Public => None,
      Self::Private(origin) => Some(origin),
    }
  }
}

/// Reference to an inline lambda body inside the analyzed module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LambdaRef {
  pub body_idx: usize,
  pub expr: ExprId,
  pub param_count: usize,
}

/// Callable target carried by [`TaintVal::Closure`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClosureKind {
  /// Reference to an intra-module `defun` by name.
  Defun(String),
  /// Reference to an inline `Expr::Lam` or `Expr::Nullary` body.
  Lambda(LambdaRef),
  /// Reference to a `zk.*` intrinsic function.
  ZkIntrinsic(String),
  /// Reference to a function from an external (non-`zk`) module.
  ExternalFn(String),
  /// Partial application of a Pact builtin (including combinators such as
  /// `where`, `and?`, `or?`, `not?`, `compose`).
  PartialBuiltin {
    builtin: Builtin,
    applied_args: Vec<TaintVal>,
    first_literal: Option<String>,
  },
  /// Joined/indeterminate callable target.
  Unknown,
}

impl ClosureKind {
  fn collapse(&self) -> Taint {
    match self {
      Self::PartialBuiltin { applied_args, .. } => applied_args
        .iter()
        .fold(Taint::Public, |acc, v| acc.join(&v.collapse())),
      Self::Defun(_) | Self::Lambda(_) | Self::ZkIntrinsic(_) | Self::ExternalFn(_) | Self::Unknown => Taint::Public,
    }
  }

  fn declassify(&self) -> Self {
    match self {
      Self::PartialBuiltin {
        builtin,
        applied_args,
        first_literal,
      } => Self::PartialBuiltin {
        builtin: *builtin,
        applied_args: applied_args.iter().map(TaintVal::declassify).collect(),
        first_literal: first_literal.clone(),
      },
      other => other.clone(),
    }
  }

  fn join(&self, other: &Self) -> Self {
    match (self, other) {
      (a, b) if a == b => a.clone(),
      (
        Self::PartialBuiltin {
          builtin: b1,
          applied_args: a1,
          first_literal: l1,
        },
        Self::PartialBuiltin {
          builtin: b2,
          applied_args: a2,
          first_literal: l2,
        },
      ) if b1 == b2 && a1.len() == a2.len() => Self::PartialBuiltin {
        builtin: *b1,
        applied_args: a1.iter().zip(a2).map(|(x, y)| x.join(y)).collect(),
        first_literal: if l1 == l2 { l1.clone() } else { None },
      },
      _ => Self::Unknown,
    }
  }
}

/// Structured abstract value tracked by the taint analyzer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TaintVal {
  Scalar(Taint),
  List {
    elem: Box<TaintVal>,
    len: Taint,
  },
  Object {
    fields: BTreeMap<String, TaintVal>,
    rest: Box<TaintVal>,
  },
  Table {
    is_private: bool,
    ref_taint: Taint,
  },
  Closure {
    captures: Vec<TaintVal>,
    pc: Taint,
    kind: ClosureKind,
  },
}

impl TaintVal {
  /// Convenience constructor for a public scalar value.
  #[must_use]
  pub const fn public() -> Self {
    Self::Scalar(Taint::Public)
  }

  /// Convenience constructor for a private scalar value.
  #[must_use]
  pub const fn private(origin: PrivateOrigin) -> Self {
    Self::Scalar(Taint::Private(origin))
  }

  /// Collapses a structured value into a single summary [`Taint`].
  #[must_use]
  pub fn collapse(&self) -> Taint {
    match self {
      Self::Scalar(t) => t.clone(),
      Self::List { elem, len } => len.join(&elem.collapse()),
      Self::Object { fields, rest } => fields.values().fold(rest.collapse(), |acc, v| acc.join(&v.collapse())),
      Self::Table { is_private, ref_taint } => {
        if *is_private {
          ref_taint.join(&Taint::Private(PrivateOrigin::new("private-table", None)))
        } else {
          ref_taint.clone()
        }
      },
      Self::Closure { captures, pc, kind } => captures
        .iter()
        .fold(pc.join(&kind.collapse()), |acc, v| acc.join(&v.collapse())),
    }
  }

  /// Returns `true` if any component of this value is `Private`.
  #[must_use]
  pub fn is_private(&self) -> bool {
    self.collapse().is_private()
  }

  /// Least upper bound of two structured abstract values.
  #[must_use]
  pub fn join(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Scalar(a), Self::Scalar(b)) => Self::Scalar(a.join(b)),
      (Self::List { elem: e1, len: l1 }, Self::List { elem: e2, len: l2 }) => Self::List {
        elem: Box::new(e1.join(e2)),
        len: l1.join(l2),
      },
      (Self::Object { fields: f1, rest: r1 }, Self::Object { fields: f2, rest: r2 }) => {
        let mut keys = BTreeSet::new();
        keys.extend(f1.keys().cloned());
        keys.extend(f2.keys().cloned());
        let mut fields = BTreeMap::new();
        for k in keys {
          let v = match (f1.get(&k), f2.get(&k)) {
            (Some(a), Some(b)) => a.join(b),
            (Some(a), None) => a.join(r2),
            (None, Some(b)) => r1.join(b),
            (None, None) => continue,
          };
          fields.insert(k, v);
        }
        Self::Object {
          fields,
          rest: Box::new(r1.join(r2)),
        }
      },
      (
        Self::Table {
          is_private: a,
          ref_taint: ra,
        },
        Self::Table {
          is_private: b,
          ref_taint: rb,
        },
      ) => Self::Table {
        // Conservatively treat a table as private only if both branches are
        // definitely private; if either may be public, writes/reads must be
        // checked.
        is_private: *a && *b,
        ref_taint: ra.join(rb),
      },
      (
        Self::Closure {
          captures: c1,
          pc: p1,
          kind: k1,
        },
        Self::Closure {
          captures: c2,
          pc: p2,
          kind: k2,
        },
      ) => {
        let len = c1.len().max(c2.len());
        let mut captures = Vec::with_capacity(len);
        for i in 0..len {
          let v = match (c1.get(i), c2.get(i)) {
            (Some(a), Some(b)) => a.join(b),
            (Some(a), None) => a.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => Self::public(),
          };
          captures.push(v);
        }
        Self::Closure {
          captures,
          pc: p1.join(p2),
          kind: k1.join(k2),
        }
      },
      _ => Self::Scalar(self.collapse().join(&other.collapse())),
    }
  }

  /// Joins `pc` into every taint slot of this structured value without shifting
  /// closure capture indices.
  #[must_use]
  pub fn taint_with(&self, pc: &Taint) -> Self {
    if !pc.is_private() {
      return self.clone();
    }
    match self {
      Self::Scalar(t) => Self::Scalar(t.join(pc)),
      Self::List { elem, len } => Self::List {
        elem: Box::new(elem.taint_with(pc)),
        len: len.join(pc),
      },
      Self::Object { fields, rest } => Self::Object {
        fields: fields.iter().map(|(k, v)| (k.clone(), v.taint_with(pc))).collect(),
        rest: Box::new(rest.taint_with(pc)),
      },
      Self::Table { is_private, ref_taint } => Self::Table {
        is_private: *is_private,
        ref_taint: ref_taint.join(pc),
      },
      Self::Closure {
        captures,
        pc: cpc,
        kind,
      } => Self::Closure {
        captures: captures.clone(),
        pc: cpc.join(pc),
        kind: kind.clone(),
      },
    }
  }

  /// Explicitly declassifies this value (via `zk.disclose`), clearing `Private`
  /// taint while preserving object/list structure.
  #[must_use]
  pub fn declassify(&self) -> Self {
    match self {
      Self::Scalar(_) => Self::public(),
      Self::List { elem, .. } => Self::List {
        elem: Box::new(elem.declassify()),
        len: Taint::Public,
      },
      Self::Object { fields, rest } => Self::Object {
        fields: fields.iter().map(|(k, v)| (k.clone(), v.declassify())).collect(),
        rest: Box::new(rest.declassify()),
      },
      Self::Table { is_private, .. } => Self::Table {
        is_private: *is_private,
        ref_taint: Taint::Public,
      },
      Self::Closure { captures, kind, .. } => Self::Closure {
        captures: captures.iter().map(Self::declassify).collect(),
        pc: Taint::Public,
        kind: kind.declassify(),
      },
    }
  }
}

/// Compact set of parameter indices tracked during single-pass summary
/// generation. Uses a zero-allocation `u64` bitmask for the first 64
/// parameters and spills to a `BTreeSet` for functions with more than 64
/// parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ParamMask {
  low: u64,
  high: BTreeSet<usize>,
}

impl ParamMask {
  const EMPTY: Self = Self {
    low: 0,
    high: BTreeSet::new(),
  };

  fn single(idx: usize) -> Self {
    if idx < 64 {
      Self {
        low: 1_u64 << idx,
        high: BTreeSet::new(),
      }
    } else {
      let mut set = BTreeSet::new();
      set.insert(idx);
      Self { low: 0, high: set }
    }
  }

  fn is_empty(&self) -> bool {
    self.low == 0 && self.high.is_empty()
  }

  fn contains(&self, idx: usize) -> bool {
    if idx < 64 {
      (self.low & (1_u64 << idx)) != 0
    } else {
      self.high.contains(&idx)
    }
  }

  fn union(&self, other: &Self) -> Self {
    let low = self.low | other.low;
    let high = if self.high.is_empty() && other.high.is_empty() {
      BTreeSet::new()
    } else if self.high.is_empty() {
      other.high.clone()
    } else if other.high.is_empty() {
      self.high.clone()
    } else {
      let mut merged = self.high.clone();
      merged.extend(other.high.iter().copied());
      merged
    };
    Self { low, high }
  }

  fn union_in_place(&mut self, other: &Self) {
    self.low |= other.low;
    if !other.high.is_empty() {
      self.high.extend(other.high.iter().copied());
    }
  }

  fn iter(&self) -> ParamMaskIter<'_> {
    ParamMaskIter {
      low: self.low,
      high: self.high.iter(),
    }
  }
}

struct ParamMaskIter<'a> {
  low: u64,
  high: std::collections::btree_set::Iter<'a, usize>,
}

impl Iterator for ParamMaskIter<'_> {
  type Item = usize;

  fn next(&mut self) -> Option<Self::Item> {
    if self.low != 0 {
      let bit = self.low.trailing_zeros() as usize;
      self.low &= self.low - 1;
      return Some(bit);
    }
    self.high.next().copied()
  }
}

/// Product lattice element combining intrinsic privacy [`Taint`] with the set
/// of caller parameters [`ParamMask`] that flow into this value during
/// single-pass function summarization.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tag {
  taint: Taint,
  params: ParamMask,
}

impl Tag {
  const fn public() -> Self {
    Self {
      taint: Taint::Public,
      params: ParamMask::EMPTY,
    }
  }

  const fn private(origin: PrivateOrigin) -> Self {
    Self {
      taint: Taint::Private(origin),
      params: ParamMask::EMPTY,
    }
  }

  fn is_tracked(&self) -> bool {
    self.taint.is_private() || !self.params.is_empty()
  }

  fn join(&self, other: &Self) -> Self {
    Self {
      taint: self.taint.join(&other.taint),
      params: self.params.union(&other.params),
    }
  }

  fn strip_params(&self) -> Self {
    Self {
      taint: self.taint.clone(),
      params: ParamMask::EMPTY,
    }
  }

  fn same_state(&self, other: &Self) -> bool {
    self.taint.is_private() == other.taint.is_private() && self.params == other.params
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ValClosureKind {
  Defun(String),
  Lambda(LambdaRef),
  ZkIntrinsic(String),
  ExternalFn(String),
  PartialBuiltin {
    builtin: Builtin,
    applied_args: Vec<Val>,
    first_literal: Option<String>,
  },
  Unknown,
}

impl ValClosureKind {
  fn collapse(&self) -> Tag {
    match self {
      Self::PartialBuiltin { applied_args, .. } => applied_args
        .iter()
        .fold(Tag::public(), |acc, v| acc.join(&v.collapse())),
      Self::Defun(_) | Self::Lambda(_) | Self::ZkIntrinsic(_) | Self::ExternalFn(_) | Self::Unknown => Tag::public(),
    }
  }

  fn declassify(&self) -> Self {
    match self {
      Self::PartialBuiltin {
        builtin,
        applied_args,
        first_literal,
      } => Self::PartialBuiltin {
        builtin: *builtin,
        applied_args: applied_args.iter().map(Val::declassify).collect(),
        first_literal: first_literal.clone(),
      },
      other => other.clone(),
    }
  }

  fn strip_params(&self) -> Self {
    match self {
      Self::PartialBuiltin {
        builtin,
        applied_args,
        first_literal,
      } => Self::PartialBuiltin {
        builtin: *builtin,
        applied_args: applied_args.iter().map(Val::strip_params).collect(),
        first_literal: first_literal.clone(),
      },
      other => other.clone(),
    }
  }

  fn join(&self, other: &Self) -> Self {
    match (self, other) {
      (a, b) if a == b => a.clone(),
      (
        Self::PartialBuiltin {
          builtin: b1,
          applied_args: a1,
          first_literal: l1,
        },
        Self::PartialBuiltin {
          builtin: b2,
          applied_args: a2,
          first_literal: l2,
        },
      ) if b1 == b2 && a1.len() == a2.len() => Self::PartialBuiltin {
        builtin: *b1,
        applied_args: a1.iter().zip(a2).map(|(x, y)| x.join(y)).collect(),
        first_literal: if l1 == l2 { l1.clone() } else { None },
      },
      _ => Self::Unknown,
    }
  }

  fn same_state(&self, other: &Self) -> bool {
    match (self, other) {
      (
        Self::PartialBuiltin {
          builtin: b1,
          applied_args: a1,
          first_literal: l1,
        },
        Self::PartialBuiltin {
          builtin: b2,
          applied_args: a2,
          first_literal: l2,
        },
      ) => b1 == b2 && l1 == l2 && a1.len() == a2.len() && a1.iter().zip(a2).all(|(x, y)| x.same_state(y)),
      (a, b) => a == b,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Val {
  Scalar(Tag),
  List {
    elem: Box<Val>,
    len: Tag,
  },
  Object {
    fields: BTreeMap<String, Val>,
    rest: Box<Val>,
  },
  Table {
    is_private: bool,
    ref_taint: Tag,
  },
  Closure {
    captures: Vec<Val>,
    pc: Tag,
    kind: ValClosureKind,
  },
}

impl Val {
  const fn public() -> Self {
    Self::Scalar(Tag::public())
  }

  const fn private(origin: PrivateOrigin) -> Self {
    Self::Scalar(Tag::private(origin))
  }

  fn collapse(&self) -> Tag {
    match self {
      Self::Scalar(t) => t.clone(),
      Self::List { elem, len } => len.join(&elem.collapse()),
      Self::Object { fields, rest } => fields.values().fold(rest.collapse(), |acc, v| acc.join(&v.collapse())),
      Self::Table { is_private, ref_taint } => {
        if *is_private {
          ref_taint.join(&Tag::private(PrivateOrigin::new("private-table", None)))
        } else {
          ref_taint.clone()
        }
      },
      Self::Closure { captures, pc, kind } => captures
        .iter()
        .fold(pc.join(&kind.collapse()), |acc, v| acc.join(&v.collapse())),
    }
  }

  fn is_tracked(&self) -> bool {
    self.collapse().is_tracked()
  }

  fn with_param(&self, idx: usize) -> Self {
    let tag = Tag {
      taint: Taint::Public,
      params: ParamMask::single(idx),
    };
    self.taint_with(&tag)
  }

  fn strip_params(&self) -> Self {
    match self {
      Self::Scalar(t) => Self::Scalar(t.strip_params()),
      Self::List { elem, len } => Self::List {
        elem: Box::new(elem.strip_params()),
        len: len.strip_params(),
      },
      Self::Object { fields, rest } => Self::Object {
        fields: fields.iter().map(|(k, v)| (k.clone(), v.strip_params())).collect(),
        rest: Box::new(rest.strip_params()),
      },
      Self::Table { is_private, ref_taint } => Self::Table {
        is_private: *is_private,
        ref_taint: ref_taint.strip_params(),
      },
      Self::Closure { captures, pc, kind } => Self::Closure {
        captures: captures.iter().map(Self::strip_params).collect(),
        pc: pc.strip_params(),
        kind: kind.strip_params(),
      },
    }
  }

  fn join(&self, other: &Self) -> Self {
    match (self, other) {
      (Self::Scalar(a), Self::Scalar(b)) => Self::Scalar(a.join(b)),
      (Self::List { elem: e1, len: l1 }, Self::List { elem: e2, len: l2 }) => Self::List {
        elem: Box::new(e1.join(e2)),
        len: l1.join(l2),
      },
      (Self::Object { fields: f1, rest: r1 }, Self::Object { fields: f2, rest: r2 }) => {
        let mut keys = BTreeSet::new();
        keys.extend(f1.keys().cloned());
        keys.extend(f2.keys().cloned());
        let mut fields = BTreeMap::new();
        for k in keys {
          let v = match (f1.get(&k), f2.get(&k)) {
            (Some(a), Some(b)) => a.join(b),
            (Some(a), None) => a.join(r2),
            (None, Some(b)) => r1.join(b),
            (None, None) => continue,
          };
          fields.insert(k, v);
        }
        Self::Object {
          fields,
          rest: Box::new(r1.join(r2)),
        }
      },
      (
        Self::Table {
          is_private: a,
          ref_taint: ra,
        },
        Self::Table {
          is_private: b,
          ref_taint: rb,
        },
      ) => Self::Table {
        is_private: *a && *b,
        ref_taint: ra.join(rb),
      },
      (
        Self::Closure {
          captures: c1,
          pc: p1,
          kind: k1,
        },
        Self::Closure {
          captures: c2,
          pc: p2,
          kind: k2,
        },
      ) => {
        let len = c1.len().max(c2.len());
        let mut captures = Vec::with_capacity(len);
        for i in 0..len {
          let v = match (c1.get(i), c2.get(i)) {
            (Some(a), Some(b)) => a.join(b),
            (Some(a), None) => a.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => Self::public(),
          };
          captures.push(v);
        }
        Self::Closure {
          captures,
          pc: p1.join(p2),
          kind: k1.join(k2),
        }
      },
      _ => Self::Scalar(self.collapse().join(&other.collapse())),
    }
  }

  fn taint_with(&self, pc: &Tag) -> Self {
    if !pc.is_tracked() {
      return self.clone();
    }
    match self {
      Self::Scalar(t) => Self::Scalar(t.join(pc)),
      Self::List { elem, len } => Self::List {
        elem: Box::new(elem.taint_with(pc)),
        len: len.join(pc),
      },
      Self::Object { fields, rest } => Self::Object {
        fields: fields.iter().map(|(k, v)| (k.clone(), v.taint_with(pc))).collect(),
        rest: Box::new(rest.taint_with(pc)),
      },
      Self::Table { is_private, ref_taint } => Self::Table {
        is_private: *is_private,
        ref_taint: ref_taint.join(pc),
      },
      Self::Closure {
        captures,
        pc: cpc,
        kind,
      } => Self::Closure {
        captures: captures.clone(),
        pc: cpc.join(pc),
        kind: kind.clone(),
      },
    }
  }

  fn declassify(&self) -> Self {
    match self {
      Self::Scalar(_) => Self::public(),
      Self::List { elem, .. } => Self::List {
        elem: Box::new(elem.declassify()),
        len: Tag::public(),
      },
      Self::Object { fields, rest } => Self::Object {
        fields: fields.iter().map(|(k, v)| (k.clone(), v.declassify())).collect(),
        rest: Box::new(rest.declassify()),
      },
      Self::Table { is_private, .. } => Self::Table {
        is_private: *is_private,
        ref_taint: Tag::public(),
      },
      Self::Closure { captures, kind, .. } => Self::Closure {
        captures: captures.iter().map(Self::declassify).collect(),
        pc: Tag::public(),
        kind: kind.declassify(),
      },
    }
  }

  fn same_state(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Scalar(a), Self::Scalar(b)) => a.same_state(b),
      (Self::List { elem: e1, len: l1 }, Self::List { elem: e2, len: l2 }) => l1.same_state(l2) && e1.same_state(e2),
      (Self::Object { fields: f1, rest: r1 }, Self::Object { fields: f2, rest: r2 }) => {
        r1.same_state(r2)
          && f1.len() == f2.len()
          && f1
            .iter()
            .zip(f2.iter())
            .all(|((k1, v1), (k2, v2))| k1 == k2 && v1.same_state(v2))
      },
      (
        Self::Table {
          is_private: a,
          ref_taint: ra,
        },
        Self::Table {
          is_private: b,
          ref_taint: rb,
        },
      ) => a == b && ra.same_state(rb),
      (
        Self::Closure {
          captures: c1,
          pc: p1,
          kind: k1,
        },
        Self::Closure {
          captures: c2,
          pc: p2,
          kind: k2,
        },
      ) => {
        p1.same_state(p2)
          && k1.same_state(k2)
          && c1.len() == c2.len()
          && c1.iter().zip(c2.iter()).all(|(a, b)| a.same_state(b))
      },
      _ => false,
    }
  }
}

/// Summary of an intra-module `defun` or `defcap` computed via SCC Kleene
/// fixed-point iteration.
#[derive(Clone, Debug)]
struct FnSummary {
  /// `None` represents lattice bottom (`⊥`) before the first evaluation pass so
  /// structured `Object`/`List` return shapes are preserved on first join.
  base_return: Option<Val>,
  param_to_return: Vec<bool>,
  /// When `base_return` is an `Object` and parameter `i` only flows into a
  /// known subset of its fields, records those field names to preserve field
  /// sensitivity at call sites.
  param_to_return_fields: Vec<Option<BTreeSet<String>>>,
  has_public_sink: bool,
  param_to_sink: Vec<bool>,
  base_may_fail: Taint,
  param_to_fail: Vec<bool>,
  can_fail: bool,
}

impl FnSummary {
  fn bottom(arity: usize) -> Self {
    Self {
      base_return: None,
      param_to_return: vec![false; arity],
      param_to_return_fields: vec![None; arity],
      has_public_sink: false,
      param_to_sink: vec![false; arity],
      base_may_fail: Taint::Public,
      param_to_fail: vec![false; arity],
      can_fail: false,
    }
  }

  fn top(arity: usize, origin: PrivateOrigin) -> Self {
    Self {
      base_return: Some(Val::private(origin.clone())),
      param_to_return: vec![true; arity],
      param_to_return_fields: vec![None; arity],
      has_public_sink: true,
      param_to_sink: vec![true; arity],
      base_may_fail: Taint::Private(origin),
      param_to_fail: vec![true; arity],
      can_fail: true,
    }
  }

  fn join_in_place(&mut self, next: &Self) -> bool {
    let mut changed = false;
    match (&mut self.base_return, &next.base_return) {
      (None, Some(n)) => {
        self.base_return = Some(n.clone());
        changed = true;
      },
      (Some(existing), Some(n)) => {
        let joined_ret = existing.join(n);
        if !existing.same_state(&joined_ret) {
          *existing = joined_ret;
          changed = true;
        }
      },
      (_, None) => {},
    }
    if next.has_public_sink && !self.has_public_sink {
      self.has_public_sink = true;
      changed = true;
    }
    if next.can_fail && !self.can_fail {
      self.can_fail = true;
      changed = true;
    }
    if next.base_may_fail.is_private() && !self.base_may_fail.is_private() {
      self.base_may_fail = self.base_may_fail.join(&next.base_may_fail);
      changed = true;
    }
    for i in 0..self.param_to_return.len().min(next.param_to_return.len()) {
      let prev_ret = self.param_to_return[i];
      let next_ret = next.param_to_return[i];
      if next_ret && !prev_ret {
        self.param_to_return[i] = true;
        self.param_to_return_fields[i].clone_from(&next.param_to_return_fields[i]);
        changed = true;
      } else if next_ret && prev_ret {
        match (&mut self.param_to_return_fields[i], &next.param_to_return_fields[i]) {
          (Some(existing), Some(added)) => {
            let before = existing.len();
            existing.extend(added.iter().cloned());
            if existing.len() != before {
              changed = true;
            }
          },
          (Some(_), None) => {
            self.param_to_return_fields[i] = None;
            changed = true;
          },
          (None, _) => {},
        }
      }
    }
    for (slot, &val) in self.param_to_sink.iter_mut().zip(&next.param_to_sink) {
      if val && !*slot {
        *slot = true;
        changed = true;
      }
    }
    for (slot, &val) in self.param_to_fail.iter_mut().zip(&next.param_to_fail) {
      if val && !*slot {
        *slot = true;
        changed = true;
      }
    }
    changed
  }
}

/// Unwraps the outer lambda/nullary wrapper `kda-pact-ir` places around a `defun` body.
fn function_body(body: &Body) -> ExprId {
  match body.expr(body.root()) {
    Expr::Lam { body, .. } | Expr::Nullary(body) => *body,
    _ => body.root(),
  }
}

/// Unwraps `Expr::Sequence` and `Expr::Let` to pinpoint the tail value expression.
fn tail_expr(body: &Body, mut id: ExprId) -> ExprId {
  loop {
    match body.expr(id) {
      Expr::Sequence(_, b) | Expr::Let { body: b, .. } => id = *b,
      _ => return id,
    }
  }
}

/// Returns `true` if `module` refers to the virtual `zk` stdlib module.
fn is_zk_module(module: &ModuleName) -> bool {
  module.namespace.is_none() && module.name.as_ref() == ZK_MODULE_NAME
}

/// Returns `true` for builtins that always sink all arguments and control-flow
/// to public chain/ledger state or verification boundaries.
const fn is_public_sink_builtin(builtin: Builtin) -> bool {
  matches!(
    builtin,
    Builtin::DefineKeySet
      | Builtin::DefineKeysetData
      | Builtin::DefineNamespace
      | Builtin::CreateTable
      | Builtin::EnforceGuard
      | Builtin::EnforceKeyset
      | Builtin::EnforceVerifier
      | Builtin::VerifySPV
      | Builtin::AcquireModuleAdmin
      | Builtin::StaticRedeploy
  )
}

#[derive(Clone, Copy)]
enum CallableDef<'a> {
  Defun(&'a Defun),
  Cap(&'a DefCap),
}

impl<'a> CallableDef<'a> {
  fn args(self) -> &'a [Arg] {
    match self {
      Self::Defun(d) => &d.args,
      Self::Cap(c) => &c.args,
    }
  }

  fn body(self) -> &'a Body {
    match self {
      Self::Defun(d) => &d.body,
      Self::Cap(c) => &c.body,
    }
  }

  fn root(self) -> ExprId {
    match self {
      Self::Defun(d) => function_body(&d.body),
      Self::Cap(c) => c.body.root(),
    }
  }

  fn name(self) -> &'a str {
    match self {
      Self::Defun(d) => d.spec.name.as_ref(),
      Self::Cap(c) => c.spec.name.as_ref(),
    }
  }
}

/// Computes strongly connected components of `adj` in reverse topological order
/// (callees before callers) via Tarjan's algorithm.
fn tarjan_sccs(nodes: &[String], adj: &BTreeMap<String, BTreeSet<String>>) -> Vec<Vec<String>> {
  struct State<'g> {
    adj: &'g BTreeMap<String, BTreeSet<String>>,
    index: usize,
    indices: BTreeMap<String, usize>,
    lowlink: BTreeMap<String, usize>,
    stack: Vec<String>,
    on_stack: BTreeSet<String>,
    sccs: Vec<Vec<String>>,
  }

  fn strongconnect(v: &str, st: &mut State<'_>) {
    let idx = st.index;
    st.index += 1;
    st.indices.insert(v.to_owned(), idx);
    st.lowlink.insert(v.to_owned(), idx);
    st.stack.push(v.to_owned());
    st.on_stack.insert(v.to_owned());

    if let Some(neighbors) = st.adj.get(v) {
      for w in neighbors {
        if !st.indices.contains_key(w) {
          strongconnect(w, st);
          let low_w = st.lowlink.get(w).copied().unwrap_or(usize::MAX);
          if let Some(low_v) = st.lowlink.get_mut(v)
            && low_w < *low_v
          {
            *low_v = low_w;
          }
        } else if st.on_stack.contains(w) {
          let idx_w = st.indices.get(w).copied().unwrap_or(usize::MAX);
          if let Some(low_v) = st.lowlink.get_mut(v)
            && idx_w < *low_v
          {
            *low_v = idx_w;
          }
        }
      }
    }

    if st.lowlink.get(v) == st.indices.get(v) {
      let mut scc = Vec::new();
      while let Some(w) = st.stack.pop() {
        st.on_stack.remove(&w);
        let done = w == v;
        scc.push(w);
        if done {
          break;
        }
      }
      st.sccs.push(scc);
    }
  }

  let mut st = State {
    adj,
    index: 0,
    indices: BTreeMap::new(),
    lowlink: BTreeMap::new(),
    stack: Vec::new(),
    on_stack: BTreeSet::new(),
    sccs: Vec::new(),
  };

  for node in nodes {
    if !st.indices.contains_key(node) {
      strongconnect(node, &mut st);
    }
  }
  st.sccs
}

struct Analyzer<'a> {
  module: &'a Module,
  meta: &'a ModuleMeta,
  tables: BTreeMap<String, &'a DefTable>,
  caps: BTreeMap<String, &'a DefCap>,
  defuns: BTreeMap<String, &'a Defun>,
  summaries: BTreeMap<String, Arc<FnSummary>>,
  bodies: Vec<&'a Body>,
  body_indices: BTreeMap<usize, usize>,
  active_lambdas: BTreeSet<LambdaRef>,
  diagnostics: Vec<TargetDiagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EvalMode {
  Report,
  Summarize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SinkStatus {
  hit_public: bool,
  param_sinks: ParamMask,
}

impl SinkStatus {
  const fn hit_public(&self) -> bool {
    self.hit_public
  }

  fn record_public(&mut self) {
    self.hit_public = true;
  }

  fn record_params(&mut self, params: &ParamMask) {
    self.param_sinks.union_in_place(params);
  }

  fn record_tag(&mut self, tag: &Tag) {
    self.hit_public = true;
    self.param_sinks.union_in_place(&tag.params);
  }

  fn merge(&mut self, other: &Self) {
    self.hit_public |= other.hit_public;
    self.param_sinks.union_in_place(&other.param_sinks);
  }
}

struct EvalCx<'a> {
  body_idx: usize,
  body: &'a Body,
  locals: Vec<Val>,
  pc: Tag,
  may_fail: Tag,
  can_fail: bool,
  mode: EvalMode,
  sinks: SinkStatus,
  resumed: Option<Val>,
  yielded: Option<Val>,
}

impl<'a> EvalCx<'a> {
  fn new(body_idx: usize, body: &'a Body, locals: Vec<Val>, mode: EvalMode) -> Self {
    Self {
      body_idx,
      body,
      locals,
      pc: Tag::public(),
      may_fail: Tag::public(),
      can_fail: false,
      mode,
      sinks: SinkStatus::default(),
      resumed: None,
      yielded: None,
    }
  }

  const fn is_reporting(&self) -> bool {
    matches!(self.mode, EvalMode::Report)
  }

  fn local(&self, index: u32) -> Val {
    let idx = index as usize;
    match self.locals.len().checked_sub(idx + 1) {
      Some(slot) => self.locals[slot].clone(),
      None => Val::public(),
    }
  }

  fn string_literal(&self, id: ExprId) -> Option<&str> {
    match self.body.expr(id) {
      Expr::Const(Literal::String(s)) => Some(s.as_ref()),
      _ => None,
    }
  }
}

impl<'a> Analyzer<'a> {
  fn new(module: &'a Module, meta: &'a ModuleMeta) -> Self {
    let mut tables = BTreeMap::new();
    let mut caps = BTreeMap::new();
    let mut defuns = BTreeMap::new();
    let mut summaries = BTreeMap::new();
    for def in &module.defs {
      match def {
        Def::Table(t) => {
          tables.insert(t.name.to_string(), t);
        },
        Def::Cap(c) => {
          caps.insert(c.spec.name.to_string(), c);
          summaries.insert(c.spec.name.to_string(), Arc::new(FnSummary::bottom(c.args.len())));
        },
        Def::Defun(d) => {
          defuns.insert(d.spec.name.to_string(), d);
          summaries.insert(d.spec.name.to_string(), Arc::new(FnSummary::bottom(d.args.len())));
        },
        Def::Const(_) | Def::Schema(_) | Def::Pact(_) => {},
      }
    }
    Self {
      module,
      meta,
      tables,
      caps,
      defuns,
      summaries,
      bodies: Vec::new(),
      body_indices: BTreeMap::new(),
      active_lambdas: BTreeSet::new(),
      diagnostics: Vec::new(),
    }
  }

  fn intern_body(&mut self, body: &'a Body) -> usize {
    let key = std::ptr::from_ref(body) as usize;
    if let Some(&idx) = self.body_indices.get(&key) {
      return idx;
    }
    let idx = self.bodies.len();
    self.bodies.push(body);
    self.body_indices.insert(key, idx);
    idx
  }

  fn run(mut self) -> Vec<TargetDiagnostic> {
    self.compute_summaries();
    self.report_module();
    self.dedup_diagnostics();
    self.diagnostics
  }

  fn dedup_diagnostics(&mut self) {
    let mut seen = BTreeSet::new();
    self.diagnostics.retain(|d| {
      let span_key = d.span.as_ref().map(|s| (s.source.as_str().to_owned(), s.start, s.end));
      seen.insert((d.code, span_key, d.message.clone()))
    });
  }

  fn initial_params(&self, fn_name: &str, args: &[Arg], step_idx: Option<u32>) -> Vec<Val> {
    let fn_meta = step_idx
      .and_then(|idx| self.meta.steps.get(&(fn_name.to_owned(), idx)))
      .or_else(|| self.meta.functions.get(fn_name));

    args
      .iter()
      .map(|arg| {
        if fn_meta.is_some_and(|m| m.witness_params.contains(arg.name.as_ref())) {
          return Val::private(PrivateOrigin::new(
            format!("witness parameter `{}`", arg.name),
            Some(arg.span.clone()),
          ));
        }
        if let Some(Type::Object(schema)) = &arg.ty
          && let Some(schema_meta) = self.meta.schemas.get(schema.name.name.as_ref())
        {
          return Self::schema_taint_object(&schema.name.name, &schema.fields, schema_meta);
        }
        Val::public()
      })
      .collect()
  }

  fn schema_taint_object(
    schema_name: &str,
    schema_fields: &BTreeMap<kda_pact_value::Field, Type>,
    schema_meta: &SchemaMeta,
  ) -> Val {
    let mut fields = BTreeMap::new();
    for field in schema_fields.keys() {
      let val = if schema_meta.is_field_private(field.0.as_ref()) {
        Val::private(PrivateOrigin::new(
          format!("private schema field `{schema_name}.{}`", field.0),
          None,
        ))
      } else {
        Val::public()
      };
      fields.insert(field.0.to_string(), val);
    }
    let rest = if schema_meta.all_private {
      Val::private(PrivateOrigin::new(format!("private schema `{schema_name}`"), None))
    } else {
      Val::public()
    };
    Val::Object {
      fields,
      rest: Box::new(rest),
    }
  }

  fn callable_def(&self, name: &str) -> Option<CallableDef<'a>> {
    if let Some(&d) = self.defuns.get(name) {
      return Some(CallableDef::Defun(d));
    }
    self.caps.get(name).copied().map(CallableDef::Cap)
  }

  fn body_callees(&self, body: &Body) -> BTreeSet<String> {
    let mut callees = BTreeSet::new();
    for raw in 0..body.len() {
      let Ok(idx) = u32::try_from(raw) else {
        break;
      };
      if let Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) = body.expr(ExprId(idx))
        && module == &self.module.name
        && (self.defuns.contains_key(text.as_ref()) || self.caps.contains_key(text.as_ref()))
      {
        callees.insert(text.to_string());
      }
    }
    callees
  }

  fn compute_summaries(&mut self) {
    let nodes: Vec<String> = self.summaries.keys().cloned().collect();
    let mut adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in &nodes {
      if let Some(def) = self.callable_def(name) {
        adj.insert(name.clone(), self.body_callees(def.body()));
      }
    }

    let sccs = tarjan_sccs(&nodes, &adj);
    for scc in sccs {
      let is_cyclic = scc.len() > 1
        || scc
          .first()
          .is_some_and(|n| adj.get(n).is_some_and(|edges| edges.contains(n)));
      let max_iters = if is_cyclic { MAX_FIXPOINT_ITERS } else { 1 };
      let mut converged = false;

      for _ in 0..max_iters {
        let mut changed = false;
        for name in &scc {
          let Some(def) = self.callable_def(name) else {
            continue;
          };
          let next = self.summarize_callable(def);
          if let Some(existing) = self.summaries.get_mut(name)
            && Arc::make_mut(existing).join_in_place(&next)
          {
            changed = true;
          }
        }
        if !changed {
          converged = true;
          break;
        }
      }

      if is_cyclic && !converged {
        for name in &scc {
          if let Some(def) = self.callable_def(name) {
            let origin = PrivateOrigin::new(format!("unconverged recursive summary of `{name}`"), None);
            self
              .summaries
              .insert(name.clone(), Arc::new(FnSummary::top(def.args().len(), origin)));
          }
        }
      }
    }
  }

  /// Summarizes `def` in a **single abstract interpretation pass** by tracking
  /// intrinsic privacy [`Taint`] and per-parameter bitmask [`ParamMask`]
  /// simultaneously through the product lattice [`Tag`].
  fn summarize_callable(&mut self, def: CallableDef<'a>) -> FnSummary {
    let name = def.name();
    let args = def.args();
    let arity = args.len();
    let body = def.body();
    let body_idx = self.intern_body(body);
    let root = def.root();

    let params: Vec<Val> = self
      .initial_params(name, args, None)
      .into_iter()
      .enumerate()
      .map(|(i, v)| v.with_param(i))
      .collect();

    let mut cx = EvalCx::new(body_idx, body, params, EvalMode::Summarize);
    let ret = self.eval(&mut cx, root);

    let base_return = ret.strip_params();
    let ret_params = ret.collapse().params;
    let mut param_to_return = vec![false; arity];
    let mut param_to_return_fields = vec![None; arity];
    let ret_obj_fields = match &ret {
      Val::Object { fields, rest } => Some((fields, rest.collapse().params)),
      _ => None,
    };

    for i in ret_params.iter() {
      if i < arity {
        param_to_return[i] = true;
        if let Some((fields, ref rest_params)) = ret_obj_fields
          && !rest_params.contains(i)
        {
          let tainted: BTreeSet<String> = fields
            .iter()
            .filter(|(_, v)| v.collapse().params.contains(i))
            .map(|(k, _)| k.clone())
            .collect();
          param_to_return_fields[i] = Some(tainted);
        }
      }
    }

    let mut param_to_sink = vec![false; arity];
    for i in cx.sinks.param_sinks.iter() {
      if i < arity {
        param_to_sink[i] = true;
      }
    }

    let mut param_to_fail = vec![false; arity];
    for i in cx.may_fail.params.iter() {
      if i < arity {
        param_to_fail[i] = true;
      }
    }

    FnSummary {
      base_return: Some(base_return),
      param_to_return,
      param_to_return_fields,
      has_public_sink: cx.sinks.hit_public(),
      param_to_sink,
      base_may_fail: cx.may_fail.taint,
      param_to_fail,
      can_fail: cx.can_fail,
    }
  }

  fn report_module(&mut self) {
    for def in &self.module.defs {
      match def {
        Def::Defun(d) => self.report_defun(d),
        Def::Cap(c) => self.report_defcap(c),
        Def::Pact(p) => self.report_defpact(p),
        Def::Const(c) => {
          if let ConstValue::Term(body) = &c.value {
            let body_idx = self.intern_body(body);
            let mut cx = EvalCx::new(body_idx, body, Vec::new(), EvalMode::Report);
            let _ = self.eval(&mut cx, body.root());
          }
        },
        Def::Schema(_) | Def::Table(_) => {},
      }
    }
  }

  fn report_defun(&mut self, defun: &'a Defun) {
    let name = defun.spec.name.as_ref();
    let params = self.initial_params(name, &defun.args, None);
    let body_idx = self.intern_body(&defun.body);
    let root = function_body(&defun.body);
    let mut cx = EvalCx::new(body_idx, &defun.body, params, EvalMode::Report);
    let ret = self.eval(&mut cx, root);

    let is_private_fn = self.meta.functions.get(name).is_some_and(|m| m.is_private);
    if !is_private_fn && let Some(origin) = ret.collapse().taint.origin() {
      let tail = tail_expr(&defun.body, root);
      self.emit_leak(
        format!(
          "private value from {} leaks via return value of public function `{name}`",
          origin.label
        ),
        defun.body.span(tail).clone(),
        true,
      );
    }
  }

  fn report_defcap(&mut self, cap: &'a DefCap) {
    let name = cap.spec.name.as_ref();
    let params = self.initial_params(name, &cap.args, None);
    let body_idx = self.intern_body(&cap.body);
    let mut cx = EvalCx::new(body_idx, &cap.body, params, EvalMode::Report);
    let _ = self.eval(&mut cx, cap.body.root());
  }

  fn report_defpact(&mut self, pact: &'a DefPact) {
    let name = pact.spec.name.as_ref();
    let pact_private = self.meta.functions.get(name).is_some_and(|m| m.is_private);
    let mut prev_yield: Option<Val> = None;

    for (i, step) in pact.steps.iter().enumerate() {
      let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
      let step_private = pact_private
        || self
          .meta
          .steps
          .get(&(name.to_owned(), step_idx))
          .is_some_and(|m| m.is_private);

      let (entity_body, main_body, rollback_body): (Option<&'a Body>, &'a Body, Option<&'a Body>) = match step {
        Step::Plain(b) => (None, b, None),
        Step::WithRollback(b, r) => (None, b, Some(r)),
        Step::LegacyEntity { entity, body } => (Some(entity), body, None),
        Step::LegacyEntityWithRollback { entity, body, rollback } => (Some(entity), body, Some(rollback)),
      };

      if let Some(entity) = entity_body {
        let _ = self.eval_pact_body(name, pact, step_idx, entity, step_private, prev_yield.clone());
      }

      let next_yield = self.eval_pact_body(name, pact, step_idx, main_body, step_private, prev_yield.clone());

      if let Some(rollback) = rollback_body {
        let _ = self.eval_pact_body(name, pact, step_idx, rollback, step_private, prev_yield.clone());
      }

      prev_yield = next_yield;
    }
  }

  fn eval_pact_body(
    &mut self,
    pact_name: &str,
    pact: &'a DefPact,
    step_idx: u32,
    body: &'a Body,
    step_private: bool,
    resumed: Option<Val>,
  ) -> Option<Val> {
    let params = self.initial_params(pact_name, &pact.args, Some(step_idx));
    let body_idx = self.intern_body(body);
    let mut cx = EvalCx::new(body_idx, body, params, EvalMode::Report);
    cx.resumed = resumed;
    let ret = self.eval(&mut cx, body.root());
    if !step_private && let Some(origin) = ret.collapse().taint.origin() {
      let tail = tail_expr(body, body.root());
      self.emit_leak(
        format!(
          "private value from {} leaks via return value of public defpact step `{pact_name}[{step_idx}]`",
          origin.label
        ),
        body.span(tail).clone(),
        true,
      );
    }
    cx.yielded
  }

  fn emit_leak(&mut self, message: String, span: Span, wrappable: bool) {
    let hint = if wrappable {
      HINT_DIRECT_DISCLOSE
    } else {
      HINT_IMPLICIT_FLOW
    };
    self.diagnostics.push(
      TargetDiagnostic::error(DIAG_ZK_TAINT_LEAK, message)
        .with_span(span)
        .with_hint(hint)
        .with_wrappable_value(wrappable),
    );
  }

  fn record_sink(&mut self, cx: &mut EvalCx<'_>, tag: &Tag, context: &str, span: Span, wrappable: bool) {
    cx.sinks.record_tag(tag);
    if let Some(origin) = tag.taint.origin()
      && cx.is_reporting()
    {
      self.emit_leak(
        format!("private value from {} leaks into {context}", origin.label),
        span,
        wrappable,
      );
    }
  }

  fn eval(&mut self, cx: &mut EvalCx<'a>, id: ExprId) -> Val {
    match cx.body.expr(id) {
      Expr::Var(name) => self.eval_var(cx, name),
      Expr::Const(_) | Expr::Value(_) | Expr::HostNative(_) => Val::public(),
      Expr::Builtin(b) => Val::Closure {
        captures: Vec::new(),
        pc: Tag::public(),
        kind: ValClosureKind::PartialBuiltin {
          builtin: *b,
          applied_args: Vec::new(),
          first_literal: None,
        },
      },
      Expr::Nullary(inner) => {
        let captures = cx.locals.clone();
        self.peek_lambda_side_effects(cx, *inner, &[]);
        Val::Closure {
          captures,
          pc: cx.pc.clone(),
          kind: ValClosureKind::Lambda(LambdaRef {
            body_idx: cx.body_idx,
            expr: *inner,
            param_count: 0,
          }),
        }
      },
      Expr::Lam { args, body } => {
        let captures = cx.locals.clone();
        let pub_args = vec![Val::public(); args.len()];
        self.peek_lambda_side_effects(cx, *body, &pub_args);
        Val::Closure {
          captures,
          pc: cx.pc.clone(),
          kind: ValClosureKind::Lambda(LambdaRef {
            body_idx: cx.body_idx,
            expr: *body,
            param_count: args.len(),
          }),
        }
      },
      Expr::Let { value, body, .. } => {
        let val = self.eval(cx, *value);
        cx.locals.push(val);
        let res = self.eval(cx, *body);
        cx.locals.pop();
        res
      },
      Expr::Sequence(a, b) => {
        let _ = self.eval(cx, *a);
        self.eval(cx, *b)
      },
      Expr::List(items) => {
        let mut elem = Val::public();
        for &item in items {
          let v = self.eval(cx, item);
          elem = elem.join(&v);
        }
        Val::List {
          elem: Box::new(elem),
          len: cx.pc.clone(),
        }
      },
      Expr::Object(entries) => {
        let mut fields = BTreeMap::new();
        for (field, expr_id) in entries {
          let v = self.eval(cx, *expr_id);
          fields.insert(field.0.to_string(), v);
        }
        Val::Object {
          fields,
          rest: Box::new(Val::public()),
        }
      },
      Expr::Form(form) => self.eval_form(cx, id, form),
      Expr::App { func, args } => self.eval_app(cx, id, *func, args),
    }
  }

  /// Evaluates a deferred lambda body with public parameter placeholders so
  /// leaks from captured private locals inside uninvoked lambdas are still caught.
  fn peek_lambda_side_effects(&mut self, cx: &mut EvalCx<'a>, body: ExprId, arg_vals: &[Val]) {
    let saved_len = cx.locals.len();
    cx.locals.extend(arg_vals.iter().cloned());
    let saved_pc = cx.pc.clone();
    let _ = self.eval(cx, body);
    cx.pc = saved_pc;
    cx.locals.truncate(saved_len);
  }

  fn eval_var(&self, cx: &EvalCx<'_>, name: &Name) -> Val {
    match &name.kind {
      NameKind::Bound(idx) | NameKind::Dynamic { index: idx, .. } => cx.local(*idx),
      NameKind::TopLevel(module, _) => {
        if is_zk_module(module) {
          return Val::Closure {
            captures: Vec::new(),
            pc: Tag::public(),
            kind: ValClosureKind::ZkIntrinsic(name.text.to_string()),
          };
        }
        if module == &self.module.name {
          if self.tables.contains_key(name.text.as_ref()) {
            return Val::Table {
              is_private: self.meta.is_table_private(name.text.as_ref()),
              ref_taint: Tag::public(),
            };
          }
          if self.defuns.contains_key(name.text.as_ref()) {
            return Val::Closure {
              captures: Vec::new(),
              pc: Tag::public(),
              kind: ValClosureKind::Defun(name.text.to_string()),
            };
          }
          return Val::public();
        }
        Val::Closure {
          captures: Vec::new(),
          pc: Tag::public(),
          kind: ValClosureKind::ExternalFn(format!("{module}.{}", name.text)),
        }
      },
      NameKind::ModRef(..) => Val::public(),
    }
  }

  fn eval_form(&mut self, cx: &mut EvalCx<'a>, id: ExprId, form: &Form) -> Val {
    match *form {
      Form::If(cond, then_br, else_br) => {
        let cond_val = self.eval(cx, cond);
        let cond_taint = cond_val.collapse();
        let saved_pc = cx.pc.clone();
        let branch_pc = saved_pc.join(&cond_taint);
        cx.pc = branch_pc.clone();
        let t_val = self.eval(cx, then_br);
        cx.pc = branch_pc.clone();
        let e_val = self.eval(cx, else_br);
        cx.pc = saved_pc;
        t_val.join(&e_val).taint_with(&branch_pc)
      },
      Form::And(a, b) | Form::Or(a, b) => {
        let a_val = self.eval(cx, a);
        let a_taint = a_val.collapse();
        let saved_pc = cx.pc.clone();
        cx.pc = saved_pc.join(&a_taint);
        let b_val = self.eval(cx, b);
        cx.pc = saved_pc;
        Val::Scalar(a_taint.join(&b_val.collapse()).join(&cx.pc))
      },
      Form::Try(fallback, body) => {
        let saved_fail = cx.may_fail.clone();
        let saved_can_fail = cx.can_fail;
        cx.may_fail = Tag::public();
        cx.can_fail = false;
        let body_val = self.eval(cx, body);
        let body_fail = cx.may_fail.clone();
        cx.may_fail = saved_fail;
        cx.can_fail = saved_can_fail;

        let saved_pc = cx.pc.clone();
        let fb_pc = saved_pc.join(&body_fail);
        cx.pc = fb_pc.clone();
        let fb_val = self.eval(cx, fallback);
        cx.pc = saved_pc;
        body_val.join(&fb_val).taint_with(&fb_pc)
      },
      Form::Enforce(test, msg) => {
        let test_val = self.eval(cx, test);
        let test_taint = test_val.collapse();
        cx.can_fail = true;
        cx.may_fail = cx.may_fail.join(&test_taint).join(&cx.pc);
        let msg_val = self.eval(cx, msg);
        self.record_error_sink(cx, id, msg, &msg_val.collapse(), "`enforce`");
        // `enforce` only ever returns the constant `true` on success (on failure
        // the circuit/tx aborts), so its return taint depends solely on `cx.pc`.
        Val::Scalar(cx.pc.clone())
      },
      Form::EnforceOne(msg, tests) => {
        let msg_val = self.eval(cx, msg);
        self.record_error_sink(cx, id, msg, &msg_val.collapse(), "`enforce-one`");
        let saved_pc = cx.pc.clone();
        let mut combined = Tag::public();
        if let Expr::List(items) = cx.body.expr(tests) {
          for &item in items {
            let v = self.eval(cx, item);
            let t = v.collapse();
            combined = combined.join(&t);
            cx.pc = cx.pc.join(&t);
          }
        } else {
          let v = self.eval(cx, tests);
          combined = v.collapse();
        }
        cx.pc = saved_pc;
        cx.can_fail = true;
        cx.may_fail = cx.may_fail.join(&combined).join(&cx.pc);
        Val::Scalar(combined.join(&cx.pc))
      },
      Form::WithCapability(cap_expr, body) => {
        self.eval_cap_application(cx, cap_expr, false);
        self.eval(cx, body)
      },
      Form::Error(msg) => {
        let msg_val = self.eval(cx, msg);
        self.record_error_sink(cx, id, msg, &msg_val.collapse(), "`error`");
        cx.can_fail = true;
        cx.may_fail = cx.may_fail.join(&cx.pc).join(&msg_val.collapse());
        Val::public()
      },
      Form::CreateUserGuard(e) | Form::Pure(e) => self.eval(cx, e),
    }
  }

  /// Checks both direct message taint and implicit control-flow `pc` taint for
  /// `enforce`, `enforce-one`, and `error`.
  fn record_error_sink(&mut self, cx: &mut EvalCx<'_>, form_id: ExprId, msg_id: ExprId, msg_tag: &Tag, label: &str) {
    let pc = cx.pc.clone();
    cx.sinks.record_public();
    cx.sinks.record_params(&msg_tag.params);
    cx.sinks.record_params(&pc.params);
    if msg_tag.taint.is_private() {
      self.record_sink(
        cx,
        msg_tag,
        &format!("{label} error message"),
        cx.body.span(msg_id).clone(),
        true,
      );
    } else if pc.taint.is_private() {
      self.record_sink(
        cx,
        &pc,
        &format!("{label} under private branch (implicit control-flow)"),
        cx.body.span(form_id).clone(),
        false,
      );
    }
  }

  /// Evaluates a capability application `(CAP a0 a1 ...)`, checking public
  /// sinks for `@event`/`@managed` capabilities, intra-module unmanaged
  /// `defcap` bodies, and external module capabilities.
  fn eval_cap_application(&mut self, cx: &mut EvalCx<'a>, cap_expr: ExprId, force_event_sink: bool) {
    let Expr::App { func, args } = cx.body.expr(cap_expr) else {
      let val = self.eval(cx, cap_expr);
      if force_event_sink {
        let pc = cx.pc.clone();
        self.record_sink(
          cx,
          &pc,
          "`emit-event` capability (implicit control-flow)",
          cx.body.span(cap_expr).clone(),
          false,
        );
        self.record_sink(
          cx,
          &val.collapse(),
          "`emit-event` capability",
          cx.body.span(cap_expr).clone(),
          false,
        );
      }
      return;
    };

    let arg_vals: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();

    if let Expr::Var(Name {
      text,
      kind: NameKind::TopLevel(module, _),
    }) = cx.body.expr(*func)
    {
      if module == &self.module.name {
        let cap_info = self.caps.get(text.as_ref()).copied();
        let is_public_cap =
          force_event_sink || cap_info.is_some_and(|c| matches!(c.meta, CapMeta::Event | CapMeta::Managed(_)));
        let cap_label = cap_info.map_or("event/managed capability", |c| c.spec.name.as_ref());

        if is_public_cap {
          let pc = cx.pc.clone();
          self.record_sink(
            cx,
            &pc,
            &format!("`@event`/`@managed` capability `{cap_label}` (implicit control-flow)"),
            cx.body.span(cap_expr).clone(),
            false,
          );
          for (&arg_id, arg_val) in args.iter().zip(&arg_vals) {
            self.record_sink(
              cx,
              &arg_val.collapse(),
              &format!("argument to `@event`/`@managed` capability `{cap_label}`"),
              cx.body.span(arg_id).clone(),
              true,
            );
          }
        }

        if let Some(summary) = self.summaries.get(text.as_ref()).cloned() {
          self.apply_cap_summary(cx, cap_expr, text, &summary, &arg_vals, args, is_public_cap);
        }
        return;
      }

      if !is_zk_module(module) {
        let ext_label = format!("{module}.{text}");
        self.record_external_call_sinks(cx, cap_expr, &ext_label, &arg_vals, args);
        return;
      }
    }

    if force_event_sink {
      let pc = cx.pc.clone();
      self.record_sink(
        cx,
        &pc,
        "`emit-event` capability (implicit control-flow)",
        cx.body.span(cap_expr).clone(),
        false,
      );
      for (&arg_id, arg_val) in args.iter().zip(&arg_vals) {
        self.record_sink(
          cx,
          &arg_val.collapse(),
          "argument to `emit-event` capability",
          cx.body.span(arg_id).clone(),
          true,
        );
      }
    }
  }

  #[expect(
    clippy::too_many_arguments,
    reason = "capability summary application needs explicit arg spans and event flag"
  )]
  fn apply_cap_summary(
    &mut self,
    cx: &mut EvalCx<'_>,
    cap_expr: ExprId,
    cap_name: &str,
    summary: &FnSummary,
    arg_vals: &[Val],
    arg_ids: &[ExprId],
    already_public_cap: bool,
  ) {
    if summary.has_public_sink {
      if already_public_cap {
        cx.sinks.record_public();
      } else {
        let pc = cx.pc.clone();
        self.record_sink(
          cx,
          &pc,
          &format!("capability `{cap_name}` whose body writes to a public sink (implicit control-flow)"),
          cx.body.span(cap_expr).clone(),
          false,
        );
      }
    }
    if !already_public_cap {
      for (i, arg_val) in arg_vals.iter().enumerate() {
        if summary.param_to_sink.get(i).copied().unwrap_or(false) {
          let span = arg_ids
            .get(i)
            .map_or_else(|| cx.body.span(cap_expr).clone(), |&id| cx.body.span(id).clone());
          self.record_sink(
            cx,
            &arg_val.collapse(),
            &format!(
              "argument {} to capability `{cap_name}` whose body flows into a public sink",
              i + 1
            ),
            span,
            true,
          );
        }
      }
    }
    Self::propagate_summary_failure(cx, summary, arg_vals);
  }

  fn propagate_summary_failure(cx: &mut EvalCx<'_>, summary: &FnSummary, arg_vals: &[Val]) {
    cx.may_fail.taint = cx.may_fail.taint.join(&summary.base_may_fail);
    if summary.can_fail {
      cx.can_fail = true;
      cx.may_fail = cx.may_fail.join(&cx.pc);
    }
    for (i, arg_val) in arg_vals.iter().enumerate() {
      if summary.param_to_fail.get(i).copied().unwrap_or(false) {
        cx.may_fail = cx.may_fail.join(&arg_val.collapse());
      }
    }
  }

  fn record_external_call_sinks(
    &mut self,
    cx: &mut EvalCx<'_>,
    app_id: ExprId,
    callee_label: &str,
    arg_vals: &[Val],
    arg_ids: &[ExprId],
  ) -> Tag {
    let pc = cx.pc.clone();
    self.record_sink(
      cx,
      &pc,
      &format!("external module call `{callee_label}` (implicit control-flow)"),
      cx.body.span(app_id).clone(),
      false,
    );
    let mut combined = pc;
    for (i, arg_val) in arg_vals.iter().enumerate() {
      let arg_taint = arg_val.collapse();
      let (span, wrappable) = match arg_ids.get(i) {
        Some(&id) => (cx.body.span(id).clone(), true),
        None => (cx.body.span(app_id).clone(), false),
      };
      self.record_sink(
        cx,
        &arg_taint,
        &format!("argument {} to external module call `{callee_label}`", i + 1),
        span,
        wrappable,
      );
      combined = combined.join(&arg_taint);
    }
    cx.can_fail = true;
    cx.may_fail = cx.may_fail.join(&combined);
    combined
  }

  fn eval_app(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, func: ExprId, args: &'a [ExprId]) -> Val {
    match cx.body.expr(func) {
      Expr::Builtin(b) => self.eval_builtin(cx, app_id, *b, args),
      Expr::Lam {
        args: lam_args,
        body: lam_body,
      } => {
        let arg_vals: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();
        self.invoke_inline_lam(cx, lam_args.len(), *lam_body, &arg_vals)
      },
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) => self.eval_top_level_call(cx, app_id, module, text, args),
      Expr::Var(Name {
        text,
        kind: NameKind::Dynamic { member, index },
      }) => {
        let holder = cx.local(*index);
        let pc = cx.pc.clone();
        self.record_sink(
          cx,
          &pc,
          &format!("dynamic module call `{text}::{member}` (implicit control-flow)"),
          cx.body.span(app_id).clone(),
          false,
        );
        self.record_sink(
          cx,
          &holder.collapse(),
          &format!("dynamic module reference `{text}::{member}`"),
          cx.body.span(func).clone(),
          false,
        );
        let mut combined = pc.join(&holder.collapse());
        for &arg_id in args {
          let arg_val = self.eval(cx, arg_id);
          let t = arg_val.collapse();
          self.record_sink(
            cx,
            &t,
            &format!("argument to dynamic module call `{text}::{member}`"),
            cx.body.span(arg_id).clone(),
            true,
          );
          combined = combined.join(&t);
        }
        cx.can_fail = true;
        cx.may_fail = cx.may_fail.join(&combined);
        Val::public()
      },
      _ => {
        let fn_val = self.eval(cx, func);
        let arg_vals: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();
        self.apply_value(cx, app_id, &fn_val, &arg_vals, args)
      },
    }
  }

  fn eval_top_level_call(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    module: &ModuleName,
    name: &str,
    args: &'a [ExprId],
  ) -> Val {
    if is_zk_module(module) {
      return self.eval_zk_intrinsic(cx, app_id, name, args);
    }

    let arg_vals: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();

    if module == &self.module.name {
      if let Some(summary) = self.summaries.get(name).cloned() {
        return self.apply_summary(cx, app_id, name, &summary, &arg_vals, args);
      }
      let mut combined = cx.pc.clone();
      for v in &arg_vals {
        combined = combined.join(&v.collapse());
      }
      return Val::Scalar(combined);
    }

    // External (non-`zk`) module calls are conservatively treated as public
    // sinks for `cx.pc` and all arguments.
    let ext_label = format!("{module}.{name}");
    let combined = self.record_external_call_sinks(cx, app_id, &ext_label, &arg_vals, args);
    Val::Scalar(combined)
  }

  fn eval_zk_intrinsic(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, name: &str, args: &'a [ExprId]) -> Val {
    let witness_label = if name == "witness" {
      args
        .first()
        .and_then(|&a| cx.string_literal(a))
        .map_or_else(|| "zk.witness".to_owned(), |s| format!("zk.witness('{s})"))
    } else {
      String::new()
    };
    let arg_vals: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();
    Self::eval_zk_intrinsic_vals(cx, app_id, name, &arg_vals, &witness_label)
  }

  fn eval_zk_intrinsic_vals(cx: &EvalCx<'_>, app_id: ExprId, name: &str, arg_vals: &[Val], witness_label: &str) -> Val {
    match name {
      "witness" => {
        let label = if witness_label.is_empty() {
          "zk.witness".to_owned()
        } else {
          witness_label.to_owned()
        };
        Val::private(PrivateOrigin::new(label, Some(cx.body.span(app_id).clone())))
      },
      "own-public-key" => Val::private(PrivateOrigin::new(
        "zk.own-public-key",
        Some(cx.body.span(app_id).clone()),
      )),
      "disclose" => arg_vals.last().map_or_else(Val::public, Val::declassify),
      "checkpoint" => Val::public(),
      "caller-contract" => Val::Scalar(cx.pc.clone()),
      // `zk.commit`, `zk.persistent-hash`, `zk.transient-hash`, `zk.merkle-member`,
      // `zk.verify-ed25519`, `zk.verify-p256`, `zk.verify-secp256k1`,
      // `zk.hash-to-curve`, and `zk.account-id` are all taint-preserving:
      // they NEVER auto-declassify private inputs.
      _ => {
        let mut combined = cx.pc.clone();
        for v in arg_vals {
          combined = combined.join(&v.collapse());
        }
        Val::Scalar(combined)
      },
    }
  }

  fn apply_summary(
    &mut self,
    cx: &mut EvalCx<'_>,
    app_id: ExprId,
    fn_name: &str,
    summary: &FnSummary,
    arg_vals: &[Val],
    arg_ids: &[ExprId],
  ) -> Val {
    if summary.has_public_sink {
      let pc = cx.pc.clone();
      self.record_sink(
        cx,
        &pc,
        &format!("call to `{fn_name}` which writes to a public sink (implicit control-flow)"),
        cx.body.span(app_id).clone(),
        false,
      );
    }
    for (i, arg_val) in arg_vals.iter().enumerate() {
      if summary.param_to_sink.get(i).copied().unwrap_or(false) {
        let (span, wrappable) = match arg_ids.get(i) {
          Some(&id) => (cx.body.span(id).clone(), true),
          None => (cx.body.span(app_id).clone(), false),
        };
        self.record_sink(
          cx,
          &arg_val.collapse(),
          &format!("argument {} to `{fn_name}` which flows into a public sink", i + 1),
          span,
          wrappable,
        );
      }
    }
    Self::propagate_summary_failure(cx, summary, arg_vals);

    let mut ret = summary.base_return.clone().unwrap_or_else(Val::public);

    for (i, arg_val) in arg_vals.iter().enumerate() {
      if !summary.param_to_return.get(i).copied().unwrap_or(false) || !arg_val.is_tracked() {
        continue;
      }
      if let Some(Some(tainted_fields)) = summary.param_to_return_fields.get(i)
        && let Val::Object { fields, .. } = &mut ret
      {
        for field_name in tainted_fields {
          fields
            .entry(field_name.clone())
            .and_modify(|existing| {
              *existing = if let Val::Scalar(tag) = existing
                && !tag.taint.is_private()
              {
                arg_val.taint_with(tag)
              } else {
                existing.join(arg_val)
              };
            })
            .or_insert_with(|| arg_val.clone());
        }
      } else if let Val::Scalar(tag) = &ret
        && !tag.taint.is_private()
      {
        // Preserve structured Object/List field sensitivity when returning a
        // parameter through a polymorphic/pass-through helper.
        ret = arg_val.taint_with(tag);
      } else if matches!(ret, Val::Object { .. } | Val::List { .. }) {
        ret = ret.taint_with(&arg_val.collapse());
      } else {
        ret = ret.join(arg_val);
      }
    }
    ret.taint_with(&cx.pc)
  }

  fn apply_value(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    fn_val: &Val,
    arg_vals: &[Val],
    arg_ids: &[ExprId],
  ) -> Val {
    if let Val::Closure { captures, pc, kind } = fn_val {
      let saved_pc = cx.pc.clone();
      cx.pc = saved_pc.join(pc);
      let result = match kind {
        ValClosureKind::Defun(name) => {
          if let Some(summary) = self.summaries.get(name).cloned() {
            let mut res = self.apply_summary(cx, app_id, name, &summary, arg_vals, arg_ids);
            let cap_taint = captures.iter().fold(Tag::public(), |acc, v| acc.join(&v.collapse()));
            res = res.taint_with(&cap_taint);
            res
          } else {
            Self::collapse_apply_fallback(cx, fn_val, arg_vals)
          }
        },
        ValClosureKind::Lambda(lref) => self.invoke_lambda_ref(cx, *lref, captures, arg_vals),
        ValClosureKind::ZkIntrinsic(name) => Self::eval_zk_intrinsic_vals(cx, app_id, name, arg_vals, ""),
        ValClosureKind::ExternalFn(label) => {
          let combined = self.record_external_call_sinks(cx, app_id, label, arg_vals, arg_ids);
          Val::Scalar(combined)
        },
        ValClosureKind::PartialBuiltin {
          builtin,
          applied_args,
          first_literal,
        } => {
          let mut combined = applied_args.clone();
          combined.extend(arg_vals.iter().cloned());
          if combined.len() < builtin.arity() {
            Val::Closure {
              captures: Vec::new(),
              pc: cx.pc.clone(),
              kind: ValClosureKind::PartialBuiltin {
                builtin: *builtin,
                applied_args: combined,
                first_literal: first_literal.clone(),
              },
            }
          } else {
            self.eval_builtin_vals(cx, app_id, *builtin, &combined, first_literal.as_deref())
          }
        },
        ValClosureKind::Unknown => Self::collapse_apply_fallback(cx, fn_val, arg_vals),
      };
      cx.pc = saved_pc;
      return result;
    }
    Self::collapse_apply_fallback(cx, fn_val, arg_vals)
  }

  fn collapse_apply_fallback(cx: &EvalCx<'_>, fn_val: &Val, arg_vals: &[Val]) -> Val {
    let mut combined = fn_val.collapse().join(&cx.pc);
    for v in arg_vals {
      combined = combined.join(&v.collapse());
    }
    Val::Scalar(combined)
  }

  fn invoke_lambda_ref(&mut self, cx: &mut EvalCx<'a>, lref: LambdaRef, captures: &[Val], arg_vals: &[Val]) -> Val {
    if !self.active_lambdas.insert(lref) {
      return Val::private(PrivateOrigin::new("recursive closure cycle", None));
    }
    let Some(&lam_body) = self.bodies.get(lref.body_idx) else {
      self.active_lambdas.remove(&lref);
      return Val::private(PrivateOrigin::new("unknown closure body", None));
    };

    let mut locals = captures.to_vec();
    for i in 0..lref.param_count {
      locals.push(arg_vals.get(i).cloned().unwrap_or_else(Val::public));
    }

    let mut sub = EvalCx::new(lref.body_idx, lam_body, locals, cx.mode);
    sub.pc = cx.pc.clone();
    sub.resumed.clone_from(&cx.resumed);
    let res = self.eval(&mut sub, lref.expr);

    cx.may_fail = cx.may_fail.join(&sub.may_fail);
    cx.can_fail |= sub.can_fail;
    cx.sinks.merge(&sub.sinks);
    if let Some(y) = sub.yielded {
      cx.yielded = Some(match cx.yielded.take() {
        Some(prev) => prev.join(&y),
        None => y,
      });
    }

    self.active_lambdas.remove(&lref);
    res
  }

  fn invoke_inline_lam(&mut self, cx: &mut EvalCx<'a>, param_count: usize, body: ExprId, arg_vals: &[Val]) -> Val {
    let saved_len = cx.locals.len();
    for i in 0..param_count {
      let val = arg_vals.get(i).cloned().unwrap_or_else(Val::public);
      cx.locals.push(val);
    }
    let res = self.eval(cx, body);
    cx.locals.truncate(saved_len);
    res
  }

  fn invoke_callable(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, func: ExprId, arg_vals: &[Val]) -> Val {
    match cx.body.expr(func) {
      Expr::Lam { args, body } => self.invoke_inline_lam(cx, args.len(), *body, arg_vals),
      Expr::Nullary(body) => self.eval(cx, *body),
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) if is_zk_module(module) => Self::eval_zk_intrinsic_vals(cx, app_id, text, arg_vals, ""),
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) if module == &self.module.name => {
        if let Some(summary) = self.summaries.get(text.as_ref()).cloned() {
          self.apply_summary(cx, app_id, text, &summary, arg_vals, &[])
        } else {
          let mut t = cx.pc.clone();
          for v in arg_vals {
            t = t.join(&v.collapse());
          }
          Val::Scalar(t)
        }
      },
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) => {
        let ext_label = format!("{module}.{text}");
        let combined = self.record_external_call_sinks(cx, app_id, &ext_label, arg_vals, &[]);
        Val::Scalar(combined)
      },
      _ => {
        let fn_val = self.eval(cx, func);
        self.apply_value(cx, app_id, &fn_val, arg_vals, &[])
      },
    }
  }

  fn table_name_of(&self, cx: &EvalCx<'_>, id: ExprId) -> Option<&'a str> {
    match cx.body.expr(id) {
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) if module == &self.module.name => self.tables.get(text.as_ref()).map(|t| t.name.as_ref()),
      _ => None,
    }
  }

  fn table_row_taint(&self, table_name: Option<&str>, is_private_table: bool) -> Val {
    if is_private_table {
      let label = table_name.map_or_else(|| "private-table".to_owned(), |n| format!("private-table `{n}`"));
      return Val::Object {
        fields: BTreeMap::new(),
        rest: Box::new(Val::private(PrivateOrigin::new(label, None))),
      };
    }
    if let Some(name) = table_name
      && let Some(def_table) = self.tables.get(name)
      && let Some(schema_meta) = self.meta.schemas.get(def_table.schema.name.name.as_ref())
    {
      return Self::schema_taint_object(&def_table.schema.name.name, &def_table.schema.fields, schema_meta);
    }
    Val::Object {
      fields: BTreeMap::new(),
      rest: Box::new(Val::public()),
    }
  }

  fn table_access_info(&mut self, cx: &mut EvalCx<'a>, table_id: ExprId) -> (Option<&'a str>, bool, Tag) {
    let table_name = self.table_name_of(cx, table_id);
    let table_val = self.eval(cx, table_id);
    let (is_private, ref_taint) = match table_val {
      Val::Table { is_private, ref_taint } => (
        is_private || table_name.is_some_and(|n| self.meta.is_table_private(n)),
        ref_taint,
      ),
      other => (
        table_name.is_some_and(|n| self.meta.is_table_private(n)),
        other.collapse(),
      ),
    };
    (table_name, is_private, ref_taint)
  }

  fn check_public_table_read_access(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    table_id: ExprId,
  ) -> (Option<&'a str>, bool, Tag) {
    let (table_name, is_private, ref_taint) = self.table_access_info(cx, table_id);
    if !is_private {
      let tbl_label = table_name.unwrap_or("table");
      let pc = cx.pc.clone();
      self.record_sink(
        cx,
        &pc,
        &format!("read from public table `{tbl_label}` (implicit control-flow)"),
        cx.body.span(app_id).clone(),
        false,
      );
      self.record_sink(
        cx,
        &ref_taint,
        &format!("table reference for public table `{tbl_label}` read"),
        cx.body.span(table_id).clone(),
        false,
      );
    }
    (table_name, is_private, ref_taint)
  }

  fn check_public_table_read(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    table_id: ExprId,
    key_id: ExprId,
  ) -> (Option<&'a str>, bool, Tag) {
    let (table_name, is_private, ref_taint) = self.check_public_table_read_access(cx, app_id, table_id);
    let key_val = self.eval(cx, key_id);
    if !is_private {
      let tbl_label = table_name.unwrap_or("table");
      self.record_sink(
        cx,
        &key_val.collapse(),
        &format!("read key of public table `{tbl_label}`"),
        cx.body.span(key_id).clone(),
        true,
      );
    }
    (table_name, is_private, ref_taint)
  }

  fn object_field_span(cx: &EvalCx<'_>, row_id: ExprId, field_name: &str) -> Option<Span> {
    let Expr::Object(entries) = cx.body.expr(row_id) else {
      return None;
    };
    entries
      .iter()
      .find(|(f, _)| f.0.as_ref() == field_name)
      .map(|(_, expr_id)| cx.body.span(*expr_id).clone())
  }

  fn check_public_table_write(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    table_id: ExprId,
    key_id: ExprId,
    row_id: ExprId,
  ) {
    let (table_name, is_private, ref_taint) = self.table_access_info(cx, table_id);
    let key_val = self.eval(cx, key_id);
    let row_val = self.eval(cx, row_id);
    if is_private {
      return;
    }

    let tbl_label = table_name.unwrap_or("table");
    let pc = cx.pc.clone();
    self.record_sink(
      cx,
      &pc,
      &format!("write to public table `{tbl_label}` (implicit control-flow)"),
      cx.body.span(app_id).clone(),
      false,
    );
    self.record_sink(
      cx,
      &ref_taint,
      &format!("table reference for public table `{tbl_label}` write"),
      cx.body.span(table_id).clone(),
      false,
    );
    self.record_sink(
      cx,
      &key_val.collapse(),
      &format!("key written to public table `{tbl_label}`"),
      cx.body.span(key_id).clone(),
      true,
    );

    let schema_meta = table_name
      .and_then(|n| self.tables.get(n))
      .and_then(|t| self.meta.schemas.get(t.schema.name.name.as_ref()));

    match &row_val {
      Val::Object { fields, rest } => {
        for (field, val) in fields {
          let field_is_private = schema_meta.is_some_and(|s| s.is_field_private(field));
          if !field_is_private {
            let (span, wrappable) = match Self::object_field_span(cx, row_id, field) {
              Some(s) => (s, true),
              None => (cx.body.span(row_id).clone(), false),
            };
            self.record_sink(
              cx,
              &val.collapse(),
              &format!("public field `{field}` written to table `{tbl_label}`"),
              span,
              wrappable,
            );
          }
        }
        let all_private = schema_meta.is_some_and(|s| s.all_private);
        if !all_private {
          let wrappable = !matches!(cx.body.expr(row_id), Expr::Object(_));
          self.record_sink(
            cx,
            &rest.collapse(),
            &format!("row written to public table `{tbl_label}`"),
            cx.body.span(row_id).clone(),
            wrappable,
          );
        }
      },
      other => {
        self.record_sink(
          cx,
          &other.collapse(),
          &format!("row written to public table `{tbl_label}`"),
          cx.body.span(row_id).clone(),
          true,
        );
      },
    }
  }

  fn check_public_table_write_vals(
    &mut self,
    cx: &mut EvalCx<'_>,
    app_id: ExprId,
    tbl_val: &Val,
    key_val: &Val,
    row_val: &Val,
  ) {
    let (is_private, ref_taint) = match tbl_val {
      Val::Table { is_private, ref_taint } => (*is_private, ref_taint.clone()),
      other => (false, other.collapse()),
    };
    if is_private {
      return;
    }
    let span = cx.body.span(app_id).clone();
    let pc = cx.pc.clone();
    self.record_sink(
      cx,
      &pc,
      "write to public table (implicit control-flow)",
      span.clone(),
      false,
    );
    self.record_sink(
      cx,
      &ref_taint,
      "table reference for public table write",
      span.clone(),
      false,
    );
    self.record_sink(
      cx,
      &key_val.collapse(),
      "key written to public table",
      span.clone(),
      false,
    );
    self.record_sink(cx, &row_val.collapse(), "row written to public table", span, false);
  }

  fn eval_builtin(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, builtin: Builtin, args: &'a [ExprId]) -> Val {
    // Partial builtin application (e.g. `(where "v" (> 0))`, `(compose f g)`,
    // `(and? p1 p2)`, `(> 0)`, `(insert pub "k")`).
    if args.len() < builtin.arity() {
      let first_literal = args.first().and_then(|&id| cx.string_literal(id)).map(str::to_owned);
      let applied_args: Vec<Val> = args.iter().map(|&a| self.eval(cx, a)).collect();
      return Val::Closure {
        captures: Vec::new(),
        pc: cx.pc.clone(),
        kind: ValClosureKind::PartialBuiltin {
          builtin,
          applied_args,
          first_literal,
        },
      };
    }

    match builtin {
      Builtin::At => self.eval_at(cx, args),
      Builtin::Remove => self.eval_remove(cx, args),
      Builtin::Take => self.eval_take(cx, args),
      Builtin::Drop => self.eval_drop(cx, args),
      Builtin::Add => self.eval_add(cx, args),
      Builtin::Identity => args.first().map_or_else(Val::public, |&a| self.eval(cx, a)),
      Builtin::Bind => self.eval_bind(cx, app_id, args),
      Builtin::Read => self.eval_read(cx, app_id, args, false),
      Builtin::ReadWithFields => self.eval_read(cx, app_id, args, true),
      Builtin::WithRead => self.eval_with_read(cx, app_id, args),
      Builtin::WithDefaultRead => self.eval_with_default_read(cx, app_id, args),
      Builtin::Select => self.eval_select(cx, app_id, args, false),
      Builtin::SelectWithFields => self.eval_select(cx, app_id, args, true),
      Builtin::FoldDb => self.eval_fold_db(cx, app_id, args),
      Builtin::Keys => self.eval_keys(cx, app_id, args),
      Builtin::Insert | Builtin::Write | Builtin::Update => {
        if let [tbl, key, row] = args {
          self.check_public_table_write(cx, app_id, *tbl, *key, *row);
        } else {
          for &a in args {
            let _ = self.eval(cx, a);
          }
        }
        Val::public()
      },
      Builtin::Map => self.eval_map(cx, app_id, args),
      Builtin::Filter => self.eval_filter(cx, app_id, args),
      Builtin::Fold => self.eval_fold(cx, app_id, args),
      Builtin::Zip => self.eval_zip(cx, app_id, args),
      Builtin::Compose => self.eval_compose(cx, app_id, args),
      Builtin::Where => self.eval_where(cx, app_id, args),
      Builtin::AndQ | Builtin::OrQ => self.eval_and_or_q(cx, app_id, args),
      Builtin::NotQ => self.eval_not_q(cx, app_id, args),
      Builtin::Resume => self.eval_resume(cx, app_id, args),
      Builtin::Cond => args
        .first()
        .map_or_else(Val::public, |&f| self.invoke_callable(cx, app_id, f, &[])),
      Builtin::EmitEvent => {
        if let Some(&cap) = args.first() {
          self.eval_cap_application(cx, cap, true);
        }
        Val::public()
      },
      Builtin::InstallCapability | Builtin::RequireCapability | Builtin::ComposeCapability => {
        if let Some(&cap) = args.first() {
          self.eval_cap_application(cx, cap, false);
        }
        Val::public()
      },
      Builtin::Yield | Builtin::YieldToChain => self.eval_yield(cx, app_id, args),
      b if is_public_sink_builtin(b) => self.eval_public_sink_builtin(cx, app_id, b, args),
      // All other pure and cryptographic builtins (including `hash-poseidon`,
      // `poseidon-hash-hack-a-chain`, `hash`, and `hash-keccak256`) are
      // taint-preserving and never auto-declassify private inputs.
      _ => self.eval_args_collapsed(cx, args),
    }
  }

  fn eval_builtin_vals(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    builtin: Builtin,
    args: &[Val],
    first_literal: Option<&str>,
  ) -> Val {
    match builtin {
      Builtin::Compose => match args {
        [f, g, x] => {
          let mid = self.apply_value(cx, app_id, f, std::slice::from_ref(x), &[]);
          self.apply_value(cx, app_id, g, &[mid], &[])
        },
        _ => Self::collapse_vals(cx, args),
      },
      Builtin::Where => match args {
        [field_val, pred_val, obj_val] => {
          let field_taint = field_val.collapse();
          let selected = match (first_literal, obj_val) {
            (Some(field_name), Val::Object { fields, rest }) => {
              fields.get(field_name).unwrap_or(rest.as_ref()).taint_with(&field_taint)
            },
            _ => Val::Scalar(field_taint.join(&obj_val.collapse())),
          };
          let pred_res = self.apply_value(cx, app_id, pred_val, &[selected], &[]);
          Val::Scalar(pred_res.collapse().join(&cx.pc))
        },
        _ => Self::collapse_vals(cx, args),
      },
      Builtin::AndQ | Builtin::OrQ => match args {
        [p1, p2, val] => {
          let r1 = self.apply_value(cx, app_id, p1, std::slice::from_ref(val), &[]);
          let t1 = r1.collapse();
          let saved_pc = cx.pc.clone();
          cx.pc = saved_pc.join(&t1);
          let r2 = self.apply_value(cx, app_id, p2, std::slice::from_ref(val), &[]);
          cx.pc = saved_pc;
          Val::Scalar(t1.join(&r2.collapse()).join(&cx.pc))
        },
        _ => Self::collapse_vals(cx, args),
      },
      Builtin::NotQ => match args {
        [p, val] => {
          let r = self.apply_value(cx, app_id, p, std::slice::from_ref(val), &[]);
          Val::Scalar(r.collapse().join(&cx.pc))
        },
        _ => Self::collapse_vals(cx, args),
      },
      Builtin::Identity => args.first().map_or_else(Val::public, |v| v.taint_with(&cx.pc)),
      Builtin::At | Builtin::Remove => Self::eval_object_builtin_vals(cx, builtin, args, first_literal),
      Builtin::Insert | Builtin::Write | Builtin::Update => {
        if let [tbl, key, row] = args {
          self.check_public_table_write_vals(cx, app_id, tbl, key, row);
        }
        Val::public()
      },
      Builtin::Yield | Builtin::YieldToChain | Builtin::EmitEvent => {
        self.eval_effect_builtin_vals(cx, app_id, builtin, args)
      },
      b if is_public_sink_builtin(b) => self.eval_effect_builtin_vals(cx, app_id, b, args),
      _ => Self::collapse_vals(cx, args),
    }
  }

  fn eval_object_builtin_vals(cx: &EvalCx<'_>, builtin: Builtin, args: &[Val], first_literal: Option<&str>) -> Val {
    match (builtin, args) {
      (Builtin::At, [key_val, container_val]) => {
        let key_taint = key_val.collapse();
        match container_val {
          Val::Object { fields, rest } => {
            if let Some(field_name) = first_literal {
              fields.get(field_name).unwrap_or(rest.as_ref()).taint_with(&key_taint)
            } else {
              Val::Scalar(key_taint.join(&container_val.collapse()))
            }
          },
          Val::List { elem, len } => elem.taint_with(&key_taint.join(len)),
          other => Val::Scalar(key_taint.join(&other.collapse())),
        }
      },
      (Builtin::Remove, [key_val, Val::Object { fields, rest }]) if first_literal.is_some() => {
        let mut next = fields.clone();
        if let Some(field_name) = first_literal {
          next.remove(field_name);
        }
        Val::Object {
          fields: next,
          rest: rest.clone(),
        }
        .taint_with(&key_val.collapse())
      },
      _ => Self::collapse_vals(cx, args),
    }
  }

  fn eval_effect_builtin_vals(&mut self, cx: &mut EvalCx<'_>, app_id: ExprId, builtin: Builtin, args: &[Val]) -> Val {
    let span = cx.body.span(app_id).clone();
    let pc = cx.pc.clone();
    let name = builtin.name();
    self.record_sink(
      cx,
      &pc,
      &format!("`{name}` (implicit control-flow)"),
      span.clone(),
      false,
    );
    let mut combined = pc;
    for v in args {
      let t = v.collapse();
      self.record_sink(cx, &t, &format!("argument to `{name}`"), span.clone(), false);
      combined = combined.join(&t);
    }
    if is_public_sink_builtin(builtin) {
      cx.can_fail = true;
      cx.may_fail = cx.may_fail.join(&combined);
    }
    if matches!(builtin, Builtin::Yield | Builtin::YieldToChain)
      && let Some(first) = args.first()
    {
      let y = first.taint_with(&cx.pc);
      cx.yielded = Some(match cx.yielded.take() {
        Some(prev) => prev.join(&y),
        None => y.clone(),
      });
      return y;
    }
    Val::public()
  }

  fn collapse_vals(cx: &EvalCx<'_>, args: &[Val]) -> Val {
    let mut combined = cx.pc.clone();
    for v in args {
      combined = combined.join(&v.collapse());
    }
    Val::Scalar(combined)
  }

  fn eval_yield(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let pc = cx.pc.clone();
    self.record_sink(
      cx,
      &pc,
      "`yield` cross-step state (implicit control-flow)",
      cx.body.span(app_id).clone(),
      false,
    );
    let mut first_val = None;
    for (idx, &a) in args.iter().enumerate() {
      let v = self.eval(cx, a);
      self.record_sink(cx, &v.collapse(), "`yield` value", cx.body.span(a).clone(), true);
      if idx == 0 {
        first_val = Some(v);
      }
    }
    if let Some(val) = first_val {
      let y = val.taint_with(&cx.pc);
      cx.yielded = Some(match cx.yielded.take() {
        Some(prev) => prev.join(&y),
        None => y.clone(),
      });
      return y;
    }
    Val::public()
  }

  fn eval_resume(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let Some(&lam_id) = args.first() else {
      return Val::public();
    };
    let resumed_val = cx.resumed.clone().unwrap_or_else(Val::public);
    self.invoke_callable(cx, app_id, lam_id, &[resumed_val])
  }

  fn eval_public_sink_builtin(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    builtin: Builtin,
    args: &'a [ExprId],
  ) -> Val {
    let pc = cx.pc.clone();
    self.record_sink(
      cx,
      &pc,
      &format!("`{}` (implicit control-flow)", builtin.name()),
      cx.body.span(app_id).clone(),
      false,
    );
    let mut combined = pc;
    for &a in args {
      let v = self.eval(cx, a);
      let t = v.collapse();
      self.record_sink(
        cx,
        &t,
        &format!("argument to `{}`", builtin.name()),
        cx.body.span(a).clone(),
        true,
      );
      combined = combined.join(&t);
    }
    cx.can_fail = true;
    cx.may_fail = cx.may_fail.join(&combined);
    Val::public()
  }

  fn eval_compose(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [f_id, g_id, x_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let x_val = self.eval(cx, *x_id);
    let mid = self.invoke_callable(cx, app_id, *f_id, &[x_val]);
    self.invoke_callable(cx, app_id, *g_id, &[mid])
  }

  fn eval_where(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [field_id, pred_id, obj_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let field_val = self.eval(cx, *field_id);
    let obj_val = self.eval(cx, *obj_id);
    let field_taint = field_val.collapse();
    let selected = match (cx.string_literal(*field_id), &obj_val) {
      (Some(field_name), Val::Object { fields, rest }) => {
        fields.get(field_name).unwrap_or(rest.as_ref()).taint_with(&field_taint)
      },
      _ => Val::Scalar(field_taint.join(&obj_val.collapse())),
    };
    let pred_res = self.invoke_callable(cx, app_id, *pred_id, &[selected]);
    Val::Scalar(pred_res.collapse().join(&cx.pc))
  }

  fn eval_and_or_q(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [p1_id, p2_id, val_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let val = self.eval(cx, *val_id);
    let r1 = self.invoke_callable(cx, app_id, *p1_id, std::slice::from_ref(&val));
    let t1 = r1.collapse();
    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&t1);
    let r2 = self.invoke_callable(cx, app_id, *p2_id, &[val]);
    cx.pc = saved_pc;
    Val::Scalar(t1.join(&r2.collapse()).join(&cx.pc))
  }

  fn eval_not_q(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [p_id, val_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let val = self.eval(cx, *val_id);
    let r = self.invoke_callable(cx, app_id, *p_id, &[val]);
    Val::Scalar(r.collapse().join(&cx.pc))
  }

  fn eval_at(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let [key_id, container_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let key_val = self.eval(cx, *key_id);
    let container_val = self.eval(cx, *container_id);
    let key_taint = key_val.collapse();

    match container_val {
      Val::Object { fields, rest } => {
        if let Some(field_name) = cx.string_literal(*key_id) {
          let selected = fields.get(field_name).unwrap_or(rest.as_ref());
          selected.taint_with(&key_taint)
        } else {
          Val::Scalar(key_taint.join(&Val::Object { fields, rest }.collapse()))
        }
      },
      Val::List { elem, len } => elem.taint_with(&key_taint.join(&len)),
      other => Val::Scalar(key_taint.join(&other.collapse())),
    }
  }

  fn eval_remove(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let [key_id, obj_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let key_val = self.eval(cx, *key_id);
    let obj_val = self.eval(cx, *obj_id);
    match (cx.string_literal(*key_id), obj_val) {
      (Some(field_name), Val::Object { mut fields, rest }) => {
        fields.remove(field_name);
        Val::Object { fields, rest }.taint_with(&key_val.collapse())
      },
      (_, other) => Val::Scalar(key_val.collapse().join(&other.collapse())),
    }
  }

  fn literal_string_list(cx: &EvalCx<'_>, list_id: ExprId) -> Option<Vec<String>> {
    let Expr::List(items) = cx.body.expr(list_id) else {
      return None;
    };
    items
      .iter()
      .map(|&item| cx.string_literal(item).map(str::to_owned))
      .collect()
  }

  fn eval_take(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let [spec_id, target_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let spec_val = self.eval(cx, *spec_id);
    let target_val = self.eval(cx, *target_id);
    let spec_taint = spec_val.collapse();

    match target_val {
      Val::Object { fields, rest } => {
        if let Some(keys) = Self::literal_string_list(cx, *spec_id) {
          let mut kept = BTreeMap::new();
          for k in keys {
            let v = fields.get(&k).unwrap_or(rest.as_ref()).clone();
            kept.insert(k, v);
          }
          Val::Object {
            fields: kept,
            rest: Box::new(Val::public()),
          }
          .taint_with(&spec_taint)
        } else {
          Val::Object { fields, rest }.taint_with(&spec_taint)
        }
      },
      Val::List { elem, len } => Val::List {
        elem,
        len: len.join(&spec_taint),
      },
      other => Val::Scalar(spec_taint.join(&other.collapse())),
    }
  }

  fn eval_drop(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let [spec_id, target_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let spec_val = self.eval(cx, *spec_id);
    let target_val = self.eval(cx, *target_id);
    let spec_taint = spec_val.collapse();

    match target_val {
      Val::Object { mut fields, rest } => {
        if let Some(keys) = Self::literal_string_list(cx, *spec_id) {
          for k in keys {
            fields.remove(&k);
          }
        }
        Val::Object { fields, rest }.taint_with(&spec_taint)
      },
      Val::List { elem, len } => Val::List {
        elem,
        len: len.join(&spec_taint),
      },
      other => Val::Scalar(spec_taint.join(&other.collapse())),
    }
  }

  fn eval_add(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let [a_id, b_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let a = self.eval(cx, *a_id);
    let b = self.eval(cx, *b_id);
    match (a, b) {
      (Val::Object { fields: f1, rest: r1 }, Val::Object { fields: f2, rest: r2 }) => {
        let mut fields = f2;
        fields.extend(f1);
        Val::Object {
          fields,
          rest: Box::new(r1.join(&r2)),
        }
      },
      (Val::List { elem: e1, len: l1 }, Val::List { elem: e2, len: l2 }) => Val::List {
        elem: Box::new(e1.join(&e2)),
        len: l1.join(&l2),
      },
      (x, y) => Val::Scalar(x.collapse().join(&y.collapse())),
    }
  }

  fn eval_bind(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [obj_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let obj_val = self.eval(cx, *obj_id);
    self.invoke_callable(cx, app_id, *lam_id, &[obj_val])
  }

  fn project_row_fields(cx: &EvalCx<'_>, row: &Val, fields_id: ExprId) -> Val {
    if let Some(names) = Self::literal_string_list(cx, fields_id)
      && let Val::Object { fields, rest } = row
    {
      let mut projected = BTreeMap::new();
      for f in names {
        let val = fields.get(&f).unwrap_or(rest.as_ref()).clone();
        projected.insert(f, val);
      }
      return Val::Object {
        fields: projected,
        rest: Box::new(Val::public()),
      };
    }
    row.clone()
  }

  fn eval_read(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId], with_fields: bool) -> Val {
    let Some(&tbl_id) = args.first() else {
      return Val::public();
    };
    let Some(&key_id) = args.get(1) else {
      let _ = self.eval(cx, tbl_id);
      return Val::public();
    };
    let (table_name, is_private, ref_taint) = self.check_public_table_read(cx, app_id, tbl_id, key_id);
    let mut extra_taint = Tag::public();
    for &extra in args.iter().skip(2) {
      extra_taint = extra_taint.join(&self.eval(cx, extra).collapse());
    }
    let row = self.table_row_taint(table_name, is_private).taint_with(&ref_taint);
    if with_fields && let Some(&fields_id) = args.get(2) {
      return Self::project_row_fields(cx, &row, fields_id).taint_with(&extra_taint);
    }
    row.taint_with(&extra_taint)
  }

  fn eval_with_read(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [tbl_id, key_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let (table_name, is_private, ref_taint) = self.check_public_table_read(cx, app_id, *tbl_id, *key_id);
    let row = self.table_row_taint(table_name, is_private).taint_with(&ref_taint);
    self.invoke_callable(cx, app_id, *lam_id, &[row])
  }

  fn eval_with_default_read(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [tbl_id, key_id, default_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let (table_name, is_private, ref_taint) = self.check_public_table_read(cx, app_id, *tbl_id, *key_id);
    let default_val = self.eval(cx, *default_id);
    let row = self
      .table_row_taint(table_name, is_private)
      .taint_with(&ref_taint)
      .join(&default_val);
    self.invoke_callable(cx, app_id, *lam_id, &[row])
  }

  fn eval_select(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId], with_fields: bool) -> Val {
    let (tbl_id, fields_id, pred_id) = if with_fields {
      let [t, f, p] = args else {
        return self.eval_args_collapsed(cx, args);
      };
      (*t, Some(*f), *p)
    } else {
      let [t, p] = args else {
        return self.eval_args_collapsed(cx, args);
      };
      (*t, None, *p)
    };

    let (table_name, is_private, ref_taint) = self.check_public_table_read_access(cx, app_id, tbl_id);
    let fields_taint = fields_id.map_or_else(Tag::public, |fid| self.eval(cx, fid).collapse());
    let row = self.table_row_taint(table_name, is_private).taint_with(&ref_taint);

    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&ref_taint);
    let pred_res = self.invoke_callable(cx, app_id, pred_id, std::slice::from_ref(&row));
    cx.pc = saved_pc;

    let elem = match fields_id {
      Some(fid) => Self::project_row_fields(cx, &row, fid).taint_with(&fields_taint),
      None => row,
    };
    let len = cx.pc.join(&pred_res.collapse()).join(&ref_taint).join(&fields_taint);
    Val::List {
      elem: Box::new(elem),
      len,
    }
  }

  fn eval_fold_db(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [tbl_id, query_id, consumer_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let (table_name, is_private, ref_taint) = self.check_public_table_read_access(cx, app_id, *tbl_id);
    let row = self.table_row_taint(table_name, is_private).taint_with(&ref_taint);
    let key_val = if is_private {
      let label = table_name.map_or_else(
        || "private-table key".to_owned(),
        |n| format!("private-table `{n}` key"),
      );
      Val::private(PrivateOrigin::new(label, None)).taint_with(&ref_taint)
    } else {
      Val::Scalar(ref_taint.clone())
    };

    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&ref_taint);
    let query_res = self.invoke_callable(cx, app_id, *query_id, &[key_val.clone(), row.clone()]);
    let query_taint = query_res.collapse();

    cx.pc = saved_pc.join(&ref_taint).join(&query_taint);
    let cons_res = self.invoke_callable(cx, app_id, *consumer_id, &[key_val, row]);
    cx.pc = saved_pc;

    Val::List {
      elem: Box::new(cons_res),
      len: cx.pc.join(&query_taint).join(&ref_taint),
    }
  }

  fn eval_keys(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let Some(&tbl_id) = args.first() else {
      return Val::public();
    };
    let (table_name, is_private, ref_taint) = self.check_public_table_read_access(cx, app_id, tbl_id);
    if is_private {
      let label = table_name.map_or_else(
        || "private-table keys".to_owned(),
        |n| format!("private-table `{n}` keys"),
      );
      let priv_taint = Tag::private(PrivateOrigin::new(label, None));
      return Val::List {
        elem: Box::new(Val::Scalar(priv_taint.join(&ref_taint))),
        len: cx.pc.join(&priv_taint).join(&ref_taint),
      };
    }
    Val::List {
      elem: Box::new(Val::Scalar(ref_taint.clone())),
      len: cx.pc.join(&ref_taint),
    }
  }

  fn eval_map(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [fn_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      Val::List { elem, len } => (*elem, len),
      other => (other, Tag::public()),
    };
    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&len);
    let mapped = self.invoke_callable(cx, app_id, *fn_id, &[elem]);
    cx.pc = saved_pc;
    Val::List {
      elem: Box::new(mapped),
      len,
    }
  }

  fn eval_filter(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [pred_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      Val::List { elem, len } => (*elem, len),
      other => (other, Tag::public()),
    };
    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&len);
    let pred = self.invoke_callable(cx, app_id, *pred_id, std::slice::from_ref(&elem));
    cx.pc = saved_pc;
    Val::List {
      elem: Box::new(elem),
      len: len.join(&pred.collapse()),
    }
  }

  fn eval_fold(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [fn_id, init_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let mut acc = self.eval(cx, *init_id);
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      Val::List { elem, len } => (*elem, len),
      other => (other, Tag::public()),
    };

    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&len);

    // Converge accumulator silently before running one reporting pass.
    // If the iteration cap is reached without convergence, conservatively
    // widen `acc` to `Private` (`Top`) instead of stopping optimistically.
    let saved_mode = cx.mode;
    if cx.is_reporting() {
      cx.mode = EvalMode::Summarize;
    }
    let mut converged = false;
    for _ in 0..MAX_FOLD_ITERS {
      let next = self.invoke_callable(cx, app_id, *fn_id, &[acc.clone(), elem.clone()]);
      let joined = acc.join(&next);
      if acc.same_state(&joined) {
        converged = true;
        break;
      }
      acc = joined;
    }
    if !converged {
      let origin = PrivateOrigin::new("unconverged `fold` accumulator", Some(cx.body.span(app_id).clone()));
      let widen = Tag {
        taint: Taint::Private(origin),
        params: acc
          .collapse()
          .params
          .union(&elem.collapse().params)
          .union(&cx.pc.params),
      };
      acc = acc.taint_with(&widen);
    }

    cx.mode = saved_mode;
    if cx.is_reporting() {
      let _ = self.invoke_callable(cx, app_id, *fn_id, &[acc.clone(), elem]);
    }
    cx.pc = saved_pc;
    acc.taint_with(&len)
  }

  fn eval_zip(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> Val {
    let [fn_id, l1_id, l2_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let l1 = self.eval(cx, *l1_id);
    let l2 = self.eval(cx, *l2_id);
    let (e1, len1) = match l1 {
      Val::List { elem, len } => (*elem, len),
      other => (other, Tag::public()),
    };
    let (e2, len2) = match l2 {
      Val::List { elem, len } => (*elem, len),
      other => (other, Tag::public()),
    };
    let combined_len = len1.join(&len2);
    let saved_pc = cx.pc.clone();
    cx.pc = saved_pc.join(&combined_len);
    let elem = self.invoke_callable(cx, app_id, *fn_id, &[e1, e2]);
    cx.pc = saved_pc;
    Val::List {
      elem: Box::new(elem),
      len: combined_len,
    }
  }

  fn eval_args_collapsed(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> Val {
    let mut combined = Tag::public();
    for &a in args {
      let v = self.eval(cx, a);
      combined = combined.join(&v.collapse());
    }
    Val::Scalar(combined)
  }
}

/// Runs privacy taint analysis on `module` under `meta` and `profile`.
///
/// Returns an empty vector when `profile.privacy_taint` is `false` (for
/// example, on the standard `kadena` target).
#[must_use]
pub fn analyze_taint(module: &Module, meta: &ModuleMeta, profile: &TargetProfile) -> Vec<TargetDiagnostic> {
  if !profile.privacy_taint {
    return Vec::new();
  }
  Analyzer::new(module, meta).run()
}

//! Sound field-sensitive, closure-aware, PC-taint static analyzer.
//!
//! Tracks private witness data from `zk.witness`, `@model [(witness ...)]`
//! parameters, private tables, and private schema fields through expressions,
//! control-flow (`if`, `and`, `or`, `try`, `enforce-one`), objects, lists,
//! closures, and intra-module function calls (via bounded Kleene fixed-point
//! iteration over function summaries).
//!
//! Cryptographic primitives (`hash-poseidon`, `zk.commit`,
//! `zk.persistent-hash`, `zk.transient-hash`) are **taint-preserving**: they do
//! not automatically declassify private data. Only an explicit `(zk.disclose x)`
//! discharges `Private` taint to `Public`.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_ir::{
  Body, Builtin, CapMeta, ConstValue, Def, DefCap, DefPact, DefTable, Defun, Expr, ExprId, Form, Literal, Module, Name,
  NameKind, Span, Step,
};
use kda_pact_value::{ModuleName, Type};

use crate::meta::{ModuleMeta, SchemaMeta};
use crate::profile::{DIAG_ZK_TAINT_LEAK, TargetDiagnostic, TargetProfile};
use crate::stdlib::ZK_MODULE_NAME;

/// Maximum Kleene fixed-point iterations for intra-module function summaries.
const MAX_FIXPOINT_ITERS: usize = 16;

/// Maximum iterations when converging `fold` accumulator taint.
const MAX_FOLD_ITERS: usize = 4;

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
  },
  Closure {
    captures: Vec<TaintVal>,
    fn_ref: Option<String>,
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
      Self::Table { is_private } => {
        if *is_private {
          Taint::Private(PrivateOrigin::new("private-table", None))
        } else {
          Taint::Public
        }
      },
      Self::Closure { captures, .. } => captures.iter().fold(Taint::Public, |acc, v| acc.join(&v.collapse())),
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
      (Self::Table { is_private: a }, Self::Table { is_private: b }) => Self::Table { is_private: *a || *b },
      (
        Self::Closure {
          captures: c1,
          fn_ref: f1,
        },
        Self::Closure {
          captures: c2,
          fn_ref: f2,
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
        let fn_ref = if f1 == f2 { f1.clone() } else { None };
        Self::Closure { captures, fn_ref }
      },
      _ => Self::Scalar(self.collapse().join(&other.collapse())),
    }
  }

  /// Joins `pc` into every taint slot of this structured value.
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
      Self::Table { is_private } => Self::Table {
        is_private: *is_private,
      },
      Self::Closure { captures, fn_ref } => {
        let mut next: Vec<Self> = captures.iter().map(|c| c.taint_with(pc)).collect();
        if next.is_empty() {
          next.push(Self::Scalar(pc.clone()));
        }
        Self::Closure {
          captures: next,
          fn_ref: fn_ref.clone(),
        }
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
      Self::Table { is_private } => Self::Table {
        is_private: *is_private,
      },
      Self::Closure { fn_ref, .. } => Self::Closure {
        captures: Vec::new(),
        fn_ref: fn_ref.clone(),
      },
    }
  }

  /// Structural privacy equivalence (ignoring origin span differences) for
  /// fixed-point termination checks.
  fn same_privacy(&self, other: &Self) -> bool {
    match (self, other) {
      (Self::Scalar(a), Self::Scalar(b)) => a.is_private() == b.is_private(),
      (Self::List { elem: e1, len: l1 }, Self::List { elem: e2, len: l2 }) => {
        l1.is_private() == l2.is_private() && e1.same_privacy(e2)
      },
      (Self::Object { fields: f1, rest: r1 }, Self::Object { fields: f2, rest: r2 }) => {
        r1.same_privacy(r2)
          && f1.len() == f2.len()
          && f1
            .iter()
            .zip(f2.iter())
            .all(|((k1, v1), (k2, v2))| k1 == k2 && v1.same_privacy(v2))
      },
      (Self::Table { is_private: a }, Self::Table { is_private: b }) => a == b,
      (
        Self::Closure {
          captures: c1,
          fn_ref: f1,
        },
        Self::Closure {
          captures: c2,
          fn_ref: f2,
        },
      ) => f1 == f2 && c1.len() == c2.len() && c1.iter().zip(c2.iter()).all(|(a, b)| a.same_privacy(b)),
      _ => false,
    }
  }
}

/// Summary of an intra-module `defun` computed via Kleene fixed-point iteration.
#[derive(Clone, Debug)]
struct FnSummary {
  base_return: TaintVal,
  param_to_return: Vec<bool>,
  has_public_sink: bool,
  param_to_sink: Vec<bool>,
}

impl FnSummary {
  fn bottom(arity: usize) -> Self {
    Self {
      base_return: TaintVal::public(),
      param_to_return: vec![false; arity],
      has_public_sink: false,
      param_to_sink: vec![false; arity],
    }
  }

  fn join_in_place(&mut self, next: &Self) -> bool {
    let mut changed = false;
    let joined_ret = self.base_return.join(&next.base_return);
    if !self.base_return.same_privacy(&joined_ret) {
      self.base_return = joined_ret;
      changed = true;
    }
    if next.has_public_sink && !self.has_public_sink {
      self.has_public_sink = true;
      changed = true;
    }
    for (slot, &val) in self.param_to_return.iter_mut().zip(&next.param_to_return) {
      if val && !*slot {
        *slot = true;
        changed = true;
      }
    }
    for (slot, &val) in self.param_to_sink.iter_mut().zip(&next.param_to_sink) {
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

/// Returns `true` if `module` refers to the virtual `zk` stdlib module.
fn is_zk_module(module: &ModuleName) -> bool {
  module.namespace.is_none() && module.name.as_ref() == ZK_MODULE_NAME
}

struct Analyzer<'a> {
  module: &'a Module,
  meta: &'a ModuleMeta,
  tables: BTreeMap<String, &'a DefTable>,
  caps: BTreeMap<String, &'a DefCap>,
  defuns: BTreeMap<String, &'a Defun>,
  summaries: BTreeMap<String, FnSummary>,
  diagnostics: Vec<TargetDiagnostic>,
}

struct EvalCx<'a> {
  body: &'a Body,
  locals: Vec<TaintVal>,
  pc: Taint,
  may_fail: Taint,
  report: bool,
  hit_public_sink: bool,
  hit_private_sink: bool,
}

impl<'a> EvalCx<'a> {
  fn new(body: &'a Body, locals: Vec<TaintVal>, report: bool) -> Self {
    Self {
      body,
      locals,
      pc: Taint::Public,
      may_fail: Taint::Public,
      report,
      hit_public_sink: false,
      hit_private_sink: false,
    }
  }

  fn local(&self, index: u32) -> TaintVal {
    let idx = index as usize;
    match self.locals.len().checked_sub(idx + 1) {
      Some(slot) => self.locals[slot].clone(),
      None => TaintVal::public(),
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
        },
        Def::Defun(d) => {
          defuns.insert(d.spec.name.to_string(), d);
          summaries.insert(d.spec.name.to_string(), FnSummary::bottom(d.args.len()));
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
      diagnostics: Vec::new(),
    }
  }

  fn run(mut self) -> Vec<TargetDiagnostic> {
    self.compute_summaries();
    self.report_module();
    self.diagnostics
  }

  fn initial_params(&self, fn_name: &str, args: &[kda_pact_ir::Arg], step_idx: Option<u32>) -> Vec<TaintVal> {
    let fn_meta = step_idx
      .and_then(|idx| self.meta.steps.get(&(fn_name.to_owned(), idx)))
      .or_else(|| self.meta.functions.get(fn_name));

    args
      .iter()
      .map(|arg| {
        if fn_meta.is_some_and(|m| m.witness_params.contains(arg.name.as_ref())) {
          return TaintVal::private(PrivateOrigin::new(
            format!("witness parameter `{}`", arg.name),
            Some(arg.span.clone()),
          ));
        }
        if let Some(Type::Object(schema)) = &arg.ty
          && let Some(schema_meta) = self.meta.schemas.get(schema.name.name.as_ref())
        {
          return Self::schema_taint_object(&schema.name.name, &schema.fields, schema_meta);
        }
        TaintVal::public()
      })
      .collect()
  }

  fn schema_taint_object(
    schema_name: &str,
    schema_fields: &BTreeMap<kda_pact_value::Field, Type>,
    schema_meta: &SchemaMeta,
  ) -> TaintVal {
    let mut fields = BTreeMap::new();
    for field in schema_fields.keys() {
      let val = if schema_meta.is_field_private(field.0.as_ref()) {
        TaintVal::private(PrivateOrigin::new(
          format!("private schema field `{schema_name}.{}`", field.0),
          None,
        ))
      } else {
        TaintVal::public()
      };
      fields.insert(field.0.to_string(), val);
    }
    let rest = if schema_meta.all_private {
      TaintVal::private(PrivateOrigin::new(format!("private schema `{schema_name}`"), None))
    } else {
      TaintVal::public()
    };
    TaintVal::Object {
      fields,
      rest: Box::new(rest),
    }
  }

  fn compute_summaries(&mut self) {
    let fn_names: Vec<String> = self.defuns.keys().cloned().collect();
    for _ in 0..MAX_FIXPOINT_ITERS {
      let mut changed = false;
      for name in &fn_names {
        let Some(&defun) = self.defuns.get(name) else {
          continue;
        };
        let next = self.summarize_defun(defun);
        if let Some(existing) = self.summaries.get_mut(name)
          && existing.join_in_place(&next)
        {
          changed = true;
        }
      }
      if !changed {
        break;
      }
    }
  }

  fn summarize_defun(&mut self, defun: &'a Defun) -> FnSummary {
    let name = defun.spec.name.as_ref();
    let base_params = self.initial_params(name, &defun.args, None);
    let root = function_body(&defun.body);

    let mut base_cx = EvalCx::new(&defun.body, base_params.clone(), false);
    let base_return = self.eval(&mut base_cx, root);
    let mut summary = FnSummary {
      base_return,
      param_to_return: vec![false; defun.args.len()],
      has_public_sink: base_cx.hit_public_sink,
      param_to_sink: vec![false; defun.args.len()],
    };

    for (i, arg) in defun.args.iter().enumerate() {
      if base_params[i].is_private() {
        summary.param_to_return[i] = summary.base_return.is_private();
        summary.param_to_sink[i] = base_cx.hit_private_sink;
        continue;
      }
      let mut params = base_params.clone();
      params[i] = TaintVal::private(PrivateOrigin::new(
        format!("parameter `{}`", arg.name),
        Some(arg.span.clone()),
      ));
      let mut cx = EvalCx::new(&defun.body, params, false);
      let ret = self.eval(&mut cx, root);
      if ret.is_private() {
        summary.param_to_return[i] = true;
      }
      if cx.hit_private_sink {
        summary.param_to_sink[i] = true;
      }
      if cx.hit_public_sink {
        summary.has_public_sink = true;
      }
    }
    summary
  }

  fn report_module(&mut self) {
    for def in &self.module.defs {
      match def {
        Def::Defun(d) => self.report_defun(d),
        Def::Cap(c) => self.report_defcap(c),
        Def::Pact(p) => self.report_defpact(p),
        Def::Const(c) => {
          if let ConstValue::Term(body) = &c.value {
            let mut cx = EvalCx::new(body, Vec::new(), true);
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
    let root = function_body(&defun.body);
    let mut cx = EvalCx::new(&defun.body, params, true);
    let ret = self.eval(&mut cx, root);

    let is_private_fn = self.meta.functions.get(name).is_some_and(|m| m.is_private);
    if !is_private_fn && let Some(origin) = ret.collapse().origin() {
      self.emit_leak(
        format!(
          "private value from {} leaks via return value of public function `{name}`",
          origin.label
        ),
        defun.body.span(root).clone(),
      );
    }
  }

  fn report_defcap(&mut self, cap: &'a DefCap) {
    let name = cap.spec.name.as_ref();
    let params = self.initial_params(name, &cap.args, None);
    let mut cx = EvalCx::new(&cap.body, params, true);
    let _ = self.eval(&mut cx, cap.body.root());
  }

  fn report_defpact(&mut self, pact: &'a DefPact) {
    let name = pact.spec.name.as_ref();
    let pact_private = self.meta.functions.get(name).is_some_and(|m| m.is_private);
    for (i, step) in pact.steps.iter().enumerate() {
      let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
      let step_private = pact_private
        || self
          .meta
          .steps
          .get(&(name.to_owned(), step_idx))
          .is_some_and(|m| m.is_private);
      let bodies: Vec<&'a Body> = match step {
        Step::Plain(b) => vec![b],
        Step::WithRollback(b, r) => vec![b, r],
        Step::LegacyEntity { entity, body } => vec![entity, body],
        Step::LegacyEntityWithRollback { entity, body, rollback } => vec![entity, body, rollback],
      };
      for body in bodies {
        let params = self.initial_params(name, &pact.args, Some(step_idx));
        let mut cx = EvalCx::new(body, params, true);
        let ret = self.eval(&mut cx, body.root());
        if !step_private && let Some(origin) = ret.collapse().origin() {
          self.emit_leak(
            format!(
              "private value from {} leaks via return value of public defpact step `{name}[{step_idx}]`",
              origin.label
            ),
            body.span(body.root()).clone(),
          );
        }
      }
    }
  }

  fn emit_leak(&mut self, message: String, span: Span) {
    self.diagnostics.push(
      TargetDiagnostic::error(DIAG_ZK_TAINT_LEAK, message)
        .with_span(span)
        .with_hint("wrap intentionally public values in `(zk.disclose ...)` before flowing them to a public sink"),
    );
  }

  fn record_sink(&mut self, cx: &mut EvalCx<'_>, taint: &Taint, context: &str, span: Span) {
    cx.hit_public_sink = true;
    if let Some(origin) = taint.origin() {
      cx.hit_private_sink = true;
      if cx.report {
        self.emit_leak(
          format!("private value from {} leaks into {context}", origin.label),
          span,
        );
      }
    }
  }

  fn eval(&mut self, cx: &mut EvalCx<'a>, id: ExprId) -> TaintVal {
    match cx.body.expr(id) {
      Expr::Var(name) => self.eval_var(cx, name),
      Expr::Const(_) | Expr::Value(_) | Expr::Builtin(_) | Expr::HostNative(_) => TaintVal::public(),
      Expr::Nullary(inner) => {
        self.peek_lambda_side_effects(cx, *inner, &[]);
        TaintVal::Closure {
          captures: cx.locals.clone(),
          fn_ref: None,
        }
      },
      Expr::Lam { args, body } => {
        let captures = cx.locals.clone();
        let pub_args = vec![TaintVal::public(); args.len()];
        self.peek_lambda_side_effects(cx, *body, &pub_args);
        TaintVal::Closure { captures, fn_ref: None }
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
        let mut elem = TaintVal::public();
        for &item in items {
          let v = self.eval(cx, item);
          elem = elem.join(&v);
        }
        TaintVal::List {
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
        TaintVal::Object {
          fields,
          rest: Box::new(TaintVal::public()),
        }
      },
      Expr::Form(form) => self.eval_form(cx, id, form),
      Expr::App { func, args } => self.eval_app(cx, id, *func, args),
    }
  }

  /// Evaluates a deferred lambda body with public parameter placeholders so
  /// leaks from captured private locals inside uninvoked lambdas are still caught.
  fn peek_lambda_side_effects(&mut self, cx: &mut EvalCx<'a>, body: ExprId, arg_vals: &[TaintVal]) {
    let saved_len = cx.locals.len();
    cx.locals.extend(arg_vals.iter().cloned());
    let saved_pc = cx.pc.clone();
    let _ = self.eval(cx, body);
    cx.pc = saved_pc;
    cx.locals.truncate(saved_len);
  }

  fn eval_var(&self, cx: &EvalCx<'_>, name: &Name) -> TaintVal {
    match &name.kind {
      NameKind::Bound(idx) => cx.local(*idx),
      NameKind::TopLevel(module, _) => {
        if module == &self.module.name {
          if self.tables.contains_key(name.text.as_ref()) {
            return TaintVal::Table {
              is_private: self.meta.is_table_private(name.text.as_ref()),
            };
          }
          if self.defuns.contains_key(name.text.as_ref()) {
            return TaintVal::Closure {
              captures: Vec::new(),
              fn_ref: Some(name.text.to_string()),
            };
          }
        }
        TaintVal::public()
      },
      NameKind::ModRef(..) => TaintVal::public(),
      NameKind::Dynamic { index, .. } => cx.local(*index),
    }
  }

  fn eval_form(&mut self, cx: &mut EvalCx<'a>, _id: ExprId, form: &Form) -> TaintVal {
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
        TaintVal::Scalar(a_taint.join(&b_val.collapse()).join(&cx.pc))
      },
      Form::Try(fallback, body) => {
        let saved_fail = cx.may_fail.clone();
        cx.may_fail = Taint::Public;
        let body_val = self.eval(cx, body);
        let body_fail = cx.may_fail.clone();
        cx.may_fail = saved_fail;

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
        if test_taint.is_private() {
          cx.may_fail = cx.may_fail.join(&test_taint);
        }
        let msg_val = self.eval(cx, msg);
        self.record_sink(
          cx,
          &msg_val.collapse(),
          "`enforce` error message",
          cx.body.span(msg).clone(),
        );
        TaintVal::Scalar(test_taint)
      },
      Form::EnforceOne(msg, tests) => {
        let msg_val = self.eval(cx, msg);
        self.record_sink(
          cx,
          &msg_val.collapse(),
          "`enforce-one` error message",
          cx.body.span(msg).clone(),
        );
        let saved_pc = cx.pc.clone();
        let mut combined = Taint::Public;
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
        if combined.is_private() {
          cx.may_fail = cx.may_fail.join(&combined);
        }
        TaintVal::Scalar(combined)
      },
      Form::WithCapability(cap_expr, body) => {
        self.eval_cap_application(cx, cap_expr, false);
        self.eval(cx, body)
      },
      Form::Error(msg) => {
        let msg_val = self.eval(cx, msg);
        self.record_sink(cx, &msg_val.collapse(), "`error` message", cx.body.span(msg).clone());
        cx.may_fail = cx.may_fail.join(&cx.pc);
        TaintVal::public()
      },
      Form::CreateUserGuard(e) | Form::Pure(e) => self.eval(cx, e),
    }
  }

  /// Evaluates a capability application `(CAP a0 a1 ...)`, checking public
  /// sinks when the capability is `@event` or `@managed` (or when invoked
  /// through `emit-event`).
  fn eval_cap_application(&mut self, cx: &mut EvalCx<'a>, cap_expr: ExprId, force_event_sink: bool) {
    let Expr::App { func, args } = cx.body.expr(cap_expr) else {
      let val = self.eval(cx, cap_expr);
      if force_event_sink {
        let taint = cx.pc.join(&val.collapse());
        self.record_sink(cx, &taint, "`emit-event` capability", cx.body.span(cap_expr).clone());
      }
      return;
    };

    let cap_info = match cx.body.expr(*func) {
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) if module == &self.module.name => self.caps.get(text.as_ref()).copied(),
      _ => None,
    };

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
      );
    }

    for &arg_id in args {
      let arg_val = self.eval(cx, arg_id);
      if is_public_cap {
        self.record_sink(
          cx,
          &arg_val.collapse(),
          &format!("argument to `@event`/`@managed` capability `{cap_label}`"),
          cx.body.span(arg_id).clone(),
        );
      }
    }
  }

  fn eval_app(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, func: ExprId, args: &'a [ExprId]) -> TaintVal {
    match cx.body.expr(func) {
      Expr::Builtin(b) => self.eval_builtin(cx, app_id, *b, args),
      Expr::Lam {
        args: lam_args,
        body: lam_body,
      } => {
        let arg_vals: Vec<TaintVal> = args.iter().map(|&a| self.eval(cx, a)).collect();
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
        );
        self.record_sink(
          cx,
          &holder.collapse(),
          &format!("dynamic module reference `{text}::{member}`"),
          cx.body.span(func).clone(),
        );
        for &arg_id in args {
          let arg_val = self.eval(cx, arg_id);
          self.record_sink(
            cx,
            &arg_val.collapse(),
            &format!("argument to dynamic module call `{text}::{member}`"),
            cx.body.span(arg_id).clone(),
          );
        }
        TaintVal::public()
      },
      _ => {
        let fn_val = self.eval(cx, func);
        let arg_vals: Vec<TaintVal> = args.iter().map(|&a| self.eval(cx, a)).collect();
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
  ) -> TaintVal {
    if is_zk_module(module) {
      return self.eval_zk_intrinsic(cx, app_id, name, args);
    }

    let arg_vals: Vec<TaintVal> = args.iter().map(|&a| self.eval(cx, a)).collect();

    if module == &self.module.name
      && let Some(summary) = self.summaries.get(name).cloned()
    {
      return self.apply_summary(cx, app_id, name, &summary, &arg_vals, args);
    }

    let mut combined = cx.pc.clone();
    for v in &arg_vals {
      combined = combined.join(&v.collapse());
    }
    TaintVal::Scalar(combined)
  }

  fn eval_zk_intrinsic(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, name: &str, args: &'a [ExprId]) -> TaintVal {
    match name {
      "witness" => {
        let witness_label = args
          .first()
          .and_then(|&a| cx.string_literal(a))
          .map_or_else(|| "zk.witness".to_owned(), |s| format!("zk.witness('{s})"));
        for &a in args {
          let _ = self.eval(cx, a);
        }
        TaintVal::private(PrivateOrigin::new(witness_label, Some(cx.body.span(app_id).clone())))
      },
      "disclose" => {
        let mut last = TaintVal::public();
        for &a in args {
          last = self.eval(cx, a);
        }
        last.declassify()
      },
      "checkpoint" => {
        for &a in args {
          let _ = self.eval(cx, a);
        }
        TaintVal::public()
      },
      // `zk.commit`, `zk.persistent-hash`, `zk.transient-hash`, `zk.merkle-member`
      // are all taint-preserving: they NEVER auto-declassify private inputs.
      _ => {
        let mut combined = cx.pc.clone();
        for &a in args {
          let v = self.eval(cx, a);
          combined = combined.join(&v.collapse());
        }
        TaintVal::Scalar(combined)
      },
    }
  }

  fn apply_summary(
    &mut self,
    cx: &mut EvalCx<'_>,
    app_id: ExprId,
    fn_name: &str,
    summary: &FnSummary,
    arg_vals: &[TaintVal],
    arg_ids: &[ExprId],
  ) -> TaintVal {
    if summary.has_public_sink {
      let pc = cx.pc.clone();
      self.record_sink(
        cx,
        &pc,
        &format!("call to `{fn_name}` which writes to a public sink (implicit control-flow)"),
        cx.body.span(app_id).clone(),
      );
    }
    for (i, arg_val) in arg_vals.iter().enumerate() {
      if summary.param_to_sink.get(i).copied().unwrap_or(false) {
        let span = arg_ids
          .get(i)
          .map_or_else(|| cx.body.span(app_id).clone(), |&id| cx.body.span(id).clone());
        self.record_sink(
          cx,
          &arg_val.collapse(),
          &format!("argument {} to `{fn_name}` which flows into a public sink", i + 1),
          span,
        );
      }
    }
    let mut ret = summary.base_return.clone();
    for (i, arg_val) in arg_vals.iter().enumerate() {
      if summary.param_to_return.get(i).copied().unwrap_or(false) && arg_val.is_private() {
        ret = ret.join(arg_val);
      }
    }
    ret.taint_with(&cx.pc)
  }

  fn apply_value(
    &mut self,
    cx: &mut EvalCx<'_>,
    app_id: ExprId,
    fn_val: &TaintVal,
    arg_vals: &[TaintVal],
    arg_ids: &[ExprId],
  ) -> TaintVal {
    if let TaintVal::Closure {
      captures,
      fn_ref: Some(name),
    } = fn_val
      && let Some(summary) = self.summaries.get(name).cloned()
    {
      let mut res = self.apply_summary(cx, app_id, name, &summary, arg_vals, arg_ids);
      let cap_taint = captures.iter().fold(Taint::Public, |acc, v| acc.join(&v.collapse()));
      res = res.taint_with(&cap_taint);
      return res;
    }
    let mut combined = fn_val.collapse().join(&cx.pc);
    for v in arg_vals {
      combined = combined.join(&v.collapse());
    }
    TaintVal::Scalar(combined)
  }

  fn invoke_inline_lam(
    &mut self,
    cx: &mut EvalCx<'a>,
    param_count: usize,
    body: ExprId,
    arg_vals: &[TaintVal],
  ) -> TaintVal {
    let saved_len = cx.locals.len();
    for i in 0..param_count {
      let val = arg_vals.get(i).cloned().unwrap_or_else(TaintVal::public);
      cx.locals.push(val);
    }
    let res = self.eval(cx, body);
    cx.locals.truncate(saved_len);
    res
  }

  fn invoke_callable(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, func: ExprId, arg_vals: &[TaintVal]) -> TaintVal {
    match cx.body.expr(func) {
      Expr::Lam { args, body } => self.invoke_inline_lam(cx, args.len(), *body, arg_vals),
      Expr::Nullary(body) => self.eval(cx, *body),
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(module, _),
      }) if is_zk_module(module) => match text.as_ref() {
        "disclose" => arg_vals.first().map_or_else(TaintVal::public, TaintVal::declassify),
        "witness" => TaintVal::private(PrivateOrigin::new("zk.witness", Some(cx.body.span(app_id).clone()))),
        _ => {
          let mut t = cx.pc.clone();
          for v in arg_vals {
            t = t.join(&v.collapse());
          }
          TaintVal::Scalar(t)
        },
      },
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
          TaintVal::Scalar(t)
        }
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

  fn table_row_taint(&self, table_name: Option<&str>, is_private_table: bool) -> TaintVal {
    if is_private_table {
      let label = table_name.map_or_else(|| "private-table".to_owned(), |n| format!("private-table `{n}`"));
      return TaintVal::Object {
        fields: BTreeMap::new(),
        rest: Box::new(TaintVal::private(PrivateOrigin::new(label, None))),
      };
    }
    if let Some(name) = table_name
      && let Some(def_table) = self.tables.get(name)
      && let Some(schema_meta) = self.meta.schemas.get(def_table.schema.name.name.as_ref())
    {
      return Self::schema_taint_object(&def_table.schema.name.name, &def_table.schema.fields, schema_meta);
    }
    TaintVal::Object {
      fields: BTreeMap::new(),
      rest: Box::new(TaintVal::public()),
    }
  }

  fn check_public_table_read(
    &mut self,
    cx: &mut EvalCx<'a>,
    table_id: ExprId,
    key_id: ExprId,
  ) -> (Option<&'a str>, bool) {
    let table_name = self.table_name_of(cx, table_id);
    let table_val = self.eval(cx, table_id);
    let is_private = table_name.is_some_and(|n| self.meta.is_table_private(n))
      || matches!(table_val, TaintVal::Table { is_private: true });
    let key_val = self.eval(cx, key_id);
    if !is_private {
      let tbl_label = table_name.unwrap_or("table");
      self.record_sink(
        cx,
        &key_val.collapse(),
        &format!("read key of public table `{tbl_label}`"),
        cx.body.span(key_id).clone(),
      );
    }
    (table_name, is_private)
  }

  fn check_public_table_write(
    &mut self,
    cx: &mut EvalCx<'a>,
    app_id: ExprId,
    table_id: ExprId,
    key_id: ExprId,
    row_id: ExprId,
  ) {
    let table_name = self.table_name_of(cx, table_id);
    let table_val = self.eval(cx, table_id);
    let is_private = table_name.is_some_and(|n| self.meta.is_table_private(n))
      || matches!(table_val, TaintVal::Table { is_private: true });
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
    );
    self.record_sink(
      cx,
      &key_val.collapse(),
      &format!("key written to public table `{tbl_label}`"),
      cx.body.span(key_id).clone(),
    );

    let schema_meta = table_name
      .and_then(|n| self.tables.get(n))
      .and_then(|t| self.meta.schemas.get(t.schema.name.name.as_ref()));

    match &row_val {
      TaintVal::Object { fields, rest } => {
        for (field, val) in fields {
          let field_is_private = schema_meta.is_some_and(|s| s.is_field_private(field));
          if !field_is_private {
            self.record_sink(
              cx,
              &val.collapse(),
              &format!("public field `{field}` written to table `{tbl_label}`"),
              cx.body.span(row_id).clone(),
            );
          }
        }
        let all_private = schema_meta.is_some_and(|s| s.all_private);
        if !all_private {
          self.record_sink(
            cx,
            &rest.collapse(),
            &format!("row written to public table `{tbl_label}`"),
            cx.body.span(row_id).clone(),
          );
        }
      },
      other => {
        self.record_sink(
          cx,
          &other.collapse(),
          &format!("row written to public table `{tbl_label}`"),
          cx.body.span(row_id).clone(),
        );
      },
    }
  }

  fn eval_builtin(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, builtin: Builtin, args: &'a [ExprId]) -> TaintVal {
    match builtin {
      Builtin::At => self.eval_at(cx, args),
      Builtin::Remove => self.eval_remove(cx, args),
      Builtin::Add => self.eval_add(cx, args),
      Builtin::Identity => args.first().map_or_else(TaintVal::public, |&a| self.eval(cx, a)),
      Builtin::Bind => self.eval_bind(cx, app_id, args),
      Builtin::Read => self.eval_read(cx, args, false),
      Builtin::ReadWithFields => self.eval_read(cx, args, true),
      Builtin::WithRead => self.eval_with_read(cx, app_id, args),
      Builtin::WithDefaultRead => self.eval_with_default_read(cx, app_id, args),
      Builtin::Insert | Builtin::Write | Builtin::Update => {
        if let [tbl, key, row] = args {
          self.check_public_table_write(cx, app_id, *tbl, *key, *row);
        } else {
          for &a in args {
            let _ = self.eval(cx, a);
          }
        }
        TaintVal::public()
      },
      Builtin::Map => self.eval_map(cx, app_id, args),
      Builtin::Filter => self.eval_filter(cx, app_id, args),
      Builtin::Fold => self.eval_fold(cx, app_id, args),
      Builtin::Zip => self.eval_zip(cx, app_id, args),
      Builtin::Cond => args
        .first()
        .map_or_else(TaintVal::public, |&f| self.invoke_callable(cx, app_id, f, &[])),
      Builtin::EmitEvent => {
        if let Some(&cap) = args.first() {
          self.eval_cap_application(cx, cap, true);
        }
        TaintVal::public()
      },
      Builtin::InstallCapability | Builtin::RequireCapability | Builtin::ComposeCapability => {
        if let Some(&cap) = args.first() {
          self.eval_cap_application(cx, cap, false);
        }
        TaintVal::public()
      },
      Builtin::Yield | Builtin::YieldToChain => {
        let pc = cx.pc.clone();
        self.record_sink(
          cx,
          &pc,
          "`yield` cross-step state (implicit control-flow)",
          cx.body.span(app_id).clone(),
        );
        for &a in args {
          let v = self.eval(cx, a);
          self.record_sink(cx, &v.collapse(), "`yield` value", cx.body.span(a).clone());
        }
        TaintVal::public()
      },
      // All other pure and cryptographic builtins (including `hash-poseidon`,
      // `poseidon-hash-hack-a-chain`, `hash`, and `hash-keccak256`) are
      // taint-preserving and never auto-declassify private inputs.
      _ => self.eval_args_collapsed(cx, args),
    }
  }

  fn eval_at(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> TaintVal {
    let [key_id, container_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let key_val = self.eval(cx, *key_id);
    let container_val = self.eval(cx, *container_id);
    let key_taint = key_val.collapse();

    match container_val {
      TaintVal::Object { fields, rest } => {
        if let Some(field_name) = cx.string_literal(*key_id) {
          let selected = fields.get(field_name).unwrap_or(rest.as_ref());
          selected.taint_with(&key_taint)
        } else {
          TaintVal::Scalar(key_taint.join(&TaintVal::Object { fields, rest }.collapse()))
        }
      },
      TaintVal::List { elem, len } => elem.taint_with(&key_taint.join(&len)),
      other => TaintVal::Scalar(key_taint.join(&other.collapse())),
    }
  }

  fn eval_remove(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> TaintVal {
    let [key_id, obj_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let key_val = self.eval(cx, *key_id);
    let obj_val = self.eval(cx, *obj_id);
    match (cx.string_literal(*key_id), obj_val) {
      (Some(field_name), TaintVal::Object { mut fields, rest }) => {
        fields.remove(field_name);
        TaintVal::Object { fields, rest }.taint_with(&key_val.collapse())
      },
      (_, other) => TaintVal::Scalar(key_val.collapse().join(&other.collapse())),
    }
  }

  fn eval_add(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> TaintVal {
    let [a_id, b_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let a = self.eval(cx, *a_id);
    let b = self.eval(cx, *b_id);
    match (a, b) {
      (TaintVal::Object { fields: f1, rest: r1 }, TaintVal::Object { fields: f2, rest: r2 }) => {
        let mut fields = f2;
        fields.extend(f1);
        TaintVal::Object {
          fields,
          rest: Box::new(r1.join(&r2)),
        }
      },
      (TaintVal::List { elem: e1, len: l1 }, TaintVal::List { elem: e2, len: l2 }) => TaintVal::List {
        elem: Box::new(e1.join(&e2)),
        len: l1.join(&l2),
      },
      (x, y) => TaintVal::Scalar(x.collapse().join(&y.collapse())),
    }
  }

  fn eval_bind(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [obj_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let obj_val = self.eval(cx, *obj_id);
    self.invoke_callable(cx, app_id, *lam_id, &[obj_val])
  }

  fn eval_read(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId], with_fields: bool) -> TaintVal {
    let Some(&tbl_id) = args.first() else {
      return TaintVal::public();
    };
    let Some(&key_id) = args.get(1) else {
      let _ = self.eval(cx, tbl_id);
      return TaintVal::public();
    };
    let (table_name, is_private) = self.check_public_table_read(cx, tbl_id, key_id);
    for &extra in args.iter().skip(2) {
      let _ = self.eval(cx, extra);
    }
    let row = self.table_row_taint(table_name, is_private);
    if with_fields
      && let Some(&fields_id) = args.get(2)
      && let Expr::List(items) = cx.body.expr(fields_id)
      && let TaintVal::Object { fields, rest } = &row
    {
      let mut projected = BTreeMap::new();
      let mut all_literal = true;
      for &item in items {
        if let Some(f) = cx.string_literal(item) {
          let val = fields.get(f).unwrap_or(rest.as_ref()).clone();
          projected.insert(f.to_owned(), val);
        } else {
          all_literal = false;
          break;
        }
      }
      if all_literal {
        return TaintVal::Object {
          fields: projected,
          rest: Box::new(TaintVal::public()),
        };
      }
    }
    row
  }

  fn eval_with_read(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [tbl_id, key_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let (table_name, is_private) = self.check_public_table_read(cx, *tbl_id, *key_id);
    let row = self.table_row_taint(table_name, is_private);
    self.invoke_callable(cx, app_id, *lam_id, &[row])
  }

  fn eval_with_default_read(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [tbl_id, key_id, default_id, lam_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let (table_name, is_private) = self.check_public_table_read(cx, *tbl_id, *key_id);
    let default_val = self.eval(cx, *default_id);
    let row = self.table_row_taint(table_name, is_private).join(&default_val);
    self.invoke_callable(cx, app_id, *lam_id, &[row])
  }

  fn eval_map(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [fn_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      TaintVal::List { elem, len } => (*elem, len),
      other => (other, Taint::Public),
    };
    let mapped = self.invoke_callable(cx, app_id, *fn_id, &[elem]);
    TaintVal::List {
      elem: Box::new(mapped),
      len,
    }
  }

  fn eval_filter(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [pred_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      TaintVal::List { elem, len } => (*elem, len),
      other => (other, Taint::Public),
    };
    let pred = self.invoke_callable(cx, app_id, *pred_id, std::slice::from_ref(&elem));
    TaintVal::List {
      elem: Box::new(elem),
      len: len.join(&pred.collapse()),
    }
  }

  fn eval_fold(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [fn_id, init_id, list_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let mut acc = self.eval(cx, *init_id);
    let list_val = self.eval(cx, *list_id);
    let (elem, len) = match list_val {
      TaintVal::List { elem, len } => (*elem, len),
      other => (other, Taint::Public),
    };

    // Converge accumulator silently before running one reporting pass.
    let saved_report = cx.report;
    cx.report = false;
    for _ in 0..MAX_FOLD_ITERS {
      let next = self.invoke_callable(cx, app_id, *fn_id, &[acc.clone(), elem.clone()]);
      let joined = acc.join(&next);
      if acc.same_privacy(&joined) {
        break;
      }
      acc = joined;
    }
    cx.report = saved_report;
    if saved_report {
      let _ = self.invoke_callable(cx, app_id, *fn_id, &[acc.clone(), elem]);
    }
    acc.taint_with(&len)
  }

  fn eval_zip(&mut self, cx: &mut EvalCx<'a>, app_id: ExprId, args: &'a [ExprId]) -> TaintVal {
    let [fn_id, l1_id, l2_id] = args else {
      return self.eval_args_collapsed(cx, args);
    };
    let l1 = self.eval(cx, *l1_id);
    let l2 = self.eval(cx, *l2_id);
    let (e1, len1) = match l1 {
      TaintVal::List { elem, len } => (*elem, len),
      other => (other, Taint::Public),
    };
    let (e2, len2) = match l2 {
      TaintVal::List { elem, len } => (*elem, len),
      other => (other, Taint::Public),
    };
    let elem = self.invoke_callable(cx, app_id, *fn_id, &[e1, e2]);
    TaintVal::List {
      elem: Box::new(elem),
      len: len1.join(&len2),
    }
  }

  fn eval_args_collapsed(&mut self, cx: &mut EvalCx<'a>, args: &'a [ExprId]) -> TaintVal {
    let mut combined = Taint::Public;
    for &a in args {
      let v = self.eval(cx, a);
      combined = combined.join(&v.collapse());
    }
    TaintVal::Scalar(combined)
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

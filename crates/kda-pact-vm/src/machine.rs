//! The evaluator: compiled bodies, application, frames, and module
//! lookup.
//!
//! Evaluation is a recursive walk over compiled bodies (`compile`), with
//! each function's locals in a frame of slots on the machine's value
//! stack. Pact forbids recursion, so depth is bounded by the program's
//! nesting and its call chain; the walk grows its native stack on demand
//! (`kda_pact_syntax::stack`) at function entries and every few levels of nesting
//! instead of keeping its own frame stack.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kda_pact_db::{DefRef, DefView, PactDb, StoredModule};
use kda_pact_ir::{Arg, Builtin, Expr, ModuleData, Span};
use kda_pact_value::{
  CapToken, FullyQualifiedName, ModuleName, Object, PactValue, QualifiedName, TableName, TableValue, Type,
};

use crate::compile::{Code, CodeCache, FormNode, Function, Node, NodeId};
use crate::coverage::Coverage;
use crate::env::{Flag, TxEnv};
use crate::error::{Callee, ErrorKind, EvalError, Invariant, PactError, Result, UserError};
use crate::gas::{self, Comparison, Concat, GasArgs, GasLogEntry, GasMeter, IntOp, ModuleOp, ObjOp};
use crate::host::HostNatives;
use crate::sizeof::Sizer;
use crate::state::{FrameKind, MergeMemo, StackFrame, State};
use crate::value::{
  Args, BodySel, CapTokenClosure, Closure, Ctx, DefPactClosure, DefunClosure, FunctionRef, LambdaClosure,
  NativeClosure, NativeFn, PartialClosure, Purity, Value,
};

/// Below this much remaining native stack, evaluation continues on a new
/// segment.
const STACK_RED_ZONE: usize = 128 * 1024;
const STACK_SEGMENT: usize = 4 * 1024 * 1024;

const WARNING_LIMIT: usize = 100;

/// Where an expression is evaluated: its frame's first slot on the value
/// stack, and its context.
#[derive(Clone, Debug)]
pub(crate) struct Env {
  pub base: usize,
  pub ctx: Rc<Ctx>,
}

/// An evaluator for one transaction's worth of state over a database.
pub struct Machine {
  pub(crate) db: Box<dyn PactDb>,
  pub(crate) env: TxEnv,
  pub(crate) state: State,
  pub(crate) gas: GasMeter,
  pub(crate) host: Option<Rc<dyn HostNatives>>,
  pub(crate) spv: Option<Rc<dyn crate::host::SpvSupport>>,
  pub(crate) coverage: Option<Rc<dyn Coverage>>,
  /// While a native runs away from where it was written: its span, and the
  /// call site its charges are logged at.
  pub(crate) log_site: Option<(Span, Span)>,
  /// The frames of the functions running, innermost last.
  pub(crate) slots: Vec<Value>,
  /// Active lambda invocation nesting depth, combined with `state.stack.len()`
  /// to enforce `env.max_call_depth` across defun and lambda calls.
  pub(crate) lambda_depth: u32,
  pub(crate) code: CodeCache,
  pub(crate) merges: MergeMemo,
  pub(crate) interrupt: Option<Arc<AtomicBool>>,
}

impl Machine {
  #[must_use]
  pub fn new(db: Box<dyn PactDb>, env: TxEnv) -> Self {
    let gas = GasMeter::new(env.gas_model, env.gas_limit);
    Self {
      db,
      env,
      state: State::default(),
      gas,
      host: None,
      spv: None,
      coverage: None,
      log_site: None,
      slots: Vec::new(),
      lambda_depth: 0,
      code: CodeCache::default(),
      merges: MergeMemo::default(),
      interrupt: None,
    }
  }

  /// Combined active call depth across named stack frames and lambda calls.
  pub(crate) fn total_call_depth(&self) -> usize {
    self.state.stack.len().saturating_add(self.lambda_depth as usize)
  }

  /// Fails with [`EvalError::MaxCallDepthExceeded`] if the combined call depth
  /// has reached `self.env.max_call_depth`.
  pub(crate) fn check_call_depth(&self, span: &Span, site: &Span) -> Result<()> {
    if self.total_call_depth() >= self.env.max_call_depth as usize {
      return called_from(
        site,
        self.fail(
          span,
          EvalError::MaxCallDepthExceeded {
            limit: self.env.max_call_depth,
          },
        ),
      );
    }
    Ok(())
  }

  pub fn set_host(&mut self, host: Rc<dyn HostNatives>) {
    self.host = Some(host);
  }

  pub fn set_spv(&mut self, spv: Rc<dyn crate::host::SpvSupport>) {
    self.spv = Some(spv);
  }

  pub fn set_coverage(&mut self, coverage: Option<Rc<dyn Coverage>>) {
    self.coverage = coverage;
  }

  /// A flag another thread may raise to stop the running transaction: once
  /// it is up, the next gas charge fails with [`EvalError::Interrupted`],
  /// which nothing catches.
  pub fn set_interrupt(&mut self, flag: Option<Arc<AtomicBool>>) {
    self.interrupt = flag;
  }

  pub fn db_mut(&mut self) -> &mut dyn PactDb {
    &mut *self.db
  }

  #[must_use]
  pub fn tx_env(&self) -> &TxEnv {
    &self.env
  }

  /// Replaces the environment; the gas meter keeps its total.
  pub fn set_tx_env(&mut self, env: TxEnv) {
    self.gas.model = env.gas_model;
    self.gas.limit = env.gas_limit;
    self.env = env;
  }

  #[must_use]
  pub fn state(&self) -> &State {
    &self.state
  }

  pub fn state_mut(&mut self) -> &mut State {
    &mut self.state
  }

  #[must_use]
  pub fn gas_used(&self) -> u64 {
    self.gas.used
  }

  pub fn set_gas_used(&mut self, milligas: u64) {
    self.gas.used = milligas;
  }

  /// Starts recording every charge made while a gas limit is set.
  pub fn enable_gas_log(&mut self) {
    self.gas.log.get_or_insert_with(Vec::new);
  }

  /// The charges recorded since the log was enabled or last taken, oldest
  /// first, leaving the log enabled and empty; `None` when it is not
  /// enabled.
  pub fn take_gas_log(&mut self) -> Option<Vec<GasLogEntry>> {
    self.gas.log.as_mut().map(std::mem::take)
  }

  /// Records a warning, as the reference does up to 100 of them between
  /// two reads of the warnings.
  pub fn warn(&mut self, span: &Span, text: &str) {
    if self.state.warnings.len() < WARNING_LIMIT {
      self.state.warnings.push(crate::state::Warning {
        span: span.clone(),
        text: text.into(),
      });
    }
  }

  /// The events emitted so far, leaving none.
  pub fn take_events(&mut self) -> Vec<crate::state::PactEvent> {
    std::mem::take(&mut self.state.events)
  }

  /// Applies a function value to arguments from the call site `site`, which
  /// the function's stack frame and its application charge report.
  ///
  /// # Errors
  ///
  /// `Cannot apply value to a non-closure.` for a Pact value, or whatever
  /// the application raises.
  pub fn apply_value_at(&mut self, site: &Span, f: &Value, args: Vec<Value>) -> Result<Value> {
    match f {
      Value::Closure(c) => self.apply(site, c, Args::from_vec(args)),
      Value::Pact(_) => self.fail(site, EvalError::CannotApplyValueToNonClosure),
    }
  }

  /// Grants a capability around nothing, as `with-capability` would with an
  /// empty body. With `normal` unset no event is emitted, no manager runs,
  /// and an unmanaged capability stays granted (the REPL's
  /// `test-capability`).
  ///
  /// # Errors
  ///
  /// Whatever acquiring the capability raises.
  pub fn acquire_capability(&mut self, span: &Span, token: &CapToken, normal: bool) -> Result<Value> {
    self.eval_cap(
      span,
      &Ctx::top(Purity::Impure, None),
      token,
      crate::caps::Pop::Invoke,
      normal,
      crate::caps::After::Value(Value::Pact(PactValue::Unit)),
    )
  }

  /// Installs a managed capability, as `install-capability` does when
  /// `autonomous`, or as a signature does otherwise.
  ///
  /// # Errors
  ///
  /// The capability is not managed, or is installed already.
  pub fn install_capability(&mut self, span: &Span, token: &CapToken, autonomous: bool) -> Result<()> {
    self.install_cap(span, token, autonomous).map(|_| ())
  }

  /// Runs a defpact continuation step against the current state from the
  /// call site `site`, as the REPL's `continue-pact` does; the environment
  /// keeps the step.
  ///
  /// # Errors
  ///
  /// The continuation checks or the step's own errors.
  pub fn resume_defpact(
    &mut self,
    site: &Span,
    step: crate::state::DefPactStep,
    cross_chain: Option<kda_pact_db::DefPactExec>,
  ) -> Result<PactValue> {
    self.env.defpact_step = Some(step);
    self.resume_pact(site, cross_chain)
  }

  // Errors.

  /// An error at `span` under the current stack. An unknown exception is
  /// a Haskell exception the reference only catches around the whole
  /// transaction, so it reports no stack and no location.
  pub(crate) fn error(&self, span: &Span, e: EvalError) -> Box<PactError> {
    let (stack, span) = match e {
      EvalError::UnknownException(_) => (Vec::new(), Span::default()),
      _ => (self.state.stack.clone(), span.clone()),
    };
    Box::new(PactError::new(ErrorKind::Eval(e), stack, span))
  }

  pub(crate) fn fail<T>(&self, span: &Span, e: EvalError) -> Result<T> {
    Err(self.error(span, e))
  }

  pub(crate) fn fail_user<T>(&self, span: &Span, e: UserError) -> Result<T> {
    Err(Box::new(PactError::new(
      ErrorKind::User(e),
      self.state.stack.clone(),
      span.clone(),
    )))
  }

  pub(crate) fn invariant<T>(&self, span: &Span, i: Invariant) -> Result<T> {
    self.fail(span, EvalError::Invariant(i))
  }

  pub(crate) fn flag(&self, f: Flag) -> bool {
    self.env.flags.has(f)
  }

  // Gas.

  #[inline]
  pub(crate) fn charge(&mut self, span: &Span, args: GasArgs<'_>) -> Result<()> {
    if self.gas.active() {
      self.charge_metered(span, span, args)
    } else {
      Ok(())
    }
  }

  /// Charges `args`, failing at `span` past the limit, and logs the charge
  /// at `site`: an application's charge fails where the function is but is
  /// logged where it is called from.
  #[inline]
  pub(crate) fn charge_logged(&mut self, span: &Span, site: &Span, args: GasArgs<'_>) -> Result<()> {
    if self.gas.active() {
      self.charge_metered(span, site, args)
    } else {
      Ok(())
    }
  }

  fn charge_metered(&mut self, span: &Span, site: &Span, args: GasArgs<'_>) -> Result<()> {
    if self.interrupt.as_ref().is_some_and(|f| f.load(Ordering::Relaxed)) {
      return self.fail(span, EvalError::Interrupted);
    }
    let cost = args.cost(self.gas.model);
    if self.gas.log.is_some() {
      let mapped = self.mapped_site(site);
      let entry = GasLogEntry {
        args: args.show(self.env.code_sizes),
        span: mapped.unwrap_or_else(|| site.clone()),
        milligas: cost,
      };
      if let Some(log) = &mut self.gas.log {
        log.push(entry);
      }
    }
    let Err(e) = self.gas.charge(cost) else {
      return Ok(());
    };
    let mapped = self.mapped_site(site);
    let site = mapped.as_ref().unwrap_or(site);
    let mut err = self.error(
      span,
      EvalError::GasExceeded {
        limit: gas::to_gas(e.limit),
        used: gas::to_gas(e.used),
      },
    );
    if site != span {
      err.call_site = Some(site.clone());
    }
    Err(err)
  }

  /// The call site `span` is reported as when it is not its own: inside a
  /// native applied away from where it was written, the native's span
  /// stands for its call site.
  pub(crate) fn mapped_site(&self, span: &Span) -> Option<Span> {
    match &self.log_site {
      Some((native, site)) if span == native => Some(site.clone()),
      _ => None,
    }
  }

  /// Charges what is only worth working out when gas is metered.
  pub(crate) fn charge_with<'a>(&mut self, span: &Span, args: impl FnOnce() -> GasArgs<'a>) -> Result<()> {
    if self.gas.active() {
      self.charge(span, args())
    } else {
      Ok(())
    }
  }

  /// `sizeOf`: the estimated size, or the gas failure of counting past what
  /// the remaining gas can pay for. Zero when gas is not metered, since
  /// every use of the size is a charge.
  pub(crate) fn size_of(
    &mut self,
    span: &Span,
    f: impl FnOnce(&mut Sizer) -> std::result::Result<(), crate::sizeof::LimitReached>,
  ) -> Result<u64> {
    if !self.gas.active() {
      return Ok(0);
    }
    let mut s = Sizer::new(self.gas.size_limit());
    match f(&mut s) {
      Ok(()) => Ok(s.total()),
      Err(crate::sizeof::LimitReached(n)) => {
        let penalty = self.gas.config().size_of_byte_penalty;
        self.charge(span, GasArgs::Constant(n.saturating_mul(penalty)))?;
        Ok(n)
      },
    }
  }

  /// `sizeOf` over definitions, sized with the given bytes per location
  /// and per native reference.
  pub(crate) fn size_of_with(
    &mut self,
    span: &Span,
    info: u64,
    builtin: u64,
    f: impl FnOnce(&mut Sizer) -> std::result::Result<(), crate::sizeof::LimitReached>,
  ) -> Result<u64> {
    if !self.gas.active() {
      return Ok(0);
    }
    let mut s = Sizer::for_code(self.gas.size_limit(), info, builtin);
    match f(&mut s) {
      Ok(()) => Ok(s.total()),
      Err(crate::sizeof::LimitReached(n)) => {
        let penalty = self.gas.config().size_of_byte_penalty;
        self.charge(span, GasArgs::Constant(n.saturating_mul(penalty)))?;
        Ok(n)
      },
    }
  }

  pub(crate) fn size_of_value(&mut self, span: &Span, v: &PactValue) -> Result<u64> {
    self.size_of(span, |s| s.value(v))
  }

  // Values.

  pub(crate) fn pact_value(&self, span: &Span, v: Value) -> Result<PactValue> {
    match v {
      Value::Pact(p) => Ok(p),
      Value::Closure(_) => self.fail(span, EvalError::ExpectedPactValue),
    }
  }

  pub(crate) fn expect_bool(&self, span: &Span, v: &Value) -> Result<bool> {
    match v {
      Value::Pact(PactValue::Bool(b)) => Ok(*b),
      Value::Pact(p) => self.fail(span, EvalError::ExpectedBoolValue(p.clone())),
      Value::Closure(_) => self.fail(span, EvalError::ExpectedPactValue),
    }
  }

  // Evaluation.

  pub(crate) fn eval(&mut self, code: &Rc<Code>, id: NodeId, env: &Env) -> Result<Value> {
    if code.checked(id) {
      match kda_pact_syntax::stack::try_grow_by(STACK_RED_ZONE, STACK_SEGMENT, || self.eval_node(code, id, env)) {
        Ok(res) => res,
        Err(kda_pact_syntax::stack::DepthLimitExceeded { limit }) => {
          let limit = self.env.max_call_depth.min(limit);
          self.fail(code.span(id), EvalError::MaxCallDepthExceeded { limit })
        },
      }
    } else {
      self.eval_node(code, id, env)
    }
  }

  fn eval_node(&mut self, code: &Rc<Code>, id: NodeId, env: &Env) -> Result<Value> {
    let span = code.span(id);
    if let Some(c) = &self.coverage {
      c.expr(span);
    }
    match code.node(id) {
      Node::Local(slot) => Ok(self.slots[env.base + *slot as usize].clone()),
      Node::Unbound(text) => self.invariant(span, Invariant::InvalidBoundVariable(text.clone())),
      Node::TopLevel(fqn, index) => {
        let def = code.resolve(&self.state.loaded.defs, *index, fqn);
        self.top_level_value(fqn, def, &env.ctx, span)
      },
      Node::Dynamic { slot, member, text } => self.eval_dynamic(*slot, member, text, env, span),
      Node::Value(v) => Ok(Value::Pact(v.clone())),
      Node::Lambda(i) => {
        let f = code.lambda(*i);
        let captured = f
          .captures
          .iter()
          .map(|(outer, _)| self.slots[env.base + *outer as usize].clone())
          .collect();
        Ok(Value::Closure(Rc::new(Closure::Lambda(LambdaClosure {
          code: code.clone(),
          function: *i,
          captured,
          ctx: env.ctx.clone(),
        }))))
      },
      Node::Let { slot, ty, value, body } => {
        let v = self.eval(code, *value, env)?;
        if let (Value::Pact(pv), Some(ty)) = (&v, ty) {
          self.typecheck(span, pv, ty)?;
        }
        self.slots[env.base + *slot as usize] = v;
        self.eval(code, *body, env)
      },
      Node::App { func, args } => self.eval_app(code, span, *func, args, env),
      Node::CallNative { native, func, args } => self.eval_call_native(code, span, *native, *func, args, env),
      Node::CallNative1 { native, func, arg } => self.eval_call_native1(code, span, *native, *func, *arg, env),
      Node::CallNative2 { native, func, a, b } => self.eval_call_native2(code, span, *native, *func, *a, *b, env),
      Node::Sequence(a, b) => {
        let v = self.eval(code, *a, env)?;
        self.enforce_saturated(span, &v)?;
        self.eval(code, *b, env)
      },
      Node::Native(b) => Ok(self.native_closure(NativeFn::Core(*b), &env.ctx, span)),
      Node::HostNative(h) => Ok(self.native_closure(NativeFn::Host(*h), &env.ctx, span)),
      Node::List(items) => {
        self.charge_with(span, || GasArgs::Concat(Concat::List(len_int(items.len()))))?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
          let v = self.eval(code, *item, env)?;
          out.push(self.pact_value(span, v)?);
        }
        Ok(Value::Pact(PactValue::List(out.into())))
      },
      Node::Object(fields) => {
        self.charge_with(span, || GasArgs::Concat(Concat::Object(len_int(fields.len()))))?;
        let mut out = Vec::with_capacity(fields.len());
        for (f, e) in fields {
          let v = self.eval(code, *e, env)?;
          out.push((f.clone(), self.pact_value(span, v)?));
        }
        Ok(Value::Pact(PactValue::Object(Arc::new(Object::from_fields(out)))))
      },
      Node::ObjectSorted(fields) => {
        self.charge_with(span, || GasArgs::Concat(Concat::Object(len_int(fields.len()))))?;
        let mut out = Vec::with_capacity(fields.len());
        for (f, e) in fields {
          let v = self.eval(code, *e, env)?;
          out.push((f.clone(), self.pact_value(span, v)?));
        }
        Ok(Value::Pact(PactValue::Object(Arc::new(Object::from_sorted_unique(
          out,
        )))))
      },
      Node::Form(form) => self.eval_form(code, span, form, env),
    }
  }

  pub(crate) fn native_closure(&self, native: NativeFn, ctx: &Rc<Ctx>, span: &Span) -> Value {
    let arity = match &native {
      NativeFn::Core(b) => b.arity(),
      NativeFn::Host(h) => self.host.as_ref().map_or(0, |host| host.arity(*h)),
    };
    Value::Closure(Rc::new(Closure::Native(NativeClosure {
      native,
      arity,
      args: Args::new(),
      ctx: ctx.clone(),
      span: span.clone(),
    })))
  }

  /// A sequence may not discard a partial application.
  fn enforce_saturated(&self, span: &Span, v: &Value) -> Result<()> {
    let Value::Closure(c) = v else { return Ok(()) };
    match &**c {
      Closure::Partial(p) => {
        let callee = match &p.frame {
          Some(f) => Callee::Defun(f.clone()),
          None => Callee::Lambda,
        };
        self.fail(
          span,
          EvalError::InvalidNumArgs {
            callee,
            expected: p.remaining.len() + p.applied.len(),
            actual: p.applied.len(),
          },
        )
      },
      Closure::Native(n) if !n.args.is_empty() => self.fail(
        span,
        EvalError::InvalidNumArgs {
          callee: Callee::Native(native_name(self, &n.native)),
          expected: n.arity + n.args.len(),
          actual: n.args.len(),
        },
      ),
      _ => Ok(()),
    }
  }

  /// `local::member`: the member of the module the local refers to, at
  /// the module's current version, run as a call back into that module.
  fn eval_dynamic(
    &mut self,
    slot: Option<u32>,
    member: &kda_pact_value::Text,
    text: &kda_pact_value::Text,
    env: &Env,
    span: &Span,
  ) -> Result<Value> {
    let Some(slot) = slot else {
      return self.invariant(span, Invariant::InvalidBoundVariable(text.clone()));
    };
    let Value::Pact(PactValue::ModRef(mr)) = &self.slots[env.base + slot as usize] else {
      return self.fail(span, EvalError::DynNameIsNotModRef(text.clone()));
    };
    let module = mr.module.clone();
    let hash = self.get_module(span, &module)?.hash.clone();
    // The reference evaluates the resolved member as a new variable at the
    // same span, so coverage counts the expression twice.
    if let Some(c) = &self.coverage {
      c.expr(span);
    }
    let ctx = match self.calling_module() {
      Some(caller) => env.ctx.with(|c| {
        c.reentrant.insert(caller);
      }),
      None => env.ctx.clone(),
    };
    let fqn = FullyQualifiedName {
      module,
      name: member.clone(),
      hash,
    };
    let def = self.state.loaded.defs.get(&fqn).cloned();
    self.top_level_value(&fqn, def, &ctx, span)
  }

  fn top_level_value(
    &mut self,
    fqn: &FullyQualifiedName,
    def: Option<DefRef>,
    ctx: &Rc<Ctx>,
    span: &Span,
  ) -> Result<Value> {
    let Some(def) = def else {
      return self.invariant(span, Invariant::UnboundFreeVariable(fqn.clone()));
    };
    let closure = match def.view() {
      DefView::Defun(_) => Closure::Defun(DefunClosure {
        fqn: fqn.clone(),
        def: def.clone(),
        ctx: ctx.clone(),
      }),
      DefView::Const(c) => {
        return match &c.value {
          kda_pact_ir::ConstValue::Value(v) => Ok(Value::Pact(v.clone())),
          kda_pact_ir::ConstValue::Term(_) => self.invariant(span, Invariant::DefConstNotEvaluated(fqn.clone())),
        };
      },
      DefView::Pact(_) => Closure::DefPact(DefPactClosure {
        fqn: fqn.clone(),
        def: def.clone(),
        ctx: ctx.clone(),
        span: span.clone(),
      }),
      DefView::Table(t) => {
        return Ok(Value::Pact(PactValue::Table(Arc::new(TableValue {
          name: TableName {
            name: t.name.clone(),
            module: fqn.module.clone(),
          },
          hash: fqn.hash.clone(),
          schema: t.schema.clone(),
        }))));
      },
      DefView::Cap(_) => Closure::CapToken(CapTokenClosure {
        fqn: fqn.clone(),
        def: def.clone(),
        span: span.clone(),
      }),
      DefView::Schema(s) => {
        let kind = kda_pact_ir::def::DefKind::Schema(s.schema.clone());
        return self.invariant(span, Invariant::InvalidDefKind(kind, "in var position"));
      },
      DefView::Signature => return self.invariant(span, Invariant::UnboundFreeVariable(fqn.clone())),
    };
    Ok(Value::Closure(Rc::new(closure)))
  }

  fn eval_app(&mut self, code: &Rc<Code>, span: &Span, func: NodeId, args: &[NodeId], env: &Env) -> Result<Value> {
    if let Node::TopLevel(fqn, index) = code.node(func)
      && let Some((def, compiled)) = code.resolve_defun(&self.state.loaded.defs, *index, fqn, &mut self.code)
    {
      // What evaluating the name and applying its closure does, without
      // the closure or repeated CodeCache lookups.
      if let Some(c) = &self.coverage {
        c.expr(code.span(func));
      }
      let mut vals = Args::with_capacity(args.len());
      for a in args {
        vals.push(self.eval(code, *a, env)?);
      }
      let mapped = self.mapped_site(span);
      let site = mapped.as_ref().unwrap_or(span);
      return self.apply_defun_with_code(site, None, fqn, &def, compiled, &env.ctx, vals);
    }
    let f = self.eval(code, func, env)?;
    let clo = match f {
      Value::Closure(c) if c.is_partial() => return self.fail(span, EvalError::CannotApplyPartialClosure),
      Value::Closure(c) => c,
      Value::Pact(_) => return self.fail(span, EvalError::CannotApplyValueToNonClosure),
    };
    let mut vals = Args::with_capacity(args.len());
    for a in args {
      vals.push(self.eval(code, *a, env)?);
    }
    self.apply(span, &clo, vals)
  }

  /// A native applied to its arity where it is written: what applying its
  /// closure does, without the closure.
  fn eval_call_native(
    &mut self,
    code: &Rc<Code>,
    span: &Span,
    native: Builtin,
    func: NodeId,
    args: &[NodeId],
    env: &Env,
  ) -> Result<Value> {
    let native_span = code.span(func);
    if let Some(c) = &self.coverage {
      c.expr(native_span);
    }
    let mut vals = Args::with_capacity(args.len());
    for a in args {
      vals.push(self.eval(code, *a, env)?);
    }
    let mapped = self.mapped_site(span);
    let site = mapped.as_ref().unwrap_or(span);
    self.call_core(native, &mut vals, &env.ctx, native_span, site)
  }

  /// Unary saturated native call without `SmallVec` or boxed node slice.
  fn eval_call_native1(
    &mut self,
    code: &Rc<Code>,
    span: &Span,
    native: Builtin,
    func: NodeId,
    arg: NodeId,
    env: &Env,
  ) -> Result<Value> {
    let native_span = code.span(func);
    if let Some(c) = &self.coverage {
      c.expr(native_span);
    }
    let mut val = [self.eval(code, arg, env)?];
    let mapped = self.mapped_site(span);
    let site = mapped.as_ref().unwrap_or(span);
    self.call_core(native, &mut val, &env.ctx, native_span, site)
  }

  /// Binary saturated native call with inline superinstruction fast paths for
  /// integer arithmetic, comparisons, and object field lookup (`at`), charging
  /// identical gas and logging at the exact same call site.
  #[expect(clippy::too_many_arguments, reason = "hot-path binary superinstruction evaluator")]
  fn eval_call_native2(
    &mut self,
    code: &Rc<Code>,
    span: &Span,
    native: Builtin,
    func: NodeId,
    a: NodeId,
    b: NodeId,
    env: &Env,
  ) -> Result<Value> {
    let native_span = code.span(func);
    if let Some(c) = &self.coverage {
      c.expr(native_span);
    }
    let lhs = self.eval(code, a, env)?;
    let rhs = self.eval(code, b, env)?;
    let mapped = self.mapped_site(span);
    let site = mapped.as_ref().unwrap_or(span);
    match (native, &lhs, &rhs) {
      (Builtin::Add, Value::Pact(PactValue::Integer(x)), Value::Pact(PactValue::Integer(y))) => {
        self.charge_logged(native_span, site, GasArgs::Native(Builtin::Add))?;
        self.charge_logged(native_span, site, GasArgs::integer_op(IntOp::Add, x, y))?;
        return Ok(Value::Pact(PactValue::Integer(x + y)));
      },
      (Builtin::Sub, Value::Pact(PactValue::Integer(x)), Value::Pact(PactValue::Integer(y))) => {
        self.charge_logged(native_span, site, GasArgs::Native(Builtin::Sub))?;
        self.charge_logged(native_span, site, GasArgs::integer_op(IntOp::Sub, x, y))?;
        return Ok(Value::Pact(PactValue::Integer(x - y)));
      },
      (Builtin::Multiply, Value::Pact(PactValue::Integer(x)), Value::Pact(PactValue::Integer(y))) => {
        self.charge_logged(native_span, site, GasArgs::Native(Builtin::Multiply))?;
        self.charge_logged(native_span, site, GasArgs::integer_op(IntOp::Mul, x, y))?;
        return Ok(Value::Pact(PactValue::Integer(x * y)));
      },
      (Builtin::Mod, Value::Pact(PactValue::Integer(x)), Value::Pact(PactValue::Integer(y))) if !y.is_zero() => {
        self.charge_logged(native_span, site, GasArgs::Native(Builtin::Mod))?;
        if let Some(rem) = x.mod_floor(y) {
          return Ok(Value::Pact(PactValue::Integer(rem)));
        }
      },
      (Builtin::Eq | Builtin::Neq, Value::Pact(PactValue::Integer(x)), Value::Pact(PactValue::Integer(y))) => {
        self.charge_logged(native_span, site, GasArgs::Native(native))?;
        self.charge_logged(native_span, site, GasArgs::Comparison(Comparison::Int(x, y)))?;
        let eq = x == y;
        return Ok(Value::Pact(PactValue::Bool(if native == Builtin::Eq {
          eq
        } else {
          !eq
        })));
      },
      (
        Builtin::Lt | Builtin::Leq | Builtin::Gt | Builtin::Geq,
        Value::Pact(PactValue::Integer(x)),
        Value::Pact(PactValue::Integer(y)),
      ) => {
        self.charge_logged(native_span, site, GasArgs::Native(native))?;
        self.charge_logged(native_span, site, GasArgs::Comparison(Comparison::Int(x, y)))?;
        let res = match native {
          Builtin::Lt => x < y,
          Builtin::Leq => x <= y,
          Builtin::Gt => x > y,
          _ => x >= y,
        };
        return Ok(Value::Pact(PactValue::Bool(res)));
      },
      (Builtin::At, Value::Pact(PactValue::String(field)), Value::Pact(PactValue::Object(obj))) => {
        self.charge_logged(native_span, site, GasArgs::Native(Builtin::At))?;
        self.charge_logged(native_span, site, GasArgs::ObjOp(ObjOp::Lookup(field, obj.len())))?;
        return match obj.get(field) {
          Some(v) => Ok(Value::Pact(v.clone())),
          None => self.fail(native_span, EvalError::ObjectIsMissingField(field.clone(), obj.clone())),
        };
      },
      _ => {},
    }
    let mut vals = [lhs, rhs];
    self.call_core(native, &mut vals, &env.ctx, native_span, site)
  }

  // Application.

  /// Applies a closure from the call site `site`. Errors of the application
  /// itself report where the function is, as the chain does; its stack
  /// frame and its charge in the gas log report the call site.
  pub(crate) fn apply(&mut self, site: &Span, clo: &Rc<Closure>, args: Args) -> Result<Value> {
    let mapped = self.mapped_site(site);
    let site = mapped.as_ref().unwrap_or(site);
    match &**clo {
      Closure::Defun(d) => self.apply_defun(site, Some(clo), &d.fqn, &d.def, &d.ctx, args),
      Closure::Lambda(lambda) => self.apply_lambda(site, lambda, args),
      Closure::Partial(p) => self.apply_partial(site, p, args),
      Closure::Native(n) => self.apply_native(site, clo, n, args),
      Closure::DefPact(d) => self.apply_defpact(site, d, args),
      Closure::CapToken(c) => self.apply_cap_token(site, c, args),
    }
  }

  /// Enforces and type-checks supplied arguments against their parameters,
  /// for a function at `span` called from `site`.
  fn check_args(&mut self, span: &Span, site: &Span, params: &[Arg], args: Args) -> Result<Vec<PactValue>> {
    let mut out = Vec::with_capacity(args.len());
    for (a, p) in args.into_iter().zip(params) {
      let pv = called_from(site, self.pact_value(span, a))?;
      if let Some(ty) = &p.ty {
        called_from(site, self.typecheck(span, &pv, ty))?;
      }
      out.push(pv);
    }
    Ok(out)
  }

  fn too_many_args<T>(&self, span: &Span, site: &Span) -> Result<T> {
    called_from(site, self.fail(span, EvalError::ClosureAppliedToTooManyArgs))
  }

  /// The compiled body `sel` of a definition.
  pub(crate) fn def_code(&mut self, span: &Span, def: &DefRef, sel: BodySel) -> Result<Rc<Code>> {
    match self.code.get(def, sel) {
      Some(code) => Ok(code),
      None => self.invariant(span, Invariant::InvalidBoundVariable("definition body".into())),
    }
  }

  /// Pushes a frame for `f` holding `params` and the `captured` values, and
  /// returns its first slot.
  pub(crate) fn push_frame_slots(
    &mut self,
    f: &Function,
    params: impl IntoIterator<Item = Value>,
    captured: &[Value],
  ) -> usize {
    let base = self.slots.len();
    self.slots.extend(params);
    self
      .slots
      .resize(base + f.frame_size as usize, Value::Pact(PactValue::Unit));
    for ((_, inner), v) in f.captures.iter().zip(captured) {
      self.slots[base + *inner as usize] = v.clone();
    }
    base
  }

  /// Applies the defun `def`, named `fqn`, whose closure is `clo` when
  /// there is one.
  fn apply_defun(
    &mut self,
    site: &Span,
    clo: Option<&Rc<Closure>>,
    fqn: &FullyQualifiedName,
    def: &DefRef,
    ctx: &Rc<Ctx>,
    args: Args,
  ) -> Result<Value> {
    self.apply_defun_with_code(site, clo, fqn, def, None, ctx, args)
  }

  #[expect(
    clippy::too_many_arguments,
    reason = "internal defun application helper with optional cached code"
  )]
  pub(crate) fn apply_defun_with_code(
    &mut self,
    site: &Span,
    clo: Option<&Rc<Closure>>,
    fqn: &FullyQualifiedName,
    def: &DefRef,
    cached_code: Option<Rc<Code>>,
    ctx: &Rc<Ctx>,
    args: Args,
  ) -> Result<Value> {
    let DefView::Defun(defun) = def.view() else {
      return self.invariant(&Span::default(), Invariant::ExpectedDefun(fqn.clone()));
    };
    let root = defun.body.root();
    let span = defun.body.span(root);
    let params: &[Arg] = match defun.body.expr(root) {
      Expr::Lam { args, .. } => args,
      Expr::Nullary(_) => &[],
      _ => return self.invariant(span, Invariant::MalformedDefun(fqn.clone())),
    };
    let (n, k) = (args.len(), params.len());
    if n == k {
      if k > 0 {
        self.charge_logged(span, site, GasArgs::ApplyLam(Some(fqn), n))?;
      }
      let pvs = self.check_args(span, site, params, args)?;
      if let Some(host) = self.host.clone()
        && let Some(res) = host.intercept_defun(self, fqn, &pvs, site)
      {
        return res.map(Value::Pact);
      }
      let code = match cached_code {
        Some(c) => c,
        None => self.def_code(span, def, BodySel::Main)?,
      };
      let base = self.push_frame_slots(&code.entry, pvs.iter().cloned().map(Value::Pact), &[]);
      let frame = StackFrame {
        name: fqn.clone(),
        args: pvs,
        kind: FrameKind::Defun,
        span: site.clone(),
      };
      let env = Env { base, ctx: ctx.clone() };
      let r = self.eval_in_frame(frame, defun.spec.ty.as_ref(), &code, code.entry.body, env, span);
      self.slots.truncate(base);
      return r.map(Value::Pact);
    }
    if n > k {
      return self.too_many_args(span, site);
    }
    if n == 0 {
      let clo = clo.cloned().unwrap_or_else(|| {
        Rc::new(Closure::Defun(DefunClosure {
          fqn: fqn.clone(),
          def: def.clone(),
          ctx: ctx.clone(),
        }))
      });
      return Ok(Value::Closure(clo));
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(Some(fqn), n))?;
    let pvs = self.check_args(span, site, params, args)?;
    let code = match cached_code {
      Some(c) => c,
      None => self.def_code(span, def, BodySel::Main)?,
    };
    Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
      frame: Some(fqn.clone()),
      code,
      function: FunctionRef::Entry,
      captured: Box::default(),
      applied: pvs.into_iter().map(Value::Pact).collect(),
      remaining: params[n..].to_vec(),
      ret: defun.spec.ty.clone(),
      ctx: ctx.clone(),
      span: span.clone(),
      site: site.clone(),
    }))))
  }

  fn apply_lambda(&mut self, site: &Span, lambda: &LambdaClosure, args: Args) -> Result<Value> {
    let function = lambda.code.lambda(lambda.function);
    let span = lambda.code.span(function.node);
    let (n, k) = (args.len(), function.params.len());
    if n > k {
      return self.too_many_args(span, site);
    }
    if n == k {
      if k > 0 {
        self.charge_logged(span, site, GasArgs::ApplyLam(None, n))?;
      }
      self.check_call_depth(span, site)?;
      let base = self.push_frame_slots(function, args, &lambda.captured);
      let env = Env {
        base,
        ctx: lambda.ctx.clone(),
      };
      self.lambda_depth = self.lambda_depth.saturating_add(1);
      let r = self.eval(&lambda.code, function.body, &env);
      self.lambda_depth = self.lambda_depth.saturating_sub(1);
      self.slots.truncate(base);
      return Ok(Value::Pact(called_from(site, self.pact_value(span, r?))?));
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(None, n))?;
    let pvs = self.check_args(span, site, &function.params, args)?;
    Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
      frame: None,
      code: lambda.code.clone(),
      function: FunctionRef::Lambda(lambda.function),
      captured: lambda.captured.clone(),
      applied: pvs.into_iter().map(Value::Pact).collect(),
      remaining: function.params[n..].to_vec(),
      ret: None,
      ctx: lambda.ctx.clone(),
      span: span.clone(),
      site: site.clone(),
    }))))
  }

  fn apply_partial(&mut self, site: &Span, p: &PartialClosure, args: Args) -> Result<Value> {
    let span = &p.span;
    self.charge_logged(span, site, GasArgs::ApplyLam(p.frame.as_ref(), args.len()))?;
    let n = args.len();
    let matched = n.min(p.remaining.len());
    let pvs = self.check_args(span, site, &p.remaining, args)?;
    if n > matched {
      return self.too_many_args(span, site);
    }
    let applied = p.applied.iter().cloned().chain(pvs.into_iter().map(Value::Pact));
    if matched < p.remaining.len() {
      return Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
        frame: p.frame.clone(),
        code: p.code.clone(),
        function: p.function,
        captured: p.captured.clone(),
        applied: applied.collect(),
        remaining: p.remaining[matched..].to_vec(),
        ret: p.ret.clone(),
        ctx: p.ctx.clone(),
        span: span.clone(),
        site: p.site.clone(),
      }))));
    }
    let f = p.code.function(p.function);
    let base = self.push_frame_slots(f, applied, &p.captured);
    let env = Env {
      base,
      ctx: p.ctx.clone(),
    };
    let r = if let Some(fqn) = &p.frame {
      // The reference records no arguments in this frame.
      let frame = StackFrame {
        name: fqn.clone(),
        args: Vec::new(),
        kind: FrameKind::Defun,
        span: p.site.clone(),
      };
      self.eval_in_frame(frame, p.ret.as_ref(), &p.code, f.body, env, span)
    } else {
      if let Err(e) = self.check_call_depth(span, site) {
        self.slots.truncate(base);
        return Err(e);
      }
      self.lambda_depth = self.lambda_depth.saturating_add(1);
      let r = self.eval(&p.code, f.body, &env);
      self.lambda_depth = self.lambda_depth.saturating_sub(1);
      r.and_then(|v| called_from(site, self.pact_value(span, v)))
    };
    self.slots.truncate(base);
    r.map(Value::Pact)
  }

  fn apply_native(&mut self, site: &Span, clo: &Rc<Closure>, n: &NativeClosure, args: Args) -> Result<Value> {
    let span = &n.span;
    let len = args.len();
    if len == n.arity {
      let mut all = n.args.clone();
      all.extend(args);
      return self.call_native_at(&n.native, all, &n.ctx, span, site);
    }
    if len > n.arity {
      return self.too_many_args(span, site);
    }
    if len == 0 && n.args.is_empty() {
      return Ok(Value::Closure(clo.clone()));
    }
    // Re-applying a partial native keeps only the newest arguments, as the
    // reference does.
    Ok(Value::Closure(Rc::new(Closure::Native(NativeClosure {
      native: match &n.native {
        NativeFn::Core(b) => NativeFn::Core(*b),
        NativeFn::Host(h) => NativeFn::Host(*h),
      },
      arity: n.arity - len,
      args,
      ctx: n.ctx.clone(),
      span: span.clone(),
    }))))
  }

  pub(crate) fn call_native(&mut self, native: &NativeFn, args: Args, ctx: &Rc<Ctx>, span: &Span) -> Result<Value> {
    self.call_native_at(native, args, ctx, span, span)
  }

  /// Calls a native at `span` from the call site `site`. A native applied
  /// where it was not written, by another native or as a value, logs its
  /// charges at the call site, as the REPL does; its errors stay at `span`.
  fn call_native_at(
    &mut self,
    native: &NativeFn,
    mut args: Args,
    ctx: &Rc<Ctx>,
    span: &Span,
    site: &Span,
  ) -> Result<Value> {
    match native {
      NativeFn::Core(b) => self.call_core(*b, &mut args, ctx, span, site),
      NativeFn::Host(h) => match self.host.clone() {
        Some(host) => host.call(self, *h, args.into_vec(), ctx, span),
        None => self.invariant(span, Invariant::InvalidBoundVariable("host native".into())),
      },
    }
  }

  pub(crate) fn call_core(
    &mut self,
    b: Builtin,
    args: &mut [Value],
    ctx: &Rc<Ctx>,
    span: &Span,
    site: &Span,
  ) -> Result<Value> {
    self.charge_logged(span, site, GasArgs::Native(b))?;
    let needs_log_site = site != span && (self.gas.log.is_some() || may_reenter(b));
    if needs_log_site {
      let outer = self.log_site.replace((span.clone(), site.clone()));
      let r = crate::natives::call(self, b, args, ctx, span);
      self.log_site = outer;
      r
    } else {
      let mut r = crate::natives::call(self, b, args, ctx, span);
      if let Err(ref mut err) = r
        && site != span
        && err.call_site.is_none()
        && err.span == *span
        && matches!(err.kind, ErrorKind::Eval(EvalError::GasExceeded { .. }))
      {
        err.call_site = Some(site.clone());
      }
      r
    }
  }

  fn apply_defpact(&mut self, site: &Span, d: &DefPactClosure, args: Args) -> Result<Value> {
    let span = &d.span;
    let DefView::Pact(p) = d.def.view() else {
      return self.invariant(span, Invariant::ExpectedDefPact(d.fqn.clone()));
    };
    if args.len() != p.args.len() {
      return self.too_many_args(span, site);
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(Some(&d.fqn), args.len()))?;
    let pvs = self.check_args(span, site, &p.args, args)?;
    self.init_defpact(span, site, d, pvs)
  }

  fn apply_cap_token(&mut self, site: &Span, c: &CapTokenClosure, args: Args) -> Result<Value> {
    let span = &c.span;
    let DefView::Cap(cap) = c.def.view() else {
      return self.invariant(span, Invariant::ExpectedDefCap(c.fqn.clone()));
    };
    if args.len() != cap.args.len() {
      return self.too_many_args(span, site);
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(Some(&c.fqn), args.len()))?;
    let pvs = self.check_args(span, site, &cap.args, args)?;
    Ok(Value::Pact(PactValue::CapToken(Arc::new(CapToken {
      name: c.fqn.clone(),
      args: pvs,
    }))))
  }

  // Frames.

  /// Pushes a frame, evaluates a function body in it, checks the result and
  /// pops. An error leaves the frame in place; whoever handles the error
  /// restores the stack.
  pub(crate) fn eval_in_frame(
    &mut self,
    frame: StackFrame,
    ret: Option<&Type>,
    code: &Rc<Code>,
    body: NodeId,
    mut env: Env,
    span: &Span,
  ) -> Result<PactValue> {
    let reentrant = !env.ctx.reentrant.is_empty()
      && env.ctx.reentrant.contains(&frame.name.module)
      && !self.flag(Flag::DisableReentrancyCheck);
    if self.env.allow_recursion && frame.kind == FrameKind::Defun {
      if self.total_call_depth() >= self.env.max_call_depth as usize {
        let site = frame.span;
        return called_from(
          &site,
          self.fail(
            span,
            EvalError::MaxCallDepthExceeded {
              limit: self.env.max_call_depth,
            },
          ),
        );
      }
    } else {
      let recursing = self
        .state
        .stack
        .iter()
        .any(|f| f.name.name == frame.name.name && f.name.module == frame.name.module);
      if recursing {
        let site = frame.span;
        return called_from(
          &site,
          self.fail(span, EvalError::RuntimeRecursionDetected(qualified(&frame.name))),
        );
      }
    }
    if let Some(c) = &self.coverage
      && let Some(def) = self.state.loaded.defs.get(&frame.name)
      && let Some(def_span) = def_span(def.view())
    {
      c.function(&frame.name, def_span);
    }
    self.state.stack.push(frame);
    if reentrant {
      env.ctx = env.ctx.narrowed(Purity::ReadOnly);
    }
    let v = self.eval(code, body, &env)?;
    match self.pop_frame(span, ret, v) {
      Ok(pv) => Ok(pv),
      Err(mut e) => {
        if e.call_site.is_none()
          && let Some(top) = self.state.stack.last()
        {
          e.call_site = Some(top.span.clone());
        }
        Err(e)
      },
    }
  }

  pub(crate) fn push_frame(&mut self, span: &Span, frame: StackFrame) -> Result<()> {
    let recursing = self
      .state
      .stack
      .iter()
      .any(|f| f.name.name == frame.name.name && f.name.module == frame.name.module);
    if recursing {
      return self.fail(span, EvalError::RuntimeRecursionDetected(qualified(&frame.name)));
    }
    if let Some(c) = &self.coverage
      && let Some(def) = self.state.loaded.defs.get(&frame.name)
      && let Some(def_span) = def_span(def.view())
    {
      c.function(&frame.name, def_span);
    }
    self.state.stack.push(frame);
    Ok(())
  }

  pub(crate) fn pop_frame(&mut self, span: &Span, ret: Option<&Type>, v: Value) -> Result<PactValue> {
    let pv = self.pact_value(span, v)?;
    if let Some(ty) = ret
      && !self.flag(Flag::DisableRuntimeRtc)
    {
      self.typecheck(span, &pv, ty)?;
    }
    self.state.stack.pop();
    Ok(pv)
  }

  /// The module of the innermost frame.
  pub(crate) fn calling_module(&self) -> Option<ModuleName> {
    self.state.stack.last().map(|f| f.name.module.clone())
  }

  // Modules.

  /// Merges a stored module's definitions and dependencies into the loaded
  /// map.
  pub(crate) fn merge_loaded(&mut self, stored: &Arc<StoredModule>) {
    self.merges.merge(&mut self.state.loaded.defs, stored);
    self.state.loaded.modules.insert(stored.name().clone(), stored.clone());
  }

  /// Reads a module from the database, charging for the load.
  pub(crate) fn read_stored_module(&mut self, span: &Span, name: &ModuleName) -> Result<Option<Arc<StoredModule>>> {
    match self.db.read_module(name) {
      Ok(Some((m, bytes))) => {
        self.charge(span, GasArgs::ModuleOp(ModuleOp::Load(bytes)))?;
        Ok(Some(m))
      },
      Ok(None) => Ok(None),
      Err(e) => self.fail(span, EvalError::from(e)),
    }
  }

  /// `lookupModuleData`: a module or interface, loaded into the transaction
  /// and charged for merging its definitions.
  pub(crate) fn lookup_module_data(&mut self, span: &Span, name: &ModuleName) -> Result<Option<Arc<StoredModule>>> {
    if let Some(m) = self.state.loaded.modules.get(name) {
      return Ok(Some(m.clone()));
    }
    let Some(m) = self.read_stored_module(span, name)? else {
      return Ok(None);
    };
    let loaded = self.state.loaded.defs.len() as u64;
    let new = (m.own_defs().len() + m.deps.len()) as u64;
    self.charge(span, GasArgs::ModuleOp(ModuleOp::MergeDeps(loaded, new)))?;
    self.merge_loaded(&m);
    Ok(Some(m))
  }

  /// `lookupModule`: like `lookup_module_data` without the merge charge,
  /// and only for modules.
  pub(crate) fn lookup_module(&mut self, span: &Span, name: &ModuleName) -> Result<Option<Arc<kda_pact_ir::Module>>> {
    let stored = match self.state.loaded.modules.get(name) {
      Some(m) => m.clone(),
      None => match self.read_stored_module(span, name)? {
        Some(m) => {
          if let ModuleData::Module(_) = m.module {
            self.merge_loaded(&m);
          }
          m
        },
        None => return Ok(None),
      },
    };
    match &stored.module {
      ModuleData::Module(m) => Ok(Some(m.clone())),
      ModuleData::Interface(_) => self.fail(span, EvalError::ExpectedModule(name.clone())),
    }
  }

  pub(crate) fn get_module(&mut self, span: &Span, name: &ModuleName) -> Result<Arc<kda_pact_ir::Module>> {
    match self.lookup_module(span, name)? {
      Some(m) => Ok(m),
      None => self.fail(span, EvalError::ModuleDoesNotExist(name.clone())),
    }
  }

  /// `getModuleMemberWithHash`: a member of the current version of a
  /// module.
  pub(crate) fn module_member(&mut self, span: &Span, qn: &QualifiedName) -> Result<(DefRef, FullyQualifiedName)> {
    let m = self.get_module(span, &qn.module)?;
    let fqn = FullyQualifiedName {
      module: qn.module.clone(),
      name: qn.name.clone(),
      hash: m.hash.clone(),
    };
    match m.defs.iter().position(|d| d.name() == &*qn.name) {
      Some(i) => Ok((DefRef::Module(m, i), fqn)),
      None => self.fail(span, EvalError::ModuleMemberDoesNotExist(fqn)),
    }
  }

  pub(crate) fn defcap(&self, span: &Span, fqn: &FullyQualifiedName) -> Result<DefRef> {
    match self.state.loaded.defs.get(fqn) {
      Some(d) if matches!(d.view(), DefView::Cap(_)) => Ok(d.clone()),
      Some(_) => self.invariant(span, Invariant::ExpectedDefCap(fqn.clone())),
      None => self.invariant(span, Invariant::UnboundFreeVariable(fqn.clone())),
    }
  }

  pub(crate) fn defun(&self, span: &Span, fqn: &FullyQualifiedName) -> Result<DefRef> {
    match self.state.loaded.defs.get(fqn) {
      Some(d) if matches!(d.view(), DefView::Defun(_)) => Ok(d.clone()),
      Some(_) => self.invariant(span, Invariant::ExpectedDefun(fqn.clone())),
      None => self.invariant(span, Invariant::UnboundFreeVariable(fqn.clone())),
    }
  }

  /// Applies a defun by reference from `site`, as natives and guards do.
  pub(crate) fn call_defun(
    &mut self,
    site: &Span,
    def: DefRef,
    fqn: FullyQualifiedName,
    ctx: &Rc<Ctx>,
    args: Args,
  ) -> Result<Value> {
    let clo = Rc::new(Closure::Defun(DefunClosure {
      fqn,
      def,
      ctx: ctx.clone(),
    }));
    self.apply(site, &clo, args)
  }

  // Forms.

  fn eval_form(&mut self, code: &Rc<Code>, span: &Span, form: &FormNode, env: &Env) -> Result<Value> {
    match form {
      FormNode::And(left, right) | FormNode::Or(left, right) => {
        let is_and = matches!(form, FormNode::And(..));
        let first = self.eval(code, *left, env)?;
        if self.expect_bool(span, &first)? != is_and {
          return Ok(first);
        }
        let second = self.eval(code, *right, env)?;
        self.expect_bool(span, &second)?;
        Ok(second)
      },
      FormNode::If(c, t, e) => {
        let v = self.eval(code, *c, env)?;
        let taken = self.expect_bool(span, &v)?;
        if let Some(cov) = &self.coverage {
          cov.branch(span, taken);
        }
        if taken {
          self.eval(code, *t, env)
        } else {
          self.eval(code, *e, env)
        }
      },
      FormNode::Enforce(cond, msg) => {
        let purity = if self.flag(Flag::DisablePact53) {
          Purity::SysOnly
        } else {
          Purity::ReadOnly
        };
        let env = Env {
          base: env.base,
          ctx: env.ctx.narrowed(purity),
        };
        let v = self.eval(code, *cond, &env)?;
        if self.expect_bool(span, &v)? {
          return Ok(v);
        }
        let m = self.eval(code, *msg, &env)?;
        self.enforce_error(span, m)
      },
      FormNode::Error(msg) => {
        let m = self.eval(code, *msg, env)?;
        self.enforce_error(span, m)
      },
      FormNode::Pure(e) => {
        let env = Env {
          base: env.base,
          ctx: env.ctx.narrowed(Purity::ReadOnly),
        };
        self.eval(code, *e, &env)
      },
      FormNode::Try(default, body) => {
        self.charge(span, GasArgs::Constant(self.gas.config().uncons_work))?;
        let saved = self.save();
        let inner = Env {
          base: env.base,
          ctx: env.ctx.narrowed(Purity::ReadOnly),
        };
        match self.eval(code, *body, &inner) {
          Err(e) if e.is_recoverable() => {
            self.restore(saved);
            self.eval(code, *default, env)
          },
          r => r,
        }
      },
      FormNode::EnforceOne { msg, conds } => self.eval_enforce_one(code, span, *msg, conds.as_deref(), env),
      FormNode::WithCapability(cap, body) => {
        if env.ctx.in_cap {
          return self.fail(span, EvalError::FormIllegalWithinDefcap("with-capability"));
        }
        let v = self.eval(code, *cap, env)?;
        let token = match &v {
          Value::Pact(PactValue::CapToken(t)) => t.clone(),
          Value::Pact(p) => return self.fail(span, EvalError::ExpectedCapToken(p.clone())),
          Value::Closure(_) => return self.fail(span, EvalError::ExpectedPactValue),
        };
        self.guard_module_call(span, &token.name.module)?;
        self.eval_cap(
          span,
          &env.ctx,
          &token,
          crate::caps::Pop::Invoke,
          true,
          crate::caps::After::Expr(code, *body, env),
        )
      },
      FormNode::CreateUserGuard(target) => self.eval_create_user_guard(code, span, target.as_ref(), env),
    }
  }

  fn enforce_error(&self, span: &Span, msg: Value) -> Result<Value> {
    match msg {
      Value::Pact(PactValue::String(ref t)) => self.fail_user(span, UserError::Enforce(t.clone())),
      Value::Pact(p) => self.fail(span, EvalError::ExpectedStringValue(p)),
      Value::Closure(_) => self.fail(span, EvalError::ExpectedPactValue),
    }
  }

  fn eval_enforce_one(
    &mut self,
    code: &Rc<Code>,
    span: &Span,
    msg: NodeId,
    conds: Option<&[NodeId]>,
    env: &Env,
  ) -> Result<Value> {
    let Some(items) = conds else {
      return self.fail(
        span,
        EvalError::NativeExecution {
          native: "enforce-one",
          message: "enforce-one: expected a list of conditions".into(),
        },
      );
    };
    if items.is_empty() {
      return Err(Box::new(PactError::new(
        ErrorKind::User(UserError::Enforce("internal CEnforceOne error".into())),
        Vec::new(),
        span.clone(),
      )));
    }
    self.charge(span, GasArgs::Constant(self.gas.config().uncons_work))?;
    let saved = self.save();
    let env = Env {
      base: env.base,
      ctx: env.ctx.narrowed(Purity::ReadOnly),
    };
    for c in items {
      match self.eval(code, *c, &env) {
        Ok(v) => {
          if self.expect_bool(span, &v)? {
            return Ok(v);
          }
        },
        Err(e) if e.is_recoverable() => {},
        Err(e) => return Err(e),
      }
      self.restore(saved.clone());
    }
    let m = self.eval(code, msg, &env)?;
    self.enforce_error(span, m)
  }

  fn eval_create_user_guard(
    &mut self,
    code: &Rc<Code>,
    span: &Span,
    target: Option<&(Box<FullyQualifiedName>, Box<[NodeId]>)>,
    env: &Env,
  ) -> Result<Value> {
    let Some((fqn, args)) = target else {
      return self.fail(
        span,
        EvalError::NativeExecution {
          native: "create-user-guard",
          message: "create-user-guard: expected function application of a top-level function".into(),
        },
      );
    };
    let mut pvs = Vec::with_capacity(args.len());
    for a in args {
      let v = self.eval(code, *a, env)?;
      pvs.push(self.pact_value(span, v)?);
    }
    match self.state.loaded.defs.get(fqn).map(DefRef::view) {
      Some(DefView::Defun(_)) => Ok(Value::Pact(PactValue::Guard(Arc::new(kda_pact_value::Guard::User(
        kda_pact_value::UserGuard {
          function: qualified(fqn),
          args: pvs,
        },
      ))))),
      Some(view) => {
        let kind = def_kind(view);
        self.fail(span, EvalError::UserGuardMustBeADefun(qualified(fqn), kind))
      },
      None => self.invariant(span, Invariant::UnboundFreeVariable((**fqn).clone())),
    }
  }

  pub(crate) fn save(&self) -> crate::state::Saved {
    crate::state::Saved {
      caps: self.state.caps.clone(),
      stack_len: self.state.stack.len(),
    }
  }

  pub(crate) fn restore(&mut self, saved: crate::state::Saved) {
    self.state.caps = saved.caps;
    self.state.stack.truncate(saved.stack_len);
  }
}

/// Marks an error raised in applying a function as reported, in the REPL,
/// at the call site.
pub(crate) fn called_from<T>(site: &Span, r: Result<T>) -> Result<T> {
  r.map_err(|mut e| {
    e.call_site = Some(site.clone());
    e
  })
}

/// A length as the reference's `Int`.
pub(crate) fn len_int(n: usize) -> i64 {
  i64::try_from(n).unwrap_or(i64::MAX)
}

/// A word as the reference's `Int`, which `fromIntegral` wraps.
pub(crate) fn word_int(n: u64) -> i64 {
  i64::from_ne_bytes(n.to_ne_bytes())
}

pub(crate) fn qualified(f: &FullyQualifiedName) -> QualifiedName {
  QualifiedName {
    name: f.name.clone(),
    module: f.module.clone(),
  }
}

fn def_span(v: DefView<'_>) -> Option<&Span> {
  match v {
    DefView::Defun(d) => Some(&d.span),
    DefView::Cap(d) => Some(&d.span),
    DefView::Pact(d) => Some(&d.span),
    DefView::Const(_) | DefView::Schema(_) | DefView::Table(_) | DefView::Signature => None,
  }
}

pub(crate) fn def_kind(v: DefView<'_>) -> kda_pact_ir::def::DefKind {
  use kda_pact_ir::def::DefKind as K;
  match v {
    DefView::Defun(_) | DefView::Signature => K::Defun,
    DefView::Const(_) => K::Const,
    DefView::Cap(_) => K::Cap,
    DefView::Schema(s) => K::Schema(s.schema.clone()),
    DefView::Table(_) => K::Table,
    DefView::Pact(_) => K::Pact,
  }
}

pub(crate) fn native_name(m: &Machine, n: &NativeFn) -> &'static str {
  match n {
    NativeFn::Core(b) => b.name(),
    NativeFn::Host(h) => m.host.as_ref().map_or("", |host| host.name(*h)),
  }
}

/// Whether builtin `b` can re-enter the evaluator (call a closure, user
/// function, guard predicate, capability manager, or dynamic code). Leaf
/// builtins never need `Machine::log_site` populated when the gas log is off.
const fn may_reenter(b: Builtin) -> bool {
  matches!(
    b,
    Builtin::Map
      | Builtin::Filter
      | Builtin::Zip
      | Builtin::Fold
      | Builtin::Bind
      | Builtin::Compose
      | Builtin::Cond
      | Builtin::FoldDb
      | Builtin::Select
      | Builtin::SelectWithFields
      | Builtin::WithDefaultRead
      | Builtin::WithRead
      | Builtin::AndQ
      | Builtin::OrQ
      | Builtin::Where
      | Builtin::NotQ
      | Builtin::EnforceGuard
      | Builtin::EnforceKeyset
      | Builtin::InstallCapability
      | Builtin::RequireCapability
      | Builtin::ComposeCapability
      | Builtin::StaticRedeploy
  )
}

/// A builtin by its source name, as keyset predicates name them; overloads
/// have no source name of their own.
pub(crate) fn builtin_by_name(name: &str, flags: crate::env::Flags) -> Option<Builtin> {
  use Builtin as B;
  Builtin::ALL.iter().copied().find(|b| {
    b.name() == name
      && !matches!(
        b,
        B::RoundPrec
          | B::CeilingPrec
          | B::FloorPrec
          | B::SortObject
          | B::StrToIntBase
          | B::EnumerateStepN
          | B::ReadMsgDefault
          | B::YieldToChain
          | B::SelectWithFields
          | B::DefineKeysetData
          | B::ReadWithFields
      )
      && !(flags.has(Flag::DisablePact51) && matches!(b, B::HashPoseidon | B::HashKeccak256))
  })
}

#[cfg(test)]
mod tests {
  use std::cell::Cell;
  use std::rc::Rc;

  use kda_pact_db::{MemoryDb, WriteSemantics};
  use kda_pact_ir::{HostNativeId, Locations, Span};
  use kda_pact_value::{Hash, PactValue};

  use super::Machine;
  use crate::compile::CodeCache;
  use crate::env::TxEnv;
  use crate::error::Result;
  use crate::host::HostNatives;
  use crate::state::{MergeMemo, State};
  use crate::value::{Ctx, Value};

  #[test]
  fn recursive_code_cache_prunes_with_zero_rc_leak() {
    let mut env = TxEnv::new(Hash(Vec::new().into()));
    env.allow_recursion = true;
    let mut m = Machine::new(Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)), env);

    // Evaluate both self-recursive and mutually recursive modules so
    // `Code.resolved` caches recursive call sites.
    let src = r"(module math g
      (defcap g () true)
      (defun fact:integer (n:integer)
        (if (<= n 1) 1 (* n (fact (- n 1))))))
    (module parity g
      (defcap g () true)
      (defun is-even:bool (n:integer)
        (if (= n 0) true (is-odd (- n 1))))
      (defun is-odd:bool (n:integer)
        (if (= n 0) false (is-even (- n 1)))))
    (math.fact 6)
    (parity.is-even 6)";
    if let Err(e) = m.run_program(src) {
      panic!("recursive program failed: {e}");
    }

    let weaks = m.code.weak_codes();
    assert!(!weaks.is_empty(), "expected compiled recursive bodies in CodeCache");
    for w in &weaks {
      // Only CodeCache should hold a strong Rc<Code>; Resolved.defs must use Weak<Code>.
      assert_eq!(
        w.strong_count(),
        1,
        "unexpected strong reference cycle on cached recursive Code"
      );
    }

    // Release external references to the modules (DB, loaded state, merge memo)
    // and prune CodeCache. Clearing `Code.resolved` before `retain` must allow
    // every cached `Rc<Code>` to drop cleanly.
    m.db = Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line));
    m.state = State::default();
    m.merges = MergeMemo::default();
    m.code.prune();

    for w in &weaks {
      assert_eq!(w.strong_count(), 0, "Rc<Code> leaked after CodeCache::prune()");
      assert!(w.upgrade().is_none(), "Weak<Code> should not upgrade after prune");
    }
  }

  #[test]
  fn mid_execution_eviction_exercises_weak_upgrade_none_fallback_live() {
    struct EvictHost {
      evicted: Cell<bool>,
      observed_expired: Cell<bool>,
    }

    impl HostNatives for EvictHost {
      fn lookup(&self, name: &str) -> Option<HostNativeId> {
        (name == "evict-cache").then_some(HostNativeId(0))
      }

      fn name(&self, _id: HostNativeId) -> &'static str {
        "evict-cache"
      }

      fn arity(&self, _id: HostNativeId) -> usize {
        0
      }

      fn call(
        &self,
        m: &mut Machine,
        _id: HostNativeId,
        _args: Vec<Value>,
        _ctx: &Rc<Ctx>,
        _span: &Span,
      ) -> Result<Value> {
        let weaks = m.code.weak_codes();
        // Evict all cached compiled bodies while the top-level lambda's `Code`
        // (not in CodeCache) still holds a `Weak<Code>` to `m.inc` in its
        // `resolved` slot.
        m.code = CodeCache::default();
        self.evicted.set(true);
        // `m.inc` is not currently executing on the stack, so its Weak<Code>
        // must have expired (`upgrade() == None`).
        if weaks.iter().any(|w| w.upgrade().is_none()) {
          self.observed_expired.set(true);
        }
        Ok(Value::Pact(PactValue::Bool(true)))
      }
    }

    let mut env = TxEnv::new(Hash(Vec::new().into()));
    env.allow_recursion = true;
    let mut m = Machine::new(Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)), env);
    let host = Rc::new(EvictHost {
      evicted: Cell::new(false),
      observed_expired: Cell::new(false),
    });
    m.set_host(host.clone());

    // The top-level lambda calls `m.inc` through the exact same `TopLevel`
    // call-site slot twice: once before `evict-cache` (populating the cached
    // `Weak<Code>`) and once after `evict-cache` (hitting `Weak::upgrade() == None`
    // and recompiling `m.inc` live).
    let src = r"(module m g
      (defcap g () true)
      (defun inc:integer (x:integer) (+ x 1)))
    (let ((go (lambda (f n acc)
                (if (= n 0)
                  acc
                  (let ((v (m.inc acc)))
                    (if (= n 2) (evict-cache) true)
                    (f f (- n 1) v))))))
      (go go 3 0))";
    let res = match m.run_program(src) {
      Ok(v) => v,
      Err(e) => panic!("mid-execution eviction program failed: {e}"),
    };
    assert!(host.evicted.get(), "host eviction hook did not run");
    assert!(
      host.observed_expired.get(),
      "expected callee Weak<Code> to expire before re-invocation"
    );
    match res.into_iter().last() {
      Some(crate::interpret::CompileValue::Value(v)) => assert_eq!(v.to_string(), "3"),
      other => panic!("expected final value 3, got {other:?}"),
    }
  }
}

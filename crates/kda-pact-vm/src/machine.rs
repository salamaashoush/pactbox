//! The evaluator: terms, application, frames, and module lookup.
//!
//! Evaluation is a recursive walk over the IR. Pact forbids recursion, so
//! depth is bounded by the program's nesting and its call chain, and the
//! walk grows its native stack on demand (`stacker`) instead of keeping its
//! own frame stack.

use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{DefRef, DefView, PactDb, StoredModule};
use kda_pact_ir::{Arg, Builtin, Expr, ExprId, Form, Literal, ModuleData, Name, NameKind, Span};
use kda_pact_value::{
  CapToken, FullyQualifiedName, ModRef, ModuleName, Object, PactValue, QualifiedName, TableName, TableValue, Type,
};

use crate::coverage::Coverage;
use crate::env::{Flag, TxEnv};
use crate::error::{Callee, ErrorKind, EvalError, Invariant, PactError, Result, UserError};
use crate::gas::{self, Concat, GasArgs, GasLogEntry, GasMeter, ModuleOp};
use crate::host::HostNatives;
use crate::sizeof::Sizer;
use crate::state::{FrameKind, StackFrame, State};
use crate::value::{
  BodySel, CapTokenClosure, Closure, Code, Ctx, DefPactClosure, DefunClosure, LambdaClosure, Locals, NativeClosure,
  NativeFn, PartialClosure, Purity, Value,
};

/// Below this much remaining native stack, evaluation continues on a new
/// segment.
const STACK_RED_ZONE: usize = 128 * 1024;
const STACK_SEGMENT: usize = 4 * 1024 * 1024;

const WARNING_LIMIT: usize = 100;

/// The locals and context an expression is evaluated in.
#[derive(Clone, Debug)]
pub struct Env {
  pub locals: Locals,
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
    }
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
      Value::Closure(c) => self.apply(site, c, args),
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
    let env = Env {
      locals: Locals::default(),
      ctx: Ctx::top(Purity::Impure, None),
    };
    self.eval_cap(
      span,
      &env,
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

  pub(crate) fn charge(&mut self, span: &Span, args: GasArgs<'_>) -> Result<()> {
    self.charge_logged(span, span, args)
  }

  /// Charges `args`, failing at `span` past the limit, and logs the charge
  /// at `site`: an application's charge fails where the function is but is
  /// logged where it is called from.
  pub(crate) fn charge_logged(&mut self, span: &Span, site: &Span, args: GasArgs<'_>) -> Result<()> {
    if !self.gas.active() {
      return Ok(());
    }
    let cost = args.cost(self.gas.model);
    let mapped = self.mapped_site(site);
    let site = mapped.as_ref().unwrap_or(site);
    if let Some(log) = &mut self.gas.log {
      log.push(GasLogEntry {
        args: args.show(self.env.code_sizes),
        span: site.clone(),
        milligas: cost,
      });
    }
    let Err(e) = self.gas.charge(cost) else {
      return Ok(());
    };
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
  fn mapped_site(&self, span: &Span) -> Option<Span> {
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

  pub(crate) fn eval(&mut self, code: &Code, id: ExprId, env: &Env) -> Result<Value> {
    stacker::maybe_grow(STACK_RED_ZONE, STACK_SEGMENT, || self.eval_expr(code, id, env))
  }

  fn eval_expr(&mut self, code: &Code, id: ExprId, env: &Env) -> Result<Value> {
    let body = code.body();
    let span = body.span(id);
    if let Some(c) = &self.coverage {
      c.expr(span);
    }
    match body.expr(id) {
      Expr::Var(name) => self.eval_var(name, env, span),
      Expr::Const(l) => Ok(Value::Pact(literal(l))),
      Expr::Value(v) => Ok(Value::Pact(v.clone())),
      Expr::Lam { .. } | Expr::Nullary(_) => Ok(Value::Closure(Rc::new(Closure::Lambda(LambdaClosure {
        code: code.clone(),
        lam: id,
        locals: env.locals.clone(),
        ctx: env.ctx.clone(),
      })))),
      Expr::Let { arg, value, body: rest } => {
        let v = self.eval(code, *value, env)?;
        if let (Value::Pact(pv), Some(ty)) = (&v, &arg.ty) {
          self.typecheck(span, pv, ty)?;
        }
        let inner = Env {
          locals: env.locals.push(v),
          ctx: env.ctx.clone(),
        };
        self.eval(code, *rest, &inner)
      },
      Expr::App { func, args } => self.eval_app(code, span, *func, args, env),
      Expr::Sequence(a, b) => {
        let v = self.eval(code, *a, env)?;
        self.enforce_saturated(span, &v)?;
        self.eval(code, *b, env)
      },
      Expr::Form(f) => self.eval_form(code, span, f, env),
      Expr::Builtin(b) => Ok(self.native_closure(NativeFn::Core(*b), env, span)),
      Expr::HostNative(h) => Ok(self.native_closure(NativeFn::Host(*h), env, span)),
      Expr::List(items) => {
        self.charge_with(span, || GasArgs::Concat(Concat::List(len_int(items.len()))))?;
        let mut out = Vec::with_capacity(items.len());
        for item in items {
          let v = self.eval(code, *item, env)?;
          out.push(self.pact_value(span, v)?);
        }
        Ok(Value::Pact(PactValue::List(out.into())))
      },
      Expr::Object(fields) => {
        self.charge_with(span, || GasArgs::Concat(Concat::Object(len_int(fields.len()))))?;
        let mut out = Vec::with_capacity(fields.len());
        for (f, e) in fields {
          let v = self.eval(code, *e, env)?;
          out.push((f.clone(), self.pact_value(span, v)?));
        }
        Ok(Value::Pact(PactValue::Object(Arc::new(Object::from_fields(out)))))
      },
    }
  }

  pub(crate) fn native_closure(&self, native: NativeFn, env: &Env, span: &Span) -> Value {
    let arity = match &native {
      NativeFn::Core(b) => b.arity(),
      NativeFn::Host(h) => self.host.as_ref().map_or(0, |host| host.arity(*h)),
    };
    Value::Closure(Rc::new(Closure::Native(NativeClosure {
      native,
      arity,
      args: Vec::new(),
      ctx: env.ctx.clone(),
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
            expected: p.remaining.len() + p.applied,
            actual: p.applied,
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

  fn eval_var(&mut self, name: &Name, env: &Env, span: &Span) -> Result<Value> {
    match &name.kind {
      NameKind::Bound(i) => match env.locals.get(*i) {
        Some(v) => Ok(v.clone()),
        None => self.invariant(span, Invariant::InvalidBoundVariable(name.text.clone())),
      },
      NameKind::TopLevel(module, hash) => {
        let fqn = FullyQualifiedName {
          module: module.clone(),
          name: name.text.clone(),
          hash: hash.clone(),
        };
        self.top_level_value(fqn, env, span)
      },
      NameKind::ModRef(module, ifs) => Ok(Value::Pact(PactValue::ModRef(Arc::new(ModRef {
        module: module.clone(),
        implements: ifs.iter().cloned().collect(),
      })))),
      NameKind::Dynamic { member, index } => {
        let Some(local) = env.locals.get(*index) else {
          return self.invariant(span, Invariant::InvalidBoundVariable(name.text.clone()));
        };
        let Value::Pact(PactValue::ModRef(mr)) = local else {
          return self.fail(span, EvalError::DynNameIsNotModRef(name.text.clone()));
        };
        let module = mr.module.clone();
        let hash = self.get_module(span, &module)?.hash.clone();
        // The reference evaluates the resolved member as a new variable
        // at the same span, so coverage counts the expression twice.
        if let Some(c) = &self.coverage {
          c.expr(span);
        }
        let mut env = env.clone();
        if let Some(caller) = self.calling_module() {
          env.ctx = env.ctx.with(|c| {
            c.reentrant.insert(caller);
          });
        }
        let fqn = FullyQualifiedName {
          module,
          name: member.clone(),
          hash,
        };
        self.top_level_value(fqn, &env, span)
      },
    }
  }

  fn top_level_value(&mut self, fqn: FullyQualifiedName, env: &Env, span: &Span) -> Result<Value> {
    let Some(def) = self.state.loaded.defs.get(&fqn).cloned() else {
      return self.invariant(span, Invariant::UnboundFreeVariable(fqn));
    };
    let closure = match def.view() {
      DefView::Defun(_) => Closure::Defun(DefunClosure {
        fqn,
        def,
        ctx: env.ctx.clone(),
      }),
      DefView::Const(c) => {
        return match &c.value {
          kda_pact_ir::ConstValue::Value(v) => Ok(Value::Pact(v.clone())),
          kda_pact_ir::ConstValue::Term(_) => self.invariant(span, Invariant::DefConstNotEvaluated(fqn)),
        };
      },
      DefView::Pact(_) => Closure::DefPact(DefPactClosure {
        fqn,
        def,
        ctx: env.ctx.clone(),
        span: span.clone(),
      }),
      DefView::Table(t) => {
        return Ok(Value::Pact(PactValue::Table(Arc::new(TableValue {
          name: TableName {
            name: t.name.clone(),
            module: fqn.module.clone(),
          },
          hash: fqn.hash,
          schema: t.schema.clone(),
        }))));
      },
      DefView::Cap(_) => Closure::CapToken(CapTokenClosure {
        fqn,
        def,
        span: span.clone(),
      }),
      DefView::Schema(s) => {
        let kind = kda_pact_ir::def::DefKind::Schema(s.schema.clone());
        return self.invariant(span, Invariant::InvalidDefKind(kind, "in var position"));
      },
      DefView::Signature => return self.invariant(span, Invariant::UnboundFreeVariable(fqn)),
    };
    Ok(Value::Closure(Rc::new(closure)))
  }

  fn eval_app(&mut self, code: &Code, span: &Span, func: ExprId, args: &[ExprId], env: &Env) -> Result<Value> {
    let f = self.eval(code, func, env)?;
    let clo = match f {
      Value::Closure(c) if c.is_partial() => return self.fail(span, EvalError::CannotApplyPartialClosure),
      Value::Closure(c) => c,
      Value::Pact(_) => return self.fail(span, EvalError::CannotApplyValueToNonClosure),
    };
    let mut vals = Vec::with_capacity(args.len());
    for a in args {
      vals.push(self.eval(code, *a, env)?);
    }
    self.apply(span, &clo, vals)
  }

  // Application.

  /// Applies a closure from the call site `site`. Errors of the application
  /// itself report where the function is, as the chain does; its stack
  /// frame and its charge in the gas log report the call site.
  pub(crate) fn apply(&mut self, site: &Span, clo: &Rc<Closure>, args: Vec<Value>) -> Result<Value> {
    let mapped = self.mapped_site(site);
    let site = mapped.as_ref().unwrap_or(site);
    match &**clo {
      Closure::Defun(d) => self.apply_defun(site, clo, d, args),
      Closure::Lambda(l) => self.apply_lambda(site, l, args),
      Closure::Partial(p) => self.apply_partial(site, p, args),
      Closure::Native(n) => self.apply_native(site, clo, n, args),
      Closure::DefPact(d) => self.apply_defpact(site, d, args),
      Closure::CapToken(c) => self.apply_cap_token(site, c, args),
    }
  }

  /// Enforces and type-checks supplied arguments against their parameters,
  /// for a function at `span` called from `site`.
  fn check_args(&mut self, span: &Span, site: &Span, params: &[Arg], args: Vec<Value>) -> Result<Vec<PactValue>> {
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

  fn apply_defun(&mut self, site: &Span, clo: &Rc<Closure>, d: &DefunClosure, args: Vec<Value>) -> Result<Value> {
    let DefView::Defun(defun) = d.def.view() else {
      return self.invariant(&Span::default(), Invariant::ExpectedDefun(d.fqn.clone()));
    };
    let root = defun.body.root();
    let span = defun.body.span(root);
    let (params, inner): (&[Arg], ExprId) = match defun.body.expr(root) {
      Expr::Lam { args, body } => (args, *body),
      Expr::Nullary(b) => (&[], *b),
      _ => return self.invariant(span, Invariant::MalformedDefun(d.fqn.clone())),
    };
    let (n, k) = (args.len(), params.len());
    let code = Code::Def(d.def.clone(), BodySel::Main);
    if n == k {
      if k > 0 {
        self.charge_logged(span, site, GasArgs::ApplyLam(Some(&d.fqn), n))?;
      }
      let pvs = self.check_args(span, site, params, args)?;
      let locals = Locals::default().extend(pvs.iter().cloned().map(Value::Pact));
      let frame = StackFrame {
        name: d.fqn.clone(),
        args: pvs,
        kind: FrameKind::Defun,
        span: site.clone(),
      };
      let env = Env {
        locals,
        ctx: d.ctx.clone(),
      };
      return self
        .eval_in_frame(frame, defun.spec.ty.as_ref(), &code, inner, env, span)
        .map(Value::Pact);
    }
    if n > k {
      return self.too_many_args(span, site);
    }
    if n == 0 {
      return Ok(Value::Closure(clo.clone()));
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(Some(&d.fqn), n))?;
    let pvs = self.check_args(span, site, params, args)?;
    Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
      frame: Some(d.fqn.clone()),
      code,
      body: inner,
      remaining: params[n..].to_vec(),
      applied: n,
      ret: defun.spec.ty.clone(),
      locals: Locals::default().extend(pvs.into_iter().map(Value::Pact)),
      ctx: d.ctx.clone(),
      span: span.clone(),
      site: site.clone(),
    }))))
  }

  fn apply_lambda(&mut self, site: &Span, l: &LambdaClosure, args: Vec<Value>) -> Result<Value> {
    let body = l.code.body();
    let span = body.span(l.lam);
    let (params, inner): (&[Arg], ExprId) = match body.expr(l.lam) {
      Expr::Lam { args, body } => (args, *body),
      Expr::Nullary(b) => (&[], *b),
      _ => return self.invariant(span, Invariant::InvalidBoundVariable("lambda".into())),
    };
    let (n, k) = (args.len(), params.len());
    if n > k {
      return self.too_many_args(span, site);
    }
    if n == k {
      if k > 0 {
        self.charge_logged(span, site, GasArgs::ApplyLam(None, n))?;
      }
      let env = Env {
        locals: l.locals.extend(args),
        ctx: l.ctx.clone(),
      };
      let v = self.eval(&l.code, inner, &env)?;
      return Ok(Value::Pact(called_from(site, self.pact_value(span, v))?));
    }
    self.charge_logged(span, site, GasArgs::ApplyLam(None, n))?;
    let pvs = self.check_args(span, site, params, args)?;
    Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
      frame: None,
      code: l.code.clone(),
      body: inner,
      remaining: params[n..].to_vec(),
      applied: n,
      ret: None,
      locals: l.locals.extend(pvs.into_iter().map(Value::Pact)),
      ctx: l.ctx.clone(),
      span: span.clone(),
      site: site.clone(),
    }))))
  }

  fn apply_partial(&mut self, site: &Span, p: &PartialClosure, args: Vec<Value>) -> Result<Value> {
    let span = &p.span;
    self.charge_logged(span, site, GasArgs::ApplyLam(p.frame.as_ref(), args.len()))?;
    let n = args.len();
    let matched = n.min(p.remaining.len());
    let mut args = args;
    let extra = args.split_off(matched);
    let pvs = self.check_args(span, site, &p.remaining, args)?;
    if !extra.is_empty() {
      return self.too_many_args(span, site);
    }
    let locals = p.locals.extend(pvs.into_iter().map(Value::Pact));
    if matched < p.remaining.len() {
      return Ok(Value::Closure(Rc::new(Closure::Partial(PartialClosure {
        frame: p.frame.clone(),
        code: p.code.clone(),
        body: p.body,
        remaining: p.remaining[matched..].to_vec(),
        applied: p.applied + matched,
        ret: p.ret.clone(),
        locals,
        ctx: p.ctx.clone(),
        span: span.clone(),
        site: p.site.clone(),
      }))));
    }
    let env = Env {
      locals,
      ctx: p.ctx.clone(),
    };
    if let Some(fqn) = &p.frame {
      // The reference records no arguments in this frame.
      let frame = StackFrame {
        name: fqn.clone(),
        args: Vec::new(),
        kind: FrameKind::Defun,
        span: p.site.clone(),
      };
      return self
        .eval_in_frame(frame, p.ret.as_ref(), &p.code, p.body, env, span)
        .map(Value::Pact);
    }
    let v = self.eval(&p.code, p.body, &env)?;
    Ok(Value::Pact(called_from(site, self.pact_value(span, v))?))
  }

  fn apply_native(&mut self, site: &Span, clo: &Rc<Closure>, n: &NativeClosure, args: Vec<Value>) -> Result<Value> {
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

  pub(crate) fn call_native(
    &mut self,
    native: &NativeFn,
    args: Vec<Value>,
    ctx: &Rc<Ctx>,
    span: &Span,
  ) -> Result<Value> {
    self.call_native_at(native, args, ctx, span, span)
  }

  /// Calls a native at `span` from the call site `site`. A native applied
  /// where it was not written, by another native or as a value, logs its
  /// charges at the call site, as the REPL does; its errors stay at `span`.
  fn call_native_at(
    &mut self,
    native: &NativeFn,
    args: Vec<Value>,
    ctx: &Rc<Ctx>,
    span: &Span,
    site: &Span,
  ) -> Result<Value> {
    match native {
      NativeFn::Core(b) => {
        self.charge_logged(span, site, GasArgs::Native(*b))?;
        let outer = std::mem::replace(
          &mut self.log_site,
          (site != span).then_some((span.clone(), site.clone())),
        );
        let r = crate::natives::call(self, *b, &args, ctx, span);
        self.log_site = outer;
        r
      },
      NativeFn::Host(h) => match self.host.clone() {
        Some(host) => host.call(self, *h, args, ctx, span),
        None => self.invariant(span, Invariant::InvalidBoundVariable("host native".into())),
      },
    }
  }

  fn apply_defpact(&mut self, site: &Span, d: &DefPactClosure, args: Vec<Value>) -> Result<Value> {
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

  fn apply_cap_token(&mut self, site: &Span, c: &CapTokenClosure, args: Vec<Value>) -> Result<Value> {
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
    code: &Code,
    body: ExprId,
    mut env: Env,
    span: &Span,
  ) -> Result<PactValue> {
    let module = frame.name.module.clone();
    let site = frame.span.clone();
    called_from(&site, self.push_frame(span, frame))?;
    if env.ctx.reentrant.contains(&module) && !self.flag(Flag::DisableReentrancyCheck) {
      env.ctx = env.ctx.narrowed(Purity::ReadOnly);
    }
    let v = self.eval(code, body, &env)?;
    called_from(&site, self.pop_frame(span, ret, v))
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
    let name = stored.name().clone();
    let hash = stored.hash().clone();
    for (fqn, d) in &stored.deps {
      self.state.loaded.defs.insert(fqn.clone(), d.clone());
    }
    for (n, d) in stored.own_defs() {
      let fqn = FullyQualifiedName {
        module: name.clone(),
        name: n,
        hash: hash.clone(),
      };
      self.state.loaded.defs.insert(fqn, d);
    }
    self.state.loaded.modules.insert(name, stored.clone());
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
    args: Vec<Value>,
  ) -> Result<Value> {
    let clo = Rc::new(Closure::Defun(DefunClosure {
      fqn,
      def,
      ctx: ctx.clone(),
    }));
    self.apply(site, &clo, args)
  }

  // Forms.

  fn eval_form(&mut self, code: &Code, span: &Span, form: &Form, env: &Env) -> Result<Value> {
    match form {
      Form::And(left, right) | Form::Or(left, right) => {
        let is_and = matches!(form, Form::And(..));
        let first = self.eval(code, *left, env)?;
        if self.expect_bool(span, &first)? != is_and {
          return Ok(first);
        }
        let second = self.eval(code, *right, env)?;
        self.expect_bool(span, &second)?;
        Ok(second)
      },
      Form::If(c, t, e) => {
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
      Form::Enforce(cond, msg) => {
        let purity = if self.flag(Flag::DisablePact53) {
          Purity::SysOnly
        } else {
          Purity::ReadOnly
        };
        let env = Env {
          locals: env.locals.clone(),
          ctx: env.ctx.narrowed(purity),
        };
        let v = self.eval(code, *cond, &env)?;
        if self.expect_bool(span, &v)? {
          return Ok(v);
        }
        let m = self.eval(code, *msg, &env)?;
        self.enforce_error(span, m)
      },
      Form::Error(msg) => {
        let m = self.eval(code, *msg, env)?;
        self.enforce_error(span, m)
      },
      Form::Pure(e) => {
        let env = Env {
          locals: env.locals.clone(),
          ctx: env.ctx.narrowed(Purity::ReadOnly),
        };
        self.eval(code, *e, &env)
      },
      Form::Try(default, body) => {
        self.charge(span, GasArgs::Constant(self.gas.config().uncons_work))?;
        let saved = self.save();
        let inner = Env {
          locals: env.locals.clone(),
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
      Form::EnforceOne(msg, conds) => self.eval_enforce_one(code, span, *msg, *conds, env),
      Form::WithCapability(cap, body) => {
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
          env,
          &token,
          crate::caps::Pop::Invoke,
          true,
          crate::caps::After::Expr(code, *body, env),
        )
      },
      Form::CreateUserGuard(app) => self.eval_create_user_guard(code, span, *app, env),
    }
  }

  fn enforce_error(&self, span: &Span, msg: Value) -> Result<Value> {
    match msg {
      Value::Pact(PactValue::String(ref t)) => self.fail_user(span, UserError::Enforce(t.clone())),
      Value::Pact(p) => self.fail(span, EvalError::ExpectedStringValue(p)),
      Value::Closure(_) => self.fail(span, EvalError::ExpectedPactValue),
    }
  }

  fn eval_enforce_one(&mut self, code: &Code, span: &Span, msg: ExprId, conds: ExprId, env: &Env) -> Result<Value> {
    let Expr::List(items) = code.body().expr(conds) else {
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
      locals: env.locals.clone(),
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

  fn eval_create_user_guard(&mut self, code: &Code, span: &Span, app: ExprId, env: &Env) -> Result<Value> {
    let body = code.body();
    let target = match body.expr(app) {
      Expr::App { func, args } => match body.expr(*func) {
        Expr::Var(Name {
          text,
          kind: NameKind::TopLevel(m, h),
        }) => Some((
          FullyQualifiedName {
            module: m.clone(),
            name: text.clone(),
            hash: h.clone(),
          },
          args,
        )),
        _ => None,
      },
      _ => None,
    };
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
    match self.state.loaded.defs.get(&fqn).map(DefRef::view) {
      Some(DefView::Defun(_)) => Ok(Value::Pact(PactValue::Guard(Arc::new(kda_pact_value::Guard::User(
        kda_pact_value::UserGuard {
          function: qualified(&fqn),
          args: pvs,
        },
      ))))),
      Some(view) => {
        let kind = def_kind(view);
        self.fail(span, EvalError::UserGuardMustBeADefun(qualified(&fqn), kind))
      },
      None => self.invariant(span, Invariant::UnboundFreeVariable(fqn)),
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
fn called_from<T>(site: &Span, r: Result<T>) -> Result<T> {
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

pub(crate) fn literal(l: &Literal) -> PactValue {
  match l {
    Literal::String(s) => PactValue::String(s.clone()),
    Literal::Integer(i) => PactValue::Integer(i.clone()),
    Literal::Decimal(d) => PactValue::Decimal(d.clone()),
    Literal::Unit => PactValue::Unit,
    Literal::Bool(b) => PactValue::Bool(*b),
  }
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

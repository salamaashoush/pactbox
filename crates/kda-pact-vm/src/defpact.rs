//! Defpacts: starting, stepping, resuming, nesting, and cross-chain yields.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{
  DefPactContinuation, DefPactExec, DefPactState, DefRef, DefView, NestedDefPactExec, Provenance, Yield,
};
use kda_pact_ir::{Span, Step};
use kda_pact_value::{DefPactId, FullyQualifiedName, Object, PactValue};

use crate::error::{EvalError, Invariant, Result, StepInfo};
use crate::machine::{Env, Machine, called_from, qualified};
use crate::state::{DefPactStep, FrameKind, PactEvent, StackFrame};
use crate::value::{BodySel, Ctx, DefPactClosure, Value};

fn info(req: &DefPactStep) -> StepInfo {
  StepInfo {
    id: req.id.clone(),
    step: req.step,
    rollback: req.rollback,
  }
}

impl Machine {
  /// `initPact`: a defpact applied to its arguments starts at step 0, or
  /// runs as a nested defpact inside a running step.
  /// Starts the defpact `d` applied at `site`, which its stack frame
  /// reports; errors report `span`.
  pub(crate) fn init_defpact(
    &mut self,
    span: &Span,
    site: &Span,
    d: &DefPactClosure,
    args: Vec<PactValue>,
  ) -> Result<Value> {
    let cont = DefPactContinuation {
      name: qualified(&d.fqn),
      args,
    };
    match &d.ctx.defpact_step {
      None => {
        let step = DefPactStep {
          step: 0,
          rollback: false,
          id: DefPactId(kda_pact_crypto::encode_base64url(&self.env.hash.0).into()),
          resume: None,
        };
        let ctx = d.ctx.with(|c| c.defpact_step = Some(Rc::new(step)));
        self.apply_pact(span, site, cont, &ctx, BTreeMap::new())
      },
      Some(parent) => {
        let id = nested_pact_id(&parent.id, &cont);
        let step = DefPactStep {
          step: parent.step,
          rollback: parent.rollback,
          id,
          resume: None,
        };
        self.apply_nested_pact(span, site, &cont, step, &d.ctx)
      },
    }
  }

  /// The defpact's definition at its current version and the requested
  /// step: the definition and the body to run, the definition's name, its
  /// step count, and whether the step has a rollback. A step the request cannot run fails
  /// only once [`select_step`](Self::select_step) is called, after the
  /// checks the reference makes first.
  fn defpact_step(
    &mut self,
    span: &Span,
    cont: &DefPactContinuation,
    req: &DefPactStep,
    count_for_error: Option<u32>,
  ) -> Result<(DefRef, BodySel, FullyQualifiedName, u32, bool)> {
    let (def, fqn) = self.module_member(span, &cont.name)?;
    let DefView::Pact(pact) = def.view() else {
      return self.invariant(span, Invariant::ExpectedDefPact(fqn));
    };
    let step_count = u32::try_from(pact.steps.len()).unwrap_or(u32::MAX);
    let step = usize::try_from(req.step)
      .ok()
      .and_then(|i| pact.steps.get(i).map(|s| (i, s)));
    let Some((i, step)) = step else {
      return self.fail(
        span,
        EvalError::InvalidDefPactStepSupplied {
          step: info(req),
          count: count_for_error.unwrap_or(step_count),
        },
      );
    };
    let has_rollback = matches!(step, Step::WithRollback(..) | Step::LegacyEntityWithRollback { .. });
    let sel = if req.rollback {
      BodySel::Rollback(i)
    } else {
      BodySel::Step(i)
    };
    Ok((def, sel, fqn, step_count, has_rollback))
  }

  /// Fails a request for a body the step lacks: the rollback of a step
  /// without one, or any part of a Pact 4 entity step.
  fn select_step(
    &mut self,
    span: &Span,
    cont: &DefPactContinuation,
    req: &DefPactStep,
    def: &DefRef,
    sel: BodySel,
  ) -> Result<()> {
    let (DefView::Pact(pact), BodySel::Step(i) | BodySel::Rollback(i)) = (def.view(), sel) else {
      return Ok(());
    };
    match (req.rollback, &pact.steps[i]) {
      (false, Step::Plain(_) | Step::WithRollback(..)) | (true, Step::WithRollback(..)) => Ok(()),
      (true, Step::Plain(_) | Step::LegacyEntity { .. }) => {
        self.fail(span, EvalError::DefPactStepHasNoRollback(info(req)))
      },
      (_, Step::LegacyEntity { .. } | Step::LegacyEntityWithRollback { .. }) => {
        self.fail(span, EvalError::EntityNotAllowedInDefPact(cont.name.clone()))
      },
    }
  }

  /// `applyPact`: runs one step under a fresh execution state, then
  /// persists it.
  fn apply_pact(
    &mut self,
    span: &Span,
    site: &Span,
    cont: DefPactContinuation,
    ctx: &Rc<Ctx>,
    nested: BTreeMap<DefPactId, NestedDefPactExec>,
  ) -> Result<Value> {
    if let Some(pe) = &self.state.defpact {
      return called_from(
        site,
        self.fail(span, EvalError::MultipleOrNestedDefPactExecFound(pe.id.clone())),
      );
    }
    let Some(req) = ctx.defpact_step.clone() else {
      return called_from(site, self.invariant(span, Invariant::PactStepNotInEnv));
    };
    let (def, sel, fqn, step_count, has_rollback) = called_from(site, self.defpact_step(span, &cont, &req, None))?;
    called_from(site, self.select_step(span, &cont, &req, &def, sel))?;
    let step = u32::try_from(req.step).unwrap_or(0);
    let frame = StackFrame {
      name: fqn,
      args: cont.args.clone(),
      kind: FrameKind::DefPact,
      span: site.clone(),
    };
    self.state.defpact = Some(DefPactExec {
      step_count,
      yield_: None,
      step,
      id: req.id.clone(),
      continuation: cont,
      step_has_rollback: has_rollback,
      nested,
    });
    let v = self.run_step(span, frame, &def, sel, ctx.clone())?;
    called_from(site, self.finish_pact(span, &req, ctx))?;
    Ok(Value::Pact(v))
  }

  /// What `applyPact` does after the step: checks nested defpacts
  /// advanced, then persists the execution state.
  fn finish_pact(&mut self, span: &Span, req: &DefPactStep, ctx: &Rc<Ctx>) -> Result<()> {
    let Some(pe) = self.state.defpact.clone() else {
      return self.invariant(span, Invariant::PactExecNotInEnv);
    };
    let last = req.step == i64::from(pe.step_count) - 1;
    let done = req.rollback || last;
    if pe.nested.values().any(|n| i64::from(n.step) != req.step) {
      return self.fail(span, EvalError::NestedDefpactsNotAdvanced(pe.id.clone()));
    }
    let bytes = self.size_of(span, |s| s.defpact_exec(&pe))?;
    self.charge(span, crate::gas::GasArgs::Write(bytes))?;
    self.check_write(span, ctx)?;
    let state = if done {
      DefPactState::Completed
    } else {
      DefPactState::Active(pe.clone())
    };
    if let Err(e) = self.db.write_defpact(&req.id, state) {
      return self.fail(span, EvalError::from(e));
    }
    self.emit_xchain_events(req.resume.as_ref(), &pe);
    Ok(())
  }

  fn emit_xchain_events(&mut self, resume: Option<&Yield>, exec: &DefPactExec) {
    let pe = exec;
    let event = |name: &str, chain: &str, hash: &kda_pact_value::ModuleHash| PactEvent {
      name: name.into(),
      args: vec![
        PactValue::String(chain.into()),
        PactValue::String(pe.continuation.name.to_string().into()),
        PactValue::List(pe.continuation.args.clone().into()),
      ],
      module: kda_pact_value::ModuleName::new("pact", None),
      module_hash: hash.clone(),
    };
    if let Some(Yield {
      provenance: Some(p),
      source_chain: Some(source),
      ..
    }) = resume
    {
      self.emit_reserved(event("X_RESUME", source, &p.module_hash));
    }
    if let Some(Yield {
      provenance: Some(p), ..
    }) = &pe.yield_
    {
      self.emit_reserved(event("X_YIELD", &p.target_chain, &p.module_hash));
    }
  }

  fn emit_reserved(&mut self, e: PactEvent) {
    if !self.flag(crate::env::Flag::DisablePactEvents) {
      self.state.events.push(e);
    }
  }

  /// `applyNestedPact`: a defpact called inside a running step runs its
  /// own step of the same number, its state kept in the parent's.
  fn apply_nested_pact(
    &mut self,
    span: &Span,
    site: &Span,
    cont: &DefPactContinuation,
    req: DefPactStep,
    ctx: &Rc<Ctx>,
  ) -> Result<Value> {
    let Some(parent) = self.state.defpact.clone() else {
      return called_from(site, self.invariant(span, Invariant::PactExecNotInEnv));
    };
    let (def, sel, fqn, step_count, has_rollback) =
      called_from(site, self.defpact_step(span, cont, &req, Some(parent.step_count)))?;
    if step_count != parent.step_count {
      return called_from(
        site,
        self.fail(
          span,
          EvalError::NestedDefPactParentStepCountMismatch {
            id: parent.id.clone(),
            count: step_count,
            parent: parent.step_count,
          },
        ),
      );
    }
    if has_rollback != parent.step_has_rollback {
      return called_from(
        site,
        self.fail(
          span,
          EvalError::NestedDefPactParentRollbackMismatch {
            id: parent.id.clone(),
            rollback: has_rollback,
            parent: parent.step_has_rollback,
          },
        ),
      );
    }
    let exec = match parent.nested.get(&req.id) {
      None if req.step == 0 => DefPactExec {
        step_count,
        yield_: None,
        step: 0,
        id: req.id.clone(),
        continuation: cont.clone(),
        step_has_rollback: has_rollback,
        nested: BTreeMap::new(),
      },
      None => {
        return called_from(
          site,
          self.fail(span, EvalError::NestedDefPactDoubleExecution(info(&req))),
        );
      },
      // The reference tests the step's own rollback flag here, not the
      // request's.
      Some(n) if req.step >= 0 && has_rollback && i64::from(n.step) == req.step => from_nested(has_rollback, n.clone()),
      Some(n) if req.step > 0 && i64::from(n.step) + 1 == req.step => {
        let mut e = from_nested(has_rollback, n.clone());
        e.step += 1;
        e
      },
      Some(_) => return called_from(site, self.fail(span, EvalError::NestedDefPactNeverStarted(info(&req)))),
    };
    called_from(site, self.select_step(span, cont, &req, &def, sel))?;
    let step = DefPactStep {
      resume: exec.yield_.clone(),
      ..req
    };
    self.state.defpact = Some(exec);
    let ctx = ctx.with(|c| c.defpact_step = Some(Rc::new(step.clone())));
    let frame = StackFrame {
      name: fqn,
      args: cont.args.clone(),
      kind: FrameKind::DefPact,
      span: site.clone(),
    };
    let v = self.run_step(span, frame, &def, sel, ctx)?;
    let Some(pe) = self.state.defpact.clone() else {
      return called_from(site, self.invariant(span, Invariant::PactExecNotInEnv));
    };
    if pe.nested.values().any(|n| i64::from(n.step) != step.step) {
      return called_from(
        site,
        self.fail(span, EvalError::NestedDefpactsNotAdvanced(pe.id.clone())),
      );
    }
    let mut parent = parent;
    parent.nested.insert(step.id.clone(), to_nested(pe));
    self.state.defpact = Some(parent);
    Ok(Value::Pact(v))
  }

  /// A step's body under its frame, whose arguments, the defpact's, are
  /// its parameters.
  fn run_step(
    &mut self,
    span: &Span,
    frame: StackFrame,
    def: &DefRef,
    sel: BodySel,
    ctx: Rc<Ctx>,
  ) -> Result<PactValue> {
    let code = self.def_code(span, def, sel)?;
    let base = self.push_frame_slots(&code.entry, frame.args.iter().cloned().map(Value::Pact), &[]);
    let r = self.eval_in_frame(frame, None, &code, code.entry.body, Env { base, ctx }, span);
    self.slots.truncate(base);
    r
  }

  /// `resumePact`: a continuation transaction's step, from the stored
  /// state or a cross-chain proof's.
  pub(crate) fn resume_pact(&mut self, span: &Span, cross_chain: Option<DefPactExec>) -> Result<PactValue> {
    let Some(req) = self.env.defpact_step.clone() else {
      return self.fail(span, EvalError::DefPactStepNotInEnvironment);
    };
    let stored = match self.db.read_defpact(&req.id) {
      Ok(s) => s,
      Err(e) => return self.fail(span, EvalError::from(e)),
    };
    let pe = match (stored, cross_chain) {
      (Some(DefPactState::Completed), _) => return self.fail(span, EvalError::DefPactAlreadyCompleted(info(&req))),
      (None, None) => return self.fail(span, EvalError::NoPreviousDefPactExecutionFound(info(&req))),
      (None, Some(cc)) => cc,
      (Some(DefPactState::Active(db)), None) => db,
      (Some(DefPactState::Active(db)), Some(cc)) => {
        let same_continuation = db.continuation.name == cc.continuation.name
          && crate::compare::values_eq(&db.continuation.args, &cc.continuation.args);
        if cc.step <= db.step + 1 || !same_continuation || db.step_count != cc.step_count {
          return self.fail(span, EvalError::CCDefPactContinuation(info(&req)));
        }
        cc
      },
    };
    if req.id != pe.id {
      return self.fail(
        span,
        EvalError::DefPactIdMismatch {
          requested: req.id.clone(),
          current: pe.id.clone(),
        },
      );
    }
    if req.step < 0 || req.step >= i64::from(pe.step_count) {
      return self.fail(
        span,
        EvalError::InvalidDefPactStepSupplied {
          step: info(&req),
          count: pe.step_count,
        },
      );
    }
    if req.rollback {
      if req.step != i64::from(pe.step) {
        return self.fail(
          span,
          EvalError::DefPactRollbackMismatch {
            step: info(&req),
            exec_rollback: pe.step_has_rollback,
          },
        );
      }
    } else if req.step != i64::from(pe.step) + 1 {
      return self.fail(
        span,
        EvalError::DefPactStepMismatch {
          step: info(&req),
          exec_step: pe.step,
        },
      );
    }
    let step = DefPactStep {
      resume: req.resume.clone().or_else(|| pe.yield_.clone()),
      ..req
    };
    let ctx = Ctx::top(crate::value::Purity::Impure, Some(Rc::new(step)));
    let v = self.apply_pact(span, span, pe.continuation, &ctx, pe.nested)?;
    self.pact_value(span, v)
  }

  /// `yield`: sets the step's yield, optionally for another chain.
  pub(crate) fn defpact_yield(
    &mut self,
    span: &Span,
    obj: Arc<Object>,
    target: Option<kda_pact_value::Text>,
  ) -> Result<()> {
    let Some(pe) = &self.state.defpact else {
      return self.fail(span, EvalError::YieldOutsideDefPact);
    };
    let has_rollback = pe.step_has_rollback;
    let y = match target {
      None => Yield {
        data: obj,
        provenance: None,
        source_chain: None,
      },
      Some(chain) => {
        let source = self.env.chain.chain_id.clone();
        let hash = self.calling_module_hash(span)?;
        if has_rollback {
          return self.fail(
            span,
            EvalError::Unhandled("Cross-chain yield not allowed in step with rollback".into()),
          );
        }
        Yield {
          data: obj,
          provenance: Some(Provenance {
            target_chain: chain,
            module_hash: hash,
          }),
          source_chain: Some(source),
        }
      },
    };
    if let Some(pe) = &mut self.state.defpact {
      pe.yield_ = Some(y);
    }
    Ok(())
  }

  /// `getCallingModule`'s current hash.
  fn calling_module_hash(&mut self, span: &Span) -> Result<kda_pact_value::ModuleHash> {
    match self.calling_module() {
      Some(m) => Ok(self.get_module(span, &m)?.hash.clone()),
      None => self.fail(span, EvalError::Unhandled("no module call in stack".into())),
    }
  }

  /// `enforceYield`: a cross-chain yield may only be resumed by the module
  /// that yielded it, at its current or a blessed hash.
  pub(crate) fn enforce_yield(&mut self, span: &Span, y: &Yield) -> Result<()> {
    let Some(p) = &y.provenance else { return Ok(()) };
    let Some(caller) = self.calling_module() else {
      return self.fail(span, EvalError::Unhandled("no module call in stack".into()));
    };
    let m = self.get_module(span, &caller)?;
    let chain = self.env.chain.chain_id.clone();
    let expected: Vec<(kda_pact_value::Text, kda_pact_value::ModuleHash)> = std::iter::once(m.hash.clone())
      .chain(m.blessed.iter().cloned())
      .map(|h| (chain.clone(), h))
      .collect();
    if expected
      .iter()
      .any(|(c, h)| *c == p.target_chain && *h == p.module_hash)
    {
      return Ok(());
    }
    self.fail(
      span,
      EvalError::YieldProvenanceDoesNotMatch {
        got: (p.target_chain.clone(), p.module_hash.clone()),
        expected,
      },
    )
  }
}

fn from_nested(step_has_rollback: bool, n: NestedDefPactExec) -> DefPactExec {
  DefPactExec {
    step_count: n.step_count,
    yield_: n.yield_,
    step: n.step,
    id: n.id,
    continuation: n.continuation,
    step_has_rollback,
    nested: n.nested,
  }
}

fn to_nested(e: DefPactExec) -> NestedDefPactExec {
  NestedDefPactExec {
    step_count: e.step_count,
    yield_: e.yield_,
    step: e.step,
    id: e.id,
    continuation: e.continuation,
    nested: e.nested,
  }
}

/// A nested defpact's id: the hash of its parent's id and its
/// continuation.
fn nested_pact_id(parent: &DefPactId, cont: &DefPactContinuation) -> DefPactId {
  let mut bytes = parent.0.as_bytes().to_vec();
  bytes.push(b':');
  bytes.extend_from_slice(continuation_json(cont).as_bytes());
  DefPactId(kda_pact_crypto::PactHash::of(&bytes).to_text().into())
}

/// The stable JSON encoding of a continuation, which nested defpact ids
/// hash: `{"args":[...],"def":"m.f"}`.
fn continuation_json(c: &DefPactContinuation) -> String {
  let args: Vec<String> = c.args.iter().map(PactValue::to_stable_json).collect();
  format!(
    "{{\"args\":[{}],\"def\":{}}}",
    args.join(","),
    PactValue::String(c.name.to_string().into()).to_stable_json()
  )
}

//! Defpact natives.

use kda_pact_value::PactValue as P;
use smallvec::smallvec;

use super::{Cx, string};
use crate::error::{EvalError, Result, StepInfo};
use crate::machine::Machine;
use crate::value::Value::{self, Closure as C, Pact as V};

pub(super) fn yield_(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (o, target) = match args {
    [V(P::Object(o))] => (o.clone(), None),
    [V(P::Object(o)), V(P::String(c))] => (o.clone(), Some(c.clone())),
    _ => return m.args_error(cx, args),
  };
  m.defpact_yield(cx.span, o.clone(), target)?;
  Ok(V(P::Object(o)))
}

pub(super) fn resume(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f)] = args else {
    return m.args_error(cx, args);
  };
  let Some(step) = cx.ctx.defpact_step.clone() else {
    return m.fail(cx.span, EvalError::NoActiveDefPactExec);
  };
  let Some(y) = &step.resume else {
    return m.fail(
      cx.span,
      EvalError::NoYieldInDefPactStep(StepInfo {
        id: step.id.clone(),
        step: step.step,
        rollback: step.rollback,
      }),
    );
  };
  m.enforce_yield(cx.span, y)?;
  m.apply(cx.span, f, smallvec![V(P::Object(y.data.clone()))])
}

pub(super) fn pact_id(m: &mut Machine, cx: &Cx<'_>, _args: &[Value]) -> Result<Value> {
  let id = m.defpact_id(cx.span)?;
  Ok(string(id.0))
}

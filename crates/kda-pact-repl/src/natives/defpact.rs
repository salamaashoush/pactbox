//! `continue-pact` and `pact-state`.

use std::sync::Arc;

use kda_pact_db::{DefPactExec, Yield};
use kda_pact_num::Integer;
use kda_pact_value::{DefPactId, Field, Object, PactValue};
use kda_pact_vm::error::Result;
use kda_pact_vm::state::DefPactStep;
use kda_pact_vm::{EvalError, Machine, Value};

use super::Call;
use crate::chains::Chains;

/// `(continue-pact step [rollback [pact-id [yield]]])`: resumes the defpact
/// the last step left, or the one named, with the given yield (keeping the
/// previous yield's provenance) or the previous yield. In a multi-chain
/// session a step whose defpact last yielded to this chain from another
/// redeems a proof the network builds; with no defpact in context and none
/// named, that is the defpact that last yielded to this chain.
pub(super) fn continue_pact(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  use PactValue as P;
  let (step, rollback, id, resume) = match args {
    [Value::Pact(P::Integer(s))] => (s, false, None, None),
    [Value::Pact(P::Integer(s)), Value::Pact(P::Bool(r))] => (s, *r, None, None),
    [
      Value::Pact(P::Integer(s)),
      Value::Pact(P::Bool(r)),
      Value::Pact(P::String(id)),
    ] => (s, *r, Some(id), None),
    [
      Value::Pact(P::Integer(s)),
      Value::Pact(P::Bool(r)),
      Value::Pact(P::String(id)),
      Value::Pact(P::Object(y)),
    ] => (s, *r, Some(id), Some(y)),
    _ => return call.args_error(m, args),
  };
  let fresh = |data: &Arc<Object>, provenance| Yield {
    data: data.clone(),
    provenance,
    source_chain: None,
  };
  let (id, resume) = match m.state().defpact.clone() {
    None => {
      let id = match id {
        Some(id) => DefPactId(id.clone()),
        None => match call.host.session().chains.as_ref().and_then(Chains::arriving) {
          Some(id) => id,
          None => return call.eval_error(m, EvalError::NoDefPactIdAndExecEnvSupplied),
        },
      };
      (id, resume.map(|y| fresh(y, None)))
    },
    Some(exec) => {
      let id = id.map_or(exec.id, |i| DefPactId(i.clone()));
      let resume = match resume {
        None => exec.yield_,
        Some(y) => Some(fresh(y, exec.yield_.and_then(|p| p.provenance))),
      };
      (id, resume)
    },
  };
  let crossing = if rollback {
    None
  } else {
    call.host.session().chains.as_mut().and_then(|c| c.crossing(m, &id))
  };
  let cross_chain = match crossing {
    None => None,
    Some(Ok(exec)) => Some(exec),
    Some(Err(e)) => return call.eval_error(m, EvalError::Continuation(e.into())),
  };
  let step = DefPactStep {
    step: step.to_i64().unwrap_or(i64::MAX),
    rollback,
    id,
    resume,
  };
  resume_step(call, m, step, cross_chain)
}

/// Runs a continuation step from the current state, or from the
/// cross-chain state a proof carried.
pub(super) fn resume_step(
  call: &Call<'_>,
  m: &mut Machine,
  step: DefPactStep,
  cross_chain: Option<DefPactExec>,
) -> Result<Value> {
  m.state_mut().defpact = None;
  let result = m.resume_defpact(call.span, step, cross_chain);
  let mut env = m.tx_env().clone();
  env.defpact_step = None;
  m.set_tx_env(env);
  result.map(Value::Pact)
}

/// `{"pactId": id,"step": n,"yield": object or false}` for the defpact the
/// last step left; `(pact-state true)` also clears it.
pub(super) fn pact_state(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let clear = match args {
    [] => false,
    [Value::Pact(PactValue::Bool(b))] => *b,
    _ => return call.args_error(m, args),
  };
  let Some(exec) = m.state().defpact.clone() else {
    return call.user_error(m, "pact-state: no pact exec in context");
  };
  if clear {
    m.state_mut().defpact = None;
  }
  let yielded = exec
    .yield_
    .map_or(PactValue::Bool(false), |y| PactValue::Object(y.data));
  let fields = [
    (Field("pactId".into()), PactValue::String(exec.id.0)),
    (
      Field("step".into()),
      PactValue::Integer(Integer::from(i64::from(exec.step))),
    ),
    (Field("yield".into()), yielded),
  ];
  Ok(Value::Pact(PactValue::Object(Arc::new(Object::from_fields(fields)))))
}

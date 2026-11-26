//! `continue-pact` and `pact-state`.

use std::sync::Arc;

use kda_pact_db::Yield;
use kda_pact_num::Integer;
use kda_pact_value::{DefPactId, Field, Object, PactValue};
use kda_pact_vm::error::Result;
use kda_pact_vm::state::DefPactStep;
use kda_pact_vm::{EvalError, Machine, Value};

use super::Call;

/// `(continue-pact step [rollback [pact-id [yield]]])`: resumes the defpact
/// the last step left, or the one named, with the given yield (keeping the
/// previous yield's provenance) or the previous yield.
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
      let Some(id) = id else {
        return call.eval_error(m, EvalError::NoDefPactIdAndExecEnvSupplied);
      };
      (DefPactId(id.clone()), resume.map(|y| fresh(y, None)))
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
  let step = DefPactStep {
    step: step.to_i64().unwrap_or(i64::MAX),
    rollback,
    id,
    resume,
  };
  m.state_mut().defpact = None;
  let result = m.resume_defpact(call.span, step, None);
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

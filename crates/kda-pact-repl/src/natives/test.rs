//! `expect`, `expect-failure` and `expect-that`.
//!
//! Each records a result under the application's location and returns the
//! same text it records. A failed expectation is not an error: the form
//! succeeds and only the record says it failed.

use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::state::State;
use kda_pact_vm::{EvalError, Machine, Value};

use super::{Call, string};
use crate::TestOutcome;
use crate::render::message;

/// The reference snapshots and restores `EvalState` around the guarded
/// expression; warnings live in its environment, so they survive.
fn restore(m: &mut Machine, saved: State) {
  let warnings = std::mem::take(&mut m.state_mut().warnings);
  *m.state_mut() = saved;
  m.state_mut().warnings = warnings;
}

fn pass(call: &Call<'_>, name: &str, text: String) -> Value {
  call.host.record(name, call.span.clone(), TestOutcome::Passed);
  string(text)
}

fn fail(call: &Call<'_>, name: &str, text: String) -> Value {
  call
    .host
    .record(name, call.span.clone(), TestOutcome::Failed(text.clone()));
  string(text)
}

/// `prettyShowValue`.
fn show(v: &Value) -> String {
  match v {
    Value::Pact(p) => p.to_string(),
    Value::Closure(_) => "<#closure>".to_owned(),
  }
}

/// `(expect name expected actual)`: `actual` is forced first, and only an
/// error from it is caught.
pub(super) fn expect(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(name)), expected, actual] = args else {
    return call.args_error(m, args);
  };
  let saved = m.state().clone();
  match call.force(m, actual) {
    Ok(Value::Pact(received)) => {
      let Value::Pact(expected) = call.force(m, expected)? else {
        return call.eval_error(m, EvalError::ExpectedPactValue);
      };
      Ok(if expected.pact_eq(&received) {
        pass(call, name, format!("Expect: success {name}"))
      } else {
        fail(
          call,
          name,
          format!("FAILURE: {name} expected: {expected}, received: {received}"),
        )
      })
    },
    Ok(Value::Closure(_)) => {
      let text = "FAILURE: expect expression did not return a pact value for comparison";
      call
        .host
        .record(name, call.span.clone(), TestOutcome::Failed(text.to_owned()));
      call.user_error(m, text)
    },
    Err(e) if call.host.catchable(&e) => {
      restore(m, saved);
      Ok(fail(
        call,
        name,
        format!(
          "FAILURE: {name} evaluation of actual failed with error message:\n{}",
          message(&e)
        ),
      ))
    },
    Err(e) => Err(e),
  }
}

/// `(expect-failure name expr)` and `(expect-failure name msg expr)`: any
/// error passes, but the second form needs `msg` within its message.
pub(super) fn expect_failure(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (name, needle, expr) = match args {
    [Value::Pact(PactValue::String(name)), expr] => (name, None, expr),
    [
      Value::Pact(PactValue::String(name)),
      Value::Pact(PactValue::String(msg)),
      expr,
    ] => (name, Some(msg), expr),
    _ => return call.args_error(m, args),
  };
  let saved = m.state().clone();
  match (call.force(m, expr), needle) {
    (Err(e), needle) if call.host.catchable(&e) => {
      restore(m, saved);
      let got = message(&e);
      Ok(match needle {
        Some(msg) if !got.contains(&**msg) => fail(
          call,
          name,
          format!("FAILURE: {name}: expected error message '{msg}', got '{got}'"),
        ),
        _ => pass(call, name, format!("Expect failure: Success: {name}")),
      })
    },
    (Err(e), _) => Err(e),
    (Ok(_), None) => Ok(fail(
      call,
      name,
      format!("FAILURE: {name}: expected failure, got result"),
    )),
    (Ok(v), Some(msg)) => Ok(fail(
      call,
      name,
      format!("FAILURE: {msg}: expected failure, got result: {}", show(&v)),
    )),
  }
}

/// `(expect-that name pred value)`: `value` arrives evaluated; nothing is
/// caught.
pub(super) fn expect_that(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(name)), pred @ Value::Closure(_), value] = args else {
    return call.args_error(m, args);
  };
  match m.apply_value_at(call.span, pred, vec![value.clone()])? {
    Value::Pact(PactValue::Bool(true)) => Ok(pass(call, name, format!("Expect-that: success {name}"))),
    Value::Pact(PactValue::Bool(false)) => Ok(fail(
      call,
      name,
      format!(
        "FAILURE: Expect-that: Did not satisfy condition: {name}, received: {}",
        show(value)
      ),
    )),
    _ => {
      call.host.record(
        name,
        call.span.clone(),
        TestOutcome::Failed("FAILURE: expect-that expression did not return a boolean".to_owned()),
      );
      call.native_failure(m, "Expect-that: condition did not return a boolean")
    },
  }
}

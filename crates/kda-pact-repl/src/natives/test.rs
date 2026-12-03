//! `expect`, `expect-failure`, `expect-that` and `expect-emitted`.
//!
//! Each records a result under the application's location and returns the
//! same text it records. A failed expectation is not an error: the form
//! succeeds and only the record says it failed.

use kda_pact_value::{PactValue, QualifiedName};
use kda_pact_vm::error::Result;
use kda_pact_vm::state::{PactEvent, State};
use kda_pact_vm::{EvalError, Machine, Value};

use super::{Call, string};
use crate::TestOutcome;
use crate::render::message;
use crate::report::{Detail, differences};

/// The reference snapshots and restores `EvalState` around the guarded
/// expression; warnings live in its environment, so they survive.
pub(super) fn restore(m: &mut Machine, saved: State) {
  let warnings = std::mem::take(&mut m.state_mut().warnings);
  *m.state_mut() = saved;
  m.state_mut().warnings = warnings;
}

pub(super) fn pass(call: &Call<'_>, name: &str, text: String) -> Value {
  call
    .host
    .record(call.native, name, call.span.clone(), TestOutcome::Passed, None);
  string(text)
}

pub(super) fn fail(call: &Call<'_>, name: &str, text: String, detail: Detail) -> Value {
  call.host.record(
    call.native,
    name,
    call.span.clone(),
    TestOutcome::Failed(text.clone()),
    Some(detail),
  );
  string(text)
}

/// `prettyShowValue`.
pub(super) fn show(v: &Value) -> String {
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
  let target_snap = call.host.target_snapshot();
  call.host.clear_last_target_error();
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
          Detail::compared(&expected, &received),
        )
      })
    },
    Ok(Value::Closure(_)) => {
      let text = "FAILURE: expect expression did not return a pact value for comparison";
      fail(call, name, text.to_owned(), Detail::default());
      call.user_error(m, text)
    },
    Err(e) if call.host.catchable(&e) => {
      restore(m, saved);
      call.host.target_revert(target_snap);
      Ok(fail(
        call,
        name,
        format!(
          "FAILURE: {name} evaluation of actual failed with error message:\n{}",
          message(&e)
        ),
        Detail::caught(&e),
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
  let target_snap = call.host.target_snapshot();
  call.host.clear_last_target_error();
  match (call.force(m, expr), needle) {
    (Err(e), needle) if call.host.catchable(&e) => {
      restore(m, saved);
      call.host.target_revert(target_snap);
      let got = message(&e);
      Ok(match needle {
        Some(msg) if !got.contains(&**msg) => fail(
          call,
          name,
          format!("FAILURE: {name}: expected error message '{msg}', got '{got}'"),
          Detail {
            expected: Some(msg.to_string()),
            ..Detail::caught(&e)
          },
        ),
        _ => pass(call, name, format!("Expect failure: Success: {name}")),
      })
    },
    (Err(e), _) => Err(e),
    (Ok(v), None) => Ok(fail(
      call,
      name,
      format!("FAILURE: {name}: expected failure, got result"),
      Detail {
        actual: Some(show(&v)),
        ..Detail::default()
      },
    )),
    (Ok(v), Some(msg)) => Ok(fail(
      call,
      name,
      format!("FAILURE: {msg}: expected failure, got result: {}", show(&v)),
      Detail {
        expected: Some(msg.to_string()),
        actual: Some(show(&v)),
        ..Detail::default()
      },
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
      Detail {
        actual: Some(show(value)),
        ..Detail::default()
      },
    )),
    _ => {
      fail(
        call,
        name,
        "FAILURE: expect-that expression did not return a boolean".to_owned(),
        Detail::default(),
      );
      call.native_failure(m, "Expect-that: condition did not return a boolean")
    },
  }
}

fn event_name(e: &PactEvent) -> String {
  QualifiedName {
    name: e.name.clone(),
    module: e.module.clone(),
  }
  .to_string()
}

/// `qualified` names an event as `env-events` does; a name without a
/// module names the event in any module.
fn names(e: &PactEvent, wanted: &str) -> bool {
  if wanted.contains('.') {
    event_name(e) == wanted
  } else {
    &*e.name == wanted
  }
}

fn render(name: &str, params: &PactValue) -> String {
  format!("{name} {params}")
}

/// `(expect-emitted name event)` and `(expect-emitted name event params)`:
/// passes when the events `env-events` would return include `event`, with
/// exactly `params` when given. Reads the events without clearing them.
pub(super) fn expect_emitted(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (name, wanted, params) = match args {
    [Value::Pact(PactValue::String(n)), Value::Pact(PactValue::String(e))] => (n, e, None),
    [
      Value::Pact(PactValue::String(n)),
      Value::Pact(PactValue::String(e)),
      Value::Pact(p @ PactValue::List(_)),
    ] => (n, e, Some(p)),
    _ => return call.args_error(m, args),
  };
  let emitted: Vec<(String, PactValue)> = m
    .state()
    .events
    .iter()
    .filter(|e| names(e, wanted))
    .map(|e| (event_name(e), PactValue::List(e.args.clone().into())))
    .collect();
  let found = emitted.iter().any(|(_, args)| params.is_none_or(|p| p.pact_eq(args)));
  if found {
    return Ok(pass(call, name, format!("Expect-emitted: success {name}")));
  }
  let all: Vec<String> = m
    .state()
    .events
    .iter()
    .map(|e| render(&event_name(e), &PactValue::List(e.args.clone().into())))
    .collect();
  let expected = params.map_or_else(|| wanted.to_string(), |p| render(wanted, p));
  let differences = match (params, emitted.as_slice()) {
    (Some(p), [(_, only)]) => differences(p, only),
    _ => Vec::new(),
  };
  let text = format!(
    "FAILURE: {name}: expected event {expected}, emitted: [{}]",
    all.join(", ")
  );
  Ok(fail(
    call,
    name,
    text,
    Detail {
      expected: Some(expected),
      actual: Some(format!("[{}]", all.join(", "))),
      differences,
      ..Detail::default()
    },
  ))
}

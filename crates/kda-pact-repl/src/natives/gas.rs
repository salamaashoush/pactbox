//! The gas meter: `env-gas`, `env-milligas`, `env-gaslimit`,
//! `env-gasmodel` and `env-gaslog`.

use kda_pact_num::Integer;
use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::{GasModel, Machine, Value};

use super::{Call, string};

/// A count the meter stores unsigned: negative input saturates to zero,
/// and anything beyond 64 bits to the maximum.
fn saturating(i: &Integer) -> u64 {
  if i.signum() < 0 {
    0
  } else {
    i.to_i64().and_then(|v| u64::try_from(v).ok()).unwrap_or(u64::MAX)
  }
}

fn integer(n: u64) -> Value {
  Value::Pact(PactValue::Integer(Integer::from(i64::try_from(n).unwrap_or(i64::MAX))))
}

/// `(env-gas)` reads whole gas, rounded up; `(env-gas n)` sets it.
pub(super) fn gas(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  match args {
    [] => Ok(integer(kda_pact_vm::gas::to_gas(m.gas_used()))),
    [Value::Pact(PactValue::Integer(g))] => {
      m.set_gas_used(saturating(g).saturating_mul(1000));
      Ok(string(format!("Set gas to {g}")))
    },
    _ => call.args_error(m, args),
  }
}

/// `(env-milligas)` reads milligas; `(env-set-milligas n)` sets it, and its
/// message has no space before the number.
pub(super) fn milligas(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  match args {
    [] => Ok(integer(m.gas_used())),
    [Value::Pact(PactValue::Integer(g))] => {
      m.set_gas_used(saturating(g));
      Ok(string(format!("Set milligas to{g}")))
    },
    _ => call.args_error(m, args),
  }
}

pub(super) fn limit(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Integer(g))] = args else {
    return call.args_error(m, args);
  };
  let mut env = m.tx_env().clone();
  env.gas_limit = Some(saturating(g).saturating_mul(1000));
  m.set_tx_env(env);
  Ok(string(format!("Set gas limit to {g}")))
}

fn describe(model: GasModel) -> (&'static str, &'static str) {
  match model {
    GasModel::Free => ("freeGasModel", "free gas model"),
    GasModel::Table => ("table", "table-based cost model"),
  }
}

/// `(env-gasmodel)` describes the model; `(env-gasmodel "table")` installs
/// the table model, the only one it accepts, keeping the limit.
pub(super) fn model(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  match args {
    [] => {
      let (name, desc) = describe(m.tx_env().gas_model);
      Ok(string(format!("Current gas model is '{name}': {desc}")))
    },
    [Value::Pact(PactValue::String(s))] if &**s == "table" => {
      let mut env = m.tx_env().clone();
      env.gas_model = GasModel::Table;
      m.set_tx_env(env);
      Ok(string(format!("Set gas model to {}", describe(GasModel::Table).1)))
    },
    _ => call.args_error(m, args),
  }
}

/// `(env-gaslog)` enables the log on its first call; later calls return
/// the total and each charge since the previous call, oldest first, and
/// empty the log.
pub(super) fn log(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  let Some(entries) = m.take_gas_log() else {
    m.enable_gas_log();
    return Ok(list(vec![PactValue::String("Enabled gas log".into())]));
  };
  let total = entries.iter().fold(0u64, |t, e| t.saturating_add(e.milligas));
  let top = call.host.current();
  let mut lines = vec![PactValue::String(format!("TOTAL: {total}mG").into())];
  lines.extend(entries.iter().map(|e| {
    let at = call.host.source_in(e.frame.as_ref(), &top).location(e.span);
    PactValue::String(format!("{} {at}: {}mG", e.args, e.milligas).into())
  }));
  Ok(list(lines))
}

fn list(items: Vec<PactValue>) -> Value {
  Value::Pact(PactValue::List(items.into()))
}

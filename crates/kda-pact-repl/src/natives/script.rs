//! `print` and `load`.

use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::{Machine, Value};

use super::Call;

/// Writes the value as the REPL renders it, a closure as `<#closure>`.
pub(super) fn print(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [v] = args else {
    return call.args_error(m, args);
  };
  let text = match v {
    Value::Pact(p) => p.to_string(),
    Value::Closure(_) => "<#closure>".to_owned(),
  };
  call.host.print(&call.location(), &text);
  Ok(Value::Pact(PactValue::Unit))
}

/// `(load path)` and `(load path reset)`. The banner is traced as a string
/// value, so with its quotes.
pub(super) fn load(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (path, reset) = match args {
    [Value::Pact(PactValue::String(p))] => (p.clone(), false),
    [Value::Pact(PactValue::String(p)), Value::Pact(PactValue::Bool(r))] => (p.clone(), *r),
    _ => return call.args_error(m, args),
  };
  let banner = PactValue::String(format!("Loading {path}...").into());
  call.host.trace(&call.location(), &banner.to_string());
  call.host.load_file(m, &path, reset)?;
  Ok(Value::Pact(PactValue::Unit))
}

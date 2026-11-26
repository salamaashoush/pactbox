//! `(typecheck "m")`: the static type checker over a loaded module.

use std::cell::RefCell;
use std::fmt::Write as _;

use kda_pact_ir::ModuleData;
use kda_pact_typecheck::{ModuleSource, check_module};
use kda_pact_value::{ModuleName, PactValue};
use kda_pact_vm::error::Result;
use kda_pact_vm::{EvalError, Machine, Value};

use super::Call;

/// The modules the transaction has loaded, then those in the database,
/// without charging for them.
struct Loaded<'m>(RefCell<&'m mut Machine>);

impl ModuleSource for Loaded<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    let mut m = self.0.borrow_mut();
    if let Some(stored) = m.state().loaded.modules.get(name) {
      return Some(stored.module.clone());
    }
    let stored = m.db_mut().read_module(name).ok().flatten()?;
    Some(stored.0.module.clone())
  }
}

/// Traces `Typechecking successful for module m` and returns unit, or fails
/// with every type error the checker found, each at its location.
pub(super) fn typecheck(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(text))] = args else {
    return call.args_error(m, args);
  };
  let Some(name) = ModuleName::parse(text) else {
    return call.native_failure(m, "invalid module name format");
  };
  let source = Loaded(RefCell::new(m));
  let module = match source.module(&name) {
    Some(ModuleData::Module(module)) => module,
    Some(ModuleData::Interface(_)) => return call.eval_error(m, EvalError::ExpectedModule(name)),
    None => return call.eval_error(m, EvalError::ModuleDoesNotExist(name)),
  };
  let report = check_module(&module, &source);
  if report.is_ok() {
    call
      .host
      .trace(call.span, &format!("Typechecking successful for module {name}"));
    return Ok(Value::Pact(PactValue::Unit));
  }
  let mut details = String::new();
  for d in &report.diagnostics {
    let _ = writeln!(details, "{}: {}", d.span, d.message);
  }
  details.pop();
  call.eval_error(m, EvalError::TypecheckingFailure(name, details.into()))
}

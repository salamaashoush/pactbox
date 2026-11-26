//! `(verify "m")` and `(verify "m" true)`: the properties and invariants
//! of a loaded module checked by `kda-pact-verify`. Each failure and
//! warning prints in Pact 4's `file:line:col:OutputFailure: ...` form and
//! the summary is the result, so a failed verification never fails the
//! script. With `true` the solver queries are written to
//! `pact-verify-<module>/`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use kda_pact_db::StoredModule;
use kda_pact_value::{ModuleHash, ModuleName, PactValue, Text};
use kda_pact_verify::{ModuleSource, VerifyOptions, VerifyReport, has_models, verify_module};
use kda_pact_vm::error::Result;
use kda_pact_vm::{EvalError, Machine, Value};

use super::Call;

/// The modules the session has loaded, then those in its database.
pub(crate) struct Loaded<'m>(pub(crate) RefCell<&'m mut Machine>);

impl ModuleSource for Loaded<'_> {
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
    let mut m = self.0.borrow_mut();
    if let Some(stored) = m.state().loaded.modules.get(name) {
      return Some(stored.clone());
    }
    m.db_mut().read_module(name).ok().flatten().map(|(s, _)| s)
  }

  fn names(&self) -> Vec<ModuleName> {
    let mut m = self.0.borrow_mut();
    let mut names: Vec<ModuleName> = m.state().loaded.modules.keys().cloned().collect();
    names.extend(m.db_mut().module_names().unwrap_or_default());
    names.sort();
    names.dedup();
    names
  }

  fn source(&self, name: &ModuleName, hash: &ModuleHash) -> Option<Text> {
    self
      .0
      .borrow_mut()
      .db_mut()
      .read_module_source(name, hash)
      .ok()
      .flatten()
  }
}

/// The loaded modules that carry `@model` annotations, by name.
pub(crate) fn modules_with_models(m: &mut Machine) -> Vec<ModuleName> {
  let source = Loaded(RefCell::new(m));
  source.names().into_iter().filter(|n| has_models(&source, n)).collect()
}

/// Verifies the module `name` if the session has it.
pub(crate) fn verify_loaded(m: &mut Machine, name: &ModuleName, options: &VerifyOptions) -> Option<VerifyReport> {
  let source = Loaded(RefCell::new(m));
  source.stored(name)?;
  Some(verify_module(name, &source, options))
}

pub(super) fn verify(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (text, dump) = match args {
    [Value::Pact(PactValue::String(t))] => (t, false),
    [Value::Pact(PactValue::String(t)), Value::Pact(PactValue::Bool(b))] => (t, *b),
    _ => return call.args_error(m, args),
  };
  let Some(name) = ModuleName::parse(text) else {
    return call.native_failure(m, "invalid module name format");
  };
  let options = VerifyOptions {
    smt_dir: dump.then(|| PathBuf::from(format!("pact-verify-{name}"))),
    ..VerifyOptions::default()
  };
  let Some(report) = verify_loaded(m, &name, &options) else {
    return call.eval_error(m, EvalError::ModuleDoesNotExist(name));
  };
  let summary = report.summary();
  let rendered = report.render();
  let lines = rendered.strip_suffix(&format!("{summary}\n")).unwrap_or(&rendered);
  for line in lines.lines() {
    call.host.print(call.span, line);
  }
  Ok(Value::Pact(PactValue::String(summary.into())))
}

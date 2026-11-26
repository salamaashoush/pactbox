//! `begin-tx`, `commit-tx` and `rollback-tx` over the session's database.

use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::state::State;
use kda_pact_vm::{EvalError, Machine, Value};

use super::{Call, string};

/// `(begin-tx)` and `(begin-tx name)`. A begin while a transaction is open
/// gets no id from the database, so the REPL forgets its record of the
/// open one and fails.
pub(super) fn begin(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let name = match args {
    [] => None,
    [Value::Pact(PactValue::String(n))] => Some(n.clone()),
    _ => return call.args_error(m, args),
  };
  let mode = m.tx_env().mode;
  let id = match m.db_mut().begin_tx(mode) {
    Ok(id) => id,
    Err(e) => return call.eval_error(m, EvalError::from(e)),
  };
  let tx = id.map(|id| (id, name));
  call.host.session().tx.clone_from(&tx);
  render(call, m, "Begin Tx", tx)
}

pub(super) fn commit(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  if let Err(e) = m.db_mut().commit_tx() {
    return call.eval_error(m, EvalError::from(e));
  }
  finish(call, m, "Commit Tx")
}

pub(super) fn rollback(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  if let Err(e) = m.db_mut().rollback_tx() {
    return call.eval_error(m, EvalError::from(e));
  }
  finish(call, m, "Rollback Tx")
}

fn finish(call: &Call<'_>, m: &mut Machine, what: &str) -> Result<Value> {
  empty_tx_state(m);
  let tx = call.host.session().tx.take();
  render(call, m, what, tx)
}

fn render(
  call: &Call<'_>,
  m: &Machine,
  what: &str,
  tx: Option<(kda_pact_db::TxId, Option<kda_pact_value::Text>)>,
) -> Result<Value> {
  match tx {
    Some((id, None)) => Ok(string(format!("{what} {}", id.0))),
    Some((id, Some(name))) => Ok(string(format!("{what} {} {name}", id.0))),
    None => call.user_error(m, format!("tx-function failure {what}")),
  }
}

/// `emptyTxState`: what a transaction loaded, granted, emitted and started
/// is dropped; the call stack and the REPL's own top-level definitions stay.
pub(crate) fn empty_tx_state(m: &mut Machine) {
  let (repl_module, _) = kda_pact_ir::lower::repl_module();
  let old = std::mem::take(m.state_mut());
  let mut fresh = State {
    stack: old.stack,
    warnings: old.warnings,
    ..State::default()
  };
  fresh.loaded.defs = old
    .loaded
    .defs
    .into_iter()
    .filter(|(fqn, _)| fqn.module == repl_module)
    .collect();
  fresh.loaded.top_level = old
    .loaded
    .top_level
    .into_iter()
    .filter(|(_, (fqn, _))| fqn.module == repl_module)
    .collect();
  *m.state_mut() = fresh;
}

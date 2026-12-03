//! `begin-tx`, `commit-tx` and `rollback-tx` over the session's database;
//! in a multi-chain session a committed transaction is also a command in
//! its chain's next block.

use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::state::State;
use kda_pact_vm::{EvalError, Machine, Value};

use super::{Call, string};
use crate::target::ReplTargetRuntime;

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
  {
    let mut s = call.host.session();
    s.tx.clone_from(&tx);
    if let (Some(chains), Some(_)) = (s.chains.as_mut(), &tx) {
      chains.begin(m);
    }
  }
  if tx.is_some() {
    call.host.with_target_mut(ReplTargetRuntime::begin_tx);
  }
  render(call, m, "Begin Tx", tx)
}

pub(super) fn commit(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  let logs = match m.db_mut().commit_tx() {
    Ok(logs) => logs,
    Err(e) => return call.eval_error(m, EvalError::from(e)),
  };
  {
    let mut s = call.host.session();
    let s = &mut *s;
    if let Some(chains) = s.chains.as_mut() {
      let tx_id = s.tx.as_ref().map(|(id, _)| *id);
      let rendered = tx_id.map_or_else(String::new, |id| format!("Commit Tx {}", id.0));
      chains.commit(m, logs, tx_id, &rendered);
    }
  }
  call.host.with_target_mut(ReplTargetRuntime::commit_tx);
  let result = finish(call, m, "Commit Tx");
  let mined = call
    .host
    .session()
    .chains
    .as_mut()
    .map_or(Ok(()), |chains| chains.after_commit(m));
  match mined {
    Ok(()) => result,
    Err(e) => call.user_error(m, format!("commit-tx: {e}")),
  }
}

pub(super) fn rollback(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  if let Err(e) = m.db_mut().rollback_tx() {
    return call.eval_error(m, EvalError::from(e));
  }
  if let Some(chains) = call.host.session().chains.as_mut() {
    chains.rollback();
  }
  call.host.with_target_mut(ReplTargetRuntime::rollback_tx);
  let result = finish(call, m, "Rollback Tx");
  if let Some(chains) = call.host.session().chains.as_ref() {
    chains.refresh(m);
  }
  result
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

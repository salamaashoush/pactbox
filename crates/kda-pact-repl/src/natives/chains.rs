//! The natives of multi-chain sessions: `env-chains`, `env-mine`,
//! `env-auto-mine`, `spv-proof` and `continue-pact-with-proof`.

use kda_pact_network::ChainGraph;
use kda_pact_value::PactValue;
use kda_pact_vm::error::Result;
use kda_pact_vm::state::DefPactStep;
use kda_pact_vm::{EvalError, Machine, Value};

use super::{Call, string};
use crate::chains::{ChainsConfig, proof_object, proof_text};

/// `(env-chains graph)` and `(env-chains graph genesis)`: starts the
/// session over on a new network over `graph`, a number of chains or a
/// graph's name, as a load with reset starts it over on a new database.
pub(super) fn env_chains(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (graph, genesis) = match args {
    [Value::Pact(g)] => (g, false),
    [Value::Pact(g), Value::Pact(PactValue::Bool(genesis))] => (g, *genesis),
    _ => return call.args_error(m, args),
  };
  let graph = match graph {
    PactValue::Integer(n) => n
      .to_i64()
      .and_then(|n| usize::try_from(n).ok())
      .and_then(ChainGraph::of_order),
    PactValue::String(name) => ChainGraph::by_name(name),
    _ => return call.args_error(m, args),
  };
  let Some(graph) = graph else {
    return call.user_error(
      m,
      "env-chains: expected 1, 2, 3, 10 or 20 chains, or singleton, pair, triangle, petersen or twenty",
    );
  };
  let network_id = {
    let s = call.host.session();
    if s.tx.is_some() || s.chains.as_ref().is_some_and(crate::chains::Chains::any_open) {
      drop(s);
      return call.user_error(m, "env-chains: cannot start a network while a transaction is open");
    }
    s.chains_config.as_ref().map(|c| c.network_id.clone())
  };
  let mut config = ChainsConfig::new(graph);
  config.genesis = genesis;
  if let Some(id) = network_id {
    config.network_id = id;
  }
  let order = config.graph.order();
  let name = config.graph.name().to_owned();
  *m = call.host.start_chains(config)?;
  let chains = if order == 1 { "chain" } else { "chains" };
  Ok(string(format!("Running {order} {chains} ({name})")))
}

/// `(env-mine)` and `(env-mine n)`: seals a block, or `n`, on every chain.
pub(super) fn env_mine(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let rounds = match args {
    [] => 1,
    [Value::Pact(PactValue::Integer(n))] => match n.to_i64().and_then(|n| u64::try_from(n).ok()) {
      Some(n) => n,
      None => return call.user_error(m, "env-mine: expected a number of blocks of at least 0"),
    },
    _ => return call.args_error(m, args),
  };
  let mut s = call.host.session();
  let Some(chains) = s.chains.as_mut() else {
    drop(s);
    return call.unsupported(m);
  };
  let mined = chains.mine(m, rounds);
  drop(s);
  match mined {
    Ok(height) => Ok(string(format!("Mined to height {height}"))),
    Err(e) => call.user_error(m, format!("env-mine: {e}")),
  }
}

/// `(env-auto-mine on)`: whether each `commit-tx` seals a block on every
/// chain once no transaction is open.
pub(super) fn env_auto_mine(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(on))] = args else {
    return call.args_error(m, args);
  };
  let mut s = call.host.session();
  let Some(chains) = s.chains.as_mut() else {
    drop(s);
    return call.unsupported(m);
  };
  chains.set_auto_mine(*on);
  Ok(string(if *on { "Auto-mining on" } else { "Auto-mining off" }))
}

/// `(env-chainweb-mode on)`: switches between Chainweb execution settings
/// (table gas model, Chainweb flags, managed `ns.validate` namespace policy)
/// and permissive REPL defaults.
pub(super) fn env_chainweb_mode(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(on))] = args else {
    return call.args_error(m, args);
  };
  let mut s = call.host.session();
  let Some(chains) = s.chains.as_mut() else {
    drop(s);
    return call.unsupported(m);
  };
  chains.set_chainweb_mode(m, *on);
  Ok(string(if *on { "Chainweb mode on" } else { "Chainweb mode off" }))
}

/// `(spv-proof id target)`: Chainweb's `/spv` for the command that last
/// yielded the defpact `id` across chains, or the command whose request
/// key is `id`, to redeem on the chain `target`; as the object
/// `verify-spv "TXOUT"` takes.
pub(super) fn spv_proof(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [
    Value::Pact(PactValue::String(id)),
    Value::Pact(PactValue::String(target)),
  ] = args
  else {
    return call.args_error(m, args);
  };
  let mut s = call.host.session();
  let Some(chains) = s.chains.as_mut() else {
    drop(s);
    return call.unsupported(m);
  };
  let Some(target) = chains.chain_id(target) else {
    drop(s);
    return call.user_error(m, format!("spv-proof: unknown chain id: {target}"));
  };
  let proof = chains.proof(m, id, target);
  drop(s);
  match proof.map(|p| proof_object(&p)) {
    Ok(Some(proof)) => Ok(Value::Pact(proof)),
    Ok(None) => call.native_failure(m, "the proof does not convert to a Pact value"),
    Err(e) => call.user_error(m, format!("spv-proof: {e}")),
  }
}

/// `(continue-pact-with-proof step proof)`: a cross-chain continuation,
/// redeeming `proof` (the object `spv-proof` returns, or `/spv`'s base64
/// text) on the current chain as Chainweb redeems a continuation's proof.
pub(super) fn continue_pact_with_proof(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Integer(step)), Value::Pact(proof)] = args else {
    return call.args_error(m, args);
  };
  let Some(proof) = proof_text(proof) else {
    return call.args_error(m, args);
  };
  let verified = {
    let s = call.host.session();
    let Some(chains) = s.chains.as_ref() else {
      drop(s);
      return call.unsupported(m);
    };
    chains.verify_continuation(&proof)
  };
  let exec = match verified {
    Ok(exec) => exec,
    Err(e) => return call.eval_error(m, EvalError::Continuation(e.into())),
  };
  let step = DefPactStep {
    step: step.to_i64().unwrap_or(i64::MAX),
    rollback: false,
    id: exec.id.clone(),
    resume: None,
  };
  super::defpact::resume_step(call, m, step, Some(exec))
}

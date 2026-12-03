//! The transaction environment and REPL settings: message data, signers,
//! chain data, flags, namespace policy, module admin, versions.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_db::DefView;
use kda_pact_ir::CapMeta;
use kda_pact_num::Integer;
use kda_pact_value::{Field, Guard, Hash, KeySet, KeySetPredicate, Object, PactValue, QualifiedName, Text};
use kda_pact_vm::error::Result;
use kda_pact_vm::state::{QualCap, Warning};
use kda_pact_vm::value::Closure;
use kda_pact_vm::{EvalError, Flag, Flags, Machine, NamespacePolicy, PACT_VERSION, Value, Version};

use super::{Call, string};
use crate::host::DebugFlag;

fn unit() -> Value {
  Value::Pact(PactValue::Unit)
}

/// `(env-stackframe)`. The reference returns each frame as Haskell's
/// derived `show` of its record, which has no counterpart here; only the
/// empty stack of a top-level call is answered.
pub(super) fn stack_frame(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  if m.state().stack.is_empty() {
    Ok(Value::Pact(PactValue::List(Arc::from([]))))
  } else {
    call.unsupported(m)
  }
}

/// Updates chain data field by field in key order; the environment is
/// written only once every field was accepted. In a multi-chain session
/// `chain-id` selects the chain later forms run on, and the block fields
/// are the chain's own.
pub(super) fn chain_data(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Object(o))] = args else {
    return call.args_error(m, args);
  };
  let multi_chain = call.host.session().chains.is_some();
  let mut select = None;
  let mut env = m.tx_env().clone();
  let cd = &mut env.chain;
  for (Field(k), v) in o.iter() {
    match (&**k, v) {
      ("chain-id", PactValue::String(s)) if multi_chain => {
        let id = call.host.session().chains.as_ref().and_then(|c| c.chain_id(s));
        match id {
          Some(id) => select = Some(id),
          None => return call.user_error(m, format!("env-chain-data: unknown chain id: {s}")),
        }
      },
      ("block-height" | "block-time" | "prev-block-hash", _) if multi_chain => {
        return call.user_error(
          m,
          format!("env-chain-data: {k} is the chain's own in a multi-chain session; env-mine seals blocks"),
        );
      },
      ("gas-limit", PactValue::Integer(i)) => cd.gas_limit = wrapping_u64(i),
      ("block-height", PactValue::Integer(i)) => cd.block_height = wrapping_u64(i),
      ("gas-price", PactValue::Decimal(d)) => cd.gas_price = d.clone(),
      ("chain-id", PactValue::String(s)) => cd.chain_id = s.clone(),
      ("sender", PactValue::String(s)) => cd.sender = s.clone(),
      ("prev-block-hash", PactValue::String(s)) => cd.prev_block_hash = s.clone(),
      ("block-time", PactValue::Time(t)) => cd.block_time = t.posix_micros(),
      _ => return call.user_error(m, format!("envChainData: bad public metadata value for key: {k}")),
    }
  }
  m.set_tx_env(env);
  if let Some(id) = select {
    let refused = {
      let mut s = call.host.session();
      let s = &mut *s;
      let depth = s.depth;
      match s.chains.as_mut() {
        Some(chains) if chains.broadcast_below(depth) => {
          Some("a file loaded while no chain is selected runs on every chain and cannot select one")
        },
        Some(chains) => chains.select(m, &mut s.tx, id).err(),
        None => None,
      }
    };
    if let Some(e) = refused {
      return call.user_error(m, format!("env-chain-data: {e}"));
    }
  }
  let chain = m.tx_env().chain.clone();
  if let Some(Err(err)) = call.host.with_target_mut(|rt| rt.on_env_chain_data(&chain)) {
    return Err(call.host.target_error_to_pact(m, call.span, err));
  }
  Ok(string("Updated public metadata"))
}

/// Haskell's `fromInteger` into a `Word64`: the integer modulo 2^64.
fn wrapping_u64(i: &Integer) -> u64 {
  let modulus = Integer::from(1_i64 << 32);
  let modulus = &modulus * &modulus;
  let r = i.mod_floor(&modulus).unwrap_or_default();
  let (hi, lo) = r.quot_rem(&Integer::from(1_i64 << 32)).unwrap_or_default();
  let part = |x: &Integer| x.to_i64().and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
  (part(&hi) << 32) | part(&lo)
}

/// Sets the message body after a stable-JSON round trip, as a transaction
/// payload would arrive; a value the round trip cannot carry is kept.
pub(super) fn data(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(v)] = args else {
    return call.args_error(m, args);
  };
  let data = PactValue::from_stable_json(&v.to_stable_json()).unwrap_or_else(|| v.clone());
  let mut env = m.tx_env().clone();
  env.data = data.clone();
  m.set_tx_env(env);
  call.host.with_target_mut(|rt| rt.on_env_data(&data));
  Ok(string("Setting transaction data"))
}

/// The events emitted so far, oldest first; `true` also clears them.
pub(super) fn events(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(clear))] = args else {
    return call.args_error(m, args);
  };
  let events: Vec<PactValue> = m
    .state()
    .events
    .iter()
    .map(|e| {
      let name = QualifiedName {
        name: e.name.clone(),
        module: e.module.clone(),
      };
      let fields = [
        (
          Field("module-hash".into()),
          PactValue::String(kda_pact_crypto::encode_base64url(&e.module_hash.0.0).into()),
        ),
        (Field("name".into()), PactValue::String(name.to_string().into())),
        (Field("params".into()), PactValue::List(e.args.clone().into())),
      ];
      PactValue::Object(Arc::new(Object::from_fields(fields)))
    })
    .collect();
  if *clear {
    m.state_mut().events.clear();
  }
  Ok(Value::Pact(PactValue::List(events.into())))
}

/// Sets the transaction hash to the base64url-decoded bytes, of any length.
pub(super) fn hash(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(s))] = args else {
    return call.args_error(m, args);
  };
  if call
    .host
    .session()
    .chains
    .as_ref()
    .is_some_and(crate::chains::Chains::open_here)
  {
    return call.user_error(
      m,
      "env-hash: a transaction's hash is its request key in a multi-chain session",
    );
  }
  let bytes = match kda_pact_crypto::decode_base64url(s.as_bytes()) {
    Ok(b) => b,
    Err(e) => return call.user_error(m, e.to_string()),
  };
  let mut env = m.tx_env().clone();
  env.hash = Hash(Arc::from(bytes));
  m.set_tx_env(env);
  Ok(string(format!("Set tx hash to {s}")))
}

/// Unscoped signers, one per key.
pub(super) fn keys(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::List(ks))] = args else {
    return call.args_error(m, args);
  };
  let mut signers = BTreeMap::new();
  let mut key_list = Vec::with_capacity(ks.len());
  for k in ks.iter() {
    let PactValue::String(k) = k else {
      return call.args_error(m, &[Value::Pact(k.clone())]);
    };
    key_list.push(k.clone());
    signers.insert(k.clone(), Vec::new());
  }
  let mut env = m.tx_env().clone();
  env.signers = signers;
  m.set_tx_env(env);
  call.host.with_target_mut(|rt| rt.on_env_keys(&key_list));
  Ok(string("Setting transaction keys"))
}

/// `{key-field: string, "caps": [capability]}` objects as signers or
/// verifiers, the last of duplicate names winning.
fn scoped(list: &[PactValue], key_field: &str) -> Option<BTreeMap<Text, Vec<QualCap>>> {
  let mut out = BTreeMap::new();
  for item in list {
    let PactValue::Object(o) = item else { return None };
    let Some(PactValue::String(key)) = o.get(key_field) else {
      return None;
    };
    let Some(PactValue::List(caps)) = o.get("caps") else {
      return None;
    };
    let mut scope: Vec<QualCap> = Vec::new();
    for c in caps.iter() {
      let PactValue::CapToken(t) = c else { return None };
      let cap = QualCap {
        name: QualifiedName {
          name: t.name.name.clone(),
          module: t.name.module.clone(),
        },
        args: t.args.clone(),
      };
      if !scope.contains(&cap) {
        scope.push(cap);
      }
    }
    out.insert(key.clone(), scope);
  }
  Some(out)
}

pub(super) fn sigs(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::List(list))] = args else {
    return call.args_error(m, args);
  };
  let Some(signers) = scoped(list, "key") else {
    return call.user_error(m, "env-sigs: Expected object with 'key': string, 'caps': [capability]");
  };
  let mut env = m.tx_env().clone();
  env.signers = signers;
  m.set_tx_env(env);
  Ok(string("Setting transaction signatures/caps"))
}

pub(super) fn verifiers(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::List(list))] = args else {
    return call.args_error(m, args);
  };
  let Some(verifiers) = scoped(list, "name") else {
    return call.native_failure(m, "Expected object with 'name': string, 'caps': [capability]");
  };
  let mut env = m.tx_env().clone();
  env.verifiers = verifiers;
  m.set_tx_env(env);
  Ok(string("Setting transaction verifiers/caps"))
}

/// Replaces the flag set with the recognised names, warns about the rest,
/// and returns the recognised names in argument order.
pub(super) fn exec_config(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::List(names))] = args else {
    return call.args_error(m, args);
  };
  let mut flags = Flags::default();
  let mut known = Vec::new();
  let mut unknown: Vec<String> = Vec::new();
  for n in names.iter() {
    let PactValue::String(s) = n else {
      return call.args_error(m, &[Value::Pact(n.clone())]);
    };
    match Flag::from_name(s) {
      Some(f) => {
        flags = flags.with(f);
        known.push(PactValue::String(s.clone()));
      },
      None => unknown.push(s.to_string()),
    }
  }
  if !unknown.is_empty() {
    m.state_mut().warnings.push(Warning {
      span: call.span.clone(),
      text: format!("Repl flags not recognized: {}", unknown.join(", ")).into(),
    });
  }
  let mut env = m.tx_env().clone();
  env.flags = flags;
  m.set_tx_env(env);
  Ok(Value::Pact(PactValue::List(known.into())))
}

/// Installs the smart policy with a module `defun` of two parameters as
/// the namespace manager.
pub(super) fn namespace_policy(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(allow_root)), Value::Closure(c)] = args else {
    return call.args_error(m, args);
  };
  let Closure::Defun(d) = &**c else {
    return call.args_error(m, args);
  };
  let DefView::Defun(defun) = d.def.view() else {
    return call.user_error(m, "invalid namespace manager function type");
  };
  if defun.args.len() != 2 {
    return call.native_failure(m, "Namespace manager function has invalid argument length");
  }
  let mut env = m.tx_env().clone();
  env.namespace_policy = NamespacePolicy::Smart {
    allow_root: *allow_root,
    manager: QualifiedName {
      name: d.fqn.name.clone(),
      module: d.fqn.module.clone(),
    },
  };
  m.set_tx_env(env);
  Ok(string("Installed namespace policy"))
}

pub(super) fn enable_repl_natives(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(enabled))] = args else {
    return call.args_error(m, args);
  };
  call.host.session().natives_in_modules = *enabled;
  Ok(string(if *enabled {
    "repl natives enabled"
  } else {
    "repl natives disabled"
  }))
}

/// Grants module admin without running the module's governance.
pub(super) fn module_admin(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::ModRef(r))] = args else {
    return call.args_error(m, args);
  };
  m.state_mut().caps.module_admin.insert(r.module.clone());
  Ok(string(format!("Acquired module admin for: {}", r.module)))
}

/// Toggles the named debug flags (`all` toggles every one, `none` clears
/// them) and traces the new set. The reference then dumps its lexer, parser
/// or desugarer output for later input, in its own Haskell renderings; no
/// dump is produced here.
pub(super) fn set_debug_flag(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(flag))] = args else {
    return call.args_error(m, args);
  };
  let named: BTreeSet<DebugFlag> = match flag.trim() {
    "lexer" => BTreeSet::from([DebugFlag::Lexer]),
    "parser" => BTreeSet::from([DebugFlag::Parser]),
    "desugar" => BTreeSet::from([DebugFlag::Desugar]),
    "all" => DebugFlag::ALL.into_iter().collect(),
    "none" => BTreeSet::new(),
    other => return call.native_failure(m, format!("unrecognized flag in env-set-debug: {other}")),
  };
  let now = {
    let mut s = call.host.session();
    s.debug = if named.is_empty() {
      BTreeSet::new()
    } else {
      s.debug.symmetric_difference(&named).copied().collect()
    };
    s.debug.clone()
  };
  let rendered: Vec<&str> = now.iter().map(|f| f.name()).collect();
  call
    .host
    .trace(call.span, &format!("set debug flags to [{}]", rendered.join(", ")));
  Ok(unit())
}

/// A `keys-all` keyset of every signer's key.
pub(super) fn sig_keyset(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  let keys = m.tx_env().signers.keys().cloned().collect();
  let ks = KeySet {
    keys,
    predicate: KeySetPredicate::KeysAll,
  };
  Ok(Value::Pact(PactValue::Guard(Arc::new(Guard::KeySet(ks)))))
}

/// Acquires the capability as `with-capability` would around nothing, and
/// leaves it granted for the rest of the transaction. Anything but an
/// unmanaged capability is first installed as a signature would install
/// it, so a managed one works once per transaction and an event one fails.
pub(super) fn test_capability(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::CapToken(token))] = args else {
    return call.args_error(m, args);
  };
  let unmanaged = m
    .state()
    .loaded
    .defs
    .get(&token.name)
    .is_some_and(|d| matches!(d.view(), DefView::Cap(c) if matches!(c.meta, CapMeta::Unmanaged)));
  if !unmanaged {
    m.install_capability(call.span, token, false)?;
  }
  m.acquire_capability(call.span, token, false)?;
  Ok(unit())
}

pub(super) fn pact_version(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return call.args_error(m, args);
  }
  Ok(string(PACT_VERSION))
}

/// `(enforce-pact-version min)` and `(enforce-pact-version min max)`, both
/// bounds inclusive.
pub(super) fn enforce_pact_version(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (min, max) = match args {
    [Value::Pact(PactValue::String(min))] => (min, None),
    [Value::Pact(PactValue::String(min)), Value::Pact(PactValue::String(max))] => (min, Some(max)),
    _ => return call.args_error(m, args),
  };
  let parse = |t: &Text| Version::parse(t).ok_or_else(|| t.clone());
  let bounds = parse(min).and_then(|min| Ok((min, max.map(parse).transpose()?)));
  let (min, max) = match bounds {
    Ok(b) => b,
    Err(unparsed) => return call.eval_error(m, EvalError::EnforcePactVersionParseFailure(unparsed)),
  };
  let current = Version::current();
  if min <= current && max.as_ref().is_none_or(|v| current <= *v) {
    return Ok(Value::Pact(PactValue::Bool(true)));
  }
  call.eval_error(m, EvalError::EnforcePactVersionFailure { min, max })
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn word64_wraps() {
    assert_eq!(wrapping_u64(&Integer::from(-1)), u64::MAX);
    assert_eq!(wrapping_u64(&Integer::from(7)), 7);
  }
}

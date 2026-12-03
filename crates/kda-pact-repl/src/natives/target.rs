//! Multi-target and zero-knowledge REPL natives:
//! `env-target`, `env-witness`, `env-caller`, `env-init`, `deploy-contract`,
//! `env-zk-mode`, `env-zk-verify`, `env-privacy-audit`, `env-ledger-state`,
//! `zk-merkle-path`, `zk-audit`, `zk-stats`, `expect-privacy-clean`,
//! `expect-taint-error`, and `expect-zk-constraints`.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::{Def, Module, ModuleData};
use kda_pact_target::{
  DIAG_ZK_TAINT_LEAK, TargetId, analyze_taint, kadena_zk_profile, midnight_profile, parse_module_meta,
  zk_circuit_profile,
};
use kda_pact_value::{Field, ModuleName, Object, PactValue};
use kda_pact_vm::error::Result;
use kda_pact_vm::{EvalError, Machine, Value};

use super::test::{fail, pass, restore, show};
use super::{Call, string};
use crate::render::message;
use crate::report::Detail;
use crate::target::{
  AuditPolicy, AuditSummary, CircuitStats, ReplTargetRuntime, TargetErrorKind, TargetRuntimeError, ZkExecMode,
};

fn parse_module_arg(call: &Call<'_>, m: &Machine, v: &Value) -> Result<ModuleName> {
  match v {
    Value::Pact(PactValue::String(text)) => match ModuleName::parse(text) {
      Some(name) => Ok(name),
      None => call.native_failure(m, "invalid module name format"),
    },
    Value::Pact(PactValue::ModRef(r)) => Ok(r.module.clone()),
    _ => call.args_error(m, std::slice::from_ref(v)),
  }
}

fn parse_u64_arg(call: &Call<'_>, m: &Machine, v: &Value) -> Result<u64> {
  let Value::Pact(PactValue::Integer(i)) = v else {
    return call.args_error(m, std::slice::from_ref(v));
  };
  match i.to_string().parse::<u64>() {
    Ok(n) => Ok(n),
    Err(_) => call.native_failure(m, format!("expected non-negative 64-bit integer, got {i}")),
  }
}

fn target_err<T>(call: &Call<'_>, m: &Machine, err: TargetRuntimeError) -> Result<T> {
  Err(call.host.target_error_to_pact(m, call.span, err))
}

fn require_target_mut<R>(
  call: &Call<'_>,
  m: &Machine,
  f: impl FnOnce(&mut (dyn ReplTargetRuntime + 'static)) -> std::result::Result<R, TargetRuntimeError>,
) -> Result<R> {
  match call.host.with_target_mut(f) {
    Some(Ok(v)) => Ok(v),
    Some(Err(err)) => target_err(call, m, err),
    None => target_err(
      call,
      m,
      TargetRuntimeError::unsupported(format!("{} requires an active target runtime", call.native.name())),
    ),
  }
}

fn require_target<R>(
  call: &Call<'_>,
  m: &Machine,
  f: impl FnOnce(&(dyn ReplTargetRuntime + 'static)) -> std::result::Result<R, TargetRuntimeError>,
) -> Result<R> {
  match call.host.with_target(f) {
    Some(Ok(v)) => Ok(v),
    Some(Err(err)) => target_err(call, m, err),
    None => target_err(
      call,
      m,
      TargetRuntimeError::unsupported(format!("{} requires an active target runtime", call.native.name())),
    ),
  }
}

/// `(env-target)` and `(env-target target)`.
pub(super) fn env_target(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  match args {
    [] => Ok(string(call.host.target_id().as_str())),
    [Value::Pact(PactValue::String(name))] => {
      let id = TargetId::new(&**name);
      call.host.set_target(m, id.clone());
      Ok(string(format!("Set target to {id}")))
    },
    _ => call.args_error(m, args),
  }
}

/// `(env-witness { ... })`.
pub(super) fn env_witness(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Object(obj))] = args else {
    return call.args_error(m, args);
  };
  let mut values = BTreeMap::new();
  for (Field(k), v) in obj.iter() {
    values.insert(k.to_string(), v.clone());
  }
  if values.is_empty() {
    call.host.with_target_mut(ReplTargetRuntime::clear_witnesses);
    return Ok(string("Cleared witness values"));
  }
  if let Some(Err(err)) = call.host.with_target_mut(|rt| rt.set_witnesses(&values)) {
    return target_err(call, m, err);
  }
  Ok(string("Updated witness values"))
}

/// `(env-caller caller-hex)`.
pub(super) fn env_caller(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(caller_hex))] = args else {
    return call.args_error(m, args);
  };
  require_target_mut(call, m, |rt| rt.set_caller(caller_hex))?;
  Ok(string(format!("Set caller to {caller_hex}")))
}

/// `(env-init data)`.
pub(super) fn env_init(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(data)] = args else {
    return call.args_error(m, args);
  };
  require_target_mut(call, m, |rt| rt.set_init_data(data))?;
  Ok(string("Set contract init data"))
}

/// `(deploy-contract module args)`.
pub(super) fn deploy_contract(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [mod_arg, Value::Pact(PactValue::List(init_args))] = args else {
    return call.args_error(m, args);
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let Some(res) = call
    .host
    .with_target_mut(|rt| rt.deploy_contract(m, &module, init_args))
  else {
    return target_err(
      call,
      m,
      TargetRuntimeError::unsupported("deploy-contract requires an active target runtime"),
    );
  };
  match res {
    Ok(val) => Ok(Value::Pact(val)),
    Err(err) => target_err(call, m, err),
  }
}

/// `(env-zk-mode mode)` where `mode` is `"check"`, `"prove"`, or `"prove-onchain"`.
pub(super) fn env_zk_mode(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(raw))] = args else {
    return call.args_error(m, args);
  };
  let Some(mode) = ZkExecMode::parse(raw) else {
    return call.native_failure(
      m,
      format!("unrecognized zk mode '{raw}'; expected 'check', 'prove', or 'prove-onchain'"),
    );
  };
  call.host.set_zk_mode_option(mode);
  if let Some(Err(err)) = call.host.with_target_mut(|rt| rt.set_zk_mode(mode)) {
    return target_err(call, m, err);
  }
  Ok(string(format!("Set ZK mode to {}", mode.as_str())))
}

/// `(env-zk-verify enabled)`.
pub(super) fn env_zk_verify(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::Bool(enabled))] = args else {
    return call.args_error(m, args);
  };
  call.host.set_verify_zkir_option(*enabled);
  if let Some(Err(err)) = call.host.with_target_mut(|rt| rt.set_verify_zkir(*enabled)) {
    return target_err(call, m, err);
  }
  Ok(string(if *enabled {
    "Enabled ZKIR verification"
  } else {
    "Disabled ZKIR verification"
  }))
}

/// `(env-privacy-audit policy)` where `policy` is `"off"`, `"report"`, or `"fail"`.
pub(super) fn env_privacy_audit(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [Value::Pact(PactValue::String(raw))] = args else {
    return call.args_error(m, args);
  };
  let Some(policy) = AuditPolicy::parse(raw) else {
    return call.native_failure(
      m,
      format!("unrecognized privacy audit policy '{raw}'; expected 'off', 'report', or 'fail'"),
    );
  };
  call.host.set_privacy_audit_option(policy);
  if let Some(Err(err)) = call.host.with_target_mut(|rt| rt.set_privacy_audit(policy)) {
    return target_err(call, m, err);
  }
  Ok(string(format!("Set privacy audit policy to {}", policy.as_str())))
}

/// `(env-ledger-state module)` and `(env-ledger-state module field)`.
pub(super) fn env_ledger_state(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (mod_arg, field) = match args {
    [mod_arg] => (mod_arg, None),
    [mod_arg, Value::Pact(PactValue::String(field))] => (mod_arg, Some(&**field)),
    _ => return call.args_error(m, args),
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let val = require_target(call, m, |rt| rt.read_ledger_state(&module, field))?;
  Ok(Value::Pact(val))
}

/// `(zk-merkle-path module field leaf)` and `(zk-merkle-path module field leaf index)`.
pub(super) fn zk_merkle_path(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (mod_arg, field, leaf, index) = match args {
    [mod_arg, Value::Pact(PactValue::String(field)), Value::Pact(leaf)] => (mod_arg, &**field, leaf, None),
    [
      mod_arg,
      Value::Pact(PactValue::String(field)),
      Value::Pact(leaf),
      idx_val,
    ] => {
      let idx = parse_u64_arg(call, m, idx_val)?;
      (mod_arg, &**field, leaf, Some(idx))
    },
    _ => return call.args_error(m, args),
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let val = require_target(call, m, |rt| rt.merkle_path(&module, field, leaf, index))?;
  Ok(Value::Pact(val))
}

fn load_ir_module(m: &mut Machine, name: &ModuleName) -> Option<ModuleData> {
  if let Some(stored) = m.state().loaded.modules.get(name) {
    return Some(stored.module.clone());
  }
  m.db_mut()
    .read_module(name)
    .ok()
    .flatten()
    .map(|(s, _)| s.module.clone())
}

fn def_span_for(module: &Module, fn_name: &str) -> Option<kda_pact_ir::Span> {
  module.defs.iter().find_map(|d| match d {
    Def::Defun(f) if &*f.spec.name == fn_name => Some(f.span.clone()),
    Def::Cap(c) if &*c.spec.name == fn_name => Some(c.span.clone()),
    Def::Pact(p) if &*p.spec.name == fn_name => Some(p.span.clone()),
    _ => None,
  })
}

fn span_contains(outer: &kda_pact_ir::Span, inner: &kda_pact_ir::Span) -> bool {
  let at = |p: kda_pact_ir::LineCol| (p.line, p.col);
  outer.source == inner.source && at(outer.start) <= at(inner.start) && at(inner.end) <= at(outer.end)
}

fn static_audit(call: &Call<'_>, m: &mut Machine, module: &ModuleName, fn_name: Option<&str>) -> Result<AuditSummary> {
  let ir_module = match load_ir_module(m, module) {
    Some(ModuleData::Module(ir)) => ir,
    Some(ModuleData::Interface(_)) => return call.eval_error(m, EvalError::ExpectedModule(module.clone())),
    None => return call.eval_error(m, EvalError::ModuleDoesNotExist(module.clone())),
  };
  let target_id = call.host.target_id();
  let profile = if target_id == TargetId::midnight() {
    midnight_profile()
  } else if target_id == TargetId::zk_circuit() {
    zk_circuit_profile()
  } else {
    kadena_zk_profile()
  };
  let (meta, meta_diags) = parse_module_meta(&ir_module);
  let mut diags = meta_diags;
  diags.extend(analyze_taint(&ir_module, &meta, &profile));
  if let Some(f) = fn_name {
    let fn_span = def_span_for(&ir_module, f);
    diags.retain(|d| {
      fn_span
        .as_ref()
        .zip(d.span.as_ref())
        .is_some_and(|(outer, inner)| span_contains(outer, inner))
        || d.message.contains(f)
    });
  }
  let findings: Vec<String> = diags.iter().map(|d| format!("[{}] {}", d.code, d.message)).collect();
  let clean = findings.is_empty();
  let raw = PactValue::Object(Arc::new(Object::from_fields([
    (Field("target".into()), PactValue::String(target_id.as_str().into())),
    (Field("module".into()), PactValue::String(module.to_string().into())),
    (Field("clean".into()), PactValue::Bool(clean)),
    (
      Field("findings".into()),
      PactValue::List(findings.iter().cloned().map(|s| PactValue::String(s.into())).collect()),
    ),
  ])));
  Ok(AuditSummary {
    target: target_id.to_string(),
    module: module.to_string(),
    clean,
    findings,
    raw,
  })
}

fn run_audit(call: &Call<'_>, m: &mut Machine, module: &ModuleName, fn_name: Option<&str>) -> Result<AuditSummary> {
  if let Some(res) = call.host.with_target(|rt| rt.audit_module(module, fn_name)) {
    return res.map_err(|err| call.host.target_error_to_pact(m, call.span, err));
  }
  static_audit(call, m, module, fn_name)
}

/// `(zk-audit module)` and `(zk-audit module fn)`.
pub(super) fn zk_audit(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (mod_arg, fn_name) = match args {
    [mod_arg] => (mod_arg, None),
    [mod_arg, Value::Pact(PactValue::String(f))] => (mod_arg, Some(&**f)),
    _ => return call.args_error(m, args),
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let summary = run_audit(call, m, &module, fn_name)?;
  Ok(Value::Pact(summary.raw))
}

/// `(zk-stats module fn)`.
pub(super) fn zk_stats(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [mod_arg, Value::Pact(PactValue::String(fn_name))] = args else {
    return call.args_error(m, args);
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let stats: CircuitStats = require_target(call, m, |rt| rt.circuit_stats(&module, fn_name))?;
  Ok(Value::Pact(stats.raw))
}

/// `(expect-privacy-clean module)` and `(expect-privacy-clean module fn)`.
pub(super) fn expect_privacy_clean(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let (mod_arg, fn_name) = match args {
    [mod_arg] => (mod_arg, None),
    [mod_arg, Value::Pact(PactValue::String(f))] => (mod_arg, Some(&**f)),
    _ => return call.args_error(m, args),
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let test_name = match fn_name {
    Some(f) => format!("{module}.{f}"),
    None => module.to_string(),
  };
  let summary = match call.host.with_target(|rt| rt.audit_module(&module, fn_name)) {
    Some(Ok(s)) => s,
    Some(Err(err)) if err.kind == TargetErrorKind::PrivacyAuditFailed => AuditSummary {
      target: call.host.target_id().to_string(),
      module: module.to_string(),
      clean: false,
      findings: vec![err.message],
      raw: PactValue::Unit,
    },
    Some(Err(err)) => return target_err(call, m, err),
    None => static_audit(call, m, &module, fn_name)?,
  };
  if summary.clean {
    Ok(pass(
      call,
      &test_name,
      format!("Expect-privacy-clean: success {test_name}"),
    ))
  } else {
    let joined = summary.findings.join("; ");
    let text = format!("FAILURE: {test_name}: privacy audit reported findings: {joined}");
    Ok(fail(
      call,
      &test_name,
      text,
      Detail {
        expected: Some("clean privacy audit".to_owned()),
        actual: Some(joined),
        ..Detail::default()
      },
    ))
  }
}

/// `(expect-taint-error name expr)` and `(expect-taint-error name msg expr)`.
pub(super) fn expect_taint_error(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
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
      let target_kind = call.host.take_last_target_error();
      restore(m, saved);
      call.host.target_revert(target_snap);
      let got = message(&e);
      let is_taint = target_kind == Some(TargetErrorKind::TaintLeak)
        || got.to_ascii_lowercase().contains("taint")
        || got.contains(DIAG_ZK_TAINT_LEAK);
      if !is_taint {
        return Ok(fail(
          call,
          name,
          format!("FAILURE: {name}: expected taint error, got '{got}'"),
          Detail {
            expected: Some("taint error".to_owned()),
            ..Detail::caught(&e)
          },
        ));
      }
      Ok(match needle {
        Some(msg) if !got.contains(&**msg) => fail(
          call,
          name,
          format!("FAILURE: {name}: expected taint error message '{msg}', got '{got}'"),
          Detail {
            expected: Some(msg.to_string()),
            ..Detail::caught(&e)
          },
        ),
        _ => pass(call, name, format!("Expect-taint-error: success {name}")),
      })
    },
    (Err(e), _) => Err(e),
    (Ok(v), None) => Ok(fail(
      call,
      name,
      format!("FAILURE: {name}: expected taint error, got result: {}", show(&v)),
      Detail {
        expected: Some("taint error".to_owned()),
        actual: Some(show(&v)),
        ..Detail::default()
      },
    )),
    (Ok(v), Some(msg)) => Ok(fail(
      call,
      name,
      format!(
        "FAILURE: {name}: expected taint error '{msg}', got result: {}",
        show(&v)
      ),
      Detail {
        expected: Some(msg.to_string()),
        actual: Some(show(&v)),
        ..Detail::default()
      },
    )),
  }
}

/// `(expect-zk-constraints name module fn max-constraints)`.
pub(super) fn expect_zk_constraints(call: &Call<'_>, m: &mut Machine, args: &[Value]) -> Result<Value> {
  let [
    Value::Pact(PactValue::String(name)),
    mod_arg,
    Value::Pact(PactValue::String(fn_name)),
    max_val,
  ] = args
  else {
    return call.args_error(m, args);
  };
  let module = parse_module_arg(call, m, mod_arg)?;
  let max = parse_u64_arg(call, m, max_val)?;
  let stats = require_target(call, m, |rt| rt.circuit_stats(&module, fn_name))?;
  if stats.constraint_or_instr_count <= max {
    Ok(pass(
      call,
      name,
      format!(
        "Expect-zk-constraints: success {name} ({} <= {max})",
        stats.constraint_or_instr_count
      ),
    ))
  } else {
    let text = format!(
      "FAILURE: {name}: expected <= {max} constraints for {module}.{fn_name}, got {}",
      stats.constraint_or_instr_count
    );
    Ok(fail(
      call,
      name,
      text,
      Detail {
        expected: Some(format!("<= {max}")),
        actual: Some(stats.constraint_or_instr_count.to_string()),
        ..Detail::default()
      },
    ))
  }
}

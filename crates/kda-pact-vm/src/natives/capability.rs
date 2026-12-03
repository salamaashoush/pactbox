//! Capability natives.

use kda_pact_db::DefView;
use kda_pact_ir::CapMeta;
use kda_pact_value::PactValue as P;

use super::{Cx, boolean, string};
use crate::caps::{After, Pop};
use crate::env::Flag;
use crate::error::{EvalError, Result, UserError};
use crate::gas::GasArgs;
use crate::machine::{Machine, qualified};
use crate::state::{PactEvent, QualCap};
use crate::value::Value::{self, Pact as V};

pub(super) fn require_capability(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::CapToken(t))] = args else {
    return m.args_error(cx, args);
  };
  let n: usize = m.state.caps.slots.iter().map(|s| 1 + s.composed.len()).sum();
  m.charge(cx.span, GasArgs::RequireCapability(n))?;
  let cap = QualCap {
    name: qualified(&t.name),
    args: t.args.clone(),
  };
  if m.state.caps.is_granted(&cap) {
    Ok(boolean(true))
  } else {
    m.fail_user(cx.span, UserError::CapabilityNotGranted(cap))
  }
}

pub(super) fn compose_capability(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::CapToken(t))] = args else {
    return m.args_error(cx, args);
  };
  m.stack_top_is_defcap(cx)?;
  let cap = QualCap {
    name: qualified(&t.name),
    args: t.args.clone(),
  };
  if m.state.caps.is_managed_in_flight(&cap) {
    return m.fail(cx.span, EvalError::RuntimeRecursionDetected(cap.name));
  }
  if m.state.caps.is_granted(&cap) {
    return Ok(boolean(true));
  }
  if !m.flag(Flag::DisablePact54Fix) {
    m.guard_module_call(cx.span, &t.name.module)?;
  }
  m.eval_cap(cx.span, &cx.ctx, t, Pop::Composed, true, After::Value(boolean(true)))
}

pub(super) fn install_capability(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::CapToken(t))] = args else {
    return m.args_error(cx, args);
  };
  if cx.ctx.in_cap {
    return m.fail(cx.span, EvalError::FormIllegalWithinDefcap("install-capability"));
  }
  m.install_cap(cx.span, t, true)?;
  Ok(string("Installed capability"))
}

pub(super) fn emit_event(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::CapToken(t))] = args else {
    return m.args_error(cx, args);
  };
  m.guard_module_call(cx.span, &t.name.module)?;
  let def = m.defcap(cx.span, &t.name)?;
  if let DefView::Cap(c) = def.view()
    && c.meta == CapMeta::Unmanaged
  {
    return m.fail(cx.span, EvalError::InvalidEventCap(t.name.clone()));
  }
  let mut hash = t.name.hash.clone();
  if m.flag(Flag::EnableLegacyEventHashes) {
    hash = m.get_module(cx.span, &t.name.module)?.hash.clone();
  }
  m.emit_event_checked(
    cx.span,
    PactEvent {
      name: t.name.name.clone(),
      args: t.args.clone(),
      module: t.name.module.clone(),
      module_hash: hash,
    },
  )?;
  Ok(boolean(true))
}

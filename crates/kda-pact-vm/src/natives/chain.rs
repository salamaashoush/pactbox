//! Message data, chain data, the transaction hash, SPV and verifiers.

use std::sync::Arc;

use kda_pact_num::{Decimal, Integer, Rounding};
use kda_pact_value::{Field, Object, PactValue as P, Time};

use super::{Cx, boolean, string};
use crate::error::{EvalError, Result, UserError};
use crate::gas::{GasArgs, ObjOp, StrOp};
use crate::machine::Machine;
use crate::state::FrameKind;
use crate::value::Value::{self, Pact as V};

impl Machine {
  /// Looks a key up in the message data, charging for the lookup. `None`
  /// when the data is not an object or lacks the key.
  pub(super) fn read_data(&mut self, cx: &Cx<'_>, key: &str) -> Result<Option<P>> {
    let P::Object(o) = &self.env.data else { return Ok(None) };
    let o = o.clone();
    self.charge(cx.span, GasArgs::ObjOp(ObjOp::Lookup(key, o.len())))?;
    Ok(o.get(key).cloned())
  }

  pub(super) fn read_failure<T>(&self, cx: &Cx<'_>) -> Result<T> {
    self.fail_user(cx.span, UserError::EnvReadFunctionFailure(cx.b.name()))
  }
}

pub(super) fn read_msg(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [] => Ok(V(m.env.data.clone())),
    [V(P::String(k))] => match m.read_data(cx, k)? {
      Some(v) => Ok(V(v)),
      None => m.read_failure(cx),
    },
    _ => m.args_error(cx, args),
  }
}

/// `parseNumLiteral`: `-?[0-9]+(\.[0-9]+)?` in ASCII digits.
fn parse_number(s: &str) -> Option<P> {
  let digits = s.strip_prefix('-').unwrap_or(s);
  let (whole, frac) = match digits.split_once('.') {
    Some((w, f)) => (w, Some(f)),
    None => (digits, None),
  };
  let ok = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
  if !ok(whole) || frac.is_some_and(|f| !ok(f) || f.len() > 255) {
    return None;
  }
  match frac {
    None => Integer::parse(s).map(P::Integer),
    Some(_) => Decimal::parse(s).map(P::Decimal),
  }
}

pub(super) fn read_integer(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k))] = args else {
    return m.args_error(cx, args);
  };
  match &m.read_data(cx, k)? {
    Some(P::Integer(i)) => Ok(V(P::Integer(i.clone()))),
    Some(P::Decimal(d)) => Ok(V(P::Integer(d.round_with(Rounding::HalfEven, 0).mantissa().clone()))),
    Some(P::String(raw)) => {
      m.charge_with(cx.span, || GasArgs::StrOp(StrOp::ConvToInt(raw.chars().count())))?;
      match parse_number(raw) {
        Some(i @ P::Integer(_)) => Ok(V(i)),
        _ => m.read_failure(cx),
      }
    },
    _ => m.read_failure(cx),
  }
}

pub(super) fn read_decimal(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k))] = args else {
    return m.args_error(cx, args);
  };
  match &m.read_data(cx, k)? {
    Some(d @ P::Decimal(_)) => Ok(V(d.clone())),
    Some(P::Integer(i)) => Ok(V(P::Decimal(Decimal::from_integer(i.clone())))),
    Some(P::String(raw)) => {
      m.charge_with(cx.span, || GasArgs::StrOp(StrOp::ConvToInt(raw.chars().count())))?;
      match &parse_number(raw) {
        Some(P::Integer(i)) => Ok(V(P::Decimal(Decimal::from_integer(i.clone())))),
        Some(d @ P::Decimal(_)) => Ok(V(d.clone())),
        _ => m.read_failure(cx),
      }
    },
    _ => m.read_failure(cx),
  }
}

pub(super) fn read_string(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k))] = args else {
    return m.args_error(cx, args);
  };
  match m.read_data(cx, k)? {
    Some(s @ P::String(_)) => Ok(V(s)),
    _ => m.read_failure(cx),
  }
}

pub(super) fn chain_data(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return m.args_error(cx, args);
  }
  let c = &m.env.chain;
  let int = |n: u64| P::Integer(Integer::from(i64::try_from(n).unwrap_or(i64::MAX)));
  let fields = [
    ("chain-id", P::String(c.chain_id.clone())),
    ("block-height", int(c.block_height)),
    ("block-time", P::Time(Time::from_posix_micros(c.block_time))),
    ("prev-block-hash", P::String(c.prev_block_hash.clone())),
    ("sender", P::String(c.sender.clone())),
    ("gas-limit", int(c.gas_limit)),
    ("gas-price", P::Decimal(c.gas_price.clone())),
  ];
  Ok(V(P::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  )))))
}

pub(super) fn tx_hash(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  if !args.is_empty() {
    return m.args_error(cx, args);
  }
  Ok(string(kda_pact_crypto::encode_base64url(&m.env.hash.0)))
}

pub(super) fn verify_spv(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(proof_type)), V(P::Object(payload))] = args else {
    return m.args_error(cx, args);
  };
  let Some(spv) = m.spv.clone() else {
    return m.fail(
      cx.span,
      EvalError::SpvVerification("SPV verification not supported".into()),
    );
  };
  match spv.verify(proof_type, payload) {
    Ok(o) => Ok(V(P::Object(Arc::new(o)))),
    Err(e) => m.fail(cx.span, EvalError::SpvVerification(e)),
  }
}

pub(super) fn enforce_verifier(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(name))] = args else {
    return m.args_error(cx, args);
  };
  m.stack_top_is_defcap(cx)?;
  let Some(caps) = m.env.verifiers.get(name) else {
    return m.fail_user(
      cx.span,
      UserError::VerifierFailure(name.clone(), "not in transaction".into()),
    );
  };
  if m.state.caps.being_evaluated.iter().any(|c| caps.contains(c)) {
    Ok(boolean(true))
  } else {
    m.fail_user(cx.span, UserError::VerifierFailure(name.clone(), "not in scope".into()))
  }
}

impl Machine {
  /// `enforceStackTopIsDefcap`.
  pub(super) fn stack_top_is_defcap(&self, cx: &Cx<'_>) -> Result<()> {
    match self.state.stack.last() {
      Some(f) if f.kind == FrameKind::Defcap => Ok(()),
      _ => self.native_error(cx, "native must be called within a defcap body"),
    }
  }
}

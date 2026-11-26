//! Hyperlane message ids and ERC-20 token messages.

use std::sync::Arc;

use kda_pact_num::{Decimal, Integer, Rounding};
use kda_pact_value::{Field, Object, PactValue as P};

use super::{Cx, string};
use crate::error::{EvalError, HyperlaneDecodeError, HyperlaneError, Result};
use crate::gas::GasArgs;
use crate::machine::Machine;
use crate::value::Value::{self, Pact as V};

/// `2^bits` as an integer.
fn power_of_two(bits: u32) -> Integer {
  Integer::from(2).pow(bits)
}

/// The low `width` bytes of a non-negative integer, big-endian.
fn be_bytes(n: &Integer, width: usize) -> Vec<u8> {
  let byte = Integer::from(256);
  let mut out = vec![0u8; width];
  let mut cur = n.clone();
  for slot in out.iter_mut().rev() {
    let (quot, rem) = cur.quot_rem(&byte).unwrap_or((Integer::ZERO, Integer::ZERO));
    *slot = u8::try_from(rem.to_i64().unwrap_or(0)).unwrap_or(0);
    cur = quot;
  }
  out
}

fn from_be_bytes(bytes: &[u8]) -> Integer {
  let byte = Integer::from(256);
  bytes
    .iter()
    .fold(Integer::ZERO, |acc, b| &(&acc * &byte) + &Integer::from(i64::from(*b)))
}

fn field<'a>(o: &'a Object, key: &str) -> std::result::Result<&'a P, HyperlaneError> {
  o.get(key).ok_or_else(|| HyperlaneError::FailedToFindKey(key.into()))
}

fn text<'a>(o: &'a Object, key: &str) -> std::result::Result<&'a str, HyperlaneError> {
  match field(o, key)? {
    P::String(s) => Ok(s),
    _ => Err(HyperlaneError::FailedToFindKey(key.into())),
  }
}

/// An integer field that must fit an unsigned type of `bytes` bytes.
fn uint(o: &Object, key: &str, bytes: u32) -> std::result::Result<Vec<u8>, HyperlaneError> {
  let P::Integer(i) = field(o, key)? else {
    return Err(HyperlaneError::FailedToFindKey(key.into()));
  };
  if i.signum() < 0 || *i >= power_of_two(bytes * 8) {
    return Err(HyperlaneError::NumberOutOfBounds(key.into()));
  }
  Ok(be_bytes(i, bytes as usize))
}

fn base64(o: &Object, key: &str, size: Option<usize>) -> std::result::Result<Vec<u8>, HyperlaneError> {
  let s = text(o, key)?;
  let bytes = kda_pact_crypto::decode_base64url(s.as_bytes()).map_err(|_| HyperlaneError::InvalidBase64(key.into()))?;
  match size {
    Some(n) if bytes.len() != n => Err(HyperlaneError::IncorrectSize(key.into(), n, bytes.len())),
    _ => Ok(bytes),
  }
}

/// The packed message: version, nonce, origin domain, sender, destination
/// domain, recipient, body.
fn pack_message(o: &Object) -> std::result::Result<Vec<u8>, HyperlaneError> {
  let mut out = uint(o, "version", 1)?;
  out.extend(uint(o, "nonce", 4)?);
  out.extend(uint(o, "originDomain", 4)?);
  out.extend(base64(o, "sender", Some(32))?);
  out.extend(uint(o, "destinationDomain", 4)?);
  out.extend(base64(o, "recipient", Some(32))?);
  out.extend(base64(o, "messageBody", None)?);
  Ok(out)
}

pub(super) fn message_id(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Object(o))] = args else {
    return m.args_error(cx, args);
  };
  let packed = match pack_message(o) {
    Ok(p) => p,
    Err(e) => return m.fail(cx.span, EvalError::Hyperlane(e)),
  };
  let id = kda_pact_crypto::encode_base64url(&kda_pact_crypto::keccak256(&packed));
  m.charge(cx.span, GasArgs::HyperlaneMessageId(id.len()))?;
  Ok(string(id))
}

/// `Text.decimal` at `Word16`: the leading digits, wrapping.
fn chain_id(s: &str) -> std::result::Result<u16, HyperlaneError> {
  let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
  if digits.is_empty() {
    return Err(HyperlaneError::InvalidChainId(
      "input does not start with a digit".into(),
    ));
  }
  Ok(
    digits
      .bytes()
      .fold(0u16, |acc, d| acc.wrapping_mul(10).wrapping_add(u16::from(d - b'0'))),
  )
}

fn encode_token(o: &Object) -> std::result::Result<String, HyperlaneError> {
  let recipient = base64(o, "recipient", None)?;
  let P::Decimal(amount) = field(o, "amount")? else {
    return Err(HyperlaneError::FailedToFindKey("amount".into()));
  };
  let cid = chain_id(text(o, "chainId")?)?;
  let rounded = amount.round_with(Rounding::HalfEven, 0).mantissa().clone();
  let wrapped = rounded.mod_floor(&power_of_two(256)).unwrap_or(Integer::ZERO);
  let mut out = be_bytes(&wrapped, 32);
  out.extend(cid.to_be_bytes());
  out.extend(recipient);
  Ok(kda_pact_crypto::encode_base64url(&out))
}

pub(super) fn encode_token_message(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Object(o))] = args else {
    return m.args_error(cx, args);
  };
  match encode_token(o) {
    Ok(s) => {
      m.charge_with(cx.span, || GasArgs::HyperlaneTokenMessage(s.chars().count()))?;
      Ok(string(s))
    },
    Err(e) => m.fail(cx.span, EvalError::Hyperlane(e)),
  }
}

pub(super) fn decode_token_message(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::HyperlaneTokenMessage(s.chars().count()))?;
  let Ok(bytes) = kda_pact_crypto::decode_base64url(s.as_bytes()) else {
    return m.fail(cx.span, EvalError::HyperlaneDecode(HyperlaneDecodeError::Base64));
  };
  if bytes.len() < 34 {
    return m.fail(cx.span, EvalError::HyperlaneDecode(HyperlaneDecodeError::Binary));
  }
  let amount = from_be_bytes(&bytes[..32]);
  let cid = u16::from_be_bytes([bytes[32], bytes[33]]);
  let recipient = std::str::from_utf8(&bytes[34..])
    .ok()
    .and_then(P::from_stable_json)
    .filter(|v| matches!(v, P::Guard(_)));
  let Some(recipient) = recipient else {
    return m.fail(
      cx.span,
      EvalError::HyperlaneDecode(HyperlaneDecodeError::ParseRecipient),
    );
  };
  let wei = Decimal::from_integer(Integer::ten_pow(18));
  let amount = Decimal::from_integer(amount).div(&wei).unwrap_or_default();
  let fields = [
    ("recipient", recipient),
    ("amount", P::Decimal(amount)),
    ("chainId", P::String(cid.to_string().into())),
  ];
  Ok(V(P::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  )))))
}

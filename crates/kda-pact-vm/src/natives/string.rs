//! Strings, number conversions, base64, `show` and `hash`.

use kda_pact_ir::Builtin;
use kda_pact_num::Integer;
use kda_pact_value::PactValue as P;

use super::{Cx, boolean, count, string};
use crate::error::{EvalError, Result};
use crate::gas::{Concat, GasArgs, HashOp, StrOp};

use crate::machine::{Machine, len_int, word_int};
use crate::value::Value::{self, Pact as V};

#[inline]
fn char_len(s: &str) -> usize {
  if s.is_ascii() { s.len() } else { s.chars().count() }
}

pub(super) fn concat(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  if l.is_empty() {
    return Ok(string(""));
  }
  let mut total_bytes = 0usize;
  let mut total_chars = 0usize;
  for v in l.iter() {
    match v {
      P::String(s) => {
        total_bytes += s.len();
        total_chars += char_len(s);
      },
      other => {
        let _ = m.as_string(cx, other)?;
      },
    }
  }
  m.charge(
    cx.span,
    GasArgs::Concat(Concat::TextList(len_int(total_chars), len_int(l.len()))),
  )?;
  let mut out = String::with_capacity(total_bytes);
  for v in l.iter() {
    if let P::String(s) = v {
      out.push_str(s);
    }
  }
  Ok(string(out))
}

pub(super) fn format(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(template)), V(P::List(items))] = args else {
    return m.args_error(cx, args);
  };
  let parts: smallvec::SmallVec<[&str; 8]> = template.split("{}").collect();
  if parts.len() == 1 {
    m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(char_len(template))))?;
    return Ok(V(P::String(template.clone())));
  }
  if parts.len() > items.len() + 1 {
    return m.native_error(cx, "not enough arguments for template");
  }
  let needed = parts.len() - 1;
  let mut rendered: smallvec::SmallVec<[std::borrow::Cow<'_, str>; 8]> = smallvec::SmallVec::with_capacity(needed);
  let mut total_chars = 0usize;
  let mut total_bytes = 0usize;
  for p in &parts {
    total_chars += char_len(p);
    total_bytes += p.len();
  }
  for v in items.iter().take(needed) {
    let s = match v {
      P::String(s) => std::borrow::Cow::Borrowed(&**s),
      other => std::borrow::Cow::Owned(m.render_value(cx, other)?),
    };
    total_chars += char_len(&s);
    total_bytes += s.len();
    rendered.push(s);
  }
  m.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(total_chars))))?;
  let mut out = String::with_capacity(total_bytes);
  for (i, p) in parts.iter().enumerate() {
    out.push_str(p);
    if let Some(r) = rendered.get(i) {
      out.push_str(r);
    }
  }
  Ok(string(out))
}

impl Machine {
  /// `renderPactValue`: `show`'s text, charged by the value's size.
  pub(super) fn render_value(&mut self, cx: &Cx<'_>, v: &P) -> Result<String> {
    let size = self.size_of_value(cx.span, v)?;
    self.charge(cx.span, GasArgs::Concat(Concat::Text(word_int(size))))?;
    Ok(v.render_show())
  }
}

pub(super) fn show(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(v)] = args else {
    return m.args_error(cx, args);
  };
  let s = m.render_value(cx, v)?;
  Ok(string(s))
}

pub(super) fn str_to_list(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Explode(s.chars().count())))?;
  Ok(V(P::List(s.chars().map(|c| P::String(c.to_string().into())).collect())))
}

/// `integerLogBase base v`: the floor of the logarithm, 0 for `v <= 0`.
fn log_base(base: &Integer, v: &Integer) -> u64 {
  let mut n = 0;
  let mut cur = v.clone();
  while cur >= *base {
    cur = cur.div_floor(base).unwrap_or(Integer::ZERO);
    n += 1;
  }
  n
}

/// The big-endian bytes of a non-negative integer, at least one.
fn integer_bytes(v: &Integer) -> Vec<u8> {
  let byte = Integer::from(256);
  let mut out = Vec::new();
  let mut cur = v.clone();
  loop {
    let (q, r) = cur.quot_rem(&byte).unwrap_or((Integer::ZERO, Integer::ZERO));
    out.push(u8::try_from(r.to_i64().unwrap_or(0)).unwrap_or(0));
    if q.is_zero() {
      break;
    }
    cur = q;
  }
  out.reverse();
  out
}

pub(super) fn int_to_str(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  const HEX: &[u8; 16] = b"0123456789abcdef";
  let [V(P::Integer(base)), V(P::Integer(n))] = args else {
    return m.args_error(cx, args);
  };
  if n.signum() < 0 {
    return m.native_error(cx, "int-to-str error: cannot show negative integer");
  }
  let radix = base.to_i64().unwrap_or(0);
  if (2..=16).contains(&radix) {
    if let Some(small) = n.to_i64() {
      // Single-pass stack-buffer conversion for non-negative `i64`.
      let rad = u64::try_from(radix).unwrap_or(10);
      let mut cur = u64::try_from(small).unwrap_or(0);
      let mut buf = [0u8; 64];
      let mut pos = buf.len();
      loop {
        pos -= 1;
        buf[pos] = HEX[usize::try_from(cur % rad).unwrap_or(0)];
        cur /= rad;
        if cur == 0 {
          break;
        }
      }
      let len = (buf.len() - pos) as u64;
      m.charge(cx.span, GasArgs::Concat(Concat::Text(word_int(len))))?;
      let text = std::str::from_utf8(&buf[pos..]).unwrap_or_default();
      return Ok(string(text));
    }
    let len = 1 + log_base(base, n);
    m.charge(cx.span, GasArgs::Concat(Concat::Text(word_int(len))))?;
    let mut digits = Vec::new();
    let mut cur = n.clone();
    loop {
      let (quot, rem) = cur.quot_rem(base).unwrap_or((Integer::ZERO, Integer::ZERO));
      let digit = u32::try_from(rem.to_i64().unwrap_or(0)).unwrap_or(0);
      digits.push(char::from_digit(digit, 16).unwrap_or('0'));
      if quot.is_zero() {
        break;
      }
      cur = quot;
    }
    return Ok(string(digits.iter().rev().collect::<String>()));
  }
  if radix == 64 {
    let bytes_len = 1 + log_base(&Integer::from(256), n);
    let len = bytes_len * 4 / 3;
    m.charge(cx.span, GasArgs::Concat(Concat::Text(word_int(len))))?;
    return Ok(string(kda_pact_crypto::encode_base64url(&integer_bytes(n))));
  }
  m.native_error(cx, "invalid base for base64URL conversion")
}

pub(super) fn str_to_int(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (base, s) = match args {
    [V(P::String(s))] if cx.b == Builtin::StrToInt => (10, s),
    [V(P::Integer(b)), V(P::String(s))] => {
      let b = b.to_i64().unwrap_or(0);
      if b != 64 && !(2..=16).contains(&b) {
        return m.native_error(cx, "Base value must be >= 2 and <= 16, or 64");
      }
      (b, s)
    },
    _ => return m.args_error(cx, args),
  };
  let len = s.chars().count();
  m.charge(cx.span, GasArgs::StrOp(StrOp::Parse(len)))?;
  if len > 512 {
    return m.fail(
      cx.span,
      EvalError::Decode("Invalid input, only up to 512 length supported".into()),
    );
  }
  if base == 64 {
    return match kda_pact_crypto::decode_base64url(s.as_bytes()) {
      Ok(bytes) => {
        let byte = Integer::from(256);
        let n = bytes
          .iter()
          .fold(Integer::ZERO, |acc, b| &(&acc * &byte) + &Integer::from(i64::from(*b)));
        Ok(V(P::Integer(n)))
      },
      Err(_) => m.fail(cx.span, EvalError::Decode("invalid b64 encoding".into())),
    };
  }
  match base_str_to_int(base, s) {
    Ok(n) => Ok(V(P::Integer(n))),
    Err(e) => m.fail(cx.span, EvalError::Decode(e.into())),
  }
}

/// `baseStrToInt` for bases 2 to 16.
fn base_str_to_int(base: i64, t: &str) -> std::result::Result<Integer, String> {
  if t.is_empty() {
    return Err(format!("empty text: {t}"));
  }
  if !t.chars().all(|c| c.is_ascii_hexdigit()) {
    return Err("invalid digit: supported digits are 0-9, A-F".into());
  }
  let b = Integer::from(base);
  let mut acc = Integer::ZERO;
  for c in t.chars() {
    let val = i64::from(c.to_digit(16).unwrap_or(0));
    if val >= base {
      return Err(format!("character '{c}' is out of range for base {base}: {t}"));
    }
    acc = &(&b * &acc) + &Integer::from(val);
  }
  Ok(acc)
}

pub(super) fn is_charset(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Integer(set)), V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  match set.to_i64() {
    Some(0) => Ok(boolean(s.is_ascii())),
    Some(1) => Ok(boolean(s.chars().all(|c| u32::from(c) < 0x100))),
    _ => m.native_error(cx, "Unsupported character set"),
  }
}

pub(super) fn base64_encode(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  Ok(string(kda_pact_crypto::encode_base64url(s.as_bytes())))
}

pub(super) fn base64_decode(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::Parse(s.chars().count())))?;
  let decoded = kda_pact_crypto::decode_base64url(s.as_bytes())
    .ok()
    .and_then(|b| String::from_utf8(b).ok());
  match decoded {
    Some(t) => Ok(string(t)),
    None => m.fail(cx.span, EvalError::Decode("invalid b64 encoding".into())),
  }
}

pub(super) fn hash(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let bytes = match args {
    [V(P::String(s))] => {
      m.charge(cx.span, GasArgs::Hash(HashOp::Blake(count(s.len()))))?;
      s.as_bytes().to_vec()
    },
    [V(v)] => {
      let size = m.size_of_value(cx.span, v)?;
      m.charge(cx.span, GasArgs::Hash(HashOp::Blake(size)))?;
      v.to_stable_json().into_bytes()
    },
    _ => return m.args_error(cx, args),
  };
  Ok(string(kda_pact_crypto::PactHash::of(&bytes).to_text()))
}

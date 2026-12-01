//! Arithmetic, comparison and rounding.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;

use kda_pact_ir::Builtin;
use kda_pact_num::{Decimal, Integer, Rounding};
use kda_pact_value::PactValue as P;

use super::{Cx, boolean};
use crate::error::{EvalError, Result};
use crate::gas::{Concat, GasArgs, IntOp, Transcendental};
use crate::machine::Machine;
use crate::machine::len_int;
use crate::value::Value::{self, Pact as V};

/// Two numbers, the integer case kept apart and any mix promoted to
/// decimals, borrowing operands without cloning whenever types match.
enum Nums<'a> {
  Ints(&'a Integer, &'a Integer),
  Decs(Cow<'a, Decimal>, Cow<'a, Decimal>),
}

fn nums(args: &[Value]) -> Option<Nums<'_>> {
  let dec = |i: &Integer| Cow::Owned(Decimal::from_integer(i.clone()));
  Some(match args {
    [V(P::Integer(a)), V(P::Integer(b))] => Nums::Ints(a, b),
    [V(P::Decimal(a)), V(P::Decimal(b))] => Nums::Decs(Cow::Borrowed(a), Cow::Borrowed(b)),
    [V(P::Integer(a)), V(P::Decimal(b))] => Nums::Decs(dec(a), Cow::Borrowed(b)),
    [V(P::Decimal(a)), V(P::Integer(b))] => Nums::Decs(Cow::Borrowed(a), dec(b)),
    _ => return None,
  })
}

fn int(i: Integer) -> Value {
  V(P::Integer(i))
}

fn decimal(d: Decimal) -> Value {
  V(P::Decimal(d))
}

#[inline]
fn char_len(s: &str) -> usize {
  if s.is_ascii() { s.len() } else { s.chars().count() }
}

pub(super) fn add(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  if let Some(n) = nums(args) {
    return match n {
      Nums::Ints(a, b) => {
        m.charge(cx.span, GasArgs::integer_op(IntOp::Add, a, b))?;
        Ok(int(a + b))
      },
      Nums::Decs(a, b) => {
        m.charge(cx.span, GasArgs::integer_op(IntOp::Add, a.mantissa(), b.mantissa()))?;
        Ok(decimal(a.add(&b)))
      },
    };
  }
  match args {
    [V(P::String(a)), V(P::String(b))] => {
      m.charge_with(cx.span, || {
        GasArgs::Concat(Concat::Text(len_int(char_len(a) + char_len(b))))
      })?;
      let mut out = String::with_capacity(a.len() + b.len());
      out.push_str(a);
      out.push_str(b);
      Ok(V(P::String(out.into())))
    },
    [V(P::Object(a)), V(P::Object(b))] => {
      m.charge(cx.span, GasArgs::Concat(Concat::Object(len_int(a.len() + b.len()))))?;
      // Left-biased union in linear time over two sorted objects.
      Ok(V(P::Object(Arc::new(a.merge_left_biased(b)))))
    },
    [V(P::List(a)), V(P::List(b))] => {
      m.charge(cx.span, GasArgs::Concat(Concat::List(len_int(a.len() + b.len()))))?;
      let mut out = Vec::with_capacity(a.len() + b.len());
      out.extend_from_slice(a);
      out.extend_from_slice(b);
      Ok(V(P::List(out.into())))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn sub(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match nums(args) {
    Some(Nums::Ints(a, b)) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Sub, a, b))?;
      Ok(int(a - b))
    },
    Some(Nums::Decs(a, b)) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Sub, a.mantissa(), b.mantissa()))?;
      Ok(decimal(a.sub(&b)))
    },
    None => m.args_error(cx, args),
  }
}

pub(super) fn mul(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match nums(args) {
    Some(Nums::Ints(a, b)) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Mul, a, b))?;
      Ok(int(a * b))
    },
    Some(Nums::Decs(a, b)) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Mul, a.mantissa(), b.mantissa()))?;
      Ok(decimal(a.mul(&b)))
    },
    None => m.args_error(cx, args),
  }
}

pub(super) fn div(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match nums(args) {
    Some(Nums::Ints(a, b)) => {
      if b.is_zero() {
        return m.fail(cx.span, EvalError::Arithmetic("div by zero".into()));
      }
      m.charge(cx.span, GasArgs::integer_op(IntOp::Div, a, b))?;
      match a.div_floor(b) {
        Some(q) => Ok(int(q)),
        None => m.fail(cx.span, EvalError::Arithmetic("div by zero".into())),
      }
    },
    Some(Nums::Decs(a, b)) => {
      if b.is_zero() {
        return m.fail(cx.span, EvalError::Arithmetic("div by zero, decimal".into()));
      }
      m.charge(cx.span, GasArgs::integer_op(IntOp::Div, a.mantissa(), b.mantissa()))?;
      match a.div(&b) {
        Some(q) => Ok(decimal(q)),
        None => m.fail(cx.span, EvalError::Arithmetic("div by zero, decimal".into())),
      }
    },
    None => m.args_error(cx, args),
  }
}

pub(super) fn negate(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(i))] => Ok(int(-i)),
    [V(P::Decimal(d))] => Ok(decimal(d.neg())),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn abs(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(i))] => Ok(int(i.abs())),
    [V(P::Decimal(d))] => Ok(decimal(d.abs())),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn pow(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match nums(args) {
    Some(Nums::Ints(a, b)) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Pow, a, b))?;
      if b.signum() < 0 {
        return m.fail(
          cx.span,
          EvalError::Arithmetic("negative exponent in integer power".into()),
        );
      }
      match int_pow(a, b) {
        Some(r) => Ok(int(r)),
        // A power this large exhausts the reference's memory.
        None => m.fail(cx.span, EvalError::UnknownException("arithmetic overflow".into())),
      }
    },
    Some(Nums::Decs(a, b)) => {
      if a.is_zero() && b.mantissa().signum() < 0 {
        return m.fail(
          cx.span,
          EvalError::FloatingPoint("zero to a negative power is undefined".into()),
        );
      }
      let (base, power) = (ceiling(&a), ceiling(&b));
      m.charge(cx.span, GasArgs::integer_op(IntOp::Pow, &base, &power))?;
      finite(m, cx, a.pow(&b))
    },
    None => m.args_error(cx, args),
  }
}

/// `a ^ b` for `b >= 0`; `None` when the result could not be represented.
fn int_pow(a: &Integer, b: &Integer) -> Option<Integer> {
  if let Some(e) = b.to_i64().and_then(|e| u32::try_from(e).ok()) {
    return Some(a.pow(e));
  }
  match a.to_i64() {
    Some(0) => Some(Integer::ZERO),
    Some(1) => Some(Integer::ONE),
    Some(-1) => Some(if b.is_even() { Integer::ONE } else { Integer::from(-1) }),
    _ => None,
  }
}

pub(super) fn modulo(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(a)), V(P::Integer(b))] => match a.mod_floor(b) {
      Some(r) => Ok(int(r)),
      // Haskell's `mod` throws on a zero divisor.
      None => m.fail(cx.span, EvalError::UnknownException("divide by zero".into())),
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn not(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Bool(b))] => Ok(boolean(!b)),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn eq(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(a), V(b)] => {
      let e = m.eq_gassed(cx.span, a, b)?;
      Ok(boolean(if cx.b == Builtin::Eq { e } else { !e }))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn cmp(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let ord = match args {
    [V(a), V(b)] if is_literal(a) && is_literal(b) || matches!((a, b), (P::Time(_), P::Time(_))) => {
      m.compare_gassed(cx.span, a, b)?
    },
    _ => None,
  };
  let Some(o) = ord else { return m.args_error(cx, args) };
  Ok(boolean(match cx.b {
    Builtin::Gt => o == Ordering::Greater,
    Builtin::Geq => o != Ordering::Less,
    Builtin::Lt => o == Ordering::Less,
    _ => o != Ordering::Greater,
  }))
}

fn is_literal(v: &P) -> bool {
  matches!(v, P::String(_) | P::Integer(_) | P::Decimal(_) | P::Bool(_) | P::Unit)
}

pub(super) fn round(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let mode = match cx.b {
    Builtin::Round | Builtin::RoundPrec => Rounding::HalfEven,
    Builtin::Ceiling | Builtin::CeilingPrec => Rounding::Ceiling,
    _ => Rounding::Floor,
  };
  match args {
    [V(P::Decimal(d))] => Ok(int(d.round_with(mode, 0).mantissa().clone())),
    [V(P::Decimal(d)), V(P::Integer(prec))] => {
      // The precision is narrowed to a byte, wrapping.
      let places = prec
        .mod_floor(&Integer::from(256))
        .and_then(|p| p.to_i64())
        .and_then(|p| u8::try_from(p).ok())
        .unwrap_or(0);
      Ok(decimal(d.round_with(mode, places)))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn dec(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(i))] => Ok(decimal(Decimal::from_integer(i.clone()))),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn bitwise(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match (cx.b, args) {
    (Builtin::BitwiseFlip, [V(P::Integer(a))]) => Ok(int(a.bit_not())),
    (Builtin::BitwiseAnd, [V(P::Integer(a)), V(P::Integer(b))]) => Ok(int(a.bit_and(b))),
    (Builtin::BitwiseOr, [V(P::Integer(a)), V(P::Integer(b))]) => Ok(int(a.bit_or(b))),
    (Builtin::BitwiseXor, [V(P::Integer(a)), V(P::Integer(b))]) => Ok(int(a.bit_xor(b))),
    (Builtin::BitShift, [V(P::Integer(a)), V(P::Integer(b))]) => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Shift, a, b))?;
      Ok(int(a.shift(b)))
    },
    _ => m.args_error(cx, args),
  }
}

/// `guardNanOrInf`: MPFR's result, failing where it is not a number.
fn finite(m: &Machine, cx: &Cx<'_>, r: Option<Decimal>) -> Result<Value> {
  finite_decimal(m, cx, r).map(decimal)
}

fn finite_decimal(m: &Machine, cx: &Cx<'_>, r: Option<Decimal>) -> Result<Decimal> {
  match r {
    Some(d) => Ok(d),
    None => m.fail(
      cx.span,
      EvalError::FloatingPoint("Floating operation resulted in Infinity or NaN".into()),
    ),
  }
}

fn ceiling(d: &Decimal) -> Integer {
  d.round_with(Rounding::Ceiling, 0).mantissa().clone()
}

fn arithmetic<T>(m: &Machine, cx: &Cx<'_>, message: &str) -> Result<T> {
  m.fail(cx.span, EvalError::Arithmetic(message.into()))
}

pub(super) fn exp(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (x, priced) = match args {
    [V(P::Integer(i))] => (Decimal::from_integer(i.clone()), i.clone()),
    [V(P::Decimal(d))] => (d.clone(), d.mantissa().clone()),
    _ => return m.args_error(cx, args),
  };
  m.charge(cx.span, GasArgs::Transcendental(Transcendental::Exp(&priced)))?;
  finite(m, cx, x.exp())
}

pub(super) fn ln(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (x, priced) = match args {
    [V(P::Integer(i))] => (Decimal::from_integer(i.clone()), i.clone()),
    [V(P::Decimal(d))] => (d.clone(), ceiling(d)),
    _ => return m.args_error(cx, args),
  };
  m.charge(cx.span, GasArgs::Transcendental(Transcendental::Ln(&priced)))?;
  if x.mantissa().signum() <= 0 {
    return arithmetic(m, cx, "Natural logarithm must be greater then 0");
  }
  finite(m, cx, x.ln())
}

pub(super) fn sqrt(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (x, priced) = match args {
    [V(P::Integer(i))] => (Decimal::from_integer(i.clone()), i.clone()),
    [V(P::Decimal(d))] => (d.clone(), d.mantissa().clone()),
    _ => return m.args_error(cx, args),
  };
  if x.mantissa().signum() < 0 {
    return arithmetic(m, cx, "Square root must be non-negative");
  }
  m.charge(cx.span, GasArgs::Transcendental(Transcendental::Sqrt(&priced)))?;
  finite(m, cx, x.sqrt())
}

/// `(log base x)`: an integer for two integers, rounded half to even.
pub(super) fn log(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let Some(n) = nums(args) else {
    return m.args_error(cx, args);
  };
  let (base, x) = match &n {
    Nums::Ints(b, x) => (
      Cow::Owned(Decimal::from_integer((*b).clone())),
      Cow::Owned(Decimal::from_integer((*x).clone())),
    ),
    Nums::Decs(b, x) => (Cow::Borrowed(b.as_ref()), Cow::Borrowed(x.as_ref())),
  };
  if *base == Decimal::from_integer(Integer::ONE) {
    return arithmetic(m, cx, "Base 1 not supported");
  }
  if base.mantissa().signum() < 0 {
    return arithmetic(m, cx, "Negative log base");
  }
  if x.mantissa().signum() <= 0 {
    return arithmetic(m, cx, "Non-positive log argument");
  }
  let (priced_base, priced_x) = match &n {
    Nums::Ints(b, x) => (Cow::Borrowed(*b), Cow::Borrowed(*x)),
    Nums::Decs(b, x) => (Cow::Owned(ceiling(b)), Cow::Owned(ceiling(x))),
  };
  m.charge(
    cx.span,
    GasArgs::Transcendental(Transcendental::LogBase(&priced_base, &priced_x)),
  )?;
  let r = finite_decimal(m, cx, x.log(&base))?;
  if let [V(P::Integer(_)), V(P::Integer(_))] = args {
    return Ok(int(r.round_with(Rounding::HalfEven, 0).mantissa().clone()));
  }
  Ok(decimal(r))
}

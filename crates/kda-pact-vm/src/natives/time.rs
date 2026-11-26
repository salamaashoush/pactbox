//! Times and durations.

use kda_pact_ir::Builtin;
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::{PactValue as P, Time};

use super::{Cx, string};
use crate::error::Result;
use crate::gas::{GasArgs, IntOp, StrOp};
use crate::machine::Machine;
use crate::value::Value::{self, Pact as V};

const ISO: &str = "%Y-%m-%dT%H:%M:%SZ";

pub(super) fn time(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  match Time::parse(ISO, s) {
    Some(t) => Ok(V(P::Time(t))),
    None => m.native_error(cx, "time default format parse failure"),
  }
}

pub(super) fn parse_time(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(fmt)), V(P::String(s))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || {
    GasArgs::StrOp(StrOp::ParseTime(fmt.chars().count(), s.chars().count()))
  })?;
  match Time::parse(fmt, s) {
    Some(t) => Ok(V(P::Time(t))),
    None => m.native_error(cx, "parse-time parse failure"),
  }
}

pub(super) fn format_time(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(fmt)), V(P::Time(t))] = args else {
    return m.args_error(cx, args);
  };
  m.charge_with(cx.span, || GasArgs::StrOp(StrOp::FormatTime(fmt.chars().count())))?;
  Ok(string(t.format(fmt)))
}

pub(super) fn add_time(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Time(t)), V(P::Decimal(d))] => Ok(V(P::Time(t.add_seconds(d)))),
    [V(P::Time(t)), V(P::Integer(i))] => Ok(V(P::Time(t.add_seconds(&Decimal::from_integer(i.clone()))))),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn diff_time(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Time(a)), V(P::Time(b))] => Ok(V(P::Decimal(a.diff_seconds(*b)))),
    _ => m.args_error(cx, args),
  }
}

/// `hours`, `minutes` and `days`: seconds as a decimal, multiplied in the
/// steps the reference takes.
pub(super) fn duration(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let steps: &[i64] = match cx.b {
    Builtin::Minutes => &[60],
    Builtin::Hours => &[60, 60],
    _ => &[60, 60, 24],
  };
  let factor = Integer::from(steps.iter().product::<i64>());
  let times = |d: Decimal| {
    steps
      .iter()
      .fold(d, |acc, k| acc.mul(&Decimal::from_integer(Integer::from(*k))))
  };
  match args {
    [V(P::Decimal(x))] => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Mul, x.mantissa(), &factor))?;
      Ok(V(P::Decimal(times(x.clone()))))
    },
    [V(P::Integer(x))] => {
      m.charge(cx.span, GasArgs::integer_op(IntOp::Mul, x, &factor))?;
      if cx.b == Builtin::Hours {
        return Ok(V(P::Decimal(Decimal::from_integer(x * &factor))));
      }
      Ok(V(P::Decimal(times(Decimal::from_integer(x.clone())))))
    },
    _ => m.args_error(cx, args),
  }
}

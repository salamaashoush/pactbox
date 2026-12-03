//! Lists, objects, higher-order natives and small utilities.

use smallvec::smallvec;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::{Builtin, Span};
use kda_pact_num::Integer;
use kda_pact_value::{Field, Object, PactValue as P};

use super::{Cx, boolean, int, string, wrap_i64};
use crate::error::{ArgKind, EvalError, Result};
use crate::gas::{Comparison, Concat, GasArgs, IntOp, ObjOp, Search, StrOp};
use crate::machine::{Env, Machine, called_from, len_int};
use crate::value::{
  Args, BodySel, Closure, NativeFn,
  Value::{self, Closure as C, Pact as V},
};

#[inline]
fn char_len(s: &str) -> usize {
  if s.is_ascii() { s.len() } else { s.chars().count() }
}

/// Byte offset of the `n`-th Unicode scalar in `s` (`s.len()` if `n >= char_len(s)`).
#[inline]
fn char_byte_offset(s: &str, n: usize) -> usize {
  if s.is_ascii() {
    n.min(s.len())
  } else {
    s.char_indices().nth(n).map_or(s.len(), |(b, _)| b)
  }
}

pub(super) fn length(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::String(s))] => {
      let n = char_len(s);
      m.charge(cx.span, GasArgs::StrOp(StrOp::Length(n)))?;
      Ok(int(i64::try_from(n).unwrap_or(i64::MAX)))
    },
    [V(P::List(l))] => Ok(int(i64::try_from(l.len()).unwrap_or(i64::MAX))),
    [V(P::Object(o))] => Ok(int(i64::try_from(o.len()).unwrap_or(i64::MAX))),
    _ => m.args_error(cx, args),
  }
}

/// How many items `take` keeps from the front, or `drop` removes from the
/// back, for a count `n` over `len` items: `n >= 0` gives `min n len`,
/// `n < 0` gives `max (len + n) 0` as the split point.
fn split_point(n: &Integer, len: usize) -> (bool, usize) {
  let len_i = Integer::from(i64::try_from(len).unwrap_or(i64::MAX));
  if n.signum() >= 0 {
    (
      true,
      if *n < len_i {
        usize::try_from(wrap_i64(n)).unwrap_or(0)
      } else {
        len
      },
    )
  } else {
    let at = &len_i + n;
    (
      false,
      if at.signum() <= 0 {
        0
      } else {
        usize::try_from(wrap_i64(&at)).unwrap_or(0)
      },
    )
  }
}

fn object_keys(m: &Machine, cx: &Cx<'_>, keys: &[P]) -> Result<Vec<Field>> {
  keys.iter().map(|k| m.as_string(cx, k).map(Field)).collect()
}

pub(super) fn take(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(n)), V(P::String(s))] => {
      let len = char_len(s);
      let (front, at) = split_point(n, len);
      if front {
        m.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(at))))?;
        if at == len {
          return Ok(V(P::String(s.clone())));
        }
        let end = char_byte_offset(s, at);
        Ok(string(&s[..end]))
      } else {
        m.charge(cx.span, GasArgs::Concat(Concat::Text(wrap_i64(&-n))))?;
        if at == 0 {
          return Ok(V(P::String(s.clone())));
        }
        let start = char_byte_offset(s, at);
        Ok(string(&s[start..]))
      }
    },
    [V(P::Integer(n)), V(P::List(l))] => {
      let (front, at) = split_point(n, l.len());
      if front {
        m.charge(cx.span, GasArgs::Concat(Concat::List(len_int(at))))?;
        if at == l.len() {
          return Ok(V(P::List(l.clone())));
        }
        Ok(V(P::List(l[..at].into())))
      } else {
        m.charge(cx.span, GasArgs::Concat(Concat::List(wrap_i64(&-n))))?;
        if at == 0 {
          return Ok(V(P::List(l.clone())));
        }
        Ok(V(P::List(l[at..].into())))
      }
    },
    [V(P::List(keys)), V(P::Object(o))] => {
      let keys = object_keys(m, cx, keys)?;
      m.charge(cx.span, GasArgs::Concat(Concat::Object(len_int(keys.len()))))?;
      let kept: Vec<_> = o
        .iter()
        .filter(|(k, _)| keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
      Ok(V(P::Object(Arc::new(Object::from_sorted_unique(kept)))))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn drop(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(n)), V(P::String(s))] => {
      let len = char_len(s);
      let (front, at) = split_point(n, len);
      if front {
        if at == 0 {
          return Ok(V(P::String(s.clone())));
        }
        let start = char_byte_offset(s, at);
        Ok(string(&s[start..]))
      } else {
        if at == len {
          return Ok(V(P::String(s.clone())));
        }
        let end = char_byte_offset(s, at);
        Ok(string(&s[..end]))
      }
    },
    [V(P::Integer(n)), V(P::List(l))] => {
      let (front, at) = split_point(n, l.len());
      let kept = if front { &l[at..] } else { &l[..at] };
      if kept.len() == l.len() {
        return Ok(V(P::List(l.clone())));
      }
      Ok(V(P::List(kept.into())))
    },
    [V(P::List(keys)), V(P::Object(o))] => {
      let keys = object_keys(m, cx, keys)?;
      let kept: Vec<_> = o
        .iter()
        .filter(|(k, _)| !keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
      Ok(V(P::Object(Arc::new(Object::from_sorted_unique(kept)))))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn reverse(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::List(l))] => {
      m.charge(cx.span, GasArgs::Concat(Concat::List(len_int(l.len()))))?;
      Ok(V(P::List(l.iter().rev().cloned().collect())))
    },
    [V(P::String(s))] => {
      let n = char_len(s);
      m.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(n))))?;
      if s.is_ascii() {
        let mut bytes = s.as_bytes().to_vec();
        bytes.reverse();
        let rev = String::from_utf8(bytes).unwrap_or_default();
        return Ok(string(rev));
      }
      Ok(string(s.chars().rev().collect::<String>()))
    },
    _ => m.args_error(cx, args),
  }
}

/// In-place `reverse` when the list `Arc` is uniquely owned.
pub(super) fn reverse_mut(m: &mut Machine, cx: &Cx<'_>, args: &mut [Value]) -> Result<Value> {
  if let [V(P::List(l))] = args {
    m.charge(cx.span, GasArgs::Concat(Concat::List(len_int(l.len()))))?;
    if let Some(slice) = Arc::get_mut(l) {
      slice.reverse();
      return Ok(std::mem::replace(&mut args[0], V(P::Unit)));
    }
    return Ok(V(P::List(l.iter().rev().cloned().collect())));
  }
  reverse(m, cx, args)
}

pub(super) fn contains(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::String(f)), V(P::Object(o))] => {
      m.charge(cx.span, GasArgs::Search(Search::Field(o.len())))?;
      Ok(boolean(o.get(f).is_some()))
    },
    [V(P::String(needle)), V(P::String(hay))] => {
      m.charge(cx.span, GasArgs::Search(Search::Substring(needle, hay)))?;
      Ok(boolean(hay.contains(&**needle)))
    },
    [V(v), V(P::List(l))] => {
      for x in l.iter() {
        if m.eq_gassed(cx.span, v, x)? {
          return Ok(boolean(true));
        }
      }
      Ok(boolean(false))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn sort(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::List(l))] => {
      if l.is_empty() {
        return Ok(V(P::List(l.clone())));
      }
      let mut max = 0;
      for v in l.iter() {
        max = max.max(m.size_of_value(cx.span, v)?);
      }
      m.charge(cx.span, GasArgs::Comparison(Comparison::Sort(max, l.len())))?;
      let mut sorted = l.to_vec();
      kda_pact_value::sort::sort_values(&mut sorted);
      Ok(V(P::List(sorted.into())))
    },
    _ => m.args_error(cx, args),
  }
}

/// In-place `sort` when the list `Arc` is uniquely owned.
pub(super) fn sort_mut(m: &mut Machine, cx: &Cx<'_>, args: &mut [Value]) -> Result<Value> {
  if let [V(P::List(l))] = args {
    if l.is_empty() {
      return Ok(std::mem::replace(&mut args[0], V(P::Unit)));
    }
    let mut max = 0;
    for v in l.iter() {
      max = max.max(m.size_of_value(cx.span, v)?);
    }
    m.charge(cx.span, GasArgs::Comparison(Comparison::Sort(max, l.len())))?;
    if let Some(slice) = Arc::get_mut(l) {
      kda_pact_value::sort::sort_values(slice);
      return Ok(std::mem::replace(&mut args[0], V(P::Unit)));
    }
    let mut sorted = l.to_vec();
    kda_pact_value::sort::sort_values(&mut sorted);
    return Ok(V(P::List(sorted.into())));
  }
  sort(m, cx, args)
}

pub(super) fn sort_object(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::List(fields)), V(P::List(objs))] => {
      if fields.is_empty() || objs.is_empty() {
        return Ok(V(P::List(objs.clone())));
      }
      let mut os: Vec<&Object> = Vec::with_capacity(objs.len());
      let mut ptrs: Vec<(*const Object, &Arc<Object>)> = Vec::with_capacity(objs.len());
      for o in objs.iter() {
        match o {
          P::Object(arc) => {
            os.push(arc);
            ptrs.push((Arc::as_ptr(arc), arc));
          },
          other => {
            return m.fail(
              cx.span,
              EvalError::NativeArguments {
                native: cx.b.name(),
                kinds: vec![ArgKind::of(other)],
              },
            );
          },
        }
      }
      let fields = object_keys(m, cx, fields)?;
      kda_pact_value::sort::sort_objects(&mut os, &fields);
      let mut out = Vec::with_capacity(os.len());
      for sorted_ref in os {
        let p: *const Object = sorted_ref;
        if let Some((_, arc)) = ptrs.iter().find(|(orig, _)| *orig == p) {
          out.push(P::Object(Arc::clone(arc)));
        } else {
          out.push(P::Object(Arc::new(sorted_ref.clone())));
        }
      }
      Ok(V(P::List(out.into())))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn distinct(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  if l.len() <= 1 {
    return Ok(V(P::List(l.clone())));
  }
  // `nubBy`: each kept element filters the rest before the next is kept,
  // preserving exact `eq_gassed` call order without `remove(0)` shifts.
  let mut rest: Vec<usize> = (0..l.len()).collect();
  let mut next = Vec::with_capacity(l.len());
  let mut out = Vec::with_capacity(l.len());
  while !rest.is_empty() {
    let head = rest[0];
    let x = &l[head];
    next.clear();
    for &idx in &rest[1..] {
      if !m.eq_gassed(cx.span, x, &l[idx])? {
        next.push(idx);
      }
    }
    out.push(x.clone());
    std::mem::swap(&mut rest, &mut next);
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn make_list(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(n)), V(v)] => {
      let size = m.size_of_value(cx.span, v)?;
      m.charge(cx.span, GasArgs::MakeList(n, size))?;
      let len = usize::try_from(wrap_i64(n)).unwrap_or(0);
      Ok(V(P::List(std::iter::repeat_n(v.clone(), len).collect())))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn enumerate(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (from, to, step) = match args {
    [V(P::Integer(f)), V(P::Integer(t))] if cx.b == Builtin::Enumerate => {
      let step = Integer::from(if f > t { -1 } else { 1 });
      (f.clone(), t.clone(), step)
    },
    [V(P::Integer(f)), V(P::Integer(t)), V(P::Integer(s))] => (f.clone(), t.clone(), s.clone()),
    _ => return m.args_error(cx, args),
  };
  if from == to {
    let size = m.size_of(cx.span, |s| s.integer(&from))?;
    let one = Integer::ONE;
    m.charge(cx.span, GasArgs::MakeList(&one, size))?;
    return Ok(V(P::List(vec![P::Integer(from)].into())));
  }
  if step.is_zero() {
    return Ok(V(P::List(Vec::new().into())));
  }
  let next = &from + &step;
  if from < to && next < from {
    return m.fail(
      cx.span,
      EvalError::Enumeration("enumerate: increment diverges below from interval bounds.".into()),
    );
  }
  if from > to && next > from {
    return m.fail(
      cx.span,
      EvalError::Enumeration("enumerate: increment diverges above from interval bounds.".into()),
    );
  }
  let span = (&from - &to).abs();
  let len = &span.div_floor(&step.abs()).unwrap_or(Integer::ZERO) + &Integer::ONE;
  let largest = from.abs().max(to.abs());
  let size = m.size_of(cx.span, |s| s.integer(&largest))?;
  m.charge(cx.span, GasArgs::MakeList(&len, size))?;
  let n = usize::try_from(wrap_i64(&len)).unwrap_or(0);
  let mut out = Vec::with_capacity(n);
  if let (Some(f), Some(s)) = (from.to_i64(), step.to_i64())
    && let Some(end) = i64::try_from(n.saturating_sub(1))
      .ok()
      .and_then(|k| k.checked_mul(s))
      .and_then(|d| f.checked_add(d))
  {
    let _ = end;
    let mut cur = f;
    for _ in 0..n {
      out.push(P::Integer(Integer::from(cur)));
      cur = cur.wrapping_add(s);
    }
    return Ok(V(P::List(out.into())));
  }
  let mut cur = from;
  for _ in 0..n {
    let next = &cur + &step;
    out.push(P::Integer(cur));
    cur = next;
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn at(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(i)), V(P::List(l))] => {
      let ix = wrap_i64(i);
      match usize::try_from(ix).ok().and_then(|ix| l.get(ix)) {
        Some(v) => Ok(V(v.clone())),
        None => m.fail(
          cx.span,
          EvalError::ArrayOutOfBounds {
            len: l.len(),
            index: Integer::from(ix),
          },
        ),
      }
    },
    [V(P::String(f)), V(P::Object(o))] => {
      m.charge(cx.span, GasArgs::ObjOp(ObjOp::Lookup(f, o.len())))?;
      match o.get(f) {
        Some(v) => Ok(V(v.clone())),
        None => m.fail(cx.span, EvalError::ObjectIsMissingField(f.clone(), o.clone())),
      }
    },
    _ => m.args_error(cx, args),
  }
}

impl Machine {
  /// Applies a function a native was given and requires a Pact value back.
  pub(crate) fn apply_for_value(&mut self, span: &Span, f: &Rc<Closure>, args: Args) -> Result<P> {
    let v = self.apply(span, f, args)?;
    self.pact_value(span, v)
  }

  /// Applies a predicate and requires a boolean back.
  pub(crate) fn apply_for_bool(&mut self, span: &Span, f: &Rc<Closure>, args: Args) -> Result<bool> {
    let v = self.apply(span, f, args)?;
    self.expect_bool(span, &v)
  }
}

pub(super) fn map(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(func), V(P::List(list))] = args else {
    return m.args_error(cx, args);
  };
  if list.is_empty() {
    return Ok(V(P::List(list.clone())));
  }
  let uncons_work = m.gas.config().uncons_work;
  let mapped = m.mapped_site(cx.span);
  let site = mapped.as_ref().unwrap_or(cx.span);
  let mut out = Vec::with_capacity(list.len());
  match &**func {
    Closure::Lambda(lambda) if lambda.code.lambda(lambda.function).params.len() == 1 => {
      let function = lambda.code.lambda(lambda.function);
      let lam_span = lambda.code.span(function.node);
      m.check_call_depth(lam_span, site)?;
      let base = m.slots.len();
      m.slots.resize(base + function.frame_size as usize, V(P::Unit));
      for ((_, inner), cap_val) in function.captures.iter().zip(lambda.captured.iter()) {
        m.slots[base + *inner as usize] = cap_val.clone();
      }
      let env = Env {
        base,
        ctx: lambda.ctx.clone(),
      };
      m.lambda_depth = m.lambda_depth.saturating_add(1);
      let res = (|| -> Result<()> {
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          m.charge_logged(lam_span, site, GasArgs::ApplyLam(None, 1))?;
          m.slots[base] = V(item.clone());
          let val = m.eval(&lambda.code, function.body, &env)?;
          out.push(called_from(site, m.pact_value(lam_span, val))?);
        }
        Ok(())
      })();
      m.lambda_depth = m.lambda_depth.saturating_sub(1);
      m.slots.truncate(base);
      res?;
    },
    Closure::Native(native) if native.arity == 1 => {
      if let NativeFn::Core(builtin) = native.native {
        let prefix = native.args.len();
        let mut buf = native.args.clone();
        buf.push(V(P::Unit));
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          buf[prefix] = V(item.clone());
          let val = m.call_core(builtin, &mut buf, &native.ctx, &native.span, site)?;
          out.push(m.pact_value(cx.span, val)?);
        }
      } else {
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          out.push(m.apply_for_value(cx.span, func, smallvec![V(item.clone())])?);
        }
      }
    },
    Closure::Defun(defun) => {
      let cached = m.code.get(&defun.def, BodySel::Main);
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        let val = m.apply_defun_with_code(
          site,
          Some(func),
          &defun.fqn,
          &defun.def,
          cached.clone(),
          &defun.ctx,
          smallvec![V(item.clone())],
        )?;
        out.push(m.pact_value(cx.span, val)?);
      }
    },
    _ => {
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        out.push(m.apply_for_value(cx.span, func, smallvec![V(item.clone())])?);
      }
    },
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn filter(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(func), V(P::List(list))] = args else {
    return m.args_error(cx, args);
  };
  if list.is_empty() {
    return Ok(V(P::List(list.clone())));
  }
  let uncons_work = m.gas.config().uncons_work;
  let mapped = m.mapped_site(cx.span);
  let site = mapped.as_ref().unwrap_or(cx.span);
  let mut out = Vec::new();
  match &**func {
    Closure::Lambda(lambda) if lambda.code.lambda(lambda.function).params.len() == 1 => {
      let function = lambda.code.lambda(lambda.function);
      let lam_span = lambda.code.span(function.node);
      m.check_call_depth(lam_span, site)?;
      let base = m.slots.len();
      m.slots.resize(base + function.frame_size as usize, V(P::Unit));
      for ((_, inner), cap_val) in function.captures.iter().zip(lambda.captured.iter()) {
        m.slots[base + *inner as usize] = cap_val.clone();
      }
      let env = Env {
        base,
        ctx: lambda.ctx.clone(),
      };
      m.lambda_depth = m.lambda_depth.saturating_add(1);
      let res = (|| -> Result<()> {
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          m.charge_logged(lam_span, site, GasArgs::ApplyLam(None, 1))?;
          m.slots[base] = V(item.clone());
          let val = m.eval(&lambda.code, function.body, &env)?;
          let pv = called_from(site, m.pact_value(lam_span, val))?;
          if m.expect_bool(cx.span, &V(pv))? {
            out.push(item.clone());
          }
        }
        Ok(())
      })();
      m.lambda_depth = m.lambda_depth.saturating_sub(1);
      m.slots.truncate(base);
      res?;
    },
    Closure::Native(native) if native.arity == 1 => {
      if let NativeFn::Core(builtin) = native.native {
        let prefix = native.args.len();
        let mut buf = native.args.clone();
        buf.push(V(P::Unit));
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          buf[prefix] = V(item.clone());
          let val = m.call_core(builtin, &mut buf, &native.ctx, &native.span, site)?;
          if m.expect_bool(cx.span, &val)? {
            out.push(item.clone());
          }
        }
      } else {
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          if m.apply_for_bool(cx.span, func, smallvec![V(item.clone())])? {
            out.push(item.clone());
          }
        }
      }
    },
    Closure::Defun(defun) => {
      let cached = m.code.get(&defun.def, BodySel::Main);
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        let val = m.apply_defun_with_code(
          site,
          Some(func),
          &defun.fqn,
          &defun.def,
          cached.clone(),
          &defun.ctx,
          smallvec![V(item.clone())],
        )?;
        if m.expect_bool(cx.span, &val)? {
          out.push(item.clone());
        }
      }
    },
    _ => {
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        if m.apply_for_bool(cx.span, func, smallvec![V(item.clone())])? {
          out.push(item.clone());
        }
      }
    },
  }
  Ok(V(P::List(out.into())))
}

fn fold_lambda(
  m: &mut Machine,
  cx: &Cx<'_>,
  site: &Span,
  uncons_work: u64,
  lambda: &crate::value::LambdaClosure,
  init: P,
  list: &[P],
) -> Result<P> {
  let function = lambda.code.lambda(lambda.function);
  let lam_span = lambda.code.span(function.node);
  m.check_call_depth(lam_span, site)?;
  let base = m.slots.len();
  m.slots.resize(base + function.frame_size as usize, V(P::Unit));
  for ((_, inner), cap_val) in function.captures.iter().zip(lambda.captured.iter()) {
    m.slots[base + *inner as usize] = cap_val.clone();
  }
  let env = Env {
    base,
    ctx: lambda.ctx.clone(),
  };
  m.lambda_depth = m.lambda_depth.saturating_add(1);
  let res = (|| -> Result<P> {
    let mut cur = init;
    for item in list {
      m.charge(cx.span, GasArgs::Constant(uncons_work))?;
      m.charge_logged(lam_span, site, GasArgs::ApplyLam(None, 2))?;
      m.slots[base] = V(cur);
      m.slots[base + 1] = V(item.clone());
      let val = m.eval(&lambda.code, function.body, &env)?;
      cur = called_from(site, m.pact_value(lam_span, val))?;
    }
    Ok(cur)
  })();
  m.lambda_depth = m.lambda_depth.saturating_sub(1);
  m.slots.truncate(base);
  res
}

pub(super) fn fold(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(func), V(init), V(P::List(list))] = args else {
    return m.args_error(cx, args);
  };
  let mut acc = init.clone();
  if list.is_empty() {
    return Ok(V(acc));
  }
  let uncons_work = m.gas.config().uncons_work;
  let mapped = m.mapped_site(cx.span);
  let site = mapped.as_ref().unwrap_or(cx.span);
  match &**func {
    Closure::Lambda(lambda) if lambda.code.lambda(lambda.function).params.len() == 2 => {
      acc = fold_lambda(m, cx, site, uncons_work, lambda, acc, list)?;
    },
    Closure::Native(native) if native.arity == 2 => {
      if let NativeFn::Core(builtin) = native.native {
        let prefix = native.args.len();
        if prefix == 0 && builtin == Builtin::Add {
          let mut buf: Option<Args> = None;
          for item in list.iter() {
            m.charge(cx.span, GasArgs::Constant(uncons_work))?;
            if let (P::Integer(lhs), P::Integer(rhs)) = (&acc, item) {
              m.charge_logged(&native.span, site, GasArgs::Native(Builtin::Add))?;
              m.charge_logged(&native.span, site, GasArgs::integer_op(IntOp::Add, lhs, rhs))?;
              acc = P::Integer(lhs + rhs);
              continue;
            }
            let args_buf = buf.get_or_insert_with(|| smallvec![V(P::Unit), V(P::Unit)]);
            args_buf[0] = V(acc);
            args_buf[1] = V(item.clone());
            let val = m.call_core(builtin, args_buf, &native.ctx, &native.span, site)?;
            acc = m.pact_value(cx.span, val)?;
          }
        } else {
          let mut buf = native.args.clone();
          buf.push(V(P::Unit));
          buf.push(V(P::Unit));
          for item in list.iter() {
            m.charge(cx.span, GasArgs::Constant(uncons_work))?;
            buf[prefix] = V(acc);
            buf[prefix + 1] = V(item.clone());
            let val = m.call_core(builtin, &mut buf, &native.ctx, &native.span, site)?;
            acc = m.pact_value(cx.span, val)?;
          }
        }
      } else {
        for item in list.iter() {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          acc = m.apply_for_value(cx.span, func, smallvec![V(acc), V(item.clone())])?;
        }
      }
    },
    Closure::Defun(defun) => {
      let cached = m.code.get(&defun.def, BodySel::Main);
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        let val = m.apply_defun_with_code(
          site,
          Some(func),
          &defun.fqn,
          &defun.def,
          cached.clone(),
          &defun.ctx,
          smallvec![V(acc), V(item.clone())],
        )?;
        acc = m.pact_value(cx.span, val)?;
      }
    },
    _ => {
      for item in list.iter() {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        acc = m.apply_for_value(cx.span, func, smallvec![V(acc), V(item.clone())])?;
      }
    },
  }
  Ok(V(acc))
}

pub(super) fn zip(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(func), V(P::List(left)), V(P::List(right))] = args else {
    return m.args_error(cx, args);
  };
  let count = left.len().min(right.len());
  if count == 0 {
    return Ok(V(P::List(Vec::new().into())));
  }
  let uncons_work = m.gas.config().uncons_work;
  let mapped = m.mapped_site(cx.span);
  let site = mapped.as_ref().unwrap_or(cx.span);
  let mut out = Vec::with_capacity(count);
  match &**func {
    Closure::Lambda(lambda) if lambda.code.lambda(lambda.function).params.len() == 2 => {
      let function = lambda.code.lambda(lambda.function);
      let lam_span = lambda.code.span(function.node);
      m.check_call_depth(lam_span, site)?;
      let base = m.slots.len();
      m.slots.resize(base + function.frame_size as usize, V(P::Unit));
      for ((_, inner), cap_val) in function.captures.iter().zip(lambda.captured.iter()) {
        m.slots[base + *inner as usize] = cap_val.clone();
      }
      let env = Env {
        base,
        ctx: lambda.ctx.clone(),
      };
      m.lambda_depth = m.lambda_depth.saturating_add(1);
      let res = (|| -> Result<()> {
        for (lhs, rhs) in left.iter().zip(right.iter()) {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          m.charge_logged(lam_span, site, GasArgs::ApplyLam(None, 2))?;
          m.slots[base] = V(lhs.clone());
          m.slots[base + 1] = V(rhs.clone());
          let val = m.eval(&lambda.code, function.body, &env)?;
          out.push(called_from(site, m.pact_value(lam_span, val))?);
        }
        Ok(())
      })();
      m.lambda_depth = m.lambda_depth.saturating_sub(1);
      m.slots.truncate(base);
      res?;
    },
    Closure::Native(native) if native.arity == 2 => {
      if let NativeFn::Core(builtin) = native.native {
        let prefix = native.args.len();
        let mut buf = native.args.clone();
        buf.push(V(P::Unit));
        buf.push(V(P::Unit));
        for (lhs, rhs) in left.iter().zip(right.iter()) {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          buf[prefix] = V(lhs.clone());
          buf[prefix + 1] = V(rhs.clone());
          let val = m.call_core(builtin, &mut buf, &native.ctx, &native.span, site)?;
          out.push(m.pact_value(cx.span, val)?);
        }
      } else {
        for (lhs, rhs) in left.iter().zip(right.iter()) {
          m.charge(cx.span, GasArgs::Constant(uncons_work))?;
          out.push(m.apply_for_value(cx.span, func, smallvec![V(lhs.clone()), V(rhs.clone())])?);
        }
      }
    },
    _ => {
      for (lhs, rhs) in left.iter().zip(right.iter()) {
        m.charge(cx.span, GasArgs::Constant(uncons_work))?;
        out.push(m.apply_for_value(cx.span, func, smallvec![V(lhs.clone()), V(rhs.clone())])?);
      }
    },
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn remove(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k)), V(P::Object(o))] = args else {
    return m.args_error(cx, args);
  };
  m.charge(cx.span, GasArgs::ObjOp(ObjOp::Remove(k, o.len())))?;
  let kept: Vec<_> = o
    .iter()
    .filter(|(f, _)| *f.0 != **k)
    .map(|(f, v)| (f.clone(), v.clone()))
    .collect();
  Ok(V(P::Object(Arc::new(Object::from_sorted_unique(kept)))))
}

pub(super) fn bind(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [o @ V(P::Object(_)), C(f)] = args else {
    return m.args_error(cx, args);
  };
  m.apply(cx.span, f, smallvec![o.clone()])
}

pub(super) fn type_of(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(v)] => Ok(string(v.type_name().to_string())),
    [C(_)] => Ok(string("<<closure>>")),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn identity(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(v)] => Ok(V(v.clone())),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn continue_(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [v] => Ok(v.clone()),
    _ => m.args_error(cx, args),
  }
}

pub(super) fn compose(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(first), C(second), arg] = args else {
    return m.args_error(cx, args);
  };
  let mid = m.apply(cx.span, first, smallvec![arg.clone()])?;
  m.apply(cx.span, second, smallvec![mid])
}

pub(super) fn cond(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f)] = args else {
    return m.args_error(cx, args);
  };
  m.apply(cx.span, f, Args::new())
}

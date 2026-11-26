//! Lists, objects, higher-order natives and small utilities.

use smallvec::smallvec;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_ir::{Builtin, Span};
use kda_pact_num::Integer;
use kda_pact_value::{Field, Object, PactValue as P};

use super::{Cx, boolean, int, string, wrap_i64};
use crate::error::{ArgKind, EvalError, Result};
use crate::gas::{Comparison, Concat, GasArgs, ObjOp, Search, StrOp};
use crate::machine::Machine;
use crate::machine::len_int;
use crate::value::{
  Args, Closure,
  Value::{self, Closure as C, Pact as V},
};

pub(super) fn length(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::String(s))] => {
      let n = s.chars().count();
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
      let chars: Vec<char> = s.chars().collect();
      let (front, at) = split_point(n, chars.len());
      if front {
        m.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(at))))?;
        Ok(string(chars[..at].iter().collect::<String>()))
      } else {
        m.charge(cx.span, GasArgs::Concat(Concat::Text(wrap_i64(&-n))))?;
        Ok(string(chars[at..].iter().collect::<String>()))
      }
    },
    [V(P::Integer(n)), V(P::List(l))] => {
      let (front, at) = split_point(n, l.len());
      if front {
        m.charge(cx.span, GasArgs::Concat(Concat::List(len_int(at))))?;
        Ok(V(P::List(l[..at].iter().cloned().collect())))
      } else {
        m.charge(cx.span, GasArgs::Concat(Concat::List(wrap_i64(&-n))))?;
        Ok(V(P::List(l[at..].iter().cloned().collect())))
      }
    },
    [V(P::List(keys)), V(P::Object(o))] => {
      let keys = object_keys(m, cx, keys)?;
      m.charge(cx.span, GasArgs::Concat(Concat::Object(len_int(keys.len()))))?;
      let kept = o
        .iter()
        .filter(|(k, _)| keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()));
      Ok(V(P::Object(Arc::new(Object::from_fields(kept)))))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn drop(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::Integer(n)), V(P::String(s))] => {
      let chars: Vec<char> = s.chars().collect();
      let (front, at) = split_point(n, chars.len());
      let kept: String = if front {
        chars[at..].iter().collect()
      } else {
        chars[..at].iter().collect()
      };
      Ok(string(kept))
    },
    [V(P::Integer(n)), V(P::List(l))] => {
      let (front, at) = split_point(n, l.len());
      let kept = if front { &l[at..] } else { &l[..at] };
      Ok(V(P::List(kept.iter().cloned().collect())))
    },
    [V(P::List(keys)), V(P::Object(o))] => {
      let keys = object_keys(m, cx, keys)?;
      let kept = o
        .iter()
        .filter(|(k, _)| !keys.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()));
      Ok(V(P::Object(Arc::new(Object::from_fields(kept)))))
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
      let n = s.chars().count();
      m.charge(cx.span, GasArgs::Concat(Concat::Text(len_int(n))))?;
      Ok(string(s.chars().rev().collect::<String>()))
    },
    _ => m.args_error(cx, args),
  }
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

pub(super) fn sort_object(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  match args {
    [V(P::List(fields)), V(P::List(objs))] => {
      if fields.is_empty() || objs.is_empty() {
        return Ok(V(P::List(objs.clone())));
      }
      let mut os: Vec<&Object> = Vec::with_capacity(objs.len());
      for o in objs.iter() {
        match o {
          P::Object(o) => os.push(o),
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
      Ok(V(P::List(
        os.into_iter().map(|o| P::Object(Arc::new(o.clone()))).collect(),
      )))
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn distinct(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  // `nubBy`: each kept element filters the rest before the next is kept.
  let mut rest: Vec<P> = l.to_vec();
  let mut out = Vec::new();
  while !rest.is_empty() {
    let x = rest.remove(0);
    let mut kept = Vec::with_capacity(rest.len());
    for y in rest {
      if !m.eq_gassed(cx.span, &x, &y)? {
        kept.push(y);
      }
    }
    out.push(x);
    rest = kept;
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
  let [C(f), V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  let mut out = Vec::with_capacity(l.len());
  for x in l.iter() {
    m.charge(cx.span, GasArgs::Constant(m.gas.config().uncons_work))?;
    out.push(m.apply_for_value(cx.span, f, smallvec![V(x.clone())])?);
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn filter(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f), V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  let mut out = Vec::new();
  for x in l.iter() {
    m.charge(cx.span, GasArgs::Constant(m.gas.config().uncons_work))?;
    if m.apply_for_bool(cx.span, f, smallvec![V(x.clone())])? {
      out.push(x.clone());
    }
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn fold(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f), V(init), V(P::List(l))] = args else {
    return m.args_error(cx, args);
  };
  let mut acc = init.clone();
  for x in l.iter() {
    m.charge(cx.span, GasArgs::Constant(m.gas.config().uncons_work))?;
    acc = m.apply_for_value(cx.span, f, smallvec![V(acc), V(x.clone())])?;
  }
  Ok(V(acc))
}

pub(super) fn zip(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f), V(P::List(l)), V(P::List(r))] = args else {
    return m.args_error(cx, args);
  };
  let mut out = Vec::with_capacity(l.len().min(r.len()));
  for (x, y) in l.iter().zip(r.iter()) {
    m.charge(cx.span, GasArgs::Constant(m.gas.config().uncons_work))?;
    out.push(m.apply_for_value(cx.span, f, smallvec![V(x.clone()), V(y.clone())])?);
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn remove(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(k)), V(P::Object(o))] = args else {
    return m.args_error(cx, args);
  };
  m.charge(cx.span, GasArgs::ObjOp(ObjOp::Remove(k, o.len())))?;
  let kept = o
    .iter()
    .filter(|(f, _)| *f.0 != **k)
    .map(|(f, v)| (f.clone(), v.clone()));
  Ok(V(P::Object(Arc::new(Object::from_fields(kept)))))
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

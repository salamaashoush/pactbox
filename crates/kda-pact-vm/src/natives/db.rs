//! User tables and the query helpers used with `select`.

use smallvec::smallvec;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{DbError, WriteType};
use kda_pact_ir::{Builtin, Span};
use kda_pact_value::{Field, Object, PactValue as P, TableValue, Text};

use super::{Cx, boolean, string};
use crate::env::Flag;
use crate::error::{EvalError, Invariant, Result, UserError};
use crate::gas::{GasArgs, ObjOp};
use crate::machine::Machine;
use crate::value::{
  Ctx, Purity,
  Value::{self, Closure as C, Pact as V},
};

/// Table operations by whether `FlagAllowReadInLocal` exempts them from the
/// table guard.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
  Read,
  Write,
}

impl Machine {
  /// `guardTable`: the module guard for the table's module, then the
  /// table's hash must be the module's current or a blessed one.
  fn guard_table(&mut self, span: &Span, tv: &TableValue, access: Access) -> Result<()> {
    if access == Access::Read && self.flag(Flag::AllowReadInLocal) {
      return Ok(());
    }
    let module = &tv.name.module;
    self.guard_module_call(span, module)?;
    let m = self.get_module(span, module)?;
    if m.hash == tv.hash || m.blessed.contains(&tv.hash) {
      Ok(())
    } else {
      self.fail(span, EvalError::HashNotBlessed(module.clone(), tv.hash.clone()))
    }
  }

  fn db_error<T>(&self, span: &Span, e: DbError) -> Result<T> {
    self.fail(span, EvalError::from(e))
  }

  /// Reads of user tables are refused in a system-only context.
  pub(crate) fn check_read(&self, span: &Span, ctx: &Rc<Ctx>, user_table: bool) -> Result<()> {
    if user_table && ctx.purity == Purity::SysOnly {
      return self.db_error(span, DbError::OpDisallowed);
    }
    Ok(())
  }

  /// Writes, key listing and table creation need an unrestricted context.
  pub(crate) fn check_write(&self, span: &Span, ctx: &Rc<Ctx>) -> Result<()> {
    if ctx.purity == Purity::Impure {
      Ok(())
    } else {
      self.db_error(span, DbError::OpDisallowed)
    }
  }

  fn read_row(&mut self, cx: &Cx<'_>, tv: &TableValue, key: &str) -> Result<Option<Arc<Object>>> {
    self.check_read(cx.span, &cx.ctx, true)?;
    match self.db.read_row(&tv.name, key) {
      Ok(r) => Ok(r),
      Err(e) => self.db_error(cx.span, e),
    }
  }

  fn table_keys(&mut self, cx: &Cx<'_>, tv: &TableValue) -> Result<Vec<Text>> {
    self.check_write(cx.span, &cx.ctx)?;
    match self.db.keys(&tv.name) {
      Ok(k) => Ok(k),
      Err(e) => self.db_error(cx.span, e),
    }
  }

  fn charge_read(&mut self, span: &Span, row: &Object) -> Result<()> {
    let size = self.size_of(span, |s| s.object(row))?;
    self.charge(span, GasArgs::Read(size))
  }

  fn field_list(&self, cx: &Cx<'_>, fields: &[P]) -> Result<Vec<Field>> {
    fields.iter().map(|f| self.as_string(cx, f).map(Field)).collect()
  }
}

fn restrict(o: &Object, fields: &[Field]) -> P {
  let kept: Vec<_> = o
    .iter()
    .filter(|(k, _)| fields.contains(k))
    .map(|(k, v)| (k.clone(), v.clone()))
    .collect();
  P::Object(Arc::new(Object::from_sorted_unique(kept)))
}

pub(super) fn create_table(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  m.guard_table(cx.span, tv, Access::Write)?;
  m.check_write(cx.span, &cx.ctx)?;
  if let Err(e) = m.db.create_user_table(&tv.name) {
    return m.db_error(cx.span, e);
  }
  Ok(string("TableCreated"))
}

pub(super) fn describe_table(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv))] = args else {
    return m.args_error(cx, args);
  };
  m.top_level_only(cx)?;
  let fields = [
    ("name", P::String(tv.name.name.clone())),
    ("module", P::String(tv.name.module.to_string().into())),
    ("type", P::String(format!("table{{{}}}", tv.schema.name).into())),
  ];
  Ok(V(P::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  )))))
}

pub(super) fn write(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv)), V(P::String(key)), V(P::Object(row))] = args else {
    return m.args_error(cx, args);
  };
  let wt = match cx.b {
    Builtin::Insert => WriteType::Insert,
    Builtin::Update => WriteType::Update,
    _ => WriteType::Write,
  };
  m.guard_table(cx.span, tv, Access::Write)?;
  let ok = if wt == WriteType::Update {
    m.partial_object_matches(cx.span, row, &tv.schema)?
  } else {
    m.object_matches(cx.span, row, &tv.schema)?
  };
  if !ok {
    return m.fail(
      cx.span,
      EvalError::WriteValueDidNotMatchSchema(tv.schema.clone(), row.clone()),
    );
  }
  let size = m.size_of(cx.span, |s| s.object(row))?;
  m.charge(cx.span, GasArgs::Write(size))?;
  m.check_write(cx.span, &cx.ctx)?;
  if let Err(e) = m.db.write_row(wt, &tv.name, key, row.clone()) {
    return m.db_error(cx.span, e);
  }
  Ok(string("Write succeeded"))
}

pub(super) fn read(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (tv, key, fields) = match args {
    [V(P::Table(tv)), V(P::String(k))] => (tv, k, None),
    [V(P::Table(tv)), V(P::String(k)), V(P::List(fs))] => (tv, k, (!fs.is_empty()).then_some(fs)),
    _ => return m.args_error(cx, args),
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  let fields = match fields {
    Some(fs) => Some(m.field_list(cx, fs)?),
    None => None,
  };
  match m.read_row(cx, tv, key)? {
    Some(row) => {
      m.charge_read(cx.span, &row)?;
      Ok(V(match fields {
        Some(fs) => restrict(&row, &fs),
        None => P::Object(row),
      }))
    },
    None => m.fail_user(cx.span, UserError::NoSuchObjectInDb(tv.name.clone(), key.clone())),
  }
}

pub(super) fn with_read(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv)), V(P::String(key)), C(f)] = args else {
    return m.args_error(cx, args);
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  match m.read_row(cx, tv, key)? {
    Some(row) => {
      m.charge_read(cx.span, &row)?;
      m.apply(cx.span, f, smallvec![V(P::Object(row))])
    },
    None => m.fail_user(cx.span, UserError::NoSuchObjectInDb(tv.name.clone(), key.clone())),
  }
}

pub(super) fn with_default_read(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv)), V(P::String(key)), V(P::Object(default)), C(f)] = args else {
    return m.args_error(cx, args);
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  match m.read_row(cx, tv, key)? {
    Some(row) => {
      m.charge_read(cx.span, &row)?;
      m.apply(cx.span, f, smallvec![V(P::Object(row))])
    },
    None => m.apply(cx.span, f, smallvec![V(P::Object(default.clone()))]),
  }
}

pub(super) fn keys(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv))] = args else {
    return m.args_error(cx, args);
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  let ks = m.table_keys(cx, tv)?;
  Ok(V(P::List(ks.into_iter().map(P::String).collect())))
}

impl Machine {
  /// A listed key whose row cannot be read.
  fn row_for_key(&mut self, cx: &Cx<'_>, tv: &TableValue, key: &Text) -> Result<Arc<Object>> {
    match self.read_row(cx, tv, key)? {
      Some(r) => Ok(r),
      None => self.invariant(cx.span, Invariant::NoSuchKeyInTable(tv.name.clone(), key.clone())),
    }
  }

  /// A query result that must be a boolean.
  fn query_bool(&self, span: &Span, v: &Value) -> Result<bool> {
    self.expect_bool(span, v)
  }
}

pub(super) fn select(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let (tv, fields, f) = match args {
    [V(P::Table(tv)), C(f)] => (tv, None, f),
    [V(P::Table(tv)), V(P::List(fs)), C(f)] if cx.b == Builtin::SelectWithFields => {
      (tv, Some(m.field_list(cx, fs)?), f)
    },
    _ => return m.args_error(cx, args),
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  let keys = m.table_keys(cx, tv)?;
  let mut out = Vec::new();
  for k in &keys {
    let row = m.row_for_key(cx, tv, k)?;
    let r = m.apply(cx.span, f, smallvec![V(P::Object(row.clone()))])?;
    if m.query_bool(cx.span, &r)? {
      out.push(match &fields {
        Some(fs) => restrict(&row, fs),
        None => P::Object(row),
      });
    }
  }
  Ok(V(P::List(out.into())))
}

pub(super) fn fold_db(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::Table(tv)), C(query), C(consumer)] = args else {
    return m.args_error(cx, args);
  };
  m.guard_table(cx.span, tv, Access::Read)?;
  let keys = m.table_keys(cx, tv)?;
  let mut matched = Vec::new();
  for k in keys {
    let row = m.row_for_key(cx, tv, &k)?;
    let r = m.apply(
      cx.span,
      query,
      smallvec![V(P::String(k.clone())), V(P::Object(row.clone()))],
    )?;
    if m.query_bool(cx.span, &r)? {
      matched.push((k, row));
    }
  }
  // The reference applies the consumer to the matches in reverse key
  // order, then returns the results in key order.
  let mut out = Vec::with_capacity(matched.len());
  for (k, row) in matched.into_iter().rev() {
    out.push(m.apply_for_value(cx.span, consumer, smallvec![V(P::String(k)), V(P::Object(row))])?);
  }
  out.reverse();
  Ok(V(P::List(out.into())))
}

pub(super) fn and_or_q(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(left), C(right), V(value)] = args else {
    return m.args_error(cx, args);
  };
  let is_and = cx.b == Builtin::AndQ;
  let first = m.apply_for_bool(cx.span, left, smallvec![V(value.clone())])?;
  if first != is_and {
    return Ok(boolean(first));
  }
  let second = m.apply_for_bool(cx.span, right, smallvec![V(value.clone())])?;
  Ok(boolean(second))
}

pub(super) fn not_q(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [C(f), V(v)] = args else {
    return m.args_error(cx, args);
  };
  let b = m.apply_for_bool(cx.span, f, smallvec![V(v.clone())])?;
  Ok(boolean(!b))
}

pub(super) fn where_(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(field)), C(pred), V(P::Object(obj))] = args else {
    return m.args_error(cx, args);
  };
  m.charge(cx.span, GasArgs::ObjOp(ObjOp::Lookup(field, obj.len())))?;
  let Some(value) = obj.get(field) else {
    return m.fail(cx.span, EvalError::ObjectIsMissingField(field.clone(), obj.clone()));
  };
  let ok = m.apply_for_bool(cx.span, pred, smallvec![V(value.clone())])?;
  Ok(boolean(ok))
}

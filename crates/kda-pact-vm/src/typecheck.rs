//! Runtime type checks of arguments, bindings, returns and rows, charged
//! per element and field checked.

use kda_pact_ir::Span;
use kda_pact_value::{Object, PactValue, PrimType, Schema, Type};

use crate::error::{ArgKind, EvalError, Result};
use crate::gas::GasArgs;
use crate::machine::Machine;

impl Machine {
  /// `typecheckArgument`.
  pub(crate) fn typecheck(&mut self, span: &Span, v: &PactValue, ty: &Type) -> Result<()> {
    if self.type_matches(span, ty, v)? {
      Ok(())
    } else {
      self.fail(
        span,
        EvalError::RunTimeTypecheckFailure {
          got: ArgKind::of(v),
          expected: ty.clone(),
        },
      )
    }
  }

  fn tick(&mut self, span: &Span, n: usize) -> Result<()> {
    let tick = self.gas.config().machine_tick_cost;
    self.charge(span, GasArgs::Constant(tick.saturating_mul(n as u64)))
  }

  /// `gassedRuntimeTypecheck`.
  pub(crate) fn type_matches(&mut self, span: &Span, ty: &Type, v: &PactValue) -> Result<bool> {
    if *ty == Type::Any {
      return Ok(true);
    }
    Ok(match v {
      PactValue::String(_) => *ty == Type::Prim(PrimType::String),
      PactValue::Integer(_) => *ty == Type::Prim(PrimType::Integer),
      PactValue::Decimal(_) => *ty == Type::Prim(PrimType::Decimal),
      PactValue::Bool(_) => *ty == Type::Prim(PrimType::Bool),
      PactValue::Unit => *ty == Type::Prim(PrimType::Unit),
      PactValue::Guard(_) => *ty == Type::Prim(PrimType::Guard),
      PactValue::Time(_) => *ty == Type::Prim(PrimType::Time),
      PactValue::CapToken(_) => *ty == Type::CapToken,
      PactValue::ModRef(m) => match ty {
        Type::ModRef(required) => {
          if m.implements.len() >= 10 {
            self.tick(span, m.implements.len())?;
          }
          required.is_subset(&m.implements)
        },
        _ => false,
      },
      PactValue::List(items) => match ty {
        Type::AnyList => true,
        Type::List(t) => {
          self.tick(span, items.len())?;
          let mut ok = true;
          for x in items.iter() {
            ok &= self.type_matches(span, t, x)?;
          }
          ok
        },
        _ => false,
      },
      PactValue::Object(o) => match ty {
        Type::AnyObject => true,
        Type::Object(sc) => self.object_matches(span, o, sc)?,
        _ => false,
      },
      PactValue::Table(t) => match ty {
        Type::Table(sc) => self.schemas_match(span, &t.schema, sc)?,
        _ => false,
      },
    })
  }

  /// `gassedTypecheckObj`: the same fields, each of its declared type.
  pub(crate) fn object_matches(&mut self, span: &Span, o: &Object, sc: &Schema) -> Result<bool> {
    if o.len() != sc.fields.len() {
      return Ok(false);
    }
    self.tick(span, o.len())?;
    for ((f, v), (g, t)) in o.iter().zip(sc.fields.iter()) {
      if f != g || !self.type_matches(span, t, v)? {
        return Ok(false);
      }
    }
    Ok(true)
  }

  /// `checkPartialSchema`: every field in the schema, of its type.
  pub(crate) fn partial_object_matches(&mut self, span: &Span, o: &Object, sc: &Schema) -> Result<bool> {
    self.tick(span, o.len())?;
    if !o.iter().all(|(f, _)| sc.fields.contains_key(f)) {
      return Ok(false);
    }
    let restricted = Schema {
      name: sc.name.clone(),
      fields: sc
        .fields
        .iter()
        .filter(|(f, _)| o.get(&f.0).is_some())
        .map(|(f, t)| (f.clone(), t.clone()))
        .collect(),
    };
    self.object_matches(span, o, &restricted)
  }

  /// `gassedTypecheckSchemas`: structural equality of two schemas' fields.
  fn schemas_match(&mut self, span: &Span, a: &Schema, b: &Schema) -> Result<bool> {
    if a.fields.len() != b.fields.len() {
      return Ok(false);
    }
    self.tick(span, a.fields.len())?;
    for ((f, t), (g, u)) in a.fields.iter().zip(b.fields.iter()) {
      if f != g || !self.types_equal(span, t, u)? {
        return Ok(false);
      }
    }
    Ok(true)
  }

  fn types_equal(&mut self, span: &Span, a: &Type, b: &Type) -> Result<bool> {
    Ok(match (a, b) {
      (Type::Prim(x), Type::Prim(y)) => x == y,
      (Type::List(x), Type::List(y)) => self.types_equal(span, x, y)?,
      (Type::Object(x), Type::Object(y)) | (Type::Table(x), Type::Table(y)) => self.schemas_match(span, x, y)?,
      (Type::ModRef(x), Type::ModRef(y)) => x == y,
      (Type::CapToken, Type::CapToken)
      | (Type::Any, Type::Any)
      | (Type::AnyList, Type::AnyList)
      | (Type::AnyObject, Type::AnyObject) => true,
      _ => false,
    })
  }
}

//! Equality and ordering with the reference's comparison gas.

use std::cmp::Ordering;

use kda_pact_ir::Span;
use kda_pact_value::{Guard, PactValue};

use crate::error::Result;
use crate::gas::{Comparison, GasArgs};
use crate::machine::Machine;

/// Element-wise `=` over argument lists.
pub(crate) fn values_eq(a: &[PactValue], b: &[PactValue]) -> bool {
  a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.pact_eq(y))
}

impl Machine {
  /// `litCmpGassed`: the ordering of two literals or times, charging for
  /// numbers and strings. `None` when they do not compare.
  pub(crate) fn compare_gassed(&mut self, span: &Span, a: &PactValue, b: &PactValue) -> Result<Option<Ordering>> {
    match (a, b) {
      (PactValue::Integer(l), PactValue::Integer(r)) => {
        self.charge(span, GasArgs::Comparison(Comparison::Int(l, r)))?;
      },
      (PactValue::Decimal(l), PactValue::Decimal(r)) => {
        self.charge(span, GasArgs::Comparison(Comparison::Decimal(l, r)))?;
      },
      (PactValue::String(l), PactValue::String(_)) => {
        self.charge(span, GasArgs::Comparison(Comparison::Text(l)))?;
      },
      _ => {},
    }
    Ok(a.pact_cmp(b))
  }

  /// `valEqGassed`: `=` charging per literal compared and per element of
  /// each list, object and argument list of equal length.
  pub(crate) fn eq_gassed(&mut self, span: &Span, a: &PactValue, b: &PactValue) -> Result<bool> {
    match (a, b) {
      (PactValue::List(x), PactValue::List(y)) => {
        if x.len() != y.len() {
          return Ok(false);
        }
        self.charge(span, GasArgs::Comparison(Comparison::List(x.len())))?;
        self.eq_all(span, x.iter().zip(y.iter()))
      },
      (PactValue::Object(x), PactValue::Object(y)) => {
        if x.len() != y.len() {
          return Ok(false);
        }
        self.charge(span, GasArgs::Comparison(Comparison::Object(x.len())))?;
        if !x.iter().zip(y.iter()).all(|((k1, _), (k2, _))| k1 == k2) {
          return Ok(false);
        }
        self.eq_all(span, x.iter().map(|(_, v)| v).zip(y.iter().map(|(_, v)| v)))
      },
      (PactValue::CapToken(x), PactValue::CapToken(y)) => {
        if x.name != y.name || x.args.len() != y.args.len() {
          return Ok(false);
        }
        self.charge(span, GasArgs::Comparison(Comparison::List(x.args.len())))?;
        self.eq_all(span, x.args.iter().zip(y.args.iter()))
      },
      (PactValue::Guard(x), PactValue::Guard(y)) => match (&**x, &**y) {
        (Guard::User(u1), Guard::User(u2)) => {
          if u1.function != u2.function || u1.args.len() != u2.args.len() {
            return Ok(false);
          }
          self.charge(span, GasArgs::Comparison(Comparison::List(u1.args.len())))?;
          self.eq_all(span, u1.args.iter().zip(u2.args.iter()))
        },
        (Guard::Capability(c1), Guard::Capability(c2)) => {
          if c1.name != c2.name || c1.pact_id != c2.pact_id || c1.args.len() != c2.args.len() {
            return Ok(false);
          }
          self.charge(span, GasArgs::Comparison(Comparison::List(c1.args.len())))?;
          self.eq_all(span, c1.args.iter().zip(c2.args.iter()))
        },
        _ => Ok(a.pact_eq(b)),
      },
      (PactValue::Integer(_) | PactValue::Decimal(_) | PactValue::String(_), _) => {
        Ok(self.compare_gassed(span, a, b)? == Some(Ordering::Equal))
      },
      _ => Ok(a.pact_eq(b)),
    }
  }

  fn eq_all<'a>(&mut self, span: &Span, pairs: impl Iterator<Item = (&'a PactValue, &'a PactValue)>) -> Result<bool> {
    for (x, y) in pairs {
      if !self.eq_gassed(span, x, y)? {
        return Ok(false);
      }
    }
    Ok(true)
  }
}

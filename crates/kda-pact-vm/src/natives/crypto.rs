//! BN254 points and pairings, Poseidon and Keccak-256.

use std::sync::Arc;

use kda_pact_crypto::{CurveError, G1Point, G2Check, G2Point};
use kda_pact_num::Integer;
use kda_pact_value::{Field, Object, PactValue as P};

use super::{Cx, boolean, string};
use crate::env::Flag;
use crate::error::{ErrorKind, EvalError, PactError, Result};
use crate::gas::{GasArgs, HashOp, ZkArg, ZkGroup};
use crate::machine::Machine;
use crate::value::Value::{self, Pact as V};

fn g1(o: &Object) -> Option<G1Point> {
  match (o.get("x")?, o.get("y")?) {
    (P::Integer(x), P::Integer(y)) => Some(G1Point {
      x: x.to_big(),
      y: y.to_big(),
    }),
    _ => None,
  }
}

fn g2(o: &Object) -> Option<G2Point> {
  let coords = |v: &P| match v {
    P::List(l) => l
      .iter()
      .map(|c| match c {
        P::Integer(i) => Some(i.to_big()),
        _ => None,
      })
      .collect::<Option<Vec<_>>>(),
    _ => None,
  };
  Some(G2Point {
    x: coords(o.get("x")?)?,
    y: coords(o.get("y")?)?,
  })
}

fn object(fields: [(&str, P); 2]) -> Value {
  V(P::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  ))))
}

fn from_g1(p: G1Point) -> Value {
  object([
    ("x", P::Integer(Integer::from_big(p.x))),
    ("y", P::Integer(Integer::from_big(p.y))),
  ])
}

fn from_g2(p: G2Point) -> Value {
  let list = |c: Vec<_>| P::List(c.into_iter().map(|i| P::Integer(Integer::from_big(i))).collect());
  object([("x", list(p.x)), ("y", list(p.y))])
}

impl Machine {
  fn curve_error<T>(&self, cx: &Cx<'_>, e: CurveError) -> Result<T> {
    match e {
      CurveError::NotOnCurve => self.fail(cx.span, EvalError::PointNotOnCurve),
      // The reference's field arithmetic throws a Haskell exception here.
      CurveError::DivisionByZero => Err(Box::new(PactError::new(
        ErrorKind::Eval(EvalError::UnknownException("Division by zero: Extension".into())),
        Vec::new(),
        kda_pact_ir::Span::default(),
      ))),
    }
  }
}

pub(super) fn pairing_check(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(p1s)), V(P::List(p2s))] = args else {
    return m.args_error(cx, args);
  };
  let n = p1s.len().max(p2s.len());
  m.charge(cx.span, GasArgs::Zk(ZkArg::Pairing(n)))?;
  let g1s: Option<Vec<G1Point>> = p1s
    .iter()
    .map(|p| match p {
      P::Object(o) => g1(o),
      _ => None,
    })
    .collect();
  let g2s: Option<Vec<G2Point>> = p2s
    .iter()
    .map(|p| match p {
      P::Object(o) => g2(o),
      _ => None,
    })
    .collect();
  let (Some(g1s), Some(g2s)) = (g1s, g2s) else {
    return m.args_error(cx, args);
  };
  let check = if m.flag(Flag::DisablePact54) {
    G2Check::OnCurve
  } else {
    G2Check::Subgroup
  };
  match kda_pact_crypto::pairing_check(&g1s, &g2s, check) {
    Ok(b) => Ok(boolean(b)),
    Err(e) => m.curve_error(cx, e),
  }
}

pub(super) fn scalar_mult(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(group)), V(P::Object(point)), V(P::Integer(scalar))] = args else {
    return m.args_error(cx, args);
  };
  match group.to_lowercase().as_str() {
    "g1" => {
      m.charge(cx.span, GasArgs::Zk(ZkArg::ScalarMult(ZkGroup::G1)))?;
      let Some(p) = g1(point) else {
        return m.args_error(cx, args);
      };
      match kda_pact_crypto::g1_scalar_mul(&p, &scalar.to_big()) {
        Ok(r) => Ok(from_g1(r)),
        Err(e) => m.curve_error(cx, e),
      }
    },
    "g2" => {
      m.charge(cx.span, GasArgs::Zk(ZkArg::ScalarMult(ZkGroup::G2)))?;
      let Some(p) = g2(point) else {
        return m.args_error(cx, args);
      };
      match kda_pact_crypto::g2_scalar_mul(&p, &scalar.to_big()) {
        Ok(r) => Ok(from_g2(r)),
        Err(e) => m.curve_error(cx, e),
      }
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn point_add(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::String(group)), V(P::Object(a)), V(P::Object(b))] = args else {
    return m.args_error(cx, args);
  };
  match group.to_lowercase().as_str() {
    "g1" => {
      m.charge(cx.span, GasArgs::Zk(ZkArg::PointAdd(ZkGroup::G1)))?;
      let (Some(pa), Some(pb)) = (g1(a), g1(b)) else {
        return m.args_error(cx, args);
      };
      match kda_pact_crypto::g1_add(&pa, &pb) {
        Ok(r) => Ok(from_g1(r)),
        Err(e) => m.curve_error(cx, e),
      }
    },
    "g2" => {
      m.charge(cx.span, GasArgs::Zk(ZkArg::PointAdd(ZkGroup::G2)))?;
      let (Some(pa), Some(pb)) = (g2(a), g2(b)) else {
        return m.args_error(cx, args);
      };
      match kda_pact_crypto::g2_add(&pa, &pb) {
        Ok(r) => Ok(from_g2(r)),
        Err(e) => m.curve_error(cx, e),
      }
    },
    _ => m.args_error(cx, args),
  }
}

pub(super) fn poseidon(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(items))] = args else {
    return m.args_error(cx, args);
  };
  let ints: Option<Vec<_>> = items
    .iter()
    .map(|v| match v {
      P::Integer(i) => Some(i.to_big()),
      _ => None,
    })
    .collect();
  let Some(ints) = ints.filter(|i| !i.is_empty() && i.len() <= 8) else {
    return m.args_error(cx, args);
  };
  m.charge(cx.span, GasArgs::Hash(HashOp::Poseidon(ints.len())))?;
  match kda_pact_crypto::poseidon(&ints) {
    Ok(h) => Ok(V(P::Integer(Integer::from_big(h)))),
    Err(_) => m.args_error(cx, args),
  }
}

pub(super) fn keccak256(m: &mut Machine, cx: &Cx<'_>, args: &[Value]) -> Result<Value> {
  let [V(P::List(items))] = args else {
    return m.args_error(cx, args);
  };
  let mut chunks = Vec::with_capacity(items.len());
  for v in items.iter() {
    chunks.push(m.as_string(cx, v)?);
  }
  m.charge_with(cx.span, || {
    GasArgs::Hash(HashOp::Keccak(chunks.iter().map(|c| c.len()).collect()))
  })?;
  match kda_pact_crypto::hash_keccak256(chunks.iter().map(|c| c.as_bytes())) {
    Ok(h) => Ok(string(h)),
    Err(_) => m.fail(cx.span, EvalError::Keccak256),
  }
}

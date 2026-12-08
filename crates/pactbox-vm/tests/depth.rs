//! A deeply nested term evaluated on the test thread's small stack: the
//! evaluator grows its stack instead of overflowing.

use std::collections::BTreeSet;

use pactbox_db::{MemoryDb, WriteSemantics};
use pactbox_ir::{Body, Builtin, Expr, Literal, Locations, Span, TopLevel};
use pactbox_num::Integer;
use pactbox_value::Hash;
use pactbox_vm::{CompileValue, Machine, TxEnv};

#[test]
fn deep_nesting_does_not_overflow() {
  let depth = 100_000;
  let mut body = Body::default();
  let mut inner = body.alloc(Expr::Const(Literal::Integer(Integer::ONE)), Span::default());
  for _ in 0..depth {
    let f = body.alloc(Expr::Builtin(Builtin::Add), Span::default());
    let one = body.alloc(Expr::Const(Literal::Integer(Integer::ONE)), Span::default());
    inner = body.alloc(
      Expr::App {
        func: f,
        args: vec![one, inner],
      },
      Span::default(),
    );
  }
  body.set_root(inner);
  let mut m = Machine::new(
    Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)),
    TxEnv::new(Hash(Vec::new().into())),
  );
  let v = m
    .run_top_level(TopLevel::Term(body), &BTreeSet::new(), "")
    .expect("evaluates");
  let CompileValue::Value(v) = v else { panic!("a value") };
  assert_eq!(v.to_string(), (depth + 1).to_string());
}

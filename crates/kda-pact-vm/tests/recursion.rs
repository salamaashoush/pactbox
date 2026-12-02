//! End-to-end VM tests for opt-in `allow_recursion` and `max_call_depth`.

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::{Locations, LowerError, LowerErrorKind};
use kda_pact_value::{Hash, PactValue};
use kda_pact_vm::{CompileValue, ErrorKind, EvalError, GasModel, Machine, TxEnv};

fn machine_with(allow_recursion: bool, max_call_depth: Option<u32>, gas_limit: Option<u64>) -> Machine {
  let mut env = TxEnv::new(Hash(Vec::new().into()));
  env.allow_recursion = allow_recursion;
  if let Some(limit) = max_call_depth {
    env.max_call_depth = limit;
  }
  if let Some(gas) = gas_limit {
    env.gas_model = GasModel::Table;
    env.gas_limit = Some(gas);
  }
  Machine::new(Box::new(MemoryDb::new(WriteSemantics::Replace, Locations::Line)), env)
}

fn last_value(results: Vec<CompileValue>) -> PactValue {
  match results.into_iter().last() {
    Some(CompileValue::Value(v)) => v,
    other => panic!("expected final PactValue, got {other:?}"),
  }
}

const FACT_MODULE: &str = r"(module math g
  (defcap g () true)
  (defun fact:integer (n:integer)
    (if (<= n 1) 1 (* n (fact (- n 1))))))";

const PARITY_MODULE: &str = r"(module parity g
  (defcap g () true)
  (defun is-even:bool (n:integer)
    (if (= n 0) true (is-odd (- n 1))))
  (defun is-odd:bool (n:integer)
    (if (= n 0) false (is-even (- n 1)))))";

#[test]
fn default_vm_rejects_recursive_defun() {
  // Static cycle in a module is rejected at lowering under default TxEnv.
  let mut m = machine_with(false, None, None);
  let err = match m.run_program(FACT_MODULE) {
    Err(e) => e,
    Ok(v) => panic!("expected RecursionDetected, got {v:?}"),
  };
  assert!(
    matches!(
      err.kind,
      ErrorKind::Lower(LowerError {
        kind: LowerErrorKind::RecursionDetected(..),
        ..
      })
    ),
    "expected lowering RecursionDetected, got {:?}",
    err.kind
  );

  // Runtime recursion via dynamic modref is rejected with RuntimeRecursionDetected.
  let mut m = machine_with(false, None, None);
  let dynamic_rec = r"(interface rec-if
      (defun bounce:integer (r:module{rec-if} n:integer)))
    (module rec-mod g
      (defcap g () true)
      (implements rec-if)
      (defun bounce:integer (r:module{rec-if} n:integer)
        (if (<= n 0) 0 (r::bounce r (- n 1)))))
    (rec-mod.bounce rec-mod 3)";
  let err = match m.run_program(dynamic_rec) {
    Err(e) => e,
    Ok(v) => panic!("expected RuntimeRecursionDetected, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::RuntimeRecursionDetected(_))),
    "expected RuntimeRecursionDetected, got {:?}",
    err.kind
  );
}

#[test]
fn allow_recursion_evaluates_fact_and_mutual_parity() {
  let mut m = machine_with(true, None, None);
  let fact_src = format!("{FACT_MODULE}\n(math.fact 10)");
  let out = match m.run_program(&fact_src) {
    Ok(v) => v,
    Err(e) => panic!("fact(10) failed: {e}"),
  };
  assert_eq!(last_value(out).to_string(), "3628800");

  let parity_src = format!("{PARITY_MODULE}\n(parity.is-even 10)");
  let out = match m.run_program(&parity_src) {
    Ok(v) => v,
    Err(e) => panic!("is-even(10) failed: {e}"),
  };
  assert!(matches!(last_value(out), PactValue::Bool(true)));

  let ten_odd_src = "(parity.is-odd 10)";
  let out = match m.run_program(ten_odd_src) {
    Ok(v) => v,
    Err(e) => panic!("is-odd(10) failed: {e}"),
  };
  assert!(matches!(last_value(out), PactValue::Bool(false)));

  let nine_odd_src = "(parity.is-odd 9)";
  let out = match m.run_program(nine_odd_src) {
    Ok(v) => v,
    Err(e) => panic!("is-odd(9) failed: {e}"),
  };
  assert!(matches!(last_value(out), PactValue::Bool(true)));
}

#[test]
fn infinite_recursion_stops_cleanly_at_max_call_depth() {
  let mut m = machine_with(true, Some(32), None);
  let src = r"(module inf g
    (defcap g () true)
    (defun spin:integer (n:integer)
      (spin (+ n 1))))
  (inf.spin 0)";
  let err = match m.run_program(src) {
    Err(e) => e,
    Ok(v) => panic!("expected MaxCallDepthExceeded, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::MaxCallDepthExceeded { limit: 32 })),
    "expected MaxCallDepthExceeded {{ limit: 32 }}, got {:?}",
    err.kind
  );
}

#[test]
fn infinite_recursion_stops_cleanly_on_gas_exhaustion() {
  let mut m = machine_with(true, Some(100_000), Some(5_000_000));
  let src = r"(module inf-gas g
    (defcap g () true)
    (defun spin:integer (n:integer)
      (spin (+ n 1))))
  (inf-gas.spin 0)";
  let err = match m.run_program(src) {
    Err(e) => e,
    Ok(v) => panic!("expected GasExceeded, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::GasExceeded { .. })),
    "expected GasExceeded, got {:?}",
    err.kind
  );
}

#[test]
fn recursive_defcap_remains_rejected_when_allow_recursion_enabled() {
  // Static defcap recursion is rejected at lowering even with allow_recursion=true.
  let mut m = machine_with(true, None, None);
  let static_cap = r"(module badcap g
    (defcap g () true)
    (defcap C ()
      (compose-capability (C))))";
  let err = match m.run_program(static_cap) {
    Err(e) => e,
    Ok(v) => panic!("expected RecursionDetected, got {v:?}"),
  };
  assert!(
    matches!(
      err.kind,
      ErrorKind::Lower(LowerError {
        kind: LowerErrorKind::RecursionDetected(..),
        ..
      })
    ),
    "expected lowering RecursionDetected for static defcap cycle, got {:?}",
    err.kind
  );

  // Runtime unmanaged defcap recursion via dynamic modref + compose-capability
  // exercises `eval_in_frame` with `FrameKind::Defcap` and must still be rejected.
  let mut m = machine_with(true, None, None);
  let runtime_unmanaged_cap = r"(interface cap-if
      (defcap LOOP:bool (r:module{cap-if} n:integer)))
    (module cap-mod g
      (defcap g () true)
      (implements cap-if)
      (defcap LOOP:bool (r:module{cap-if} n:integer)
        (if (<= n 0) true (compose-capability (r::LOOP r (- n 1)))))
      (defun start:bool (r:module{cap-if})
        (with-capability (LOOP r 2) true)))
    (cap-mod.start cap-mod)";
  let err = match m.run_program(runtime_unmanaged_cap) {
    Err(e) => e,
    Ok(v) => panic!("expected RuntimeRecursionDetected for unmanaged defcap, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::RuntimeRecursionDetected(_))),
    "expected RuntimeRecursionDetected for runtime defcap recursion, got {:?}",
    err.kind
  );

  // Runtime managed defcap recursion exercises `push_frame` with `FrameKind::Defcap`
  // and must still be rejected.
  let mut m = machine_with(true, None, None);
  let runtime_managed_cap = r"(interface mcap-if
      (defcap MLOOP:bool (r:module{mcap-if} amt:integer)
        @managed amt mgr)
      (defun mgr:integer (managed:integer requested:integer)))
    (module mcap-mod g
      (defcap g () true)
      (implements mcap-if)
      (defun mgr:integer (managed:integer requested:integer)
        (- managed requested))
      (defcap MLOOP:bool (r:module{mcap-if} amt:integer)
        @managed amt mgr
        (if (<= amt 0) true (compose-capability (r::MLOOP r (- amt 1)))))
      (defun start:bool (r:module{mcap-if})
        (with-capability (MLOOP r 2) true)))
    (install-capability (mcap-mod.MLOOP mcap-mod 10))
    (mcap-mod.start mcap-mod)";
  let err = match m.run_program(runtime_managed_cap) {
    Err(e) => e,
    Ok(v) => panic!("expected RuntimeRecursionDetected for managed defcap, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::RuntimeRecursionDetected(_))),
    "expected RuntimeRecursionDetected for managed defcap recursion, got {:?}",
    err.kind
  );
}

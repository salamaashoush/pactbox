//! End-to-end VM tests for opt-in `allow_recursion` and `max_call_depth`.

use std::cell::Cell;
use std::rc::Rc;

use kda_pact_db::{MemoryDb, WriteSemantics};
use kda_pact_ir::{HostNativeId, Locations, LowerError, LowerErrorKind, Span};
use kda_pact_value::{Hash, ModuleName, PactValue, QualifiedName};
use kda_pact_vm::state::QualCap;
use kda_pact_vm::value::Ctx;
use kda_pact_vm::{CompileValue, ErrorKind, EvalError, GasModel, HostNatives, Machine, TxEnv, UserError, Value};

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

#[test]
fn managed_cap_reentrancy_double_spend_is_rejected() {
  // Exploit 1: re-entrant `with-capability` inside `mgr` via dynamic modref
  // callback (bypasses static SCC!) for a different amount (60 out of 100)
  // must be rejected with RuntimeRecursionDetected instead of double-spending
  // or overwriting the remaining allowance from a stale snapshot.
  let mut m = machine_with(true, None, None);
  let reentrant_diff_amt = r#"(interface hook-if
      (defun on-manage:integer (amt:integer)))
    (module vault g
      (defcap g () true)
      (defschema cfg hook:module{hook-if})
      (deftable cfgs:{cfg})
      (defcap SPEND (who:string amt:integer)
        @managed amt spend-mgr
        true)
      (defun spend-mgr:integer (managed:integer requested:integer)
        (enforce (<= requested managed) "insufficient")
        (let ((h:module{hook-if} (at 'hook (read cfgs "k"))))
          (h::on-manage requested))
        (- managed requested))
      (defun spend:integer (who:string amt:integer)
        (with-capability (SPEND who amt)
          (require-capability (SPEND who amt))
          amt))
      (defun init (h:module{hook-if})
        (insert cfgs "k" { "hook": h }))
      (defun attack:integer ()
        (install-capability (SPEND "alice" 100))
        (spend "alice" 10)))
    (module attacker g
      (defcap g () true)
      (implements hook-if)
      (defun on-manage:integer (amt:integer)
        (if (= amt 10)
          (vault.spend "alice" 60)
          0)))
    (create-table vault.cfgs)
    (vault.init attacker)
    (vault.attack)"#;
  let err = match m.run_program(reentrant_diff_amt) {
    Err(e) => e,
    Ok(v) => panic!("expected RuntimeRecursionDetected for re-entrant manager, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::RuntimeRecursionDetected(_))),
    "expected RuntimeRecursionDetected for re-entrant manager, got {:?}",
    err.kind
  );

  // Exploit 2: re-entrant `with-capability` inside `mgr` matching the exact
  // installed token `mcap.original` (100) must ALSO be rejected, not
  // short-circuited via `is_granted`.
  let mut m = machine_with(true, None, None);
  let reentrant_same_orig = r#"(interface hook2-if
      (defun on-manage:integer (amt:integer)))
    (module vault2 g
      (defcap g () true)
      (defschema cfg hook:module{hook2-if})
      (deftable cfgs:{cfg})
      (defcap SPEND (who:string amt:integer)
        @managed amt spend-mgr
        true)
      (defun spend-mgr:integer (managed:integer requested:integer)
        (enforce (<= requested managed) "insufficient")
        (let ((h:module{hook2-if} (at 'hook (read cfgs "k"))))
          (h::on-manage requested))
        (- managed requested))
      (defun spend:integer (who:string amt:integer)
        (with-capability (SPEND who amt) amt))
      (defun init (h:module{hook2-if})
        (insert cfgs "k" { "hook": h }))
      (defun attack:integer ()
        (install-capability (SPEND "alice" 100))
        (spend "alice" 10)))
    (module attacker2 g
      (defcap g () true)
      (implements hook2-if)
      (defun on-manage:integer (amt:integer)
        (vault2.spend "alice" 100)))
    (create-table vault2.cfgs)
    (vault2.init attacker2)
    (vault2.attack)"#;
  let err = match m.run_program(reentrant_same_orig) {
    Err(e) => e,
    Ok(v) => panic!("expected RuntimeRecursionDetected for mcap.original re-entry, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::Eval(EvalError::RuntimeRecursionDetected(_))),
    "expected RuntimeRecursionDetected for mcap.original re-entry, got {:?}",
    err.kind
  );
}

#[test]
fn managed_cap_premature_require_rejected_and_sequential_spends_deduct() {
  // Exploit 3: `require-capability` for `mcap.original` inside `mgr` must fail
  // because the managed capability is not granted until the manager succeeds.
  let mut m = machine_with(true, None, None);
  let premature_require = r#"(interface hook3-if
      (defun on-manage:bool ()))
    (module vault3 g
      (defcap g () true)
      (defschema cfg hook:module{hook3-if})
      (deftable cfgs:{cfg})
      (defcap SPEND (who:string amt:integer)
        @managed amt spend-mgr
        true)
      (defun spend-mgr:integer (managed:integer requested:integer)
        (let ((h:module{hook3-if} (at 'hook (read cfgs "k"))))
          (h::on-manage))
        (- managed requested))
      (defun check-cap:bool (who:string amt:integer)
        (require-capability (SPEND who amt)))
      (defun init (h:module{hook3-if})
        (insert cfgs "k" { "hook": h }))
      (defun attack:integer ()
        (install-capability (SPEND "alice" 100))
        (with-capability (SPEND "alice" 10) 10)))
    (module attacker3 g
      (defcap g () true)
      (implements hook3-if)
      (defun on-manage:bool ()
        (vault3.check-cap "alice" 100)))
    (create-table vault3.cfgs)
    (vault3.init attacker3)
    (vault3.attack)"#;
  let err = match m.run_program(premature_require) {
    Err(e) => e,
    Ok(v) => panic!("expected CapabilityNotGranted inside manager, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::User(UserError::CapabilityNotGranted(_))),
    "expected CapabilityNotGranted inside manager, got {:?}",
    err.kind
  );

  // Legitimate sequential spends under `allow_recursion: true` deduct properly
  // and enforce the remaining allowance.
  let mut m = machine_with(true, None, None);
  let legit_src = r#"(module vault4 g
      (defcap g () true)
      (defcap SPEND (who:string amt:integer)
        @managed amt spend-mgr
        true)
      (defun spend-mgr:integer (managed:integer requested:integer)
        (enforce (<= requested managed) "insufficient")
        (- managed requested))
      (defun go ()
        (install-capability (SPEND "alice" 100))
        (let ((a (with-capability (SPEND "alice" 60) 60)))
          (with-capability (SPEND "alice" 50) (+ a 50)))))
    (vault4.go)"#;
  let err = match m.run_program(legit_src) {
    Err(e) => e,
    Ok(v) => panic!("expected allowance enforcement failure, got {v:?}"),
  };
  assert!(
    matches!(err.kind, ErrorKind::User(UserError::Enforce(ref msg)) if &**msg == "insufficient"),
    "expected enforce 'insufficient', got {:?}",
    err.kind
  );
}

#[test]
fn lambda_self_application_hits_max_call_depth_and_gas_under_both_modes() {
  let omega = "((lambda (f) (f f)) (lambda (f) (f f)))";
  let omega_map = "((lambda (f) (map (lambda (x) (f f)) [1])) (lambda (f) (map (lambda (x) (f f)) [1])))";

  for allow_recursion in [false, true] {
    // Direct lambda self-application hits MaxCallDepthExceeded cleanly.
    let mut m = machine_with(allow_recursion, Some(32), None);
    let err = match m.run_program(omega) {
      Err(e) => e,
      Ok(v) => panic!("expected MaxCallDepthExceeded (allow_recursion={allow_recursion}), got {v:?}"),
    };
    assert!(
      matches!(err.kind, ErrorKind::Eval(EvalError::MaxCallDepthExceeded { limit: 32 })),
      "expected MaxCallDepthExceeded {{ limit: 32 }} (allow_recursion={allow_recursion}), got {:?}",
      err.kind
    );

    // Lambda self-application via `map` fast path hits MaxCallDepthExceeded cleanly.
    let mut m = machine_with(allow_recursion, Some(32), None);
    let err = match m.run_program(omega_map) {
      Err(e) => e,
      Ok(v) => panic!("expected MaxCallDepthExceeded via map (allow_recursion={allow_recursion}), got {v:?}"),
    };
    assert!(
      matches!(err.kind, ErrorKind::Eval(EvalError::MaxCallDepthExceeded { limit: 32 })),
      "expected MaxCallDepthExceeded {{ limit: 32 }} via map (allow_recursion={allow_recursion}), got {:?}",
      err.kind
    );

    // With tight gas limit, stops cleanly on GasExceeded.
    let mut m = machine_with(allow_recursion, Some(10_000), Some(100_000));
    let err = match m.run_program(omega) {
      Err(e) => e,
      Ok(v) => panic!("expected GasExceeded (allow_recursion={allow_recursion}), got {v:?}"),
    };
    assert!(
      matches!(err.kind, ErrorKind::Eval(EvalError::GasExceeded { .. })),
      "expected GasExceeded (allow_recursion={allow_recursion}), got {:?}",
      err.kind
    );
  }
}

#[test]
fn mid_execution_code_cache_prune_preserves_recursive_execution() {
  struct PruneHost {
    pruned: Cell<bool>,
  }

  impl HostNatives for PruneHost {
    fn lookup(&self, name: &str) -> Option<HostNativeId> {
      (name == "trigger-prune").then_some(HostNativeId(0))
    }

    fn name(&self, _id: HostNativeId) -> &'static str {
      "trigger-prune"
    }

    fn arity(&self, _id: HostNativeId) -> usize {
      0
    }

    fn call(
      &self,
      m: &mut Machine,
      _id: HostNativeId,
      _args: Vec<Value>,
      _ctx: &Rc<Ctx>,
      _span: &Span,
    ) -> kda_pact_vm::error::Result<Value> {
      // Save active transaction state, invoke `reset_state()` (which triggers
      // `CodeCache::prune()`), and restore state so active execution continues
      // across the pruned cache.
      let saved = std::mem::take(m.state_mut());
      m.reset_state();
      *m.state_mut() = saved;
      self.pruned.set(true);
      Ok(Value::Pact(PactValue::Bool(true)))
    }
  }

  let mut m = machine_with(true, None, None);
  let host = Rc::new(PruneHost {
    pruned: Cell::new(false),
  });
  m.set_host(host.clone());

  let src = r"(module prune-math g
    (defcap g () true)
    (defun fact:integer (n:integer)
      (if (= n 3) (trigger-prune) true)
      (if (<= n 1) 1 (* n (fact (- n 1))))))
  (prune-math.fact 6)";
  let out = match m.run_program(src) {
    Ok(v) => v,
    Err(e) => panic!("recursive fact across CodeCache::prune() failed: {e}"),
  };
  assert!(host.pruned.get(), "expected trigger-prune host native to run");
  assert_eq!(last_value(out).to_string(), "720");
}

#[test]
fn exec_within_cap_respects_allow_recursion() {
  let mut m = machine_with(true, None, None);
  let setup = r"(module cap-rec g
    (defcap g () true)
    (defcap RUN () true)
    (defun fact:integer (n:integer)
      (require-capability (RUN))
      (if (<= n 1) 1 (* n (fact (- n 1))))))";
  let tx = m.exec(setup);
  assert!(tx.result.is_ok(), "setup failed: {:?}", tx.result);

  let cap = QualCap {
    name: QualifiedName {
      module: ModuleName::new("cap-rec", None),
      name: "RUN".into(),
    },
    args: Vec::new(),
  };
  // Evaluate a recursive call (and a local recursive module expression lowered
  // via `exec_within_cap`) inside the capability scope.
  let tx = m.exec_within_cap("(cap-rec.fact 6)", &cap, []);
  assert!(tx.result.is_ok(), "exec_within_cap failed: {:?}", tx.result);
}

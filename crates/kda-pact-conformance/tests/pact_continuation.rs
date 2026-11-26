//! The reference's `PactContinuationTest.hs`: batches of commands run as
//! its `pact -s` server runs them (`kda_pact_server::execute` over a fresh
//! in-memory SQLite database per batch), with a stub SPV for the
//! cross-chain cases, and the same assertions on results, events, error
//! types and continuation state. The two-party escrow and managed-capability
//! cases read their commands from the reference's `cont-scripts`.

#[cfg(test)]
mod tests {
  use std::collections::HashMap;
  use std::path::Path;
  use std::rc::Rc;
  use std::sync::atomic::{AtomicU64, Ordering};

  use kda_pact_api::{
    ApiRequest, Command, CommandResult, ContMsg, ExecMsg, PactEvent, PactResult, PactRpc, Payload, PublicMeta,
    SigCapability, Signer, UserSig, Verifier,
  };
  use kda_pact_crypto::{PactHash, ed25519_sign, encode_base16, generate_ed25519_keypair};
  use kda_pact_db::{DefPactExec, ExecutionMode};
  use kda_pact_db_sqlite::SqliteDb;
  use kda_pact_ir::Locations;
  use kda_pact_num::{Decimal, Integer};
  use kda_pact_value::names::{DefPactId, QualifiedName};
  use kda_pact_value::{Field, Hash, ModuleName, Object, PactValue, Text, Time};
  use kda_pact_vm::{Machine, SpvSupport, TxEnv};

  struct Key {
    secret: [u8; 32],
    public: [u8; 32],
  }

  fn key() -> Key {
    let pair = generate_ed25519_keypair().unwrap();
    Key {
      secret: pair.secret,
      public: pair.public,
    }
  }

  impl Key {
    fn public_hex(&self) -> String {
      encode_base16(&self.public)
    }
  }

  /// A nonce no other command in the run shares, as the reference's default
  /// of the current time is.
  fn fresh_nonce() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("nonce-{}", NEXT.fetch_add(1, Ordering::Relaxed))
  }

  fn sign(payload: &Payload, keys: &[&Key]) -> Command {
    let cmd = payload.to_json();
    let hash = PactHash::of(cmd.as_bytes());
    let sigs = keys
      .iter()
      .map(|k| UserSig::Ed25519(encode_base16(&ed25519_sign(&k.secret, hash.as_bytes()))))
      .collect();
    Command { cmd, hash, sigs }
  }

  fn signer(k: &Key, clist: Vec<SigCapability>) -> Signer {
    Signer {
      scheme: None,
      pub_key: k.public_hex(),
      address: None,
      clist,
    }
  }

  /// `mkExec`: default metadata, no network id.
  fn exec_with(code: &str, data: PactValue, k: &Key, verifiers: Option<Vec<Verifier>>, nonce: Option<&str>) -> Command {
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: code.to_owned(),
        data,
      }),
      nonce: nonce.map_or_else(fresh_nonce, str::to_owned),
      meta: PublicMeta::default(),
      signers: vec![signer(k, Vec::new())],
      verifiers,
      network_id: None,
    };
    sign(&payload, &[k])
  }

  /// `makeExecCmd'`: the admin keyset is the signer's key.
  fn exec_admin(k: &Key, code: &str, nonce: Option<&str>) -> Command {
    let data = object([("admin-keyset", PactValue::List(vec![string(&k.public_hex())].into()))]);
    exec_with(code, data, k, None, nonce)
  }

  /// `makeContCmd'`: continues the defpact `exec` started.
  fn cont(k: &Key, rollback: bool, exec: &Command, step: i64, nonce: &str, proof: Option<&str>) -> Command {
    let payload = Payload {
      rpc: PactRpc::Continuation(ContMsg {
        pact_id: DefPactId(exec.hash.to_text().into()),
        step,
        rollback,
        data: PactValue::Unit,
        proof: proof.map(str::to_owned),
      }),
      nonce: nonce.to_owned(),
      meta: PublicMeta::default(),
      signers: vec![signer(k, Vec::new())],
      verifiers: None,
      network_id: None,
    };
    sign(&payload, &[k])
  }

  fn string(s: &str) -> PactValue {
    PactValue::String(s.into())
  }

  fn decimal(s: &str) -> PactValue {
    PactValue::Decimal(Decimal::parse(s).unwrap())
  }

  fn object<const N: usize>(fields: [(&str, PactValue); N]) -> PactValue {
    PactValue::Object(Object::from_fields(fields.into_iter().map(|(k, v)| (Field(k.into()), v))).into())
  }

  type Results = HashMap<PactHash, CommandResult>;

  /// `runAll'`: a fresh server, every command run in order.
  fn run_all(cmds: &[&Command], spv: Option<Rc<dyn SpvSupport>>) -> Results {
    let db = SqliteDb::open_in_memory(Locations::Line).unwrap();
    let mut machine = Machine::new(Box::new(db), TxEnv::new(Hash(Vec::new().into())));
    if let Some(spv) = spv {
      machine.set_spv(spv);
    }
    cmds
      .iter()
      .map(|c| {
        (
          c.hash,
          kda_pact_server::execute(&mut machine, c, ExecutionMode::Transactional),
        )
      })
      .collect()
  }

  #[track_caller]
  fn result<'r>(rs: &'r Results, cmd: &Command) -> &'r CommandResult {
    rs.get(&cmd.hash)
      .unwrap_or_else(|| panic!("no result for {}", cmd.hash.to_text()))
  }

  /// `succeedsWith'`: the value and the events.
  #[track_caller]
  fn succeeds_with_events(rs: &Results, cmd: &Command) -> (PactValue, Vec<PactEvent>) {
    let r = result(rs, cmd);
    match &r.result {
      PactResult::Success(v) => (v.clone(), r.events.clone()),
      PactResult::Failure(e) => panic!("expected a value, found {e:?}"),
    }
  }

  /// `succeedsWith`: the value, and no events.
  #[track_caller]
  fn succeeds_with(rs: &Results, cmd: &Command) -> PactValue {
    let (v, events) = succeeds_with_events(rs, cmd);
    assert!(events.is_empty(), "unexpected events {events:?}");
    v
  }

  #[track_caller]
  fn succeeds(rs: &Results, cmd: &Command) {
    succeeds_with(rs, cmd);
  }

  #[track_caller]
  fn assert_value(rs: &Results, cmd: &Command, expected: &PactValue) {
    let v = succeeds_with(rs, cmd);
    assert_eq!(v.to_stable_json(), expected.to_stable_json());
  }

  /// `failsWith'`: the on-chain error type.
  #[track_caller]
  fn fails_with_code(rs: &Results, cmd: &Command, error_type: &str) {
    match &result(rs, cmd).result {
      PactResult::Failure(e) => assert_eq!(e.error_type, error_type, "{e:?}"),
      PactResult::Success(v) => panic!("expected a failure, found {}", v.to_stable_json()),
    }
  }

  #[track_caller]
  fn fails(rs: &Results, cmd: &Command) {
    assert!(matches!(result(rs, cmd).result, PactResult::Failure(_)));
  }

  #[track_caller]
  fn assert_events(events: &[PactEvent], expected: &[(&str, Vec<PactValue>, &str, &str)]) {
    let got: Vec<(String, String, String, String)> = events
      .iter()
      .map(|e| {
        (
          e.name.clone(),
          PactValue::List(e.params.clone().into()).to_stable_json(),
          e.module.to_string(),
          e.module_hash.to_string(),
        )
      })
      .collect();
    let want: Vec<(String, String, String, String)> = expected
      .iter()
      .map(|(n, p, m, h)| {
        (
          (*n).to_owned(),
          PactValue::List(p.clone().into()).to_stable_json(),
          (*m).to_owned(),
          (*h).to_owned(),
        )
      })
      .collect();
    assert_eq!(got, want);
  }

  fn three_step_pact(name: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
        (module {name} 'k
          (defpact tester ()
            (step "step 0")
            (step "step 1")
            (step "step 2")))"#
    )
  }

  fn three_step_nested_pact(name: &str) -> String {
    format!(
      r#"(interface iface
       (defpact ndp:string ())
      )
      (module {name} g
       (defcap g () true)
       (defpact tester ()
         (step "step 0")
         (step "step 1")
         (step "step 2")))
       (module {name}-2 g
       (defcap g () true)
       (implements iface)
       (defpact ndp:string ()
         (step (let ((unused 1)) ({name}.tester) "step 0"))
         (step (let ((unused 1)) (continue ({name}.tester)) "step 1"))
         (step (let ((unused 1)) (continue ({name}.tester)) "step 2"))))
       (module {name}-nested g
         (defcap g () true)
         (defpact nestedTester (m:module{{iface}})
           (step (let ((unused 1)) (m::ndp) "step 0"))
           (step (let ((unused 1)) (continue (m::ndp)) "step 1"))
           (step (let ((unused 1)) (continue (m::ndp)) "step 2"))))"#
    )
  }

  fn error_step_pact(name: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
      (module {name} 'k
        (defpact tester ()
          (step "step 0")
          (step (+ "will throw error in step 1"))
      (step "step 2")))"#
    )
  }

  fn error_step_nested_pact(name: &str) -> String {
    format!(
      r#"(module {name} g
         (defcap g () true)
         (defpact tester ()
           (step "step 0")
           (step (+ "will throw error in step 1"))
           (step "step 2")))
         (module {name}-nested g
           (defcap g () true)
           (defpact nestedTester ()
             (step (let ((unused 1)) ({name}.tester) "step 0"))
             (step (let ((unused 1)) (continue ({name}.tester)) "step 1"))
             (step (let ((unused 1)) (continue ({name}.tester)) "step 2"))))"#
    )
  }

  fn simple_server_cmd() {
    let k = key();
    let cmd = exec_with("(+ 1 2)", PactValue::Unit, &k, None, Some("test1"));
    let rs = run_all(&[&cmd], None);
    assert_value(&rs, &cmd, &PactValue::Integer(Integer::from(3)));
  }

  fn correct_next_step(code: &str, command: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, command, None);
    let next = cont(&k, false, &start, 1, "test3", None);
    let check = cont(&k, false, &start, 1, "test4", None);
    let rs = run_all(&[&module, &start, &next, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &next, &string("step 1"));
    fails_with_code(&rs, &check, "EvalError");
  }

  fn incorrect_next_step(code: &str, command: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, command, None);
    let wrong = cont(&k, false, &start, 2, "test3", None);
    let check = cont(&k, false, &start, 1, "test4", None);
    let rs = run_all(&[&module, &start, &wrong, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    fails_with_code(&rs, &wrong, "EvalError");
    assert_value(&rs, &check, &string("step 1"));
  }

  fn last_step(code: &str, command: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, command, None);
    let step1 = cont(&k, false, &start, 1, "test3", None);
    let step2 = cont(&k, false, &start, 2, "test4", None);
    let check = cont(&k, false, &start, 3, "test5", None);
    let rs = run_all(&[&module, &start, &step1, &step2, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &step1, &string("step 1"));
    assert_value(&rs, &step2, &string("step 2"));
    fails_with_code(&rs, &check, "EvalError");
  }

  fn err_step(code: &str, command: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, command, None);
    let err = cont(&k, false, &start, 1, "test3", None);
    let check = cont(&k, false, &start, 2, "test4", None);
    let rs = run_all(&[&module, &start, &err, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    fails(&rs, &err);
    fails_with_code(&rs, &check, "EvalError");
  }

  #[test]
  fn pact_continuation() {
    simple_server_cmd();
    correct_next_step(&three_step_pact("testCorrectNextStep"), "(testCorrectNextStep.tester)");
    incorrect_next_step(
      &three_step_pact("testIncorrectNextStep"),
      "(testIncorrectNextStep.tester)",
    );
    last_step(&three_step_pact("testLastStep"), "(testLastStep.tester)");
    err_step(&error_step_pact("testErrStep"), "(testErrStep.tester)");
  }

  #[test]
  fn nested_pact_continuation() {
    simple_server_cmd();
    let n = "testCorrectNextNestedStep";
    correct_next_step(&three_step_nested_pact(n), &format!("({n}-nested.nestedTester {n}-2)"));
    let n = "testIncorrectNextNestedStep";
    incorrect_next_step(&three_step_nested_pact(n), &format!("({n}-nested.nestedTester {n}-2)"));
    let n = "testNestedLastStep";
    last_step(&three_step_nested_pact(n), &format!("({n}-nested.nestedTester {n}-2)"));
    let n = "testNestedErrStep";
    err_step(&error_step_nested_pact(n), &format!("({n}-nested.nestedTester)"));
  }

  #[test]
  fn old_nested_pacts() {
    let k = key();
    let module = exec_admin(&k, &three_step_pact("nestedPact"), None);
    let nested = exec_admin(&k, "(nestedPact.tester) (nestedPact.tester)", None);
    let rs = run_all(&[&module, &nested], None);
    succeeds(&rs, &module);
    fails_with_code(&rs, &nested, "EvalError");
  }

  fn pact_with_rollback(name: &str, rollback1: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
      (module {name} 'k
        (defpact tester ()
          (step-with-rollback "step 0" "rollback 0")
          (step-with-rollback "step 1" {rollback1})
          (step               "step 2")))"#
    )
  }

  #[test]
  fn pact_rollback() {
    // Correct rollback step: runs the rollback and completes the defpact.
    let k = key();
    let module = exec_admin(
      &k,
      &pact_with_rollback("testCorrectRollbackStep", r#""rollback 1""#),
      None,
    );
    let start = exec_admin(&k, "(testCorrectRollbackStep.tester)", None);
    let next = cont(&k, false, &start, 1, "test3", None);
    let rollback = cont(&k, true, &start, 1, "test4", None);
    let check = cont(&k, false, &start, 2, "test5", None);
    let rs = run_all(&[&module, &start, &next, &rollback, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &next, &string("step 1"));
    assert_value(&rs, &rollback, &string("rollback 1"));
    fails_with_code(&rs, &check, "EvalError");

    // Incorrect rollback step: fails and leaves the defpact as it was.
    let k = key();
    let module = exec_admin(
      &k,
      &pact_with_rollback("testIncorrectRollbackStep", r#""rollback 1""#),
      None,
    );
    let start = exec_admin(&k, "(testIncorrectRollbackStep.tester)", None);
    let next = cont(&k, false, &start, 1, "test3", None);
    let wrong = cont(&k, true, &start, 2, "test4", None);
    let check = cont(&k, false, &start, 2, "test5", None);
    let rs = run_all(&[&module, &start, &next, &wrong, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &next, &string("step 1"));
    fails_with_code(&rs, &wrong, "EvalError");
    assert_value(&rs, &check, &string("step 2"));

    // A failing rollback leaves the defpact as it was.
    let k = key();
    let module = exec_admin(
      &k,
      &pact_with_rollback("testRollbackErr", r#"(+ "will throw error in rollback 1")"#),
      None,
    );
    let start = exec_admin(&k, "(testRollbackErr.tester)", None);
    let next = cont(&k, false, &start, 1, "test3", None);
    let err = cont(&k, true, &start, 1, "test4", None);
    let check = cont(&k, false, &start, 2, "test5", None);
    let rs = run_all(&[&module, &start, &next, &err, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &next, &string("step 1"));
    fails(&rs, &err);
    assert_value(&rs, &check, &string("step 2"));

    // Rolling back a step without a rollback fails.
    let k = key();
    let module = exec_admin(&k, &three_step_pact("testNoRollbackFunc"), None);
    let start = exec_admin(&k, "(testNoRollbackFunc.tester)", None);
    let next = cont(&k, false, &start, 1, "test3", None);
    let no_rollback = cont(&k, true, &start, 1, "test4", None);
    let check = cont(&k, false, &start, 2, "test5", None);
    let rs = run_all(&[&module, &start, &next, &no_rollback, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &next, &string("step 1"));
    fails_with_code(&rs, &no_rollback, "EvalError");
    assert_value(&rs, &check, &string("step 2"));
  }

  fn pact_with_yield(name: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
      (module {name} 'k
        (defpact tester (name)
          (step
            (let ((result0 (+ name "->Step0")))
              (yield {{ "step0-result": result0}})
              result0))
          (step
            (resume {{"step0-result" := res0 }}
            (let ((result1 (+ res0 "->Step1")))
              (yield {{"step1-result": result1}})
              result1)))
          (step
            (resume {{ "step1-result" := res1 }}
               (+ res1 "->Step2")))))"#
    )
  }

  fn nested_pact_with_yield(name: &str) -> String {
    format!(
      r#"(module nested-{name} g
        (defcap g () true)
        (defpact tester (name)
          (step
            (let ((result0 (+ name "->Step0")))
              (yield {{ "step0-result": result0}})
              result0))
          (step
            (resume {{"step0-result" := res0 }}
            (let ((result1 (+ res0 "->Step1")))
              (yield {{"step1-result": result1}})
              result1)))
          (step
            (resume {{ "step1-result" := res1 }}
               (+ res1 "->Step2")))))
       (module {name} g
        (defcap g () true)
        (defpact tester (name)
          (step
            (let ((result0 (+ name "->Step0")))
              (nested-{name}.tester name)
              (yield {{ "step0-result": result0}})
              result0))
          (step
            (resume {{"step0-result" := res0 }}
            (let ((result1 (+ res0 "->Step1")))
              (continue (nested-{name}.tester name))
              (yield {{"step1-result": result1}})
              result1)))
          (step
            (resume {{ "step1-result" := res1 }}
               (continue (nested-{name}.tester name))
               (+ res1 "->Step2")))))"#
    )
  }

  fn pact_with_yield_err(name: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
               (module {name} 'k
                 (defpact tester (name)
                   (step
                     (let ((result0 (+ name "->Step0")))
                      (yield {{ "step0-result": result0 }})
                      result0))
                   (step "step 1 has no yield")
                   (step
                     (resume {{ "step0-result" := res0 }}
                        (+ res0 "->Step2")))))"#
    )
  }

  fn nested_pact_with_yield_err(name: &str) -> String {
    format!(
      r#"(module nested-{name} g
        (defcap g () true)
        (defpact tester (name)
         (step
           (let ((result0 (+ name "->Step0")))
            (yield {{ "step0-result": result0 }})
            result0))
         (step "step 1 has no yield")
         (step
           (resume {{ "step0-result" := res0 }}
              (+ res0 "->Step2")))))
      (module {name} g
       (defcap g () true)
       (defpact tester (name)
         (step
           (let ((result0 (+ name "->Step0")))
            (nested-{name}.tester name)
            (yield {{ "step0-result": result0 }})
              result0))
         (step
         (let ((unused 1))
         (continue (nested-{name}.tester name))
         "step 1 has no yield"
         ))
         (step
           (resume {{ "step0-result" := res0 }}
              (continue (nested-{name}.tester name))
              (+ res0 "->Step2")))))"#
    )
  }

  fn pact_with_same_name_yield(name: &str) -> String {
    format!(
      r#"(define-keyset 'k (read-keyset "admin-keyset"))
        (module {name} 'k
          (defpact tester ()
            (step
              (let ((result0 "step 0"))
               (yield {{ "result": result0 }})
               result0))
            (step
              (let ((result1 "step 1"))
               (yield {{ "result": result1 }})
               result1))
            (step
              (resume {{ "result" := res }}
                res))))"#
    )
  }

  fn nested_pact_with_same_name_yield(name: &str) -> String {
    format!(
      r#"(module nested-{name} g
        (defcap g () true)
        (defpact tester ()
          (step
            (let ((result0 "step 0"))
             (yield {{ "result": result0 }})
             result0))
          (step
            (let ((result1 "step 1"))
             (yield {{ "result": result1 }})
             result1))
          (step
            (resume {{ "result" := res }}
              res))))
       (module {name} g
        (defcap g () true)
        (defpact tester ()
          (step
            (let ((result0 "step 0"))
             (nested-{name}.tester)
             (yield {{ "result": result0 }})
             result0))
          (step
            (let ((result1 "step 1"))
             (continue (nested-{name}.tester))
             (yield {{ "result": result1 }})
             result1))
          (step
            (resume {{ "result" := res }}
              (enforce (= (continue (nested-{name}.tester)) "step 1") "failure")
              res))))"#
    )
  }

  fn valid_yield(name: &str, code: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, &format!(r#"({name}.tester "testing")"#), None);
    let resume_and_yield = cont(&k, false, &start, 1, "test3", None);
    let resume_only = cont(&k, false, &start, 2, "test4", None);
    let check = cont(&k, false, &start, 3, "test5", None);
    let rs = run_all(&[&module, &start, &resume_and_yield, &resume_only, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("testing->Step0"));
    assert_value(&rs, &resume_and_yield, &string("testing->Step0->Step1"));
    assert_value(&rs, &resume_only, &string("testing->Step0->Step1->Step2"));
    fails_with_code(&rs, &check, "EvalError");
  }

  fn no_yield(name: &str, code: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, &format!(r#"({name}.tester "testing")"#), None);
    let no_yield_step = cont(&k, false, &start, 1, "test3", None);
    let resume_err = cont(&k, false, &start, 2, "test3", None);
    let check = cont(&k, false, &start, 1, "test5", None);
    let rs = run_all(&[&module, &start, &no_yield_step, &resume_err, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("testing->Step0"));
    assert_value(&rs, &no_yield_step, &string("step 1 has no yield"));
    fails(&rs, &resume_err);
    fails_with_code(&rs, &check, "EvalError");
  }

  fn reset_yield(name: &str, code: &str) {
    let k = key();
    let module = exec_admin(&k, code, None);
    let start = exec_admin(&k, &format!("({name}.tester)"), None);
    let yield_same_key = cont(&k, false, &start, 1, "test3", None);
    let resume = cont(&k, false, &start, 2, "test4", None);
    let check = cont(&k, false, &start, 3, "test5", None);
    let rs = run_all(&[&module, &start, &yield_same_key, &resume, &check], None);
    succeeds(&rs, &module);
    assert_value(&rs, &start, &string("step 0"));
    assert_value(&rs, &yield_same_key, &string("step 1"));
    assert_value(&rs, &resume, &string("step 1"));
    fails_with_code(&rs, &check, "EvalError");
  }

  /// `mkFakeSPV`: proves `exec` for the proof `hi there` alone.
  struct FakeSpv {
    proof: &'static str,
    exec: Option<DefPactExec>,
  }

  impl SpvSupport for FakeSpv {
    fn verify(&self, _: &str, _: &Object) -> Result<Object, Text> {
      Err("SPV verification not supported".into())
    }

    fn verify_continuation(&self, proof: &str) -> Result<DefPactExec, Text> {
      match &self.exec {
        Some(exec) if proof == self.proof => Ok(exec.clone()),
        Some(_) => Err("Invalid proof".into()),
        None => Err("Cross-chain continuations not supported".into()),
      }
    }
  }

  const FAKE_PROOF: &str = "hi there";

  fn pact_cross_chain_yield(bless: &str) -> String {
    format!(
      r#"(module cross-chain-tester GOV
        (defcap GOV () true)
        (defschema schema-a a-result:string)
        {bless}
        (defpact cross-chain (name)
          (step
            (let*
              ((nameA (+ name "->A"))
               (r:object{{schema-a}} {{ "a-result": nameA }}))
              (yield r "")
              nameA))
          (step
            (resume {{ "a-result" := ar }}
                    (+ ar "->B")))
          ))"#
    )
  }

  const NESTED_PACT_CROSS_CHAIN_YIELD: &str = r#"(module nested-tester GOV
        (defcap GOV () true)
        (defschema schema-a a-result:string)
        (defpact cross-chain (name)
          (step
            (let*
              ((nameA (+ name "->A"))
               (r:object{schema-a} { "a-result": nameA }))
              (yield r "")
              nameA))
          (step
            (resume { "a-result" := ar }
                    (+ ar "->B")))
          ))
      (module cross-chain-tester GOV
        (defcap GOV () true)
        (defschema schema-a a-result:string)
        (defpact cross-chain (name)
          (step
            (let*
              ((nameA (+ name "->A"))
               (r:object{schema-a} { "a-result": nameA }))
              (nested-tester.cross-chain name)
              (yield r "")
              nameA))
          (step
            (resume { "a-result" := ar }
            (continue (nested-tester.cross-chain name))
                    (+ ar "->B")))
          ))"#;

  enum CrossChainOutcome {
    Resumes,
    DupeFails,
  }

  /// `testCrossChainYield`: step 0 on one server; step 1 on a fresh one,
  /// whose module is `step1_module`, from the state an SPV stub proves.
  fn cross_chain_yield(
    step0_module: &str,
    step1_module: &str,
    start_code: &str,
    name: &str,
    hash: &str,
    outcome: &CrossChainOutcome,
    spv_proves: bool,
  ) {
    let k = key();
    let module = exec_admin(&k, step0_module, Some("xchain"));
    let module1 = exec_admin(&k, step1_module, Some("xchain"));
    let start = exec_admin(&k, start_code, Some("xchain"));
    let chain0 = run_all(&[&module, &start], None);
    succeeds(&chain0, &module);
    let (v, events) = succeeds_with_events(&chain0, &start);
    assert_eq!(v.to_stable_json(), string(&format!("{name}->A")).to_stable_json());
    let args = vec![
      string(""),
      string("cross-chain-tester.cross-chain"),
      PactValue::List(vec![string(name)].into()),
    ];
    assert_events(&events, &[("X_YIELD", args.clone(), "pact", hash)]);
    let exec = result(&chain0, &start).continuation.clone().expect("a continuation");
    let source = exec.yield_.as_ref().and_then(|y| y.source_chain.clone());
    assert_eq!(source.as_deref(), Some(""));

    let spv = FakeSpv {
      proof: FAKE_PROOF,
      exec: spv_proves.then_some(exec),
    };
    let resume = cont(&k, false, &start, 1, "chain1Cont", Some(FAKE_PROOF));
    let dupe = cont(&k, false, &start, 1, "chain1ContDupe", Some(FAKE_PROOF));
    let chain1 = run_all(&[&module1, &resume, &dupe], Some(Rc::new(spv)));
    succeeds(&chain1, &module1);
    match outcome {
      CrossChainOutcome::Resumes => {
        let (v, events) = succeeds_with_events(&chain1, &resume);
        assert_eq!(v.to_stable_json(), string(&format!("{name}->A->B")).to_stable_json());
        assert_events(&events, &[("X_RESUME", args, "pact", hash)]);
        fails_with_code(&chain1, &dupe, "EvalError");
      },
      CrossChainOutcome::DupeFails => fails_with_code(&chain1, &dupe, "EvalError"),
    }
  }

  #[test]
  fn pact_yield() {
    valid_yield("testValidYield", &pact_with_yield("testValidYield"));
    no_yield("testNoYield", &pact_with_yield_err("testNoYield"));
    reset_yield("testResetYield", &pact_with_same_name_yield("testResetYield"));

    let start = r#"(cross-chain-tester.cross-chain "emily")"#;
    let hash = "kuBrddl82uCHbhV1ECaH7fMf00Pq9lc2mPShU4Us_Jg";
    let same = pact_cross_chain_yield("");
    // Succeeds with the same module.
    cross_chain_yield(&same, &same, start, "emily", hash, &CrossChainOutcome::Resumes, true);
    // Fails with a different module: the yield's provenance names another hash.
    let other = pact_cross_chain_yield(r#"(bless "_9xPxvYomOU0iEqXpcrChvoA-E9qoaE1TqU460xN1AA")"#);
    cross_chain_yield(&same, &other, start, "emily", hash, &CrossChainOutcome::DupeFails, true);
    // Succeeds with a module that blesses the first.
    let blessing = pact_cross_chain_yield(&format!(r#"(bless "{hash}")"#));
    cross_chain_yield(
      &same,
      &blessing,
      start,
      "emily",
      hash,
      &CrossChainOutcome::Resumes,
      true,
    );
    // Fails without SPV support.
    cross_chain_yield(
      &same,
      &blessing,
      start,
      "emily",
      hash,
      &CrossChainOutcome::DupeFails,
      false,
    );
  }

  #[test]
  fn nested_pact_yield() {
    valid_yield("testNestedValidYield", &nested_pact_with_yield("testNestedValidYield"));
    no_yield("testNestedNoYield", &nested_pact_with_yield_err("testNestedNoYield"));
    reset_yield(
      "testNestedResetYield",
      &nested_pact_with_same_name_yield("testNestedResetYield"),
    );
    cross_chain_yield(
      NESTED_PACT_CROSS_CHAIN_YIELD,
      NESTED_PACT_CROSS_CHAIN_YIELD,
      r#"(cross-chain-tester.cross-chain "jose")"#,
      "jose",
      "J7Ua1U7GmzmmoMpEz3mASyG5aYEPGT6zZAkDZn7bl9I",
      &CrossChainOutcome::Resumes,
      true,
    );
  }

  #[test]
  fn elide_modref_events() {
    let code = r"
      (interface iface
        (defun f:bool ()))
      (module evmodule G
        (defcap G () true)
        (implements iface)
        (defun f:bool () true)
        (defcap EVENT (mod:module{iface})
          @event true)
        (defun emit(mod:module{iface})
          (emit-event (EVENT mod))))
      (evmodule.emit evmodule)";
    let k = key();
    let cmd = exec_with(code, PactValue::Unit, &k, None, None);
    let rs = run_all(&[&cmd], None);
    let r = result(&rs, &cmd);
    let json = r.to_json();
    assert!(!json.contains("refInfo"), "{json}");
    // The reference's server fails the event (a module reference is not a
    // Pact value there), so the driver's check holds over no events at all.
    match &r.result {
      PactResult::Failure(e) => assert_eq!(
        e.message,
        "Expected a Pact value, but got a closure or table reference."
      ),
      PactResult::Success(v) => panic!("expected a failure, found {}", v.to_stable_json()),
    }
    assert!(r.events.is_empty());
  }

  #[test]
  fn verifiers() {
    let k = key();
    let verifier = Verifier {
      name: "TESTING-VERIFIER".to_owned(),
      proof: decimal("3"),
      clist: vec![SigCapability {
        name: QualifiedName {
          name: "TRANSFER".into(),
          module: ModuleName::new("coin", None),
        },
        args: vec![string("jeff"), decimal("10")],
      }],
    };
    let cmd = exec_with("(+ 1 2)", PactValue::Unit, &k, Some(vec![verifier]), Some("test1"));
    let rs = run_all(&[&cmd], None);
    succeeds(&rs, &cmd);
  }

  /// `mkApiReq`: a command from a request file of `cont-scripts`, and the
  /// request it came from.
  fn api_req(dir: &Path, name: &str) -> (ApiRequest, Command) {
    let path = dir.join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let req = ApiRequest::from_yaml(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    let cmd = req.signed_command(dir, Time::from_posix_micros(0)).unwrap();
    (req, cmd)
  }

  /// `twoPartyEscrow`: the setup commands, then `tests`; checks the setup and
  /// that every request in `conts` continues the escrow the setup started.
  fn two_party_escrow(dir: &Path, tests: &[&Command], conts: &[&ApiRequest]) -> Results {
    let setup: Vec<Command> = [
      "setup-01-system.yaml",
      "setup-02-accounts.yaml",
      "setup-03-test.yaml",
      "setup-04-create.yaml",
      "setup-05-reset.yaml",
      "setup-06-escrow.yaml",
      "setup-07-balance.yaml",
    ]
    .iter()
    .map(|n| api_req(dir, n).1)
    .collect();
    let mut all: Vec<&Command> = setup.iter().collect();
    all.extend_from_slice(tests);
    let rs = run_all(&all, None);
    assert_value(&rs, &setup[0], &string("system module loaded"));
    assert_value(&rs, &setup[1], &string("TableCreated"));
    assert_value(&rs, &setup[2], &string("test module loaded"));
    succeeds(&rs, &setup[3]);
    succeeds(&rs, &setup[4]);
    succeeds(&rs, &setup[5]);
    assert_value(&rs, &setup[6], &decimal("98.00"));
    for req in conts {
      assert_eq!(req.pact_tx_hash, Some(setup[5].hash), "{:?}", req.nonce);
    }
    rs
  }

  #[test]
  fn two_party_escrow_cases() {
    let Some(tests) = kda_pact_conformance::pact_tests("two_party_escrow_cases") else {
      return;
    };
    let dir = tests.join("cont-scripts");

    // The debtor cannot cancel before the timeout.
    let (req, cancel) = api_req(&dir, "fail-deb-cancel-01-rollback.yaml");
    let (_, balance) = api_req(&dir, "fail-deb-cancel-02-balance.yaml");
    let rs = two_party_escrow(&dir, &[&cancel, &balance], &[&req]);
    fails_with_code(&rs, &cancel, "TxFailure");
    assert_value(&rs, &balance, &decimal("98.00"));

    // After the timeout the debtor's cancel refunds the escrow.
    let (_, set_time) = api_req(&dir, "pass-deb-cancel-01-set-time.yaml");
    let (req, cancel) = api_req(&dir, "pass-deb-cancel-02-rollback.yaml");
    let (_, balance) = api_req(&dir, "pass-deb-cancel-03-balance.yaml");
    let rs = two_party_escrow(&dir, &[&set_time, &cancel, &balance], &[&req]);
    succeeds(&rs, &set_time);
    succeeds(&rs, &cancel);
    assert_value(&rs, &balance, &decimal("100.00"));

    // The creditor cancels at once.
    let (_, reset) = api_req(&dir, "pass-cred-cancel-01-reset.yaml");
    let (req, cancel) = api_req(&dir, "pass-cred-cancel-02-rollback.yaml");
    let (_, balance) = api_req(&dir, "pass-cred-cancel-03-balance.yaml");
    let rs = two_party_escrow(&dir, &[&reset, &cancel, &balance], &[&req]);
    succeeds(&rs, &reset);
    succeeds(&rs, &cancel);
    assert_value(&rs, &balance, &decimal("100.00"));

    // Neither party can finish alone.
    let (r1, cred) = api_req(&dir, "fail-cred-finish-01-cont.yaml");
    let (r2, deb) = api_req(&dir, "fail-deb-finish-01-cont.yaml");
    let rs = two_party_escrow(&dir, &[&cred, &deb], &[&r1, &r2]);
    fails_with_code(&rs, &cred, "TxFailure");
    fails_with_code(&rs, &deb, "TxFailure");

    // The price cannot be negotiated up.
    let (req, up) = api_req(&dir, "fail-both-price-up-01-cont.yaml");
    let rs = two_party_escrow(&dir, &[&up], &[&req]);
    fails_with_code(&rs, &up, "TxFailure");

    // Both finish together at a lower price.
    let (req, down) = api_req(&dir, "pass-both-price-down-01-cont.yaml");
    let (_, cred_balance) = api_req(&dir, "pass-both-price-down-02-cred-balance.yaml");
    let (_, deb_balance) = api_req(&dir, "pass-both-price-down-03-deb-balance.yaml");
    let rs = two_party_escrow(&dir, &[&down, &cred_balance, &deb_balance], &[&req]);
    assert_value(&rs, &down, &string("Escrow completed with 1.75 paid and 0.25 refunded"));
    assert_value(&rs, &cred_balance, &decimal("1.75"));
    assert_value(&rs, &deb_balance, &decimal("98.25"));

    // A bad capability on a signature fails the same finish.
    let (req, bad) = api_req(&dir, "fail-both-price-down-01-cont-badcaps.yaml");
    let rs = two_party_escrow(&dir, &[&bad], &[&req]);
    fails_with_code(&rs, &bad, "TxFailure");
  }

  #[test]
  fn managed_caps() {
    let Some(tests) = kda_pact_conformance::pact_tests("managed_caps") else {
      return;
    };
    let dir = tests.join("cont-scripts");
    let (_, system) = api_req(&dir, "setup-01-system.yaml");
    let (_, accounts) = api_req(&dir, "setup-02-accounts.yaml");
    let (_, create) = api_req(&dir, "setup-04-create.yaml");
    let (_, pay) = api_req(&dir, "managed-01-pay.yaml");
    let (_, pay_fails) = api_req(&dir, "managed-02-pay-fails.yaml");
    let rs = run_all(&[&system, &accounts, &create, &pay, &pay_fails], None);
    assert_value(&rs, &system, &string("system module loaded"));
    assert_value(&rs, &accounts, &string("TableCreated"));
    succeeds(&rs, &create);
    let (v, events) = succeeds_with_events(&rs, &pay);
    assert_eq!(v.to_stable_json(), string("Transfer succeeded").to_stable_json());
    assert_events(
      &events,
      &[(
        "PAY",
        vec![string("Alice"), string("Bob"), decimal("0.9")],
        "accounts",
        "xkYy5KYtEkV1WFZ791iCnZjRBx6um5FEe1aU-rPCOv8",
      )],
    );
    fails_with_code(&rs, &pay_fails, "TxFailure");
  }
}

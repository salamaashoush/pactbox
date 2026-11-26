//! Pact 5 semantics the verifier follows where Pact 4's analysis did not,
//! each with the verdict it must give and, for counterexamples, a replay
//! the VM confirms.

mod common;

use kda_pact_verify::{Replay, Verdict, VerifyReport};

fn report(code: &str) -> VerifyReport {
  let loaded = common::load(&[("test.pact", code)]).unwrap_or_else(|e| panic!("{e}"));
  common::verify(&loaded, "test")
}

/// The verdict of the check of `function` written at `line` (one-based).
fn verdict(r: &VerifyReport, function: &str, line: u32) -> Verdict {
  r.checks
    .iter()
    .find(|c| &*c.function == function && c.span.start.line + 1 == line)
    .map_or_else(
      || panic!("no check of {function} at line {line}:\n{}", r.render()),
      |c| c.verdict.clone(),
    )
}

fn confirmed() -> Verdict {
  Verdict::Falsified {
    replay: Replay::Confirmed,
  }
}

#[test]
fn object_columns_are_stored_field_by_field() {
  let r = report(
    r#"(module test 'ks
  (defschema inner a:integer b:string)
  (defschema row o:object{inner} n:integer)
  (deftable rows:{row})
  (defun put (k:string x:integer)
    @model [(property (= (at 'a (at 'o (read rows k 'after))) x))]
    (write rows k {"o": {"a": x, "b": "s"}, "n": 1}))
  (defun get-a:integer (k:string)
    @model [(property (>= result 0))]
    (at 'a (at 'o (read rows k)))))"#,
  );
  assert_eq!(verdict(&r, "put", 6), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "get-a", 9), confirmed(), "{}", r.render());
}

#[test]
fn message_data_takes_the_type_the_code_gives_it() {
  let r = report(
    r#"(module test 'ks
  (defun positive:integer ()
    @model [(property (> result 0))]
    (let ((x:integer (read-msg "x")))
      (enforce (> x 0) "positive")
      x))
  (defun any:integer ()
    @model [(property (> result 0))]
    (let ((x:integer (read-msg "x"))) x)))"#,
  );
  assert_eq!(verdict(&r, "positive", 3), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "any", 8), confirmed(), "{}", r.render());
}

#[test]
fn try_recovers_from_user_errors_only() {
  let r = report(
    r#"(module test 'ks
  (defun recovered:integer (x:integer)
    @model [(property (= result 1))]
    (try 1 (let ((y (enforce (> x 10) "big"))) 2)))
  (defun division:integer (x:integer)
    @model [(property (!= x 0))]
    (try 1 (/ 10 x))))"#,
  );
  assert_eq!(verdict(&r, "recovered", 3), confirmed(), "{}", r.render());
  // Division by zero is not a user error, so `try` does not recover and
  // the transaction fails: `x` is never zero when it succeeds.
  assert_eq!(verdict(&r, "division", 6), Verdict::Verified, "{}", r.render());
}

#[test]
fn managed_capabilities_must_be_installed_and_respect_their_manager() {
  let r = report(
    r#"(module test 'ks
  (defcap PAY:bool (who:string amount:decimal)
    @managed amount PAY-mgr
    true)
  (defun PAY-mgr:decimal (managed:decimal requested:decimal)
    (enforce (<= requested managed) "over")
    (- managed requested))
  (defun pay:string (who:string amount:decimal)
    @model [(property (> amount 0.0))]
    (with-capability (PAY who amount) "paid")))"#,
  );
  assert_eq!(verdict(&r, "pay", 9), confirmed(), "{}", r.render());
}

#[test]
fn let_annotations_are_checked_at_run_time() {
  let r = report(
    r#"(module test 'ks
  (defschema two a:integer b:integer)
  (defun narrow:integer (x:integer)
    @model [(property (> x 0))]
    (let ((o:object{two} {"a": x, "b": 1, "c": 2})) (at 'a o))))"#,
  );
  assert_eq!(verdict(&r, "narrow", 4), Verdict::Vacuous, "{}", r.render());
}

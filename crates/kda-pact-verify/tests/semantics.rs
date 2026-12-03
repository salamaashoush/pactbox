//! Pact 5 semantics the verifier follows where Pact 4's analysis did not,
//! each with the verdict it must give and, for counterexamples, a replay
//! the VM confirms.

mod common;

use std::sync::Arc;

use kda_pact_db::StoredModule;
use kda_pact_ir::{Models, ModuleData};
use kda_pact_value::{ModuleHash, ModuleName, Text};
use kda_pact_verify::{ModuleSource, Replay, SolverConfig, SolverKind, Verdict, VerifyOptions, VerifyReport};

/// The loaded modules as storage gives them back: without their models.
struct Stored<'a>(&'a common::Loaded);

impl ModuleSource for Stored<'_> {
  fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
    let s = self.0.stored(name)?;
    let module = match &s.module {
      ModuleData::Module(m) => {
        let mut m = (**m).clone();
        m.models = Models::default();
        ModuleData::Module(Arc::new(m))
      },
      ModuleData::Interface(i) => {
        let mut i = (**i).clone();
        i.models = Models::default();
        ModuleData::Interface(Arc::new(i))
      },
    };
    Some(Arc::new(StoredModule {
      module,
      deps: s.deps.clone(),
    }))
  }

  fn names(&self) -> Vec<ModuleName> {
    self.0.names()
  }

  fn source(&self, name: &ModuleName, hash: &ModuleHash) -> Option<Text> {
    self.0.source(name, hash)
  }
}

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

const NO_LAMBDAS: &str =
  "cvc5 has no lambdas, which this function's lists of unknown length or table keys are encoded with";

/// The verdict of a check whose encoding needs lambdas (sequence map and
/// fold, key sets): cvc5, which has none, must say it cannot decide.
fn with_lambdas(v: Verdict) -> Verdict {
  if common::options().solver.kind == SolverKind::Cvc5 {
    Verdict::Unknown(NO_LAMBDAS.to_owned())
  } else {
    v
  }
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

#[test]
fn stored_modules_take_their_models_from_their_source() {
  let code = r#"(define-keyset 'other (read-keyset "keyset"))
  (module test 'ks
  (defschema row n:integer)
  (deftable rows:{row})
  (defun put (k:string x:integer)
    @model [(property (> x 0))]
    (enforce (> x 0) "positive")
    (write rows k {"n": x}))
  (defun get:integer (k:string)
    @model [(property (>= result 0))]
    (at 'n (read rows k))))"#;
  let loaded = common::load(&[("test.pact", code)]).unwrap_or_else(|e| panic!("{e}"));
  let direct = common::verify(&loaded, "test");
  let stored = kda_pact_verify::verify_module(&common::module("test"), &Stored(&loaded), &common::options());
  assert_eq!(stored.checks.len(), 2, "{}", stored.render());
  assert_eq!(verdict(&stored, "put", 6), Verdict::Verified, "{}", stored.render());
  assert_eq!(verdict(&stored, "get", 10), confirmed(), "{}", stored.render());
  assert_eq!(direct.render(), stored.render());
}

#[test]
fn natives_the_encoding_abstracts_take_the_vms_values() {
  let r = report(
    r#"(module test 'ks
  (defun square:integer (x:integer)
    @model [(property (>= result 0))]
    (^ x 2))
  (defun power:integer (x:integer y:integer)
    @model [(property (>= result 0))]
    (enforce (<= y 1) "small")
    (^ x y))
  (defun masked:integer (x:integer)
    @model [(property (!= result 0))]
    (& x 6))
  (defun rounded:decimal (x:decimal p:integer)
    @model [(property (= result x))]
    (round x p))
  (defun grows:decimal (x:decimal)
    @model [(property (> result -1.0))]
    (exp x)))"#,
  );
  assert_eq!(verdict(&r, "square", 3), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "power", 6), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "masked", 10), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "rounded", 13), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "grows", 16), Verdict::Verified, "{}", r.render());
}

#[test]
fn guards_take_the_principals_replay_can_build() {
  let r = report(
    r#"(module test 'ks
  (defun account:string (g:guard a:string)
    @model [(property (!= (take 2 a) "w:"))]
    (enforce (validate-principal g a) "not the guard's principal")
    a))"#,
  );
  assert_eq!(verdict(&r, "account", 3), confirmed(), "{}", r.render());
}

#[test]
fn signatures_count_only_where_their_capabilities_are_in_scope() {
  let r = report(
    r"(module test 'ks
  (defcap OUTER () true)
  (defun scoped:bool (g:guard)
    @model [(property (= result false))]
    (let ((inside (with-capability (OUTER) (try false (enforce-guard g)))))
      (let ((outside (try false (enforce-guard g))))
        (and inside (not outside)))))
  (defun monotone:bool ()
    @model [(property (= result false))]
    (let ((outside (try false (enforce-keyset 'ks))))
      (let ((inside (with-capability (OUTER) (try false (enforce-keyset 'ks)))))
        (and outside (not inside))))))",
  );
  // A signature scoped to OUTER passes inside it and nowhere else.
  assert_eq!(verdict(&r, "scoped", 4), confirmed(), "{}", r.render());
  // A keyset passing with no capability in force passes with more.
  assert_eq!(verdict(&r, "monotone", 9), Verdict::Verified, "{}", r.render());
}

#[test]
fn a_steps_model_is_checked_on_its_own_transaction() {
  let r = report(
    r#"(module test 'ks
  (defschema row n:integer)
  (deftable rows:{row})
  (defpact two (k:string x:integer)
    (step
      (enforce (> x 0) "positive")
      @model [(property (> x 0))])
    (step
      (write rows k {"n": x})
      @model [(property (> x 0)) (property (= (column-delta rows 'n) x))])))"#,
  );
  assert_eq!(verdict(&r, "two", 7), Verdict::Verified, "{}", r.render());
  // The step runs only once the first has succeeded.
  let at = |col: u32| {
    r.checks
      .iter()
      .find(|c| c.span.start.line + 1 == 10 && c.span.start.col == col)
      .map(|c| c.verdict.clone())
  };
  assert_eq!(at(24), Some(Verdict::Verified), "{}", r.render());
  // Another transaction may have written the row between the steps.
  assert_eq!(at(43), Some(confirmed()), "{}", r.render());
}

#[test]
fn lists_of_unknown_length_are_mapped_and_folded_exactly() {
  let r = report(
    r#"(module test 'ks
  (defun total:integer (xs:[integer])
    @model [(property (>= result 0))]
    (fold (+) 0 xs))
  (defun positives:integer (xs:[integer])
    @model [(property (= result 0))]
    (length (filter (< 0) xs)))
  (defun halves:integer (xs:[integer])
    @model [(property (= result 0))]
    (length (map (lambda (x) (enforce (> x 0) "positive")) xs))))"#,
  );
  assert_eq!(verdict(&r, "total", 3), with_lambdas(confirmed()), "{}", r.render());
  assert_eq!(verdict(&r, "positives", 6), with_lambdas(confirmed()), "{}", r.render());
  assert_eq!(verdict(&r, "halves", 9), with_lambdas(confirmed()), "{}", r.render());
}

#[test]
fn lists_of_objects_are_lists_of_records() {
  let r = report(
    r#"(module test 'ks
  (defschema option days:integer rate:decimal)
  (defschema sale options:[object{option}] total:decimal)
  (deftable sales:{sale})
  (defun check-option:integer (o:object{option})
    (enforce (> (at 'days o) 0) "positive days")
    (at 'days o))
  (defun create:string (k:string options:[object{option}])
    @model [(property (> (length options) 0))]
    (enforce (> (length options) 0) "an option")
    (map (check-option) options)
    (write sales k {"options": options, "total": 0.0}))
  (defun first-days:integer (k:string)
    @model [(property (> result 0))]
    (at 'days (at 0 (at 'options (read sales k))))))"#,
  );
  assert_eq!(
    verdict(&r, "create", 9),
    with_lambdas(Verdict::Verified),
    "{}",
    r.render()
  );
  // Another writer may have stored a list whose first option has no days.
  assert_eq!(verdict(&r, "first-days", 14), confirmed(), "{}", r.render());
}

#[test]
fn keys_and_select_list_the_rows_that_exist() {
  let r = report(
    r#"(module test 'ks
  (defschema item owner:string n:integer)
  (deftable items:{item})
  (defun all-items:[object{item}] ()
    (map (read items) (keys items)))
  (defun count-of:integer (who:string)
    @model [(property (= result 0))]
    (length (select items (where 'owner (= who)))))
  (defun none-negative:bool ()
    @model [(property (= result true))]
    (enforce (= [] (filter (lambda (o) (< (at 'n o) 0)) (all-items))) "negative")
    true)
  (defun listed:integer ()
    @model [(property (= result 0))]
    (length (keys items))))"#,
  );
  assert_eq!(verdict(&r, "count-of", 7), with_lambdas(confirmed()), "{}", r.render());
  assert_eq!(
    verdict(&r, "none-negative", 10),
    with_lambdas(Verdict::Verified),
    "{}",
    r.render()
  );
  assert_eq!(verdict(&r, "listed", 14), with_lambdas(confirmed()), "{}", r.render());
}

#[test]
fn calls_through_module_references_reach_every_implementation() {
  let loaded = common::load(&[(
    "test.pact",
    r#"(interface priced
  (defun price:decimal (item:string)))
(module shop 'ks
  (implements priced)
  (defun price:decimal (item:string) 1.0))
(module test 'ks
  (defschema row total:decimal)
  (deftable totals:{row})
  (defun buy:decimal (seller:module{priced} item:string)
    @model [(property (>= result 0.0))]
    (seller::price item))
  (defun record:string (seller:module{priced} k:string)
    @model [(property (= (column-delta totals 'total) 0.0))]
    (with-read totals k { "total" := t }
      (seller::price "x")
      (update totals k { "total": t }))))"#,
  )])
  .unwrap_or_else(|e| panic!("{e}"));
  let r = common::verify(&loaded, "test");
  // A module no one has loaded may return any price; none can change this
  // module's table while it runs.
  assert!(
    matches!(verdict(&r, "buy", 10), Verdict::Falsified { .. }),
    "{}",
    r.render()
  );
  assert_eq!(verdict(&r, "record", 13), Verdict::Verified, "{}", r.render());
}

#[test]
fn cvc5_leaves_lambda_encodings_undecided() {
  if std::process::Command::new("cvc5").arg("--version").output().is_err() {
    eprintln!("cvc5 is not on PATH; skipped");
    return;
  }
  let loaded = common::load(&[(
    "test.pact",
    r"(module test 'ks
  (defun total:integer (xs:[integer])
    @model [(property (>= result 0))]
    (fold (+) 0 xs))
  (defun first:integer (xs:[integer])
    @model [(property (>= (length xs) 0))]
    (length xs)))",
  )])
  .unwrap_or_else(|e| panic!("{e}"));
  let options = VerifyOptions {
    solver: SolverConfig::cvc5(),
    ..VerifyOptions::default()
  };
  let r = kda_pact_verify::verify_module(&common::module("test"), &loaded, &options);
  assert_eq!(
    verdict(&r, "total", 3),
    Verdict::Unknown(NO_LAMBDAS.to_owned()),
    "{}",
    r.render()
  );
  assert_eq!(verdict(&r, "first", 6), Verdict::Verified, "{}", r.render());
}

#[test]
fn time_formats_and_lists_of_unknown_length_are_rendered_by_the_vm() {
  let r = report(
    r#"(module test 'ks
  (defun stamp:string (when:time)
    @model [(property (= result "x"))]
    (format-time "%Y-%m-%d" when))
  (defun shown:string (xs:[integer])
    @model [(property (= result "x"))]
    (format "{}" xs))
  (defun digests:[string] (rows:[[string]])
    @model [(property (= (length rows) 0))]
    (map (lambda (row) (hash row)) rows)))"#,
  );
  assert_eq!(verdict(&r, "stamp", 3), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "shown", 6), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "digests", 9), with_lambdas(confirmed()), "{}", r.render());
}

#[test]
fn folds_with_accumulator_dependent_failures_and_effects_verify_soundly() {
  let r = report(
    r#"(module test 'ks
  (defschema acct
    @model [(invariant (>= balance 0))]
    balance:integer)
  (deftable accts:{acct})

  (defun bounded-sum:integer (xs:[integer])
    @model [(property (< result 50))]
    (fold (lambda (acc:integer x:integer)
            (enforce (<= (+ acc x) 100) "overflow")
            (+ acc x))
          0 xs))

  (defun check-guards:bool (gs:[guard])
    @model [(property (= result true))]
    (map (lambda (g:guard) (enforce-guard g)) gs)
    true)

  (defun batch-write-bad:[string] (ks:[string] amt:integer)
    (map (lambda (k:string) (write accts k { "balance": amt })) ks))

  (defun batch-write-good:[string] (ks:[string] amt:integer)
    (enforce (>= amt 0) "non-negative")
    (map (lambda (k:string) (write accts k { "balance": amt })) ks)))"#,
  );
  // Accumulator-dependent failure: falsified when xs sums to >= 50 and <= 100.
  assert_eq!(
    verdict(&r, "bounded-sum", 8),
    with_lambdas(confirmed()),
    "{}",
    r.render()
  );
  // Guard enforcement inside map over unknown-length list succeeds cleanly.
  assert_eq!(
    verdict(&r, "check-guards", 15),
    with_lambdas(Verdict::Verified),
    "{}",
    r.render()
  );
  // Batch write without non-negative guard violates schema invariant (amt < 0).
  let bad_inv = r
    .checks
    .iter()
    .find(|c| &*c.function == "batch-write-bad")
    .map(|c| c.verdict.clone());
  assert_eq!(bad_inv, Some(with_lambdas(confirmed())), "{}", r.render());
  // Batch write with (enforce (>= amt 0)) preserves schema invariant across any list!
  let good_inv = r
    .checks
    .iter()
    .find(|c| &*c.function == "batch-write-good")
    .map(|c| c.verdict.clone());
  assert_eq!(good_inv, Some(with_lambdas(Verdict::Verified)), "{}", r.render());
}

#[test]
fn target_directives_alone_do_not_trigger_verification() {
  let code = r"(module test 'ks
  @model [
    (targets ['kadena 'midnight])
    (private-table notes {'adt: 'historic-merkle-tree, 'depth: 20})
  ]
  (defschema note
    @model [(field-bits 254)]
    amount:integer)
  (deftable notes:{note})
  (defun transfer:bool (x:integer y:integer)
    @model [(private x) (public y) (zk) (witness w) (circuit-bound 64)]
    (> (+ x y) 0))
  (defpact settle (result:integer)
    @model [(private result)]
    (step
      result
      @model [(target 'midnight)])))";
  let loaded = common::load(&[("test.pact", code)]).unwrap_or_else(|e| panic!("{e}"));
  assert!(!kda_pact_verify::has_models(&loaded, &common::module("test")));
  let r = common::verify(&loaded, "test");
  assert!(r.lines.is_empty(), "{}", r.render());
  assert!(r.checks.is_empty(), "{}", r.render());

  let comma_code = r"(module test 'ks
  @model [(targets ['kadena 'midnight]), (zk-system 'plonk)]
  (defun id:integer (x:integer) x))";
  let comma_loaded = common::load(&[("test.pact", comma_code)]).unwrap_or_else(|e| panic!("{e}"));
  assert!(!kda_pact_verify::has_models(&comma_loaded, &common::module("test")));
  let comma_r = common::verify(&comma_loaded, "test");
  assert!(comma_r.lines.is_empty(), "{}", comma_r.render());
  assert!(comma_r.checks.is_empty(), "{}", comma_r.render());
}

#[test]
fn target_directives_combine_with_smt_properties_and_reject_unknown_forms() {
  let combined = r#"(module test 'ks
  @model [
    (targets ['kadena 'midnight])
    (private-table notes {'adt: 'historic-merkle-tree, 'depth: 20})
  ]
  (defschema note
    @model [(field-bits 254) (invariant (>= amount 0))]
    amount:integer)
  (deftable notes:{note})
  (defun ok:bool (x:integer)
    @model [(private x) (property (= result true))]
    true)
  (defpact settle (x:integer)
    @model [(witness result) (property (> x 0))]
    (step
      (let ((ok (enforce (> x 0) "positive")))
        x))))"#;
  let loaded = common::load(&[("test.pact", combined)]).unwrap_or_else(|e| panic!("{e}"));
  assert!(kda_pact_verify::has_models(&loaded, &common::module("test")));
  let r = common::verify(&loaded, "test");
  assert!(r.lines.is_empty(), "{}", r.render());
  assert_eq!(verdict(&r, "ok", 11), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "settle", 14), Verdict::Verified, "{}", r.render());

  for bogus in [
    r"(module test 'ks
  @model [(targets ['kadena]) (bogus-prop x)]
  (defun ok:bool () true))",
    r"(module test 'ks
  (defun ok:bool (x:integer)
    @model [(private x) (bogus-prop x)]
    true))",
    r"(module test 'ks
  (defschema note
    @model [(field-bits 254) (bogus-prop amount)]
    amount:integer)
  (deftable notes:{note})
  (defun ok:bool () true))",
  ] {
    let loaded = common::load(&[("test.pact", bogus)]).unwrap_or_else(|e| panic!("{e}"));
    assert!(kda_pact_verify::has_models(&loaded, &common::module("test")));
    let r = common::verify(&loaded, "test");
    assert!(
      r.lines.iter().any(|l| l.text.contains("could not parse")),
      "expected parse error for:\n{bogus}\ngot:\n{}",
      r.render()
    );
  }

  let bad_pact = r"(module test 'ks
  (defpact bad (x:integer)
    @model [(witness result) (property (= result 1))]
    (step x)))";
  let bad_pact_loaded = common::load(&[("test.pact", bad_pact)]).unwrap_or_else(|e| panic!("{e}"));
  let bad_pact_r = common::verify(&bad_pact_loaded, "test");
  assert!(
    bad_pact_r
      .lines
      .iter()
      .any(|l| l.text.contains("Invalid usage of `result` within a defpact model")),
    "{}",
    bad_pact_r.render()
  );
}

#[test]
fn hash_poseidon_and_hackachain_return_integer_symbolically() {
  let r = report(
    r"(module test 'ks
  (defun commit:integer (x:integer y:integer)
    @model [(property (>= result 0))]
    (hash-poseidon x y))
  (defun commit-nonzero:integer (x:integer y:integer)
    @model [(property (= result 0))]
    (hash-poseidon x y))
  (defun commit-legacy:integer (x:integer y:integer)
    @model [(property (>= result 0))]
    (poseidon-hash-hack-a-chain x y))
  (defun commit-list:integer (x:integer y:integer)
    @model [(property (>= result 0))]
    (let ((f hash-poseidon))
      (f [x y])))
  (defun commit-const:integer ()
    @model [(property (> result 0))]
    (hash-poseidon 1 2)))",
  );
  assert_eq!(verdict(&r, "commit", 3), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "commit-nonzero", 6), confirmed(), "{}", r.render());
  assert_eq!(verdict(&r, "commit-legacy", 9), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "commit-list", 12), Verdict::Verified, "{}", r.render());
  assert_eq!(verdict(&r, "commit-const", 16), Verdict::Verified, "{}", r.render());
}

#[test]
fn recursive_defuns_and_lambdas_terminate_with_unroll_diagnostic() {
  use std::cell::RefCell;

  use kda_pact_db::{MemoryDb, WriteSemantics};
  use kda_pact_ir::{Locations, SourceName};
  use kda_pact_syntax::Entry;
  use kda_pact_value::{Field, Guard, Hash, KeySet, KeySetPredicate, Object, PactValue};
  use kda_pact_vm::{Machine, TxEnv};

  struct RecursiveLoaded(RefCell<Machine>);

  impl ModuleSource for RecursiveLoaded {
    fn stored(&self, name: &ModuleName) -> Option<Arc<StoredModule>> {
      self
        .0
        .borrow_mut()
        .db_mut()
        .read_module(name)
        .ok()
        .flatten()
        .map(|(m, _)| m)
    }

    fn names(&self) -> Vec<ModuleName> {
      self.0.borrow_mut().db_mut().module_names().unwrap_or_default()
    }

    fn source(&self, name: &ModuleName, hash: &ModuleHash) -> Option<Text> {
      self
        .0
        .borrow_mut()
        .db_mut()
        .read_module_source(name, hash)
        .ok()
        .flatten()
    }
  }

  let db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
  let mut env = TxEnv::new(Hash(Arc::from(&[][..])));
  env.allow_recursion = true;
  let admin = PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
    keys: std::iter::once(Text::from("admin")).collect(),
    predicate: KeySetPredicate::KeysAll,
  })));
  env.data = PactValue::Object(Arc::new(Object::from_fields([(Field(Text::from("keyset")), admin)])));
  env.signers.insert(Text::from("admin"), Vec::new());
  let mut machine = Machine::new(Box::new(db), env);
  machine
    .run_source(
      &SourceName::default(),
      "(define-keyset 'ks (read-keyset \"keyset\"))",
      Entry::Repl,
    )
    .unwrap_or_else(|e| panic!("keyset setup failed: {e}"));

  let code = r"(module test 'ks
  (defun fact:integer (n:integer)
    @model [(property (>= result 1))]
    (if (<= n 1) 1 (* n (fact (- n 1)))))
  (defun fib:integer (n:integer)
    @model [(property (>= result 0))]
    (if (<= n 1) n (+ (fib (- n 1)) (fib (- n 2)))))
  (defun is-even:bool (n:integer)
    @model [(property (= result true))]
    (if (= n 0) true (is-odd (- n 1))))
  (defun is-odd:bool (n:integer)
    (if (= n 0) false (is-even (- n 1))))
  (defun omega:integer ()
    @model [(property (= result 0))]
    ((lambda (f) (f f)) (lambda (f) (f f)))))";

  machine
    .run_source(&SourceName::new("rec.pact"), code, Entry::Repl)
    .unwrap_or_else(|e| panic!("recursive module load failed: {e}"));

  let loaded = RecursiveLoaded(RefCell::new(machine));
  let r = kda_pact_verify::verify_module(&common::module("test"), &loaded, &common::options());

  for (func, line) in [("fact", 3), ("fib", 6), ("is-even", 9), ("omega", 14)] {
    match verdict(&r, func, line) {
      Verdict::Unsupported(msg) => {
        assert!(
          msg.contains("recursive") || msg.contains("unrolling") || msg.contains("depth"),
          "expected recursion/unroll diagnostic for {func}, got: {msg}"
        );
      },
      other => panic!(
        "expected Verdict::Unsupported for {func}, got {other:?}\n{}",
        r.render()
      ),
    }
  }
}

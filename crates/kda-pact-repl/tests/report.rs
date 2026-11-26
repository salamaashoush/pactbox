//! The result model a run builds: suites and tests in source order, what
//! an error keeps from running, failure details, the event stream, a
//! fail-fast stop, and `expect-emitted`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use kda_pact_repl::files::Memory;
use kda_pact_repl::report::{Difference, Event, FileResult, Status, SuiteKind};
use kda_pact_repl::select::{UnitKind, list_tests, matching};
use kda_pact_repl::test_runner::{Observer, Selection, run_script};
use kda_pact_repl::{Capture, Repl, ReplConfig, TestOutcome};

const LIB: &str = r#"(module coin g
  (defcap g () true)
  (defcap TRANSFER (from:string to:string amount:decimal) @event true)
  (defun pay (from:string to:string amount:decimal)
    (with-capability (TRANSFER from to amount) { "from": from, "amounts": [1 2 amount] })))
"#;

fn files(scripts: &[(&str, &str)]) -> ReplConfig {
  let memory = Memory::default();
  memory.insert("lib.pact", LIB);
  for (path, text) in scripts {
    memory.insert(*path, *text);
  }
  ReplConfig {
    files: Arc::new(memory),
    ..ReplConfig::default()
  }
}

fn zero() -> Rc<dyn Fn() -> Duration> {
  Rc::new(|| Duration::ZERO)
}

fn run(script: &str) -> FileResult {
  run_script(
    Path::new("t.repl"),
    files(&[("t.repl", script)]),
    &Selection::All,
    Observer::quiet(zero()),
  )
}

/// A suite's kind, name and status, with each test's label and status.
type Shape = (SuiteKind, Option<String>, Status, Vec<(String, Status)>);

fn shape(r: &FileResult) -> Vec<Shape> {
  r.suites
    .iter()
    .map(|s| {
      (
        s.info.kind,
        s.info.name.clone(),
        s.status,
        s.tests
          .iter()
          .map(|t| (t.info.name.clone().unwrap_or_default(), t.status))
          .collect(),
      )
    })
    .collect()
}

const SCRIPT: &str = r#"(expect "first" 1 1)
(env-data {})
(expect "second" 1 2)
(begin-tx "setup")
(load "lib.pact")
(commit-tx)
(begin-tx "pays")
(expect "alice" { "from": "alice", "amounts": [1 2 1.0] } (coin.pay "alice" "bob" 1.0))
(commit-tx)
(begin-tx "broken")
(expect "before" 1 1)
(enforce false "setup failed")
(expect "never" 1 1)
(commit-tx)
(expect "after" 1 1)
"#;

#[test]
fn suites_hold_their_tests_and_an_error_skips_the_rest() {
  let r = run(SCRIPT);
  let s = |n: &str, st| (n.to_owned(), st);
  assert_eq!(
    shape(&r),
    [
      (
        SuiteKind::Script,
        None,
        Status::Failed,
        vec![s("first", Status::Passed), s("second", Status::Failed)]
      ),
      (SuiteKind::Transaction, Some("setup".into()), Status::Passed, vec![]),
      (
        SuiteKind::Transaction,
        Some("pays".into()),
        Status::Passed,
        vec![s("alice", Status::Passed)]
      ),
      (
        SuiteKind::Transaction,
        Some("broken".into()),
        Status::Error,
        vec![s("before", Status::Passed), s("never", Status::Skipped)]
      ),
      (
        SuiteKind::Script,
        None,
        Status::Skipped,
        vec![s("after", Status::Skipped)]
      ),
    ]
  );
  assert_eq!(r.status, Status::Error);
  let error = r.suites[3].error.as_ref().unwrap();
  assert!(
    error.message.starts_with("t.repl:12:0: setup failed"),
    "{}",
    error.message
  );
  assert_eq!(r.error.as_ref(), Some(error));
  assert_eq!(r.suites[2].tests[0].info.path.as_deref(), Some("pays -> alice"));
  assert_eq!(r.loaded, ["lib.pact", "t.repl"]);
}

#[test]
fn a_failure_carries_both_values_and_where_they_differ() {
  let r = run("(expect \"obj\" { \"a\": [1 2], \"b\": 1 } { \"a\": [1 3], \"c\": 2 })\n");
  let f = r.suites[0].tests[0].failure.as_ref().unwrap();
  assert_eq!(f.detail.expected.as_deref(), Some("{\"a\": [1 2],\"b\": 1}"));
  assert_eq!(f.detail.actual.as_deref(), Some("{\"a\": [1 3],\"c\": 2}"));
  let d = |p: &str, e: Option<&str>, a: Option<&str>| Difference {
    path: p.into(),
    expected: e.map(Into::into),
    actual: a.map(Into::into),
  };
  assert_eq!(
    f.detail.differences,
    [
      d(".a[1]", Some("2"), Some("3")),
      d(".b", Some("1"), None),
      d(".c", None, Some("2"))
    ]
  );
  assert_eq!(
    f.message,
    "FAILURE: obj expected: {\"a\": [1 2],\"b\": 1}, received: {\"a\": [1 3],\"c\": 2}"
  );

  let caught = run("(defun f () (enforce false \"deep\"))\n(expect \"caught\" 1 (f))\n");
  let f = caught.suites[0].tests[0].failure.as_ref().unwrap();
  assert_eq!(f.detail.error.as_deref(), Some("deep"));
  assert_eq!(f.detail.frames.len(), 1, "{:?}", f.detail.frames);
}

#[test]
fn results_a_loaded_script_records_are_tests_of_the_form_that_loaded_it() {
  let config = files(&[
    (
      "t.repl",
      "(begin-tx \"outer\")\n(load \"inner.repl\")\n(commit-tx)\n(load \"inner.repl\")\n",
    ),
    ("inner.repl", "(expect \"inner one\" 1 1)\n(expect \"inner two\" 1 2)\n"),
  ]);
  let r = run_script(Path::new("t.repl"), config, &Selection::All, Observer::quiet(zero()));
  let s = |n: &str, st| (n.to_owned(), st);
  assert_eq!(
    shape(&r),
    [
      (
        SuiteKind::Transaction,
        Some("outer".into()),
        Status::Failed,
        vec![s("inner one", Status::Passed), s("inner two", Status::Failed)]
      ),
      (
        SuiteKind::Script,
        None,
        Status::Failed,
        vec![s("inner one", Status::Passed), s("inner two", Status::Failed)]
      ),
    ]
  );
  let t = &r.suites[0].tests[1];
  assert_eq!(
    (t.info.span.source.as_str(), t.info.path.as_deref()),
    ("inner.repl", None)
  );
  assert_eq!(r.results.len(), 4);
}

#[test]
fn events_announce_each_step_in_order() {
  let seen = Rc::new(RefCell::new(Vec::new()));
  let log = seen.clone();
  let observer = Observer {
    on_event: Box::new(move |e| {
      log.borrow_mut().push(match e {
        Event::FileStarted { file } => format!("file {file}"),
        Event::SuiteStarted { suite, .. } => format!("suite {:?}", suite.name),
        Event::TestStarted { test, .. } => format!("test {:?}", test.name),
        Event::TestFinished { test, .. } => format!("done {:?} {:?}", test.info.name, test.status),
        Event::SuiteFinished { suite, .. } => format!("suite done {:?} {:?}", suite.info.name, suite.status),
        Event::FileFinished { file } => format!("file done {:?}", file.status),
      });
    }),
    ..Observer::quiet(zero())
  };
  let script = "(expect \"a\" 1 1)\n(begin-tx \"tx\")\n(expect \"b\" 1 2)\n(enforce false \"x\")\n(expect \"c\" 1 1)\n(commit-tx)\n";
  let r = run_script(
    Path::new("t.repl"),
    files(&[("t.repl", script)]),
    &Selection::All,
    observer,
  );
  assert_eq!(r.status, Status::Error);
  assert_eq!(
    *seen.borrow(),
    [
      "file t.repl",
      "suite None",
      "test Some(\"a\")",
      "done Some(\"a\") Passed",
      "suite done None Passed",
      "suite Some(\"tx\")",
      "test Some(\"b\")",
      "done Some(\"b\") Failed",
      "done Some(\"c\") Skipped",
      "suite done Some(\"tx\") Error",
      "file done Error",
    ]
  );
}

#[test]
fn fail_fast_stops_before_the_next_form() {
  let observer = Observer {
    fail_fast: true,
    ..Observer::quiet(zero())
  };
  let script = "(expect \"a\" 1 2)\n(expect \"b\" 1 1)\n(begin-tx \"tx\")\n(expect \"c\" 1 1)\n(commit-tx)\n";
  let r = run_script(
    Path::new("t.repl"),
    files(&[("t.repl", script)]),
    &Selection::All,
    observer,
  );
  assert!(r.error.is_none());
  assert_eq!(r.status, Status::Failed);
  let statuses: Vec<Status> = r.tests().map(|t| t.status).collect();
  assert_eq!(statuses, [Status::Failed, Status::Skipped, Status::Skipped]);
  assert_eq!(r.suites[1].status, Status::Skipped);
}

#[test]
fn metered_sessions_give_each_test_and_suite_its_gas() {
  let config = ReplConfig {
    gas_limit: Some(u64::MAX),
    gas_model: kda_pact_vm::GasModel::Table,
    ..files(&[(
      "t.repl",
      "(begin-tx \"tx\")\n(expect \"sum\" 6 (fold (+) 0 [1 2 3]))\n(commit-tx)\n",
    )])
  };
  let r = run_script(Path::new("t.repl"), config, &Selection::All, Observer::quiet(zero()));
  let test = r.suites[0].tests[0].milligas.unwrap();
  assert!(test > 0);
  assert!(r.suites[0].milligas.unwrap() >= test);
  assert_eq!(run(SCRIPT).suites[0].tests[0].milligas, None);
}

#[test]
fn a_filter_selects_by_path_and_a_transaction_brings_its_tests() {
  let units = list_tests("t.repl", SCRIPT);
  let paths = |p: &str| -> Vec<String> { matching(&units, p).into_iter().filter_map(|u| u.path).collect() };
  assert_eq!(paths("pays"), ["pays", "pays -> alice"]);
  assert_eq!(paths("ever"), ["broken -> never"]);
  let r = run_script(
    Path::new("t.repl"),
    files(&[("t.repl", SCRIPT)]),
    &Selection::Units(matching(&units, "secon")),
    Observer::quiet(zero()),
  );
  let s = |n: &str, st| (n.to_owned(), st);
  assert_eq!(
    shape(&r),
    [(
      SuiteKind::Script,
      None,
      Status::Failed,
      vec![s("second", Status::Failed)]
    )]
  );
}

const EVENTS: &str = r#"(load "lib.pact")
(coin.pay "alice" "bob" 1.0)
(coin.pay "bob" "carol" 2.0)
(expect-emitted "qualified" "coin.TRANSFER")
(expect-emitted "bare, with params" "TRANSFER" ["bob" "carol" 2.0])
(expect-emitted "params differ" "coin.TRANSFER" ["bob" "carol" 3.0])
(expect-emitted "no such event" "coin.MINT")
(expect-emitted "wrong module" "other.TRANSFER")
(expect "events stay" 2 (length (env-events false)))
"#;

#[test]
fn expect_emitted_finds_events_by_name_and_params() {
  let r = run(EVENTS);
  let got: Vec<(String, Status)> = r.tests().map(|t| (t.info.name.clone().unwrap(), t.status)).collect();
  let s = |n: &str, st| (n.to_owned(), st);
  assert_eq!(
    got,
    [
      s("qualified", Status::Passed),
      s("bare, with params", Status::Passed),
      s("params differ", Status::Failed),
      s("no such event", Status::Failed),
      s("wrong module", Status::Failed),
      s("events stay", Status::Passed),
    ]
  );
  let tests: Vec<_> = r.tests().collect();
  let differ = tests[2].failure.as_ref().unwrap();
  assert_eq!(
    differ.message,
    "FAILURE: params differ: expected event coin.TRANSFER [\"bob\" \"carol\" 3.0], emitted: [coin.TRANSFER [\"alice\" \"bob\" 1.0], coin.TRANSFER [\"bob\" \"carol\" 2.0]]"
  );
  assert!(differ.detail.differences.is_empty(), "two candidates, no single diff");
  assert_eq!(tests[0].info.kind, UnitKind::ExpectEmitted);
  assert_eq!(tests[0].results[0].native, "expect-emitted");
  assert_eq!(
    list_tests("t.repl", EVENTS)
      .iter()
      .filter(|u| u.kind == UnitKind::ExpectEmitted)
      .count(),
    5
  );
}

#[test]
fn expect_emitted_returns_its_text_and_diffs_a_single_candidate() {
  let mut repl = Repl::new(files(&[]), Capture::default());
  repl.eval("(load \"lib.pact\")\n(coin.pay \"a\" \"b\" 1.0)").unwrap();
  repl
    .eval("(expect-emitted \"ok\" \"TRANSFER\" [\"a\" \"b\" 1.0])")
    .unwrap();
  repl
    .eval("(expect-emitted \"bad\" \"TRANSFER\" [\"a\" \"c\" 1.0])")
    .unwrap();
  let results = repl.results();
  assert_eq!(results[0].outcome, TestOutcome::Passed);
  let detail = results[1].detail.as_ref().unwrap();
  assert_eq!(
    detail.differences,
    [Difference {
      path: "[1]".into(),
      expected: Some("\"c\"".into()),
      actual: Some("\"b\"".into()),
    }]
  );
  let wrong = repl.eval("(expect-emitted \"bad args\" 1)");
  assert!(wrong.is_err());
}

#[test]
fn a_script_that_defines_a_name_like_a_new_native_keeps_its_own() {
  let r = run(
    "(defun expect-emitted (a b) (+ a b))\n(expect \"user definition wins\" 3 (expect-emitted 1 2))\n(defconst expect-emitted-params 7)\n(expect \"constant\" 7 expect-emitted-params)\n",
  );
  assert_eq!(r.status, Status::Passed, "{:?}", r.error);
}

//! Listing a script's tests and running some of them.

#[cfg(test)]
mod select {
  use std::path::PathBuf;

  use kda_pact_repl::ReplConfig;
  use kda_pact_repl::select::{SelectError, TestSelector, UnitKind, UnitOutcome, list_tests, run_file_selected};
  use kda_pact_repl::test_runner::FileStatus;

  const SCRIPT: &str = r#"(env-data { "n": 1 })
(begin-tx "hello")
(expect "greets" "hi" "hi")
(expect "counts" 2 (+ 1 1))
(commit-tx)
(begin-tx "broken")
(expect "fails" 1 2)
(expect "greets" "a" "a")
(commit-tx)
(begin-tx)
(expect "loose" true true)
(commit-tx)
(expect "outside" 1 1)
(expect "dup" 1 1)
(expect "dup" 2 2)
(begin-tx "erroring")
(enforce false "boom")
(expect "after the error" 1 1)
(commit-tx)
"#;

  fn script(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("select");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, SCRIPT).unwrap();
    path
  }

  fn run(name: &str, selectors: &[TestSelector]) -> kda_pact_repl::select::SelectedReport {
    run_file_selected(&script(name), selectors, ReplConfig::default()).unwrap()
  }

  fn path(p: &str) -> TestSelector {
    TestSelector::Path(p.to_owned())
  }

  #[test]
  fn units_are_listed_with_paths_and_kinds() {
    let units = list_tests("t.repl", SCRIPT);
    let listed: Vec<(Option<&str>, UnitKind, u32, u32)> = units
      .iter()
      .map(|u| (u.path.as_deref(), u.kind, u.span.start.line + 1, u.span.end.line + 1))
      .collect();
    assert_eq!(
      listed,
      [
        (Some("hello"), UnitKind::Transaction, 2, 5),
        (Some("hello -> greets"), UnitKind::Expect, 3, 3),
        (Some("hello -> counts"), UnitKind::Expect, 4, 4),
        (Some("broken"), UnitKind::Transaction, 6, 9),
        (Some("broken -> fails"), UnitKind::Expect, 7, 7),
        (Some("broken -> greets"), UnitKind::Expect, 8, 8),
        (None, UnitKind::Transaction, 10, 12),
        (Some("loose"), UnitKind::Expect, 11, 11),
        (Some("outside"), UnitKind::Expect, 13, 13),
        (Some("dup"), UnitKind::Expect, 14, 14),
        (Some("dup"), UnitKind::Expect, 15, 15),
        (Some("erroring"), UnitKind::Transaction, 16, 19),
        (Some("erroring -> after the error"), UnitKind::Expect, 18, 18),
      ]
    );
  }

  #[test]
  fn a_test_runs_after_its_setup_and_alone_is_reported() {
    let r = run("one.repl", &[path("hello -> counts")]);
    assert!(r.passed(), "{r:?}");
    assert_eq!(r.units.len(), 1);
    assert_eq!(r.file.results.iter().map(|t| &*t.name).collect::<Vec<_>>(), ["counts"]);
    assert!(matches!(r.file.status, FileStatus::Passed));
  }

  #[test]
  fn a_transaction_reports_its_tests_and_the_run_stops_after_it() {
    let r = run("tx.repl", &[path("broken")]);
    assert!(!r.passed());
    let UnitOutcome::Failed(failures) = &r.units[0].outcome else {
      panic!("{r:?}")
    };
    assert_eq!(failures.len(), 1);
    // The erroring transaction after it never ran.
    assert!(matches!(r.file.status, FileStatus::Failed), "{:?}", r.file.status);
    assert_eq!(r.file.results.len(), 2);
  }

  #[test]
  fn lines_select_the_innermost_unit() {
    let r = run("line.repl", &[TestSelector::Line(11)]);
    assert_eq!(r.units[0].unit.path.as_deref(), Some("loose"));
    let r = run("line-tx.repl", &[TestSelector::Line(12)]);
    assert_eq!(r.units[0].unit.kind, UnitKind::Transaction);
    assert!(r.passed());
  }

  #[test]
  fn a_bare_label_finds_a_test_inside_a_transaction_unless_ambiguous() {
    let r = run("label.repl", &[path("counts")]);
    assert_eq!(r.units[0].unit.path.as_deref(), Some("hello -> counts"));

    let err = run_file_selected(&script("ambiguous.repl"), &[path("greets")], ReplConfig::default()).unwrap_err();
    let SelectError::Ambiguous(_, units) = &err else {
      panic!("{err}")
    };
    assert_eq!(units.len(), 2);
    assert!(err.to_string().contains("hello -> greets") && err.to_string().contains("broken -> greets"));

    let dup = run_file_selected(&script("dup.repl"), &[path("dup")], ReplConfig::default()).unwrap_err();
    assert!(matches!(dup, SelectError::Ambiguous(_, ref u) if u.len() == 2), "{dup}");
    let none = run_file_selected(&script("none.repl"), &[path("nothing")], ReplConfig::default()).unwrap_err();
    assert_eq!(none.to_string(), "no test matches `nothing`");
  }

  #[test]
  fn a_test_after_an_error_in_its_transaction_reports_the_error() {
    let r = run("error.repl", &[path("erroring -> after the error")]);
    let UnitOutcome::Error(message) = &r.units[0].outcome else {
      panic!("{r:?}")
    };
    assert!(message.contains("boom"), "{message}");
    assert!(matches!(r.file.status, FileStatus::Error(_)));
    // Selecting earlier units leaves the error unreached.
    let r = run("before-error.repl", &[path("outside"), TestSelector::Line(3)]);
    assert!(r.passed(), "{r:?}");
    assert_eq!(r.units.len(), 2);
  }
}

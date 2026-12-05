//! The REPL against scripts: the files under `tests/scripts` (each also
//! passes under the reference `pact`), and the reference's observable
//! output for results, prints, traces and errors.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kda_pact_repl::files::Memory;
use kda_pact_repl::report::Event;
use kda_pact_repl::test_runner::{self, FileStatus, RunOptions, Selection};
use kda_pact_repl::{Capture, Channel, Discard, Repl, ReplConfig, ReplError, TestOutcome, is_incomplete};
use kda_pact_vm::{Flag, Flags};

fn scripts() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("scripts")
}

fn script(name: &str) -> String {
  scripts().join(name).to_string_lossy().into_owned()
}

type Ran = (Repl, Capture, Result<(), ReplError>);

/// Runs `code` as a REPL script written to a scratch file.
fn run_code(name: &str, code: &str) -> std::io::Result<Ran> {
  let dir = std::env::temp_dir().join(format!("kda-pact-repl-{}-{name}", std::process::id()));
  std::fs::create_dir_all(&dir)?;
  let path = dir.join(name);
  std::fs::write(&path, code)?;
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  let result = repl.run_file(&path.to_string_lossy());
  Ok((repl, capture, result))
}

fn run_all(files: &[PathBuf], jobs: NonZeroUsize) -> Vec<test_runner::FileReport> {
  let scripts: Vec<(PathBuf, Selection)> = files.iter().map(|f| (f.clone(), Selection::All)).collect();
  let options = RunOptions { jobs, fail_fast: false };
  let quiet: Arc<dyn Fn(&Event<'_>) + Send + Sync> = Arc::new(|_| {});
  let run = test_runner::run_files(&scripts, &ReplConfig::default(), options, &quiet);
  run.files.iter().map(test_runner::FileReport::of).collect()
}

#[test]
fn every_script_passes() {
  let files = test_runner::discover(&[scripts()], &["repl"]).unwrap();
  assert!(files.len() >= 4, "{files:?}");
  let reports = run_all(&files, NonZeroUsize::new(4).unwrap());
  assert_eq!(reports.len(), files.len());
  for r in &reports {
    assert!(
      r.passed(),
      "{}: {:?} {:?}",
      r.path.display(),
      r.status,
      r.failures().collect::<Vec<_>>()
    );
  }
}

#[test]
fn reports_keep_the_order_of_their_files() {
  let files = test_runner::discover(&[scripts()], &["repl"]).unwrap();
  let reports = run_all(&files, NonZeroUsize::new(3).unwrap());
  let paths: Vec<&PathBuf> = reports.iter().map(|r| &r.path).collect();
  assert_eq!(paths, files.iter().collect::<Vec<_>>());
}

#[test]
fn print_writes_values_as_the_repl_renders_them() {
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  repl.run_file(&script("print.repl")).unwrap();
  assert_eq!(
    capture.texts(Channel::Print),
    [
      "\"printed\"",
      "{\"a\": true,\"b\": [1 2.0]}",
      "KeySet {keys: [],pred: keys-all}"
    ]
  );
}

#[test]
fn the_gas_log_reports_each_charge_since_it_was_last_read() {
  let (_, capture, result) = run_code(
    "gaslog.repl",
    "(env-gasmodel \"table\")\n(env-gaslimit 100000)\n(env-gaslog)\n(map (+ 1) [1 2 3])\n(env-gaslog)\n(env-gaslog)\n",
  )
  .unwrap();
  result.unwrap();
  let traces = capture.texts(Channel::Trace);
  assert_eq!(traces[2], "[\"Enabled gas log\"]");
  let log = &traces[4];
  assert!(
    log.starts_with("[\"TOTAL: 1315mG\" \"GConcat (ListConcat (GasListLength 3)) "),
    "{log}"
  );
  assert!(log.contains("gaslog.repl:3:11-3:18: 300mG\""), "{log}");
  assert_eq!(log.matches("mG\"").count(), 15, "{log}");
  assert_eq!(traces[5], "[\"TOTAL: 0mG\"]");
}

#[test]
fn top_level_results_are_traced_and_unit_is_not() {
  let (_, capture, result) = run_code(
    "trace.repl",
    "(begin-tx)\n(module m g (defcap g () true) (defun f () 1))\n(+ 1 2)\n(print 1)\n(commit-tx)\n",
  )
  .unwrap();
  result.unwrap();
  let traces = capture.texts(Channel::Trace);
  assert_eq!(traces.len(), 4, "{traces:?}");
  assert_eq!(traces[0], "\"Begin Tx 0\"");
  assert!(traces[1].starts_with("Loaded module m, hash "), "{}", traces[1]);
  assert_eq!(traces[2], "3");
  assert_eq!(traces[3], "\"Commit Tx 0\"");
}

/// A native named alone traces its documentation page instead of running
/// (`topLevelHasDocs`), even where a module member of the same name is in
/// scope; a native that shares another's page (`begin-named-tx`) has none
/// and fails as a name.
#[test]
fn a_native_named_alone_traces_its_page() {
  let (_, capture, result) = run_code(
    "bare.repl",
    "+\nkeys\n(module m g (defcap g () true) (defun keys-2 () 1))\n(use m)\nkeys-2\n(m.keys-2)\n",
  )
  .unwrap();
  result.unwrap();
  let traces = capture.texts(Channel::Trace);
  assert_eq!(traces.len(), 6, "{traces:?}");
  assert_eq!(traces[0], kda_pact_repl::docs::markdown("+").unwrap());
  assert!(traces[0].starts_with("## add (+)\n"), "{}", traces[0]);
  assert!(traces[1].contains("to return all keys present"), "{}", traces[1]);
  assert!(traces[4].starts_with("## keys-2\n"), "{}", traces[4]);
  assert_eq!(traces[5], "1");
  let (_, _, result) = run_code("alias.repl", "begin-named-tx\n").unwrap();
  let e = result.unwrap_err().to_string();
  assert!(e.contains("Cannot find module:  begin-named-tx"), "{e}");
}

#[test]
fn a_failed_expect_is_recorded_and_returned_not_raised() {
  let (repl, capture, result) = run_code(
    "expect.repl",
    "(expect \"one\" 1 1)\n(expect \"two\" 1 2)\n(expect \"decimal is not integer\" 1 1.0)\n",
  )
  .unwrap();
  result.unwrap();
  let results = repl.results();
  assert_eq!(results.len(), 3);
  assert!(results[0].passed());
  assert_eq!(
    results[1].outcome,
    TestOutcome::Failed("FAILURE: two expected: 1, received: 2".into())
  );
  assert_eq!(
    results[2].outcome,
    TestOutcome::Failed("FAILURE: decimal is not integer expected: 1, received: 1.0".into())
  );
  assert_eq!(repl.failures().len(), 2);
  assert!(
    repl.failures()[0]
      .to_string()
      .ends_with(":FAILURE: two expected: 1, received: 2")
  );
  assert_eq!(
    capture.texts(Channel::Trace)[1],
    "\"FAILURE: two expected: 1, received: 2\""
  );
}

#[test]
fn expect_failure_on_a_value_records_a_failure() {
  let (repl, _, result) = run_code("expect-failure.repl", "(expect-failure \"no error\" 1)\n").unwrap();
  result.unwrap();
  assert_eq!(
    repl.failures()[0].outcome,
    TestOutcome::Failed("FAILURE: no error: expected failure, got result".into())
  );
}

#[test]
fn an_uncaught_error_renders_with_its_excerpt_and_frames() {
  let (_, _, result) = run_code(
    "err.repl",
    "(module m g (defcap g () true) (defun f (x) (enforce (> x 1) \"too small\")))\n(m.f 0)\n",
  )
  .unwrap();
  let e = result.unwrap_err();
  let text = e.to_string();
  let lines: Vec<&str> = text.lines().collect();
  assert!(lines[0].ends_with("err.repl:1:44: too small"), "{text}");
  assert_eq!(
    lines[1],
    " 1 | (module m g (defcap g () true) (defun f (x) (enforce (> x 1) \"too small\")))"
  );
  assert_eq!(lines[2], format!("   | {}{}", " ".repeat(44), "^".repeat(29)));
  assert!(
    lines[3].starts_with("  at(m.f.{uyvHOc2jDkgObjX9rwhmkAqz6UriDi96kyUlLMwCe8A} 0):"),
    "{text}"
  );
}

#[test]
fn stack_frames_abbreviate_long_arguments() {
  let (_, _, result) = run_code(
    "frame.repl",
    "(module m g (defcap g () true) (defun f (s n) (enforce false s)))\n\
     (m.f \"a string of twenty two\" 1234567890123456789)\n",
  )
  .unwrap();
  let text = result.unwrap_err().to_string();
  let frame = text.lines().nth(3).unwrap_or_default();
  assert!(frame.contains("} \"a string of ...\" 123456789012...):"), "{text}");
}

/// Checked against pact 5.4.1: the message is laid out in 80 columns, so
/// a list after a long text breaks one item per line and a single item is
/// spaced inside its brackets.
#[test]
fn a_list_in_a_message_is_laid_out_as_the_reference_does() {
  let imports = |list: &str| {
    let code = format!("(module m mg (defcap mg () true))\n(module n ng (defcap ng () true)\n  (use m [ {list} ]))\n");
    let (_, _, result) = run_code("imports.repl", &code).unwrap();
    let text = result.unwrap_err().to_string();
    let message = text.split_once(": ").unwrap().1.to_owned();
    message[..message.find("\n 2 |").unwrap()].to_owned()
  };
  let head = "Invalid imports, module or interface m does not implement the following members: ";
  assert_eq!(imports("x"), format!("{head}[ x ]"));
  assert_eq!(imports("x y"), format!("{head}[ x\n{}, y ]", " ".repeat(head.len())));
}

/// Checked against pact 5.4.1: a defpact's own checks on being applied
/// (here, that no defpact is running) report the application, not the
/// defpact's name.
#[test]
fn a_defpact_application_error_spans_the_application() {
  let code = "(module m g (defcap g () true)\n  (defpact p () (step 1) (step 2)))\n(p)\n(p)\n";
  let (_, _, result) = run_code("nested.repl", code).unwrap();
  let text = result.unwrap_err().to_string();
  let lines: Vec<&str> = text.lines().collect();
  assert!(
    lines[0].ends_with("nested.repl:4:0: defpact execution context already in the environment:  defpact id: DldRwCblQ7Loqy6wYJnaodHl30d3j3eH-qtFzfEv46g"),
    "{text}"
  );
  assert_eq!(lines[2], "   | ^^^");
}

#[test]
fn a_syntax_error_stops_the_file_before_anything_runs() {
  let (_, capture, result) = run_code("syntax.repl", "(print \"never\")\n(+ 1\n").unwrap();
  let text = result.unwrap_err().to_string();
  assert_eq!(capture.lines(), []);
  assert_eq!(text.lines().nth(1), Some(" 1 | (print \"never\")"));
  assert!(text.ends_with("   | ^\n\n"), "{text:?}");
}

#[test]
fn syntax_errors_use_the_repl_wording_and_span_their_token() {
  let (_, _, result) = run_code("wording.repl", "(module m g (defcap g () true) \"doc\" \"doc2\")").unwrap();
  let text = result.unwrap_err().to_string();
  let lines: Vec<&str> = text.lines().collect();
  assert!(lines[0].ends_with("wording.repl:1:31: Expected: [')']"), "{text}");
  assert_eq!(lines[2], format!("   | {}^^^^^", " ".repeat(31)));
  let (_, _, result) = run_code("lexical.repl", "(+ 1 \"abc\n").unwrap();
  let text = result.unwrap_err().to_string();
  assert!(
    text
      .lines()
      .next()
      .unwrap()
      .ends_with("lexical.repl:1:6: Lexical Error: String literal parsing error:  newline in string literal"),
    "{text}"
  );
}

#[test]
fn an_error_in_a_loaded_module_renders_against_the_module_file() {
  let module = "(module m g\n  (defcap g () true)\n  (defun inner (x:integer)\n    (enforce (> x 10) \"too small\"))\n  (defun outer (x:integer)\n    (inner (+ x 1))))\n";
  let dir = std::env::temp_dir().join(format!("kda-pact-repl-{}-crossfile", std::process::id()));
  std::fs::create_dir_all(&dir).unwrap();
  std::fs::write(dir.join("crossfile.pact"), module).unwrap();
  let main = dir.join("crossfile.repl");
  std::fs::write(&main, "(load \"crossfile.pact\")\n(m.outer 1)\n").unwrap();
  let mut repl = Repl::new(ReplConfig::default(), Capture::default());
  let text = repl.run_file(&main.to_string_lossy()).unwrap_err().to_string();
  let lines: Vec<&str> = text.lines().collect();
  assert!(lines[0].ends_with("crossfile.pact:4:4: too small"), "{text}");
  assert_eq!(lines[1], " 4 |     (enforce (> x 10) \"too small\"))");
  assert!(lines[3].starts_with("  at(m.inner."), "{text}");
  assert!(lines[3].ends_with("/crossfile.pact:5:4-5:19"), "{text}");
  assert!(lines[4].starts_with("  at(m.outer."), "{text}");
  assert!(lines[4].ends_with("/crossfile.repl:1:0-1:11"), "{text}");

  let main = dir.join("crossfile-gas.repl");
  std::fs::write(
    &main,
    "(env-gasmodel \"table\")\n(env-gaslimit 100000)\n(load \"crossfile.pact\")\n(env-gaslog)\n(m.outer 20)\n(env-gaslog)\n",
  )
  .unwrap();
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  repl.run_file(&main.to_string_lossy()).unwrap();
  let log = capture.texts(Channel::Trace).pop().unwrap();
  assert!(
    log.contains(&format!(
      "\"GNative (RBuiltinWrap CoreAdd) {}: 100mG\"",
      dir.join("crossfile.pact:5:11-5:18").display()
    )),
    "{log}"
  );
}

#[test]
fn pact_files_see_only_core_natives() {
  let (_, _, result) = run_code("core.pact", "(print 1)\n").unwrap();
  assert!(result.unwrap_err().to_string().contains("print"));
}

#[test]
fn a_missing_load_escapes_expect_failure() {
  let (repl, _, result) = run_code("missing.repl", "(expect-failure \"io\" (load \"nonexistent.repl\"))\n").unwrap();
  assert!(matches!(result, Err(ReplError::Io { .. })), "{result:?}");
  assert!(repl.results().is_empty());
}

#[test]
fn rendered_reports_name_the_file() {
  let report = test_runner::run_file(Path::new(&script("tx.repl")), ReplConfig::default());
  assert!(matches!(report.status, FileStatus::Passed), "{:?}", report.status);
  assert!(report.passed_count() >= 8);
}

#[test]
fn input_with_an_open_form_is_incomplete() {
  assert!(is_incomplete("(+ 1"));
  assert!(is_incomplete("(module m g\n  (defun f () 1)"));
  assert!(!is_incomplete("(+ 1 2)"));
  assert!(!is_incomplete("(+ 1 2))"));
  assert!(!is_incomplete("\"open string"));
}

#[test]
fn interactive_input_runs_against_one_session() {
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  repl.eval("(env-data {\"x\": 5})").unwrap();
  repl.eval("(read-integer \"x\")").unwrap();
  assert_eq!(capture.texts(Channel::Trace), ["\"Setting transaction data\"", "5"]);
  let e = repl.eval("(enforce false \"no\")").unwrap_err().to_string();
  assert!(e.starts_with("(interactive):1:0: no\n"), "{e}");
}

/// Module loads after a commit, against the gas log pact 5.4.1 printed for
/// the same script: each load is priced by the length of the stored module,
/// whose locations name the file as the script was run, relative to this
/// crate.
#[test]
fn module_loads_are_priced_by_their_stored_size() {
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  repl.run_file("tests/data/module_loads.repl").unwrap();
  let expected = std::fs::read_to_string("tests/data/module_loads.expected").unwrap();
  assert_eq!(capture.texts(Channel::Print), expected.lines().collect::<Vec<_>>());
}

/// Code from one file run from another, against pact 5.4.1's output for
/// the same scripts: an error inside a lambda `sub/lib.repl` defined shows
/// that file's line, its frame the call site in `main.repl`, and each gas
/// log entry names the file its code is in.
#[test]
fn locations_name_the_file_their_code_came_from() {
  let capture = Capture::default();
  let mut repl = Repl::new(ReplConfig::default(), capture.clone());
  let error = repl.run_file("tests/data/cross_file/main.repl").unwrap_err();
  let stdout = std::fs::read_to_string("tests/data/cross_file/expected.stdout").unwrap();
  let stderr = std::fs::read_to_string("tests/data/cross_file/expected.stderr").unwrap();
  assert_eq!(capture.texts(Channel::Print), stdout.lines().collect::<Vec<_>>());
  assert_eq!(Some(error.to_string().as_str()), stderr.strip_suffix("\nLoad failed\n"));
}

/// The milligas a session used spans its transactions, as the reference's
/// gas goldens read it after a whole script. Against pact 5.4.1's gas log
/// for the same script run under both names: the longer name stores
/// longer locations, so loading the module back costs 3 milligas more.
#[test]
fn session_milligas_spans_transactions_and_prices_module_loads_by_name() {
  let script = "(env-gasmodel \"table\")\n(env-gaslimit 100000000000)\n(env-gaslog)\n(begin-tx)\n(module m g\n  (defcap g ()\n  (map (+ 1) (enumerate 0 20))))\n(commit-tx)\n(env-gaslog)\n(begin-tx)\n(acquire-module-admin m)\n(env-gaslog)\n(acquire-module-admin m)\n(env-gaslog)\n(commit-tx)\n(env-gaslog)\n";
  for (name, milligas) in [
    ("ama.repl", 295_840),
    ("a-much-longer-directory-name-for-spans/ama.repl", 295_843),
  ] {
    let files = Memory::default();
    files.insert(name, script);
    let config = ReplConfig {
      files: Arc::new(files),
      ..ReplConfig::default()
    };
    let mut repl = Repl::new(config, Discard);
    repl.run_file(name).unwrap();
    assert_eq!(repl.milligas(), milligas, "{name}");
  }
}

#[test]
fn configured_flags_hold_from_the_start_of_the_session() {
  let config = ReplConfig {
    flags: Flags::default().with(Flag::DisablePact51),
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, Discard);
  let e = repl.eval("(hash-keccak256 [\"\"])").unwrap_err().to_string();
  assert!(e.contains("hash-keccak256"), "{e}");
  let mut repl = Repl::new(ReplConfig::default(), Discard);
  repl.eval("(hash-keccak256 [\"\"])").unwrap();
}

#[test]
fn typecheck_traces_success_and_fails_with_every_diagnostic() {
  let (repl, capture, result) = run_code(
    "typecheck.repl",
    "(module ok g (defcap g () true) (defun f:integer (x:integer) (+ x 1)))\n(typecheck \"ok\")\n(module bad g (defcap g () true)\n  (defun f:integer (x:string) (+ x 1))\n  (defun h:string () (f \"a\")))\n(expect-failure \"bad\" \"static typechecking failed for bad\" (typecheck \"bad\"))\n(expect-failure \"missing\" \"Cannot find module\" (typecheck \"nope\"))\n(typecheck \"bad\")\n",
  )
  .unwrap();
  assert!(
    capture
      .texts(Channel::Trace)
      .contains(&"Typechecking successful for module ok".to_owned())
  );
  assert!(repl.failures().is_empty(), "{:?}", repl.failures());
  let text = result.unwrap_err().to_string();
  let lines: Vec<&str> = text.lines().collect();
  assert!(
    lines[0].ends_with("typecheck.repl:8:0: static typechecking failed for bad"),
    "{text}"
  );
  assert!(
    lines[1].ends_with("typecheck.repl:3:30-3:37: `+` cannot combine string and integer"),
    "{text}"
  );
  assert!(
    lines[2].ends_with("typecheck.repl:4:21-4:28: expected string, found integer"),
    "{text}"
  );
}

#[test]
fn shadowed_natives_are_printed_and_the_first_fails_before_anything_runs() {
  let (_, capture, result) = run_code(
    "shadow.repl",
    "(print \"never\")\n(defun f (length:integer) (let ((map 1)) (lambda (at) at)))\n",
  )
  .unwrap();
  assert_eq!(
    capture.texts(Channel::Print),
    [
      "Variable length shadows native of the same name in definition defun #repl.f at argument position 0",
      "Variable at shadows native of the same name in the body of definition defun #repl.f",
      "Variable map shadows native of the same name in the body of definition defun #repl.f",
    ]
  );
  let text = result.unwrap_err().to_string();
  assert!(
    text
      .lines()
      .next()
      .unwrap()
      .ends_with("shadow.repl:2:10: Variable length shadows native with the same name"),
    "{text}"
  );
  let (_, capture, result) = run_code(
    "shadow-schema.repl",
    "(interface i (defschema expect a:integer) (defconst take 1))\n",
  )
  .unwrap();
  assert!(result.is_err());
  assert_eq!(
    capture.texts(Channel::Print),
    [
      "Variable expect shadows native of the same name in the definition name of defscema #repl.expect",
      "Variable take shadows native of the same name in the definition name of defconst i.take",
    ]
  );
}

#[test]
fn programs_shadow_only_core_natives() {
  let (_, capture, result) = run_code(
    "program.pact",
    "(module m g (defcap g () true) (defun f (expect) expect))\n",
  )
  .unwrap();
  result.unwrap();
  assert_eq!(capture.texts(Channel::Print), Vec::<String>::new());
}

#[test]
fn coverage_is_taken_per_run_with_each_line_and_measure() {
  let files = Memory::default();
  files.insert(
    "m.pact",
    "(module m g\n  (defcap g () true)\n  (defun pick (x:integer)\n    (if (> x 0)\n      \"up\"\n      \"down\"))\n  (defun unused () 1))\n",
  );
  files.insert("t.repl", "(begin-tx)\n(load \"m.pact\")\n(commit-tx)\n(m.pick 1)\n");
  let config = ReplConfig {
    files: Arc::new(files),
    coverage: true,
    ..ReplConfig::default()
  };
  let mut repl = Repl::new(config, Discard);
  repl.run_file("t.repl").unwrap();
  let report = repl.take_coverage().unwrap();
  let module = report.files().find(|f| f.source == "m.pact").unwrap();
  let lines: Vec<_> = module.lines().collect();
  assert!(lines.contains(&(3, kda_pact_repl::LineCoverage::Partial)), "{lines:?}");
  assert!(
    lines.contains(&(5, kda_pact_repl::LineCoverage::Uncovered)),
    "{lines:?}"
  );
  assert_eq!(module.function_measure(), kda_pact_repl::Measure { hit: 1, total: 3 });
  assert_eq!(module.branch_measure(), kda_pact_repl::Measure { hit: 1, total: 2 });
  assert!(repl.take_coverage().unwrap().is_empty());
}

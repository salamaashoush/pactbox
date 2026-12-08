//! The `pact` binary's streams and exit codes.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// `pact` in `dir`, with `PACT_HOME` there too, so that no test reads or
/// writes the user's cache and keystore or another test's.
fn run(args: &[&str], dir: &Path) -> std::io::Result<Output> {
  Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir)
    .env("NO_COLOR", "1")
    .env("PACT_HOME", dir.join(".pact-home"))
    .output()
}

fn scratch(name: &str, files: &[(&str, &str)]) -> std::io::Result<PathBuf> {
  let dir = std::env::temp_dir().join(format!("pactbox-cli-{}-{name}", std::process::id()));
  std::fs::create_dir_all(&dir)?;
  for (file, text) in files {
    std::fs::write(dir.join(file), text)?;
  }
  Ok(dir)
}

fn text(bytes: &[u8]) -> String {
  String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn a_passing_script_loads_successfully() {
  let dir = scratch("ok", &[("ok.repl", "(print \"hi\")\n(expect \"one\" 1 1)\n")]).unwrap();
  let out = run(&["run", "ok.repl"], &dir).unwrap();
  assert!(out.status.success());
  assert_eq!(text(&out.stdout), "\"hi\"\nLoad successful\n");
  assert_eq!(text(&out.stderr), "");
}

#[test]
fn failed_expectations_go_to_stdout_and_load_failed_to_stderr() {
  let dir = scratch("fail", &[("f.repl", "(expect \"one\" 1 1)\n(expect \"two\" 1 2)\n")]).unwrap();
  let out = run(&["run", "f.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let stdout = text(&out.stdout);
  assert!(stdout.starts_with("f.repl:1:"), "{stdout}");
  assert!(stdout.ends_with(":FAILURE: two expected: 1, received: 2\n"), "{stdout}");
  assert_eq!(text(&out.stderr), "Load failed\n");
}

#[test]
fn an_error_and_load_failed_go_to_stderr() {
  let dir = scratch("err", &[("e.repl", "(+ 1\n")]).unwrap();
  let out = run(&["run", "e.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let stderr = text(&out.stderr);
  assert!(stderr.starts_with("e.repl:1:0: "), "{stderr}");
  assert!(stderr.ends_with(" 1 | (+ 1\n   | ^\n\n\nLoad failed\n"), "{stderr:?}");
}

#[test]
fn trace_prefixes_lines_with_their_location() {
  let dir = scratch("trace", &[("t.repl", "(+ 1 2)\n(print \"p\")\n")]).unwrap();
  let out = run(&["run", "--trace", "t.repl"], &dir).unwrap();
  let stdout = text(&out.stdout);
  let lines: Vec<&str> = stdout.lines().collect();
  assert_eq!(lines[0], "t.repl:0:0-0:7:Trace: 3");
  assert!(
    lines[1].starts_with("t.repl:1:") && lines[1].ends_with(":Print: \"p\""),
    "{stdout}"
  );
  assert_eq!(lines[2], "Load successful");
}

#[test]
fn test_reports_every_file_and_fails_when_one_does() {
  let dir = scratch(
    "test",
    &[
      ("a.repl", "(expect \"a\" 1 1)\n"),
      ("b.repl", "(expect \"b\" 1 2)\n"),
      ("c.repl", "(enforce false \"boom\")\n"),
    ],
  )
  .unwrap();
  let out = run(&["test", "--format", "json", "."], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let statuses: Vec<&str> = report["files"]
    .as_array()
    .unwrap()
    .iter()
    .map(|f| f["status"].as_str().unwrap())
    .collect();
  assert_eq!(statuses, ["passed", "failed", "error"]);
  assert_eq!(report["summary"]["passed"], 1);

  let filtered = run(&["test", "--filter", "a.repl", "."], &dir).unwrap();
  assert!(filtered.status.success(), "{}", text(&filtered.stdout));
  assert!(text(&filtered.stdout).contains("1 of 1 files passed"));
}

const SELECTABLE: &str = r#"(begin-tx "hello-world")
(expect "should greet the world" "Hello, World!" "Hello, World!")
(expect "some other test case" 1 2)
(commit-tx)
(begin-tx "hello-salama")
(expect "should greet salama" "Hello, Salama!" "Hello, Salama!")
(commit-tx)
(expect "dup" 1 1)
(expect "dup" 1 1)
"#;

#[test]
fn test_runs_the_tests_a_name_or_line_selects() {
  let dir = scratch(
    "select",
    &[("t.repl", SELECTABLE), ("other.repl", "(expect \"x\" 1 1)\n")],
  )
  .unwrap();
  let one = run(
    &["test", "t.repl", "--name", "hello-world -> should greet the world"],
    &dir,
  )
  .unwrap();
  assert!(one.status.success(), "{}", text(&one.stdout));
  assert!(
    text(&one.stdout).contains("1 of 1 selected tests passed"),
    "{}",
    text(&one.stdout)
  );

  let tx = run(&["test", "t.repl", "-n", "hello-world", "--format", "json"], &dir).unwrap();
  assert_eq!(tx.status.code(), Some(1));
  let report: serde_json::Value = serde_json::from_slice(&tx.stdout).unwrap();
  assert_eq!(report["units"][0]["status"], "failed");
  assert_eq!(report["units"][0]["failures"].as_array().unwrap().len(), 1);

  let both = run(
    &["test", "t.repl", "-n", "hello-salama", "-n", "should greet the world"],
    &dir,
  )
  .unwrap();
  assert!(both.status.success(), "{}", text(&both.stdout));
  assert!(text(&both.stdout).contains("2 of 2 selected tests passed"));

  let line = run(&["test", "t.repl:6"], &dir).unwrap();
  assert!(line.status.success());
  // Tests taking >= 1 ms append ` (N ms)` after the name; match the prefix.
  assert!(
    text(&line.stdout).contains("  hello-salama (line 5)\n    PASS  should greet salama"),
    "{}",
    text(&line.stdout)
  );

  let ambiguous = run(&["test", "t.repl", "-n", "dup"], &dir).unwrap();
  assert_eq!(ambiguous.status.code(), Some(2));
  assert!(
    text(&ambiguous.stderr).contains("matches 2 tests"),
    "{}",
    text(&ambiguous.stderr)
  );
  let two_files = run(&["test", "t.repl", "other.repl", "-n", "x"], &dir).unwrap();
  assert_eq!(two_files.status.code(), Some(2));
}

#[test]
fn test_lists_every_transaction_and_expectation() {
  let dir = scratch("list", &[("t.repl", SELECTABLE)]).unwrap();
  let out = run(&["test", "--list", "--format", "json", "t.repl"], &dir).unwrap();
  assert!(out.status.success());
  let listed: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let paths: Vec<&str> = listed
    .as_array()
    .unwrap()
    .iter()
    .map(|u| u["path"].as_str().unwrap())
    .collect();
  assert_eq!(
    paths,
    [
      "hello-world",
      "hello-world -> should greet the world",
      "hello-world -> some other test case",
      "hello-salama",
      "hello-salama -> should greet salama",
      "dup",
      "dup",
    ]
  );
  assert_eq!(listed[1]["line"], 2);
  let human = run(&["test", "--list", "t.repl"], &dir).unwrap();
  assert!(
    text(&human.stdout).contains("t.repl:5     transaction    hello-salama"),
    "{}",
    text(&human.stdout)
  );
}

const VERIFIED: &str = r#"(begin-tx)
(module m g
  (defcap g () true)
  (defun pos:integer (x:integer)
    @model [(property (> result 0))]
    (enforce (> x 0) "positive")
    x)
  (defun bad:integer (x:integer)
    @model [(property (> result 0))]
    x))
(commit-tx)
(expect "verify reports and does not fail" "Verification of m failed" (verify "m"))
"#;

#[test]
fn verify_proves_properties_and_reports_counterexamples() {
  let dir = scratch("verify", &[("m.repl", VERIFIED)]).unwrap();
  let out = run(&["verify", "m.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
  let stdout = text(&out.stdout);
  assert!(
    stdout.starts_with("m.repl:9:22:OutputFailure: Invalidating model found in m.bad"),
    "{stdout}"
  );
  assert!(stdout.ends_with("Verification of m failed\n"), "{stdout}");

  let missing = run(&["verify", "--solver-path", "/no/such/z3", "m.repl"], &dir).unwrap();
  assert_eq!(missing.status.code(), Some(2));
  assert!(text(&missing.stderr).contains("was not found"));
  let unknown = run(&["verify", "-m", "other", "m.repl"], &dir).unwrap();
  assert_eq!(unknown.status.code(), Some(2));

  // In a script, `verify` prints the failures and returns the summary.
  let script = run(&["run", "m.repl"], &dir).unwrap();
  assert!(script.status.success(), "{}", text(&script.stderr));
  assert!(text(&script.stdout).contains("OutputFailure: Invalidating model found in m.bad"));
}

#[test]
fn verify_reports_every_check_as_json_set_up_by_the_script_that_loads_it() {
  let module = "(module m \"m-admin\"\n  (defun pos:integer (x:integer)\n    @model [(property (> result 0))]\n    (enforce (> x 0) \"positive\")\n    x)\n  (defun bad:integer (x:integer)\n    @model [(property (> result 0))]\n    x))\n";
  let setup = "(env-data { \"ks\": [\"k\"] })\n(env-keys [\"k\"])\n(begin-tx)\n(define-keyset \"m-admin\" (read-keyset \"ks\"))\n(load \"m.pact\")\n(commit-tx)\n";
  let dir = scratch("verify-json", &[("m.pact", module)]).unwrap();
  std::fs::create_dir_all(dir.join("tests")).unwrap();
  std::fs::write(dir.join("tests/setup.repl"), setup.replace("m.pact", "../m.pact")).unwrap();
  let out = run(&["verify", "--format", "json", "m.pact"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
  let reports: serde_json::Value = serde_json::from_str(&text(&out.stdout)).unwrap();
  let report = &reports[0];
  assert_eq!(report["module"], "m");
  assert_eq!(report["setup"], "tests/setup.repl");
  assert_eq!(report["failed"], true);
  let checks = report["checks"].as_array().unwrap();
  let verdicts: Vec<(&str, &str)> = checks
    .iter()
    .map(|c| (c["function"].as_str().unwrap(), c["verdict"].as_str().unwrap()))
    .collect();
  assert_eq!(verdicts, [("pos", "verified"), ("bad", "falsified")]);
  assert_eq!(checks[1]["kind"], "property");
  assert_eq!(checks[1]["detail"], "counterexample confirmed by the evaluator");
  assert!(
    checks[1]["counterexample"].as_str().is_some_and(|c| c.contains('x')),
    "{}",
    checks[1]
  );
  assert_eq!(checks[1]["range"]["start"]["line"], 6);

  let unset = scratch("verify-unset", &[("m.pact", module)]).unwrap();
  let out = run(&["verify", "m.pact"], &unset).unwrap();
  assert_eq!(out.status.code(), Some(2), "without its setup the module does not load");
}

#[test]
fn check_reports_syntax_shadowing_and_type_errors() {
  let dir = scratch(
    "check",
    &[
      ("bad.repl", "(+ 1 2))\n(defun f ( 1)\n"),
      ("good.pact", "(+ 1 2)\n"),
      ("dep.pact", "(module dep g (defcap g () true) (defun one:integer () 1))\n"),
      (
        "typed.repl",
        "(load \"dep.pact\")\n(module m g (defcap g () true)\n  (defun f:string () (dep.one))\n  (defun g2 (length) length))\n(module n g (defcap g () true) (defun h () (missing.x)))\n",
      ),
    ],
  )
  .unwrap();
  let out = run(&["check", "bad.repl", "good.pact", "typed.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let stdout = text(&out.stdout);
  assert!(
    stdout.contains("bad.repl:1:8: error: Too many closing parens, remaining tokens: [(, defun"),
    "{stdout}"
  );
  assert!(
    stdout.contains("bad.repl:2:12: error: Expected: [')', IDENT]"),
    "{stdout}"
  );
  assert!(!stdout.contains("good.pact"), "{stdout}");
  assert!(
    stdout.contains("typed.repl:3:22: error: expected string, found integer"),
    "{stdout}"
  );
  assert!(
    stdout.contains(
      "typed.repl:4:14: error: Variable length shadows native of the same name in definition defun m.g2 at argument position 0"
    ),
    "{stdout}"
  );
  assert!(stdout.contains("typed.repl:5:45: warning: not checked: "), "{stdout}");
  assert!(run(&["check", "good.pact", "dep.pact"], &dir).unwrap().status.success());

  let out = run(&["check", "--format", "json", "typed.repl"], &dir).unwrap();
  let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  assert_eq!(v["summary"]["errors"], 2);
  assert_eq!(v["summary"]["warnings"], 1);
  assert_eq!(v["files"][0]["diagnostics"][0]["start"]["line"], 3);
}

#[test]
fn fmt_rewrites_checks_and_leaves_unparsable_files_alone() {
  let messy = "(module m g (defcap g () true) (defun f (x) (+ x 1)))";
  let dir = scratch("fmt", &[("a.pact", messy), ("b.repl", "(+ 1"), ("c.repl", "(+ 1 2)\n")]).unwrap();
  let out = run(&["fmt", "--check", "."], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  assert!(text(&out.stdout).contains("a.pact"), "{}", text(&out.stdout));
  assert!(text(&out.stderr).contains("b.repl:1:"), "{}", text(&out.stderr));
  assert_eq!(std::fs::read_to_string(dir.join("a.pact")).unwrap(), messy);

  let out = run(&["fmt", "a.pact", "c.repl"], &dir).unwrap();
  assert!(out.status.success(), "{}", text(&out.stderr));
  let formatted = std::fs::read_to_string(dir.join("a.pact")).unwrap();
  assert_ne!(formatted, messy);
  assert!(
    run(&["fmt", "--check", "a.pact", "c.repl"], &dir)
      .unwrap()
      .status
      .success()
  );
  assert_eq!(std::fs::read_to_string(dir.join("b.repl")).unwrap(), "(+ 1");

  let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["fmt"])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .spawn()
    .unwrap();
  std::io::Write::write_all(&mut child.stdin.take().unwrap(), messy.as_bytes()).unwrap();
  let out = child.wait_with_output().unwrap();
  assert!(out.status.success());
  assert_eq!(text(&out.stdout), formatted);
}

#[test]
fn builtins_lists_core_and_repl_natives() {
  let out = run(&["builtins"], Path::new(".")).unwrap();
  let stdout = text(&out.stdout);
  assert!(stdout.lines().any(|l| l.split_whitespace().eq(["+", "2"])));
  assert!(
    stdout
      .lines()
      .any(|l| l.split_whitespace().eq(["continue-pact", "1,", "2,", "3,", "4"]))
  );
}

#[test]
fn keygen_prints_a_matching_keypair() {
  fn key(hex: &str) -> [u8; 32] {
    let bytes = pactbox_crypto::decode_base16(hex.as_bytes()).unwrap();
    bytes.try_into().unwrap()
  }
  let out = run(&["keygen"], Path::new(".")).unwrap();
  assert!(out.status.success());
  let stdout = text(&out.stdout);
  let lines: Vec<&str> = stdout.lines().collect();
  let [public, secret] = lines[..] else {
    panic!("{stdout}")
  };
  let public = public.strip_prefix("public: ").unwrap();
  let secret = secret.strip_prefix("secret: ").unwrap();
  assert_eq!(pactbox_crypto::ed25519_public_key(&key(secret)), key(public));

  let out = run(&["keygen", "--json"], Path::new(".")).unwrap();
  let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let (public, secret) = (v["public"].as_str().unwrap(), v["secret"].as_str().unwrap());
  assert_eq!(pactbox_crypto::ed25519_public_key(&key(secret)), key(public));
}

#[test]
fn an_abort_escapes_handlers_and_ends_the_run() {
  let dir = scratch(
    "abort",
    &[(
      "abort.repl",
      "(print \"before\")\n(expect-failure \"x\" (+ 1 1\u{130}))\n(print \"after\")\n",
    )],
  )
  .unwrap();
  let out = run(&["run", "abort.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  assert_eq!(text(&out.stdout), "\"before\"\n");
  assert_eq!(text(&out.stderr), "pact: Char.digitToInt: not a digit '\\304'\n\n");
}

fn coverage_fixture(name: &str) -> std::io::Result<PathBuf> {
  let dir = scratch(name, &[("coverage.repl", include_str!("coverage/coverage.repl"))])?;
  std::fs::create_dir_all(dir.join("sub"))?;
  std::fs::write(dir.join("sub/lib.pact"), include_str!("coverage/sub/lib.pact"))?;
  Ok(dir)
}

#[test]
fn coverage_is_the_reference_report_even_when_the_script_fails() {
  let dir = coverage_fixture("coverage").unwrap();
  let out = run(&["run", "--coverage", "coverage.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
  assert_eq!(
    std::fs::read_to_string(dir.join("coverage/lcov.info")).unwrap(),
    include_str!("coverage/coverage.lcov")
  );
}

#[test]
fn coverage_misses_a_load_resolved_against_another_directory() {
  let dir = coverage_fixture("coverage-elsewhere").unwrap();
  let script = dir.join("coverage.repl");
  run(&["run", "--coverage", &script.to_string_lossy()], Path::new(".")).unwrap();
  let lcov = std::fs::read_to_string(dir.join("coverage/lcov.info")).unwrap();
  assert!(
    lcov.ends_with("SF:sub/lib.pact\nFNF:0\nFNH:0\nBRF:0\nBRH:0\nLF:0\nLH:0\nend_of_record\n"),
    "{lcov}"
  );
}

#[test]
fn test_coverage_adds_up_every_file() {
  let dir = scratch(
    "test-coverage",
    &[
      (
        "lib.pact",
        "(module lib g (defcap g () true) (defun f (x) (if x 1 2)))\n",
      ),
      ("a.repl", "(load \"lib.pact\")\n(lib.f true)\n"),
      ("b.repl", "(load \"lib.pact\")\n(lib.f false)\n"),
    ],
  )
  .unwrap();
  let out = run(&["test", "--coverage"], &dir).unwrap();
  assert!(out.status.success(), "{}", text(&out.stdout));
  let lcov = std::fs::read_to_string(dir.join("coverage/lcov.info")).unwrap();
  assert!(lcov.contains("SF:a.repl\n") && lcov.contains("SF:b.repl\n"), "{lcov}");
  assert!(lcov.contains("\nFNDA:2,lib.f.{"), "{lcov}");
  assert!(lcov.contains("\nBRDA:0,0,0,1\nBRDA:0,0,1,1\n"), "{lcov}");
}

#[test]
fn selected_tests_write_their_coverage() {
  let dir = scratch(
    "selected-coverage",
    &[
      (
        "lib.pact",
        "(module lib g (defcap g () true) (defun f (x) (if x 1 2)))\n",
      ),
      (
        "a.repl",
        "(load \"lib.pact\")\n(expect \"one\" 1 (lib.f true))\n(expect \"two\" 2 (lib.f false))\n",
      ),
    ],
  )
  .unwrap();
  for args in [
    &["test", "a.repl:2", "--coverage"][..],
    &["test", "a.repl", "--name", "one", "--coverage"],
  ] {
    let _ = std::fs::remove_dir_all(dir.join("coverage"));
    let out = run(args, &dir).unwrap();
    assert!(out.status.success(), "{args:?}: {}", text(&out.stdout));
    let lcov = std::fs::read_to_string(dir.join("coverage/lcov.info")).unwrap();
    assert!(lcov.contains("SF:a.repl\n"), "{lcov}");
    assert!(lcov.contains("\nFNDA:1,lib.f.{"), "{lcov}");
    assert!(lcov.contains("\nBRDA:0,0,0,1\nBRDA:0,0,1,0\n"), "{lcov}");
  }
}

#[test]
fn test_reports_gas_per_test_and_top_level_form() {
  let dir = scratch(
    "gas-report",
    &[
      ("lib.pact", "(module lib g (defcap g () true) (defun f (x) (if x 1 (fold (+) 0 [1 2 3]))))\n"),
      (
        "a.repl",
        "(load \"lib.pact\")\n(begin-tx \"calls\")\n(expect \"one\" 1 (lib.f true))\n(commit-tx)\n(expect \"two\" 6 (lib.f false))\n",
      ),
    ],
  )
  .unwrap();
  let out = run(&["test", "--gas-report", "--format", "json", "a.repl"], &dir).unwrap();
  assert!(out.status.success(), "{}", text(&out.stdout));
  let report: serde_json::Value = serde_json::from_str(&text(&out.stdout)).unwrap();
  let gas = &report["files"][0]["gas"];
  let calls = gas["calls"].as_array().unwrap();
  assert_eq!(calls.len(), 5);
  let milligas = |v: &serde_json::Value| v["milligas"].as_u64().unwrap();
  assert!(milligas(&calls[0]) > 0, "loading a module costs gas");
  assert_eq!(milligas(gas), calls.iter().map(milligas).sum::<u64>());
  let units = gas["units"].as_array().unwrap();
  let paths: Vec<&str> = units.iter().map(|u| u["path"].as_str().unwrap()).collect();
  assert_eq!(paths, ["calls", "calls -> one", "two"]);
  assert_eq!(
    milligas(&units[0]),
    milligas(&calls[1]) + milligas(&calls[2]) + milligas(&calls[3])
  );
  assert_eq!(milligas(&units[2]), milligas(&calls[4]));
  assert!(
    milligas(&units[2]) > milligas(&units[1]),
    "the fold costs more than a constant"
  );

  let out = run(&["test", "--gas-report", "a.repl"], &dir).unwrap();
  let stdout = text(&out.stdout);
  assert!(stdout.contains("  PASS  two gas "), "{stdout}");
  assert!(stdout.contains("  total\n"), "{stdout}");
}

#[test]
fn chains_run_each_script_on_a_network() {
  let script = "(module test G (defcap G () true)\n  (defschema s foo:string) (deftable t:{s})\n  (defun add (k:string) (insert t k { 'foo: k }))\n  (defun has (k:string) (contains k (keys t))))\n(create-table test.t)\n(env-chain-data { \"chain-id\": \"1\" })\n(test.add \"a\")\n(expect \"on chain 1\" true (test.has \"a\"))\n(env-chain-data { \"chain-id\": \"2\" })\n(expect \"not on chain 2\" false (test.has \"a\"))\n";
  let dir = scratch("chains", &[("c.repl", script)]).unwrap();
  for args in [
    &["run", "--chains", "3", "c.repl"][..],
    &["test", "--chains", "triangle", "c.repl"],
  ] {
    let out = run(args, &dir).unwrap();
    assert!(
      out.status.success(),
      "{args:?}: {}{}",
      text(&out.stdout),
      text(&out.stderr)
    );
  }
  let out = run(&["run", "c.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1), "one database: the row is on every chain");
  let out = run(&["run", "--genesis", "c.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(2), "--genesis needs --chains");
  let genesis =
    "(env-chain-data { \"chain-id\": \"9\" })\n(expect \"funded\" 190000000.0 (coin.get-balance \"sender09\"))\n";
  let dir = scratch("genesis", &[("g.repl", genesis)]).unwrap();
  let out = run(&["run", "--chains", "petersen", "--genesis", "g.repl"], &dir).unwrap();
  assert!(out.status.success(), "{}{}", text(&out.stdout), text(&out.stderr));
}

#[test]
fn doc_prints_a_natives_page() {
  let dir = scratch("doc", &[]).unwrap();
  let out = run(&["doc", "fold"], &dir).unwrap();
  assert!(out.status.success());
  let page = text(&out.stdout);
  assert!(page.starts_with("## fold\n"), "{page}");
  assert!(page.contains("(fold app init [list])"), "{page}");
  assert!(text(&run(&["doc", "+"], &dir).unwrap().stdout).starts_with("## add (+)\n"));
  let missing = run(&["doc", "no-such-native"], &dir).unwrap();
  assert_eq!(missing.status.code(), Some(2));
  assert!(text(&missing.stderr).contains("no documentation for `no-such-native`"));
}

/// The request files `pactbox-api` tests against, with `pact -a` and
/// `pact -u` output, or for `e*` files the failure, recorded from the
/// reference binary beside them.
fn request_fixtures() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../pactbox-api/tests/fixtures")
}

#[test]
fn request_prints_the_reference_commands() {
  let dir = request_fixtures();
  let mut checked = 0;
  for entry in std::fs::read_dir(&dir).unwrap() {
    let name = entry.unwrap().file_name().into_string().unwrap();
    let Some(stem) = name
      .strip_suffix(".yaml")
      .filter(|s| std::path::Path::new(s).extension().is_none_or(|e| e != "out"))
    else {
      continue;
    };
    if stem.starts_with('e') {
      let out = run(&["request", name.as_str()], &dir).unwrap();
      assert_eq!(out.status.code(), Some(1), "{name}");
      assert_eq!(text(&out.stdout), "", "{name}");
      let expected = std::fs::read_to_string(dir.join(format!("{stem}.err"))).unwrap();
      assert_eq!(text(&out.stderr), format!("pact: {expected}\n"), "{name}");
      checked += 1;
      continue;
    }
    let cases: &[(&[&str], String)] = if stem.starts_with('u') {
      &[(&["request", "--unsigned"], format!("{stem}.out.yaml"))]
    } else {
      &[
        (&["request"], format!("{stem}.send.json")),
        (&["request", "--local"], format!("{stem}.local.json")),
      ]
    };
    for (args, expected) in cases {
      let out = run(&[args, &[name.as_str()][..]].concat(), &dir).unwrap();
      assert!(out.status.success(), "{name}: {}", text(&out.stderr));
      assert_eq!(
        text(&out.stdout),
        std::fs::read_to_string(dir.join(expected)).unwrap(),
        "{args:?} {name}"
      );
      checked += 1;
    }
  }
  assert_eq!(checked, 25);
}

#[test]
fn request_reads_files_beside_the_request() {
  let fixtures = request_fixtures();
  let parent = fixtures.parent().unwrap();
  let out = run(&["request", "-l", "fixtures/a3.yaml"], parent).unwrap();
  assert!(out.status.success(), "{}", text(&out.stderr));
  assert_eq!(
    text(&out.stdout),
    std::fs::read_to_string(fixtures.join("a3.local.json")).unwrap()
  );
}

#[test]
fn request_defaults_the_nonce_and_creation_time_to_now() {
  let dir = scratch(
    "request-now",
    &[("r.yaml", "code: \"1\"\npublicMeta:\n  chainId: \"0\"\n")],
  )
  .unwrap();
  let seconds = || {
    std::time::SystemTime::now()
      .duration_since(std::time::UNIX_EPOCH)
      .unwrap()
      .as_secs()
  };
  let before = seconds();
  let out = run(&["request", "--local", "r.yaml"], &dir).unwrap();
  let after = seconds();
  assert!(out.status.success(), "{}", text(&out.stderr));
  let command: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let payload: serde_json::Value = serde_json::from_str(command["cmd"].as_str().unwrap()).unwrap();
  let created = payload["meta"]["creationTime"].as_u64().unwrap();
  assert!((before..=after).contains(&created), "{payload}");
  assert_eq!(payload["meta"]["ttl"], 1800);
  let nonce = payload["nonce"].as_str().unwrap();
  let (date, rest) = nonce.split_once(' ').unwrap();
  assert_eq!(date.len(), 10, "{nonce}");
  assert!(rest.ends_with(" UTC"), "{nonce}");
}

#[test]
fn request_failures_go_to_stderr() {
  let dir = scratch("request-fail", &[("cont.yaml", "type: cont\n")]).unwrap();
  let out = run(&["request", "cont.yaml"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  assert_eq!(text(&out.stdout), "");
  let expected = std::fs::read_to_string(request_fixtures().join("cont-without-hash.err")).unwrap();
  assert_eq!(text(&out.stderr), format!("pact: {expected}\n"));

  let missing = run(&["request", "-u", "none.yaml"], &dir).unwrap();
  assert_eq!(missing.status.code(), Some(1));
  assert!(
    text(&missing.stderr).starts_with("pact: none.yaml: "),
    "{}",
    text(&missing.stderr)
  );

  let both = run(&["request", "-l", "-u", "cont.yaml"], &dir).unwrap();
  assert_eq!(both.status.code(), Some(2));
}

#[test]
fn test_filters_by_test_path_across_files() {
  let dir = scratch(
    "filter-tests",
    &[
      (
        "a.repl",
        "(begin-tx \"pays\")\n(expect \"alice pays\" 1 1)\n(commit-tx)\n(expect \"other\" 1 2)\n",
      ),
      ("b.repl", "(expect \"bob pays\" 1 1)\n(expect \"unrelated\" 1 2)\n"),
      ("c.repl", "(expect \"nothing here\" 1 2)\n"),
    ],
  )
  .unwrap();
  let out = run(&["test", "--filter", "pays", "--format", "json", "."], &dir).unwrap();
  assert!(out.status.success(), "{}", text(&out.stdout));
  let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let paths: Vec<&str> = report["files"]
    .as_array()
    .unwrap()
    .iter()
    .map(|f| f["path"].as_str().unwrap())
    .collect();
  assert_eq!(paths, ["a.repl", "b.repl"]);
  assert_eq!(report["summary"]["tests"]["total"], 2);
  let units: Vec<&str> = report["units"]
    .as_array()
    .unwrap()
    .iter()
    .map(|u| u["path"].as_str().unwrap())
    .collect();
  assert_eq!(units, ["pays", "pays -> alice pays", "bob pays"]);
}

#[test]
fn fail_fast_stops_at_the_first_failure() {
  let dir = scratch(
    "fail-fast",
    &[
      ("a.repl", "(expect \"a1\" 1 2)\n(expect \"a2\" 1 1)\n"),
      ("b.repl", "(expect \"b\" 1 1)\n"),
    ],
  )
  .unwrap();
  let out = run(&["test", "--fail-fast", "-j", "1", "--format", "json", "."], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  assert_eq!(report["not_run"], serde_json::json!(["b.repl"]));
  assert_eq!(report["summary"]["tests"]["skipped"], 1);
  let stopped = run(&["test", "--fail-fast", "-j", "1", "."], &dir).unwrap();
  assert_eq!(stopped.status.code(), Some(1));
  assert!(text(&stopped.stdout).contains("1 not run"), "{}", text(&stopped.stdout));
}

#[test]
fn test_streams_events_and_writes_junit() {
  let dir = scratch(
    "jsonl",
    &[(
      "t.repl",
      "(begin-tx \"tx\")\n(expect \"ok\" 1 1)\n(expect \"bad\" 1 2)\n(commit-tx)\n",
    )],
  )
  .unwrap();
  let out = run(&["test", "--format", "jsonl", "--junit", "junit.xml", "t.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let events: Vec<String> = text(&out.stdout)
    .lines()
    .map(|l| {
      let v: serde_json::Value = serde_json::from_str(l).unwrap();
      v["event"].as_str().unwrap().to_owned()
    })
    .collect();
  assert_eq!(
    events,
    [
      "run-started",
      "file-started",
      "suite-started",
      "test-started",
      "test-finished",
      "test-started",
      "test-finished",
      "suite-finished",
      "file-finished",
      "run-finished"
    ]
  );
  let junit = std::fs::read_to_string(dir.join("junit.xml")).unwrap();
  assert!(junit.contains("tests=\"2\" failures=\"1\""), "{junit}");
  assert!(junit.contains("<testcase name=\"tx -&gt; bad\""), "{junit}");

  let tap = run(&["test", "--format", "tap", "t.repl"], &dir).unwrap();
  assert!(text(&tap.stdout).starts_with("TAP version 14\n1..2\nok 1 - t.repl > tx -> ok\nnot ok 2"));
}

#[test]
fn test_shows_each_test_and_expands_failures_with_a_diff() {
  let dir = scratch(
    "tree",
    &[(
      "t.repl",
      "(begin-tx \"tx\")\n(expect \"obj\" { \"a\": [1 2] } { \"a\": [1 3] })\n(commit-tx)\n",
    )],
  )
  .unwrap();
  let out = run(&["test", "t.repl"], &dir).unwrap();
  assert_eq!(out.status.code(), Some(1));
  let stdout = text(&out.stdout);
  assert!(stdout.contains("  tx (line 1)\n    FAIL  obj"), "{stdout}");
  assert!(stdout.contains("      .a[1]: expected 2, received 3\n"), "{stdout}");
  assert!(stdout.contains("    2 | (expect \"obj\""), "{stdout}");
  let dots = run(&["test", "--reporter", "dot", "t.repl"], &dir).unwrap();
  assert!(text(&dots.stdout).starts_with("F\n"), "{}", text(&dots.stdout));
  let list = run(&["test", "--list", "--format", "json", "t.repl"], &dir).unwrap();
  let listed: serde_json::Value = serde_json::from_slice(&list.stdout).unwrap();
  assert_eq!(listed[1]["role"], "test");
  assert_eq!(listed[1]["suite"]["name"], "tx");
}

#[test]
fn a_new_project_passes_its_own_tests() {
  let dir = scratch("new", &[]).unwrap();
  let project = dir.join("todos");
  let _ = std::fs::remove_dir_all(&project);
  let out = run(&["new", "todos"], &dir).unwrap();
  assert!(out.status.success(), "{}", text(&out.stderr));
  assert_eq!(
    text(&out.stdout),
    "Created todos/\n  pact.toml\n  pact/todos.pact\n  pact/todos.repl\n  .gitignore\nRun its tests with: cd todos && pact test\n"
  );
  let tested = run(&["test"], &project).unwrap();
  assert!(
    tested.status.success(),
    "{}{}",
    text(&tested.stdout),
    text(&tested.stderr)
  );

  let again = run(&["new", "todos"], &dir).unwrap();
  assert_eq!(again.status.code(), Some(1));
  assert_eq!(text(&again.stderr), "pact: todos already exists\n");
  let bad = run(&["new", "9lives"], &dir).unwrap();
  assert_eq!(bad.status.code(), Some(1));
  assert_eq!(
    text(&bad.stderr),
    "pact: `9lives` cannot name a project: start with a letter, then use letters, digits, `-` or `_`\n"
  );
}

#[test]
fn codegen_writes_checks_and_prunes_typescript() {
  let dir = scratch("codegen", &[]).unwrap();
  let project = dir.join("shop");
  let _ = std::fs::remove_dir_all(&project);
  assert!(run(&["new", "shop"], &dir).unwrap().status.success());
  let manifest = project.join("pact.toml");
  let mut toml = std::fs::read_to_string(&manifest).unwrap();
  toml.push_str("\n[codegen]\nmodules = [\"coin\"]\n");
  std::fs::write(&manifest, &toml).unwrap();

  let stale = run(&["codegen", "--check"], &project).unwrap();
  assert_eq!(stale.status.code(), Some(1));
  assert!(
    text(&stale.stderr).contains("shop.ts is out of date"),
    "{}",
    text(&stale.stderr)
  );

  let wrote = run(&["codegen"], &project).unwrap();
  assert!(wrote.status.success(), "{}", text(&wrote.stderr));
  let out = project.join("src/pact");
  let shop = std::fs::read_to_string(out.join("shop.ts")).unwrap();
  assert!(shop.contains("export const shop = defineModule<{"), "{shop}");
  assert!(
    shop.contains("\\\"namespace\\\":{\\\"bound\\\":\\\"shop\\\"}"),
    "{shop}"
  );
  assert!(
    std::fs::read_to_string(out.join("deps/coin.ts"))
      .unwrap()
      .contains("getBalance(account: string): P.PactDecimal;")
  );
  assert_eq!(
    std::fs::read_to_string(out.join("index.ts")).unwrap(),
    "// Generated by `pact codegen`; regenerate rather than edit.\n\nexport { coin } from \"./deps/coin.js\";\nexport type { CoinSchema, CrosschainSchema, AllocationSchema } from \"./deps/coin.js\";\nexport { shop } from \"./shop.js\";\nexport type { Todo } from \"./shop.js\";\n"
  );
  assert!(run(&["codegen", "--check"], &project).unwrap().status.success());
  assert!(shop.contains("from \"@pactbox/wasm\""), "{shop}");
  let node = run(&["codegen", "--runtime", "node", "--out", "node-out"], &project).unwrap();
  assert!(node.status.success(), "{}", text(&node.stderr));
  let shop_node = std::fs::read_to_string(project.join("node-out/shop.ts")).unwrap();
  assert!(shop_node.contains("from \"@pactbox/node\""), "{shop_node}");

  std::fs::write(&manifest, toml.replace("modules = [\"coin\"]", "modules = []")).unwrap();
  std::fs::write(out.join("mine.ts"), "export const mine = 1;\n").unwrap();
  let pruned = run(&["codegen"], &project).unwrap();
  assert!(pruned.status.success(), "{}", text(&pruned.stderr));
  assert!(!out.join("deps/coin.ts").exists());
  assert!(out.join("mine.ts").exists(), "a file codegen did not write is kept");

  let source = project.join("pact/shop.pact");
  let code = std::fs::read_to_string(&source).unwrap();
  std::fs::write(
    &source,
    code.replacen("(defun ", "(defun broken:integer () \"text\")\n  (defun ", 1),
  )
  .unwrap();
  let failed = run(&["codegen", "--check"], &project).unwrap();
  assert_eq!(failed.status.code(), Some(1));
  assert!(
    text(&failed.stderr).contains("pact/shop.pact:"),
    "{}",
    text(&failed.stderr)
  );
}

/// A child process stopped when the test ends, however it ends.
struct Stop(std::process::Child);

impl Drop for Stop {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

/// Lines of a child's standard output as they come, for waiting on one.
fn lines(stdout: std::process::ChildStdout) -> std::sync::mpsc::Receiver<String> {
  let (tx, rx) = std::sync::mpsc::channel();
  std::thread::spawn(move || {
    for line in std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok) {
      if tx.send(line).is_err() {
        return;
      }
    }
  });
  rx
}

fn wait_for(rx: &std::sync::mpsc::Receiver<String>, needle: &str) -> Vec<String> {
  let mut seen = Vec::new();
  while let Ok(line) = rx.recv_timeout(std::time::Duration::from_secs(60)) {
    let found = line.contains(needle);
    seen.push(line);
    if found {
      return seen;
    }
  }
  panic!("no line with {needle:?} in {seen:#?}");
}

#[test]
fn dev_deploys_a_new_project_and_upgrades_it_on_save() {
  let dir = scratch("dev", &[]).unwrap();
  let project = dir.join("todos");
  let _ = std::fs::remove_dir_all(&project);
  assert!(run(&["new", "todos"], &dir).unwrap().status.success());
  let manifest = project.join("pact.toml");
  let text = std::fs::read_to_string(&manifest).unwrap();
  let text = text.replace("chains = \"petersen\"", "chains = 3\nport = 0");
  std::fs::write(&manifest, text).unwrap();

  let mut child = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["dev"])
      .current_dir(&project)
      .env("NO_COLOR", "1")
      .env("PACT_HOME", project.join(".pact-home"))
      .stdout(std::process::Stdio::piped())
      .spawn()
      .unwrap(),
  );
  let rx = lines(child.0.stdout.take().unwrap());
  let started = wait_for(&rx, "Watching for changes");
  assert!(started[0].starts_with("Serving 3 chains of `development` at http://127.0.0.1:"));
  assert!(
    started
      .iter()
      .any(|l| l.trim_start().starts_with("alice") && l.contains("k:"))
  );
  assert!(
    started
      .iter()
      .any(|l| l == "  chains 0, 1, 2: install: todos.todos (gas 5675)"),
    "{started:#?}"
  );
  assert!(started.iter().any(|l| l == "15 sent; namespace todos"), "{started:#?}");
  let dev: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(project.join(".pact/dev.json")).unwrap()).unwrap();
  assert_eq!(dev["namespace"], "todos");
  assert_eq!(dev["chains"], serde_json::json!([0, 1, 2]));
  assert_eq!(dev["accounts"].as_array().map(Vec::len), Some(12));

  let module = project.join("pact/todos.pact");
  let source = std::fs::read_to_string(&module).unwrap();
  let source = source.replace(
    "  (defun get-todos:[object{todo}]",
    "  (defun todo-count:integer ()\n    (length (keys todos)))\n\n  (defun get-todos:[object{todo}]",
  );
  std::fs::write(&module, source).unwrap();
  let upgraded = wait_for(&rx, "sent; namespace todos");
  assert!(
    upgraded
      .iter()
      .any(|l| l.starts_with("  chains 0, 1, 2: upgrade: todos.todos: ")),
    "{upgraded:#?}"
  );
  assert_eq!(upgraded.last().map(String::as_str), Some("3 sent; namespace todos"));
}

/// `pact` with `PACT_HOME` at `home`, `CI` unset, and `input` on stdin.
fn run_with_input(args: &[&str], dir: &Path, home: &Path, input: &str) -> std::io::Result<Output> {
  let mut child = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir)
    .env("NO_COLOR", "1")
    .env("PACT_HOME", home)
    .env_remove("CI")
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()?;
  if let Some(mut stdin) = child.stdin.take() {
    std::io::Write::write_all(&mut stdin, input.as_bytes())?;
  }
  child.wait_with_output()
}

#[test]
fn the_keystore_seals_imports_and_exports_keys() {
  let dir = scratch("keystore", &[]).unwrap();
  let home = dir.join("home");
  let _ = std::fs::remove_dir_all(&home);
  let created = run_with_input(&["key", "new", "deployer"], &dir, &home, "pass\n").unwrap();
  assert!(created.status.success(), "{}", text(&created.stderr));
  let line = text(&created.stdout);
  let public = line.trim().strip_prefix("deployer  ").unwrap().to_owned();
  assert_eq!(public.len(), 64);
  assert_eq!(
    text(&run_with_input(&["key", "list"], &dir, &home, "").unwrap().stdout),
    format!("deployer  {public}\n")
  );
  assert_eq!(
    text(
      &run_with_input(&["key", "export", "deployer"], &dir, &home, "")
        .unwrap()
        .stdout
    ),
    format!("{public}\n")
  );
  let secret = text(
    &run_with_input(&["key", "export", "deployer", "--secret"], &dir, &home, "pass\n")
      .unwrap()
      .stdout,
  );
  assert_eq!(secret.trim().len(), 64);
  let wrong = run_with_input(&["key", "export", "deployer", "--secret"], &dir, &home, "nope\n").unwrap();
  assert_eq!(wrong.status.code(), Some(1));
  assert_eq!(text(&wrong.stderr), "pact: wrong passphrase, or the file was changed\n");
  let again = run_with_input(&["key", "new", "deployer"], &dir, &home, "pass\n").unwrap();
  assert_eq!(text(&again.stderr), "pact: the keystore already has a key `deployer`\n");

  let plain = format!("publicKey: \"{public}\"\nsecretKey: \"{}\"\n", secret.trim());
  std::fs::write(dir.join("plain.yaml"), plain).unwrap();
  let imported = run_with_input(&["key", "import", "copy", "plain.yaml"], &dir, &home, "other\n").unwrap();
  assert_eq!(
    text(&imported.stdout),
    format!("copy  {public}\n"),
    "{}",
    text(&imported.stderr)
  );
}

#[test]
fn slh_dsa_keys_are_generated_sealed_and_exported_with_their_scheme() {
  let dir = scratch("keystore-pq", &[]).unwrap();
  let home = dir.join("home");
  let _ = std::fs::remove_dir_all(&home);
  let created = run_with_input(
    &["key", "new", "pq", "--scheme", "SLH-DSA-SHA2-128s"],
    &dir,
    &home,
    "pass\n",
  )
  .unwrap();
  assert!(created.status.success(), "{}", text(&created.stderr));
  let key = text(&created.stdout).trim().strip_prefix("pq  ").unwrap().to_owned();
  assert!(key.starts_with('q') && key.len() == 65, "{key}");
  assert_eq!(
    text(
      &run_with_input(&["key", "export", "pq"], &dir, &home, "")
        .unwrap()
        .stdout
    ),
    format!("{key}\n")
  );
  let secret = text(
    &run_with_input(&["key", "export", "pq", "--secret"], &dir, &home, "pass\n")
      .unwrap()
      .stdout,
  );
  assert_eq!(secret.trim().len(), 128);

  let generated = run(&["keygen", "--scheme", "SLH-DSA-SHA2-192s"], &dir).unwrap();
  assert!(generated.status.success(), "{}", text(&generated.stderr));
  let file = text(&generated.stdout);
  assert!(file.ends_with("scheme: SLH-DSA-SHA2-192s\n"), "{file}");
  std::fs::write(dir.join("pq.yaml"), &file).unwrap();
  let imported = run_with_input(&["key", "import", "pq2", "pq.yaml"], &dir, &home, "other\n").unwrap();
  assert!(imported.status.success(), "{}", text(&imported.stderr));
  let public = file.lines().next().unwrap().strip_prefix("public: ").unwrap();
  assert_eq!(text(&imported.stdout), format!("pq2  q{public}\n"));
  let refused = run(&["keygen", "--scheme", "WebAuthn"], &dir).unwrap();
  assert!(!refused.status.success());
}

#[test]
fn signers_sign_offline_and_their_copies_combine() {
  let keys = [
    (
      "a",
      "6e7a1cdd29b0b78fd13af4c5598feff4ef2a97166e3ca6f2e4fbfccd80505bf1",
      "0505050505050505050505050505050505050505050505050505050505050505",
    ),
    (
      "b",
      "8a875fff1eb38451577acd5afee405456568dd7c89e090863a0557bc7af49f17",
      "0606060606060606060606060606060606060606060606060606060606060606",
    ),
  ];
  let mut files: Vec<(String, String)> = keys
    .iter()
    .map(|(n, p, s)| (format!("{n}.yaml"), format!("public: \"{p}\"\nsecret: \"{s}\"\n")))
    .collect();
  files.push((
    "request.yaml".to_owned(),
    format!(
      "code: (+ 1 2)\nnonce: offline-test\nnetworkId: development\npublicMeta:\n  chainId: \"0\"\n  sender: s\n  gasLimit: 100\n  gasPrice: 0.00000001\n  ttl: 600\n  creationTime: 0\nsigners:\n  - public: {}\n  - public: {}\n",
      keys[0].1, keys[1].1
    ),
  ));
  let borrowed: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
  let dir = scratch("offline", &borrowed).unwrap();
  let unsigned = run(&["request", "request.yaml", "--unsigned"], &dir).unwrap();
  assert!(unsigned.status.success(), "{}", text(&unsigned.stderr));
  std::fs::write(dir.join("data.yaml"), &unsigned.stdout).unwrap();
  for (name, _, _) in &keys {
    let out = run(&["sign", "data.yaml", "--key-file", &format!("{name}.yaml")], &dir).unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(text(&out.stdout).contains(": null"), "{}", text(&out.stdout));
    std::fs::write(dir.join(format!("signed-{name}.yaml")), &out.stdout).unwrap();
  }
  let combined = run(&["combine-sigs", "signed-a.yaml", "signed-b.yaml"], &dir).unwrap();
  assert!(combined.status.success(), "{}", text(&combined.stderr));
  let command = pactbox_api::Command::from_json(text(&combined.stdout).trim()).unwrap();
  assert_eq!(command.sigs.len(), 2);
  assert!(command.verify().is_ok());
}

/// A port nothing listens on now.
fn free_port() -> std::io::Result<u16> {
  Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

#[test]
fn accounts_are_funded_read_and_moved_across_chains() {
  let dir = scratch("account", &[]).unwrap();
  let port = free_port().unwrap().to_string();
  let _server = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["server", "--chains", "3", "--genesis", "--port", &port])
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .spawn()
      .unwrap(),
  );
  let url = format!("http://127.0.0.1:{port}");
  let account = |args: &[&str]| {
    let mut all = vec!["account"];
    all.extend_from_slice(args);
    all.extend_from_slice(&["--url", &url]);
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(&all)
      .current_dir(&dir)
      .env(
        "ME_SECRET",
        "f54e7dab2c18fb1145d72123a6f23f3bfba23e8d80a60fe2bece5319d04c9d1f",
      )
      .output()
      .unwrap()
  };
  for attempt in 0.. {
    if account(&["balance", "sender00", "--chains", "0"]).status.success() {
      break;
    }
    assert!(attempt < 100, "pact server did not start");
    std::thread::sleep(std::time::Duration::from_millis(100));
  }
  let me = "k:20c028217deb6ac9705a1e74ad8c774a52b0097f026ede2d251d786f1661e05b";

  let funded = account(&["fund", me, "50.0", "--chain", "0"]);
  assert!(funded.status.success(), "{}", text(&funded.stderr));
  let read = account(&["balance", me, "--chains", "0,1,2"]);
  assert_eq!(
    text(&read.stdout),
    "chain 0: 50.0  guard KeySet {keys: [20c028217deb6ac9705a1e74ad8c774a52b0097f026ede2d251d786f1661e05b],pred: keys-all}\nchain 1: no account\nchain 2: no account\n"
  );

  let created = account(&["create", "bob", "--chain", "1", "--guard-key", &me[2..]]);
  assert!(created.status.success(), "{}", text(&created.stderr));
  let unsigned = account(&["transfer", me, "bob", "1.0", "--chain", "0"]);
  assert_eq!(unsigned.status.code(), Some(1));
  assert!(
    text(&unsigned.stderr).contains("needs a signer"),
    "{}",
    text(&unsigned.stderr)
  );
  let missing = account(&[
    "transfer",
    me,
    "bob",
    "1.0",
    "--chain",
    "0",
    "--secret-env",
    "ME_SECRET",
  ]);
  assert_eq!(missing.status.code(), Some(1), "bob has no account on chain 0");

  let moved = account(&[
    "transfer",
    me,
    me,
    "12.5",
    "--chain",
    "0",
    "--to-chain",
    "2",
    "--secret-env",
    "ME_SECRET",
  ]);
  assert!(moved.status.success(), "{}", text(&moved.stderr));
  assert_eq!(text(&moved.stdout).lines().count(), 2, "both steps' results");
  let after = account(&["balance", me, "--chains", "2", "--json"]);
  let json = text(&after.stdout);
  assert!(json.contains("\"balance\":12.5"), "{json}");
}

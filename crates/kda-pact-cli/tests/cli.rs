//! The `pact` binary's streams and exit codes.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str], dir: &Path) -> std::io::Result<Output> {
  Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir)
    .env("NO_COLOR", "1")
    .output()
}

fn scratch(name: &str, files: &[(&str, &str)]) -> std::io::Result<PathBuf> {
  let dir = std::env::temp_dir().join(format!("kda-pact-cli-{}-{name}", std::process::id()));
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
  for args in [&["ok.repl"][..], &["run", "ok.repl"]] {
    let out = run(args, &dir).unwrap();
    assert!(out.status.success());
    assert_eq!(text(&out.stdout), "\"hi\"\nLoad successful\n");
    assert_eq!(text(&out.stderr), "");
  }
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
    let bytes = kda_pact_crypto::decode_base16(hex.as_bytes()).unwrap();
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
  assert_eq!(kda_pact_crypto::ed25519_public_key(&key(secret)), key(public));

  let out = run(&["keygen", "--json"], Path::new(".")).unwrap();
  let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
  let (public, secret) = (v["public"].as_str().unwrap(), v["secret"].as_str().unwrap());
  assert_eq!(kda_pact_crypto::ed25519_public_key(&key(secret)), key(public));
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
  let out = run(&["abort.repl"], &dir).unwrap();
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
  for args in [&["-c", "coverage.repl"][..], &["run", "--coverage", "coverage.repl"]] {
    let _ = std::fs::remove_dir_all(dir.join("coverage"));
    let out = run(args, &dir).unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert_eq!(
      std::fs::read_to_string(dir.join("coverage/lcov.info")).unwrap(),
      include_str!("coverage/coverage.lcov")
    );
  }
}

#[test]
fn coverage_misses_a_load_resolved_against_another_directory() {
  let dir = coverage_fixture("coverage-elsewhere").unwrap();
  let script = dir.join("coverage.repl");
  run(&["-c", &script.to_string_lossy()], Path::new(".")).unwrap();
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

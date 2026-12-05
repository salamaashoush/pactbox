//! Integration tests for `pact test` JS runner orchestration (Phase 4 of
//! `docs/plans/js-testing-and-bundlers.md`).

#[cfg(unix)]
#[cfg(test)]
mod tests {
  use std::fs;
  use std::os::unix::fs::PermissionsExt;
  use std::path::{Path, PathBuf};
  use std::process::Command;

  fn pact_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_pact"))
  }

  fn temp_project(tag: &str, pact_toml: &str, package_json: &str, repl_code: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pact-test-js-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("pact")).unwrap();
    fs::write(dir.join("pact.toml"), pact_toml).unwrap();
    fs::write(dir.join("package.json"), package_json).unwrap();
    fs::write(dir.join("pact/sample.repl"), repl_code).unwrap();
    dir
  }

  fn write_fake_runner(dir: &Path, name: &str, script: &str) {
    let bin_dir = dir.join("node_modules").join(".bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let path = bin_dir.join(name);
    fs::write(&path, script).unwrap();
    let mut perms = fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&path, perms).unwrap();
  }

  const MANIFEST_AUTO: &str = r#"[project]
name = "demo"
namespace = "demo"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]
"#;

  const PKG_VITEST: &str = r#"{"devDependencies":{"@pact-toolbox/vitest":"^0.1.0","vitest":"^3.1.0"}}"#;

  #[test]
  fn failing_repl_and_failing_vitest_exit_1_with_combined_counts_and_json() {
    let dir = temp_project(
      "combined",
      MANIFEST_AUTO,
      PKG_VITEST,
      "(expect \"ok\" 2 (+ 1 1))\n(expect \"bad\" 99 (+ 1 1))\n",
    );
    write_fake_runner(
      &dir,
      "vitest",
      r#"#!/bin/sh
OUT=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--outputFile" ]; then
    shift
    OUT="$1"
  fi
  shift
done
if [ -n "$OUT" ]; then
  printf '{"numPassedTests":3,"numFailedTests":2,"success":false}\n' > "$OUT"
fi
exit 1
"#,
    );

    // Human mode: exit 1, combined summary shows repl (1 passed, 1 failed) + vitest (3 passed, 2 failed) = 4 passed, 3 failed.
    let out = Command::new(pact_bin()).arg("test").current_dir(&dir).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "stdout: {stdout}");
    assert!(
      stdout.contains("Summary: repl 1 passed, 1 failed | vitest 3 passed, 2 failed | total 4 passed, 3 failed"),
      "stdout: {stdout}"
    );

    // JSON mode: valid JSON with `js` object attached.
    let jout = Command::new(pact_bin())
      .args(["test", "--format", "json"])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert_eq!(jout.status.code(), Some(1));
    let parsed: serde_json::Value = serde_json::from_slice(&jout.stdout).expect("valid combined JSON output");
    assert_eq!(parsed["js"]["runner"], "vitest");
    assert_eq!(parsed["js"]["passed"], 3);
    assert_eq!(parsed["js"]["failed"], 2);
    assert_eq!(parsed["js"]["ok"], false);

    // `--repl` skips JS; `--js` skips `.repl`.
    let repl_only = Command::new(pact_bin())
      .args(["test", "--repl"])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert!(!String::from_utf8_lossy(&repl_only.stdout).contains("vitest"));

    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn network_and_node_reach_the_runner_as_its_target() {
    let dir = temp_project("target", MANIFEST_AUTO, PKG_VITEST, "(expect \"ok\" 2 (+ 1 1))\n");
    write_fake_runner(
      &dir,
      "vitest",
      r#"#!/bin/sh
printf '%s' "$PACT_TOOLBOX_TEST_TARGET" > target.json
OUT=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--outputFile" ]; then
    shift
    OUT="$1"
  fi
  shift
done
printf '{"numPassedTests":1,"numFailedTests":0,"success":true}\n' > "$OUT"
"#,
    );

    let plain = Command::new(pact_bin())
      .args(["test", "--js"])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert_eq!(
      plain.status.code(),
      Some(0),
      "{}",
      String::from_utf8_lossy(&plain.stderr)
    );
    assert_eq!(fs::read_to_string(dir.join("target.json")).unwrap(), "");

    let out = Command::new(pact_bin())
      .args(["test", "--js", "--network", "local", "--node", "http://127.0.0.1:1848"])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let target: serde_json::Value =
      serde_json::from_str(&fs::read_to_string(dir.join("target.json")).unwrap()).unwrap();
    assert_eq!(
      target,
      serde_json::json!({ "network": "local", "node": "http://127.0.0.1:1848" })
    );

    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn missing_runner_exits_2_with_package_manager_install_hint() {
    let dir = temp_project("missing", MANIFEST_AUTO, PKG_VITEST, "(expect \"ok\" 2 (+ 1 1))\n");
    fs::write(dir.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();

    let out = Command::new(pact_bin()).arg("test").current_dir(&dir).output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "stderr: {stderr}");
    assert!(
      stderr.contains("pnpm add -D vitest @pact-toolbox/vitest"),
      "stderr: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
  }

  #[test]
  fn trailing_args_after_double_dash_reach_vitest_unchanged() {
    let dir = temp_project("args", MANIFEST_AUTO, PKG_VITEST, "(expect \"ok\" 2 (+ 1 1))\n");
    let args_log = dir.join("seen-args.txt");
    write_fake_runner(
      &dir,
      "vitest",
      &format!(
        r#"#!/bin/sh
printf '%s\n' "$@" > "{}"
OUT=""
while [ $# -gt 0 ]; do
  if [ "$1" = "--outputFile" ]; then
    shift
    OUT="$1"
  fi
  shift
done
if [ -n "$OUT" ]; then
  printf '{{"numPassedTests":1,"numFailedTests":0,"success":true}}\n' > "$OUT"
fi
exit 0
"#,
        args_log.display()
      ),
    );

    let out = Command::new(pact_bin())
      .args(["test", "--", "-t", "my-test-name"])
      .current_dir(&dir)
      .output()
      .unwrap();
    assert_eq!(
      out.status.code(),
      Some(0),
      "stderr: {}",
      String::from_utf8_lossy(&out.stderr)
    );
    let seen = fs::read_to_string(&args_log).unwrap();
    assert!(seen.contains("-t\nmy-test-name"), "seen args: {seen}");

    let _ = fs::remove_dir_all(&dir);
  }
}

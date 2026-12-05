//! JS test runner discovery, launching and combined reporting for `pact test`
//! (section 6 of `docs/plans/js-testing-and-bundlers.md`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kda_pact_project::{JsRunner, Manifest, TestJs, find_root};
use serde_json::{Value, json};

use super::{Format, Reporter, TestArgs};

/// The environment variable `pact test` names the target network in, as
/// JSON `{ "network", "node" }`; the runner plugins merge it over their own
/// options.
pub(crate) const TARGET_ENV: &str = "PACT_TOOLBOX_TEST_TARGET";

/// The environment variable `pact test` hands Rstest's reporters in, as the
/// JSON of its `reporters` option, which `@pact-toolbox/rstest`'s preset
/// sets. Rstest's command line names reporters without options, so a JSON
/// report reaches a file only through the config.
const RSTEST_REPORTERS_ENV: &str = "PACT_TOOLBOX_RSTEST_REPORTERS";

/// The target `--network` and `--node` ask for, as [`TARGET_ENV`] holds it.
fn target(args: &TestArgs) -> Option<String> {
  if args.network.is_none() && args.node.is_none() {
    return None;
  }
  let mut target = serde_json::Map::new();
  if let Some(network) = &args.network {
    target.insert("network".to_owned(), json!(network));
  }
  if let Some(node) = &args.node {
    target.insert("node".to_owned(), json!(node));
  }
  Some(Value::Object(target).to_string())
}

/// Resolved JS runner ready to launch.
#[derive(Clone, Debug)]
pub(crate) struct Discovered {
  pub(crate) runner: JsRunner,
  pub(crate) project_root: PathBuf,
  pub(crate) pkg_dir: PathBuf,
  pub(crate) bin: PathBuf,
}

/// Outcome of launching the JS runner once.
#[derive(Clone, Debug)]
pub(crate) struct JsOutcome {
  pub(crate) runner: JsRunner,
  pub(crate) passed: u64,
  pub(crate) failed: u64,
  pub(crate) counts_known: bool,
  pub(crate) ok: bool,
  pub(crate) signal_or_error: bool,
  pub(crate) report_path: PathBuf,
}

impl JsOutcome {
  pub(crate) fn to_json(&self) -> Value {
    let mut obj = json!({
      "runner": self.runner.as_str(),
      "ok": self.ok,
      "report": self.report_path.to_string_lossy(),
    });
    if self.counts_known {
      obj["passed"] = json!(self.passed);
      obj["failed"] = json!(self.failed);
    }
    obj
  }
}

/// Discovers the configured or automatically detected JS runner for `cwd`.
///
/// Returns:
/// - `Ok(Some(d))` when a JS runner should run,
/// - `Ok(None)` when no JS runner is configured/detected,
/// - `Err(msg)` (exit code 2) when configuration is ambiguous, `[test] js` is
///   explicitly disabled while `--js` was passed, or the runner binary is missing.
pub(crate) fn discover(cwd: &Path, explicit_js: bool) -> Result<Option<Discovered>, String> {
  let Some(project_root) = find_root(cwd) else {
    if explicit_js {
      return Err(format!("no pact.toml in {} or above it", cwd.display()));
    }
    return Ok(None);
  };
  let manifest_path = project_root.join(kda_pact_project::MANIFEST);
  let text = std::fs::read_to_string(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
  let manifest = Manifest::parse(&manifest_path.to_string_lossy(), &text).map_err(|e| e.to_string())?;

  let pkg = find_package_json(&project_root);
  let selected = match manifest.test.js {
    TestJs::Disabled => {
      if explicit_js {
        return Err("JS tests are disabled by `[test] js = false` in pact.toml".to_owned());
      }
      return Ok(None);
    },
    TestJs::Runner(r) => Some(r),
    TestJs::Auto => match &pkg {
      Some((pkg_path, _)) => detect_from_package_json(pkg_path)?,
      None => None,
    },
  };

  let Some(runner) = selected else {
    if explicit_js {
      return Err(
        "no JS test runner found: add `@pact-toolbox/vitest` or `@pact-toolbox/rstest` to package.json, or set `[test] js` in pact.toml"
          .to_owned(),
      );
    }
    return Ok(None);
  };

  let pkg_dir = pkg
    .as_ref()
    .map_or_else(|| project_root.clone(), |(_, dir)| dir.clone());
  let Some(bin) = find_runner_bin(&pkg_dir, runner) else {
    let hint = install_hint(&pkg_dir, runner);
    return Err(format!(
      "`{}` is not installed in node_modules/.bin; install it with `{hint}`",
      runner.as_str()
    ));
  };

  Ok(Some(Discovered {
    runner,
    project_root,
    pkg_dir,
    bin,
  }))
}

fn find_package_json(start: &Path) -> Option<(PathBuf, PathBuf)> {
  for dir in start.ancestors() {
    let candidate = dir.join("package.json");
    if candidate.is_file() {
      return Some((candidate, dir.to_path_buf()));
    }
  }
  None
}

fn detect_from_package_json(path: &Path) -> Result<Option<JsRunner>, String> {
  let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  let parsed: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
  let has = |pkg_name: &str| {
    ["dependencies", "devDependencies"]
      .iter()
      .any(|section| parsed.get(section).and_then(|o| o.get(pkg_name)).is_some())
  };
  let has_vitest = has("@pact-toolbox/vitest");
  let has_rstest = has("@pact-toolbox/rstest");
  match (has_vitest, has_rstest) {
    (true, true) => Err(format!(
      "{} lists both `@pact-toolbox/vitest` and `@pact-toolbox/rstest`; set `[test] js = \"vitest\"` or `\"rstest\"` in pact.toml",
      path.display()
    )),
    (true, false) => Ok(Some(JsRunner::Vitest)),
    (false, true) => Ok(Some(JsRunner::Rstest)),
    (false, false) => Ok(None),
  }
}

fn find_runner_bin(start: &Path, runner: JsRunner) -> Option<PathBuf> {
  let name = runner.as_str();
  #[cfg(windows)]
  let candidates = [format!("{name}.cmd"), name.to_owned()];
  #[cfg(not(windows))]
  let candidates = [name.to_owned()];

  for dir in start.ancestors() {
    let bin_dir = dir.join("node_modules").join(".bin");
    for cand in &candidates {
      let path = bin_dir.join(cand);
      if path.is_file() {
        return Some(path);
      }
    }
  }
  None
}

fn install_hint(dir: &Path, runner: JsRunner) -> String {
  let pkgs = match runner {
    JsRunner::Vitest => "vitest @pact-toolbox/vitest",
    JsRunner::Rstest => "@rstest/core @pact-toolbox/rstest",
  };
  for ancestor in dir.ancestors() {
    if ancestor.join("pnpm-lock.yaml").is_file() {
      return format!("pnpm add -D {pkgs}");
    }
    if ancestor.join("yarn.lock").is_file() {
      return format!("yarn add -D {pkgs}");
    }
    if ancestor.join("bun.lock").is_file() || ancestor.join("bun.lockb").is_file() {
      return format!("bun add -d {pkgs}");
    }
    if ancestor.join("package-lock.json").is_file() {
      return format!("npm install -D {pkgs}");
    }
  }
  format!("npm install -D {pkgs}")
}

/// Runs the discovered JS test runner once in non-watch mode and parses its
/// JSON report.
pub(crate) fn run(discovered: &Discovered, args: &TestArgs) -> Result<JsOutcome, String> {
  let report_dir = discovered.project_root.join(".pact").join("test");
  std::fs::create_dir_all(&report_dir).map_err(|e| format!("{}: {e}", report_dir.display()))?;
  let report_path = report_dir.join(format!("{}.json", discovered.runner.as_str()));
  let _ = std::fs::remove_file(&report_path);

  let mut cmd = Command::new(&discovered.bin);
  cmd.current_dir(&discovered.pkg_dir);
  cmd.arg("run");

  match discovered.runner {
    JsRunner::Vitest => {
      if args.format == Format::Human {
        let rep = if args.reporter == Reporter::Dot {
          "dot"
        } else {
          "default"
        };
        cmd.args(["--reporter", rep]);
      }
      cmd.args(["--reporter", "json", "--outputFile"]);
      cmd.arg(&report_path);
    },
    JsRunner::Rstest => {
      cmd.env(
        RSTEST_REPORTERS_ENV,
        rstest_reporters(args.format, args.reporter, &report_path).to_string(),
      );
    },
  }

  if args.control.fail_fast {
    cmd.args(["--bail", "1"]);
  }
  if let Some(target) = target(args) {
    cmd.env(TARGET_ENV, target);
  }
  if let Some(pattern) = &args.filter {
    cmd.arg(pattern);
  }
  cmd.args(&args.runner_args);

  if args.format == Format::Human {
    cmd.stdout(Stdio::inherit()).stderr(Stdio::inherit());
  } else {
    cmd.stdout(Stdio::null()).stderr(Stdio::inherit());
  }

  let status = cmd
    .status()
    .map_err(|e| format!("failed to launch `{}`: {e}", discovered.bin.display()))?;

  let signal_or_error = status.code().is_none();
  let exit_ok = status.success();

  if let Some((passed, failed, json_ok)) = parse_report(discovered.runner, &report_path) {
    return Ok(JsOutcome {
      runner: discovered.runner,
      passed,
      failed,
      counts_known: true,
      ok: exit_ok && json_ok && failed == 0,
      signal_or_error,
      report_path,
    });
  }

  Ok(JsOutcome {
    runner: discovered.runner,
    passed: 0,
    failed: u64::from(!exit_ok),
    counts_known: false,
    ok: exit_ok,
    signal_or_error,
    report_path,
  })
}

/// Rstest's `reporters`: the terminal's, when the output is for a person,
/// then the JSON report written to `report_path`.
fn rstest_reporters(format: Format, reporter: Reporter, report_path: &Path) -> Value {
  let json = json!(["json", { "outputPath": report_path.to_string_lossy() }]);
  if format != Format::Human {
    return json!([json]);
  }
  let terminal = if reporter == Reporter::Dot { "dot" } else { "default" };
  json!([terminal, json])
}

/// Launches the JS runner in watch mode (inheriting the terminal).
pub(crate) fn run_watch(discovered: &Discovered, args: &TestArgs) -> Result<std::process::ExitStatus, String> {
  let mut cmd = Command::new(&discovered.bin);
  cmd.current_dir(&discovered.pkg_dir);
  if discovered.runner == JsRunner::Rstest {
    cmd.arg("watch");
  }
  if let Some(target) = target(args) {
    cmd.env(TARGET_ENV, target);
  }
  if let Some(pattern) = &args.filter {
    cmd.arg(pattern);
  }
  cmd.args(&args.runner_args);
  cmd
    .stdin(Stdio::inherit())
    .stdout(Stdio::inherit())
    .stderr(Stdio::inherit());
  cmd
    .status()
    .map_err(|e| format!("failed to launch `{}`: {e}", discovered.bin.display()))
}

fn parse_report(runner: JsRunner, path: &Path) -> Option<(u64, u64, bool)> {
  let text = std::fs::read_to_string(path).ok()?;
  let v: Value = serde_json::from_str(&text).ok()?;
  match runner {
    JsRunner::Vitest => {
      let passed = v.get("numPassedTests")?.as_u64()?;
      let failed = v.get("numFailedTests")?.as_u64()?;
      let ok = v.get("success").and_then(Value::as_bool).unwrap_or(failed == 0);
      Some((passed, failed, ok))
    },
    JsRunner::Rstest => {
      let summary = v.get("summary")?;
      let passed = summary.get("passedTests")?.as_u64()?;
      let failed = summary.get("failedTests")?.as_u64()?;
      // Rstest 0.12 reports `pass`, 1.0 `passed`.
      let ok = v
        .get("status")
        .and_then(Value::as_str)
        .map_or(failed == 0, |s| matches!(s, "pass" | "passed"));
      Some((passed, failed, ok))
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parses_vitest_and_rstest_json_reports() {
    let dir = std::env::temp_dir().join(format!("pact-test-js-parse-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let vitest = dir.join("vitest.json");
    std::fs::write(&vitest, r#"{"numPassedTests":7,"numFailedTests":1,"success":false}"#).unwrap();
    assert_eq!(parse_report(JsRunner::Vitest, &vitest), Some((7, 1, false)));

    let rstest = dir.join("rstest.json");
    std::fs::write(
      &rstest,
      r#"{"tool":"rstest","status":"passed","summary":{"tests":5,"passedTests":5,"failedTests":0}}"#,
    )
    .unwrap();
    assert_eq!(parse_report(JsRunner::Rstest, &rstest), Some((5, 0, true)));
    std::fs::write(
      &rstest,
      r#"{"tool":"rstest","status":"pass","summary":{"tests":5,"passedTests":5,"failedTests":0}}"#,
    )
    .unwrap();
    assert_eq!(parse_report(JsRunner::Rstest, &rstest), Some((5, 0, true)));
    std::fs::write(
      &rstest,
      r#"{"tool":"rstest","status":"fail","summary":{"tests":5,"passedTests":5,"failedTests":0}}"#,
    )
    .unwrap();
    assert_eq!(parse_report(JsRunner::Rstest, &rstest), Some((5, 0, false)));
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn rstest_writes_its_json_report_beside_the_terminal_reporter() {
    let path = Path::new("/p/.pact/test/rstest.json");
    let file = json!(["json", { "outputPath": "/p/.pact/test/rstest.json" }]);
    assert_eq!(
      rstest_reporters(Format::Human, Reporter::Tree, path),
      json!(["default", file])
    );
    assert_eq!(
      rstest_reporters(Format::Human, Reporter::Dot, path),
      json!(["dot", file])
    );
    assert_eq!(rstest_reporters(Format::Json, Reporter::Tree, path), json!([file]));
  }

  #[test]
  fn detects_only_pact_toolbox_runner_packages() {
    let dir = std::env::temp_dir().join(format!("pact-test-js-detect-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let pkg = dir.join("package.json");

    // Plain vitest without @pact-toolbox/vitest is ignored (no surprise runs).
    std::fs::write(&pkg, r#"{"devDependencies":{"vitest":"^3.1.0"}}"#).unwrap();
    assert_eq!(detect_from_package_json(&pkg).unwrap(), None);

    // @pact-toolbox/vitest triggers Vitest.
    std::fs::write(&pkg, r#"{"devDependencies":{"@pact-toolbox/vitest":"^0.1.0"}}"#).unwrap();
    assert_eq!(detect_from_package_json(&pkg).unwrap(), Some(JsRunner::Vitest));

    // Both present returns an actionable error asking for `[test] js`.
    std::fs::write(
      &pkg,
      r#"{"devDependencies":{"@pact-toolbox/vitest":"^0.1.0","@pact-toolbox/rstest":"^0.1.0"}}"#,
    )
    .unwrap();
    assert!(detect_from_package_json(&pkg).unwrap_err().contains("[test] js"));
    let _ = std::fs::remove_dir_all(&dir);
  }
}

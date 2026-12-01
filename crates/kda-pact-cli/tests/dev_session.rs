//! Integration tests for `pact dev`'s bundler-plugin session contract:
//! `.pact/dev.lock` creation and stale cleanup, codegen sync after deploy
//! before `deployed` SSE, and `--parent-pid` automatic exit.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> std::io::Result<PathBuf> {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-dev-session-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir)?;
  Ok(dir)
}

struct Stop(Child);

impl Drop for Stop {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

#[test]
fn dev_writes_lock_runs_codegen_and_exits_when_parent_dies() {
  let dir = scratch("lifecycle").unwrap();
  let project = dir.join("demo");
  let status = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["new", "demo", "--contracts", "--no-git"])
    .current_dir(&dir)
    .stdin(Stdio::null())
    .status()
    .unwrap();
  assert!(status.success());

  // Configure fast local 1-chain port=0 and explicit [codegen].
  let manifest_path = project.join("pact.toml");
  let text = std::fs::read_to_string(&manifest_path).unwrap();
  let updated = format!(
    "{}\n[codegen]\nout = \"src/pact\"\nruntime = \"wasm\"\n",
    text.replace("chains = \"petersen\"", "chains = 1\nport = 0")
  );
  std::fs::write(&manifest_path, updated).unwrap();

  // Plant a stale `.pact/dev.lock` with a dead PID and unused port; `pact dev` must clean and replace it.
  std::fs::create_dir_all(project.join(".pact")).unwrap();
  std::fs::write(
    project.join(".pact/dev.lock"),
    r#"{"pid": 999999, "port": 1, "endpoint": "http://127.0.0.1:1"}"#,
  )
  .unwrap();

  #[cfg(unix)]
  {
    let mut dummy_parent = Stop(
      Command::new("sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap(),
    );
    let parent_pid = dummy_parent.0.id();

    let mut child = Stop(
      Command::new(env!("CARGO_BIN_EXE_pact"))
        .args(["dev", "--parent-pid", &parent_pid.to_string()])
        .current_dir(&project)
        .env("NO_COLOR", "1")
        .env("PACT_HOME", project.join(".pact-home"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap(),
    );

    let stdout = child.0.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut watching = false;
    while Instant::now() < deadline {
      line.clear();
      if reader.read_line(&mut line).unwrap() == 0 {
        break;
      }
      if line.contains("Watching for changes") {
        watching = true;
        break;
      }
    }
    assert!(watching, "pact dev did not reach watching state");

    // Lock file must hold our child's PID and a real bound port.
    let lock_raw = std::fs::read_to_string(project.join(".pact/dev.lock")).unwrap();
    let lock: serde_json::Value = serde_json::from_str(&lock_raw).unwrap();
    assert_eq!(lock["pid"].as_u64(), Some(u64::from(child.0.id())));
    assert!(lock["port"].as_u64().unwrap_or(0) > 0);

    // Codegen must have written `src/pact/index.ts` and `src/pact/demo.ts`.
    assert!(project.join("src/pact/index.ts").is_file());
    assert!(project.join("src/pact/demo.ts").is_file());

    // Starting a second `pact dev` while the first is live must fail cleanly.
    let dup = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["dev"])
      .current_dir(&project)
      .env("NO_COLOR", "1")
      .output()
      .unwrap();
    assert!(!dup.status.success());
    let dup_err = String::from_utf8_lossy(&dup.stderr);
    assert!(
      dup_err.contains("already running"),
      "expected already-running error, got: {dup_err}"
    );

    // Kill the parent process; `pact dev` should exit on its own and remove `.pact/dev.lock`.
    let _ = dummy_parent.0.kill();
    let _ = dummy_parent.0.wait();

    let exit_deadline = Instant::now() + Duration::from_secs(10);
    let mut exited = false;
    while Instant::now() < exit_deadline {
      if let Some(st) = child.0.try_wait().unwrap() {
        assert!(st.success(), "expected clean exit on parent death, got {st}");
        exited = true;
        break;
      }
      std::thread::sleep(Duration::from_millis(100));
    }
    assert!(exited, "pact dev did not exit after --parent-pid died");
    assert!(
      !project.join(".pact/dev.lock").exists(),
      ".pact/dev.lock should be removed on clean exit"
    );
  }
}

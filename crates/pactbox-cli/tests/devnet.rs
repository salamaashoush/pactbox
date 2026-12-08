//! Integration tests for `pact devnet` lifecycle & control commands and
//! `pact dev --network` CLI overrides (`--port`, `--indexer`, `--logs`).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> std::io::Result<PathBuf> {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-devnet-test-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir)?;
  Ok(dir)
}

fn pact(args: &[&str], dir: &Path, home: &Path) -> Output {
  match Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(args)
    .current_dir(dir)
    .env("NO_COLOR", "1")
    .env("PACT_HOME", home)
    .stdin(Stdio::null())
    .output()
  {
    Ok(o) => o,
    Err(e) => panic!("failed to run pact: {e}"),
  }
}

struct Stop(Child);

impl Drop for Stop {
  fn drop(&mut self) {
    let _ = self.0.kill();
    let _ = self.0.wait();
  }
}

struct CleanupDevnet {
  name: String,
  dir: PathBuf,
  home: PathBuf,
}

impl Drop for CleanupDevnet {
  fn drop(&mut self) {
    let _ = Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["devnet", "stop", "--name", &self.name])
      .current_dir(&self.dir)
      .env("NO_COLOR", "1")
      .env("PACT_HOME", &self.home)
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
  }
}

#[test]
fn devnet_detached_lifecycle_mine_snapshot_time_logs_and_reset() {
  let dir = scratch("lifecycle").unwrap();
  let home = dir.join("pact-home");
  let _guard = CleanupDevnet {
    name: "ci".to_owned(),
    dir: dir.clone(),
    home: home.clone(),
  };

  // 1. Start detached 2-chain devnet on an ephemeral port with indexer enabled by default.
  let start = pact(
    &[
      "devnet", "start", "--detach", "--name", "ci", "--chains", "2", "--port", "0",
    ],
    &dir,
    &home,
  );
  let stdout = String::from_utf8_lossy(&start.stdout);
  let stderr = String::from_utf8_lossy(&start.stderr);
  assert!(
    start.status.success(),
    "start failed:\nstdout: {stdout}\nstderr: {stderr}"
  );
  assert!(
    stdout.contains("Devnet running: ci (2 chains, `development`"),
    "{stdout}"
  );
  assert!(stdout.contains("Indexer"), "{stdout}");

  // 2. Starting the same name again while running must fail cleanly.
  let dup = pact(
    &["devnet", "start", "--detach", "--name", "ci", "--port", "0"],
    &dir,
    &home,
  );
  assert!(!dup.status.success());
  assert!(
    String::from_utf8_lossy(&dup.stderr).contains("already running"),
    "{}",
    String::from_utf8_lossy(&dup.stderr)
  );

  // 3. Status JSON reports running, live cut height, and GraphQL endpoint.
  let st = pact(&["devnet", "status", "--name", "ci", "--json"], &dir, &home);
  assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
  let parsed: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
  let entry = &parsed["devnets"][0];
  assert_eq!(entry["name"], "ci");
  assert_eq!(entry["running"], true);
  assert_eq!(entry["chains"], 2);
  assert!(entry["graphql"].as_str().unwrap_or("").ends_with("/graphql"));
  let h0 = entry["height"].as_u64().unwrap_or(0);

  // 4. Mine 2 rounds via `pact devnet mine`.
  let mine = pact(&["devnet", "mine", "2", "--name", "ci"], &dir, &home);
  assert!(mine.status.success(), "{}", String::from_utf8_lossy(&mine.stderr));
  assert!(String::from_utf8_lossy(&mine.stdout).contains("Mined 2 blocks across 2 chains"));

  let st2 = pact(&["devnet", "status", "--name", "ci", "--json"], &dir, &home);
  let parsed2: serde_json::Value = serde_json::from_slice(&st2.stdout).unwrap();
  let h1 = parsed2["devnets"][0]["height"].as_u64().unwrap_or(0);
  assert!(h1 > h0, "expected height to advance after mine ({h0} -> {h1})");

  // 5. Snapshot, advance time, and revert.
  let snap = pact(&["devnet", "snapshot", "--name", "ci"], &dir, &home);
  assert!(snap.status.success(), "{}", String::from_utf8_lossy(&snap.stderr));
  let snap_out = String::from_utf8_lossy(&snap.stdout);
  let snap_id = snap_out
    .trim()
    .strip_prefix("Snapshot ")
    .expect("expected `Snapshot <id>`");

  let tm = pact(&["devnet", "time", "--advance", "60", "--name", "ci"], &dir, &home);
  assert!(tm.status.success(), "{}", String::from_utf8_lossy(&tm.stderr));
  assert!(String::from_utf8_lossy(&tm.stdout).contains("Devnet clock:"));

  let rev = pact(&["devnet", "revert", snap_id, "--name", "ci"], &dir, &home);
  assert!(rev.status.success(), "{}", String::from_utf8_lossy(&rev.stderr));
  assert!(String::from_utf8_lossy(&rev.stdout).contains("Reverted to snapshot"));

  // 6. Logs contain the startup banner and pretty condensed request lines.
  let logs = pact(&["devnet", "logs", "--name", "ci", "-n", "100"], &dir, &home);
  assert!(logs.status.success(), "{}", String::from_utf8_lossy(&logs.stderr));
  let log_text = String::from_utf8_lossy(&logs.stdout);
  assert!(log_text.contains("Devnet running: ci"), "{log_text}");
  assert!(log_text.contains("/make-blocks"), "{log_text}");

  // 7. Stop and reset cleanly remove the process and instance directory.
  let stop = pact(&["devnet", "stop", "--name", "ci"], &dir, &home);
  assert!(stop.status.success(), "{}", String::from_utf8_lossy(&stop.stderr));
  assert!(String::from_utf8_lossy(&stop.stdout).contains("Stopped devnet"));

  let reset = pact(&["devnet", "reset", "--name", "ci"], &dir, &home);
  assert!(reset.status.success(), "{}", String::from_utf8_lossy(&reset.stderr));
  assert!(!home.join("devnet").join("ci").exists());
}

#[test]
fn dev_supports_port_indexer_and_pretty_logs_overrides() {
  let dir = scratch("dev-flags").unwrap();
  let home = dir.join("pact-home");
  let project = dir.join("demo");
  let init = pact(&["new", "demo", "--contracts", "--no-git"], &dir, &home);
  assert!(init.status.success(), "{}", String::from_utf8_lossy(&init.stderr));

  // Keep manifest fast (1 chain), and override port + indexer + logs on CLI.
  let manifest_path = project.join("pact.toml");
  let text = std::fs::read_to_string(&manifest_path).unwrap();
  std::fs::write(&manifest_path, text.replace("chains = \"petersen\"", "chains = 1")).unwrap();

  let mut child = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(["dev", "--network", "local", "--port", "0", "--indexer", "--logs"])
      .current_dir(&project)
      .env("NO_COLOR", "1")
      .env("PACT_HOME", &home)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::inherit())
      .spawn()
      .unwrap(),
  );

  let stdout = child.0.stdout.take().unwrap();
  let mut reader = BufReader::new(stdout);
  let mut line = String::new();
  let deadline = Instant::now() + Duration::from_secs(15);
  let mut saw_graphql = false;
  let mut saw_watching = false;
  while Instant::now() < deadline {
    line.clear();
    if reader.read_line(&mut line).unwrap() == 0 {
      break;
    }
    if line.contains("GraphQL at http://127.0.0.1:") {
      saw_graphql = true;
    }
    if line.contains("Watching for changes") {
      saw_watching = true;
      break;
    }
  }
  assert!(saw_graphql, "expected --indexer to print GraphQL URL");
  assert!(saw_watching, "expected pact dev to reach watching state");

  // `.pact/dev.json` must record the GraphQL indexer URL and `.pact/devnet.log` must exist.
  let dev_json: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(project.join(".pact/dev.json")).unwrap()).unwrap();
  assert!(dev_json["graphql"].as_str().unwrap_or("").ends_with("/graphql"));
  let log_text = std::fs::read_to_string(project.join(".pact/devnet.log")).unwrap();
  assert!(
    log_text.contains("ch 0"),
    "expected pretty request logs in .pact/devnet.log:\n{log_text}"
  );
}

#[test]
fn devnet_persist_survives_stop_and_restart_and_explicit_name_fails_when_stopped() {
  let dir = scratch("persist").unwrap();
  let home = dir.join("pact-home");
  let _guard = CleanupDevnet {
    name: "keep".to_owned(),
    dir: dir.clone(),
    home: home.clone(),
  };

  // 1. Start persisted 1-chain devnet in manual mining mode on an ephemeral port and mine 3 blocks.
  let start = pact(
    &[
      "devnet",
      "start",
      "--detach",
      "--name",
      "keep",
      "--chains",
      "1",
      "--port",
      "0",
      "--mining",
      "manual",
      "--persist",
    ],
    &dir,
    &home,
  );
  assert!(
    start.status.success(),
    "start failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&start.stdout),
    String::from_utf8_lossy(&start.stderr)
  );
  let mine = pact(&["devnet", "mine", "3", "--name", "keep"], &dir, &home);
  assert!(mine.status.success(), "{}", String::from_utf8_lossy(&mine.stderr));

  let st1 = pact(&["devnet", "status", "--name", "keep", "--json"], &dir, &home);
  let parsed1: serde_json::Value = serde_json::from_slice(&st1.stdout).unwrap();
  let h_before = parsed1["devnets"][0]["height"].as_u64().unwrap_or(0);
  assert!(h_before >= 3, "expected height >= 3 before stop, got {h_before}");

  // 2. Stop preserves `config.json` and `chains/`; `status` still shows `keep` as stopped.
  let stop = pact(&["devnet", "stop", "--name", "keep"], &dir, &home);
  assert!(stop.status.success(), "{}", String::from_utf8_lossy(&stop.stderr));

  let st_stopped = pact(&["devnet", "status", "--name", "keep", "--json"], &dir, &home);
  assert!(st_stopped.status.success());
  let parsed_stopped: serde_json::Value = serde_json::from_slice(&st_stopped.stdout).unwrap();
  assert_eq!(parsed_stopped["devnets"][0]["name"], "keep");
  assert_eq!(parsed_stopped["devnets"][0]["running"], false);
  assert_eq!(parsed_stopped["devnets"][0]["persist"], true);

  // 3. Explicit `--name keep` while stopped MUST fail (never fall back to default/1848).
  let bad_mine = pact(&["devnet", "mine", "1", "--name", "keep"], &dir, &home);
  assert!(!bad_mine.status.success());
  assert!(
    String::from_utf8_lossy(&bad_mine.stderr).contains("is not running"),
    "{}",
    String::from_utf8_lossy(&bad_mine.stderr)
  );

  // 4. Restart reuses saved config (`persist: true`, `chains: 1`) and resumes exact height!
  let restart = pact(&["devnet", "restart", "--name", "keep"], &dir, &home);
  assert!(
    restart.status.success(),
    "restart failed:\nstdout: {}\nstderr: {}",
    String::from_utf8_lossy(&restart.stdout),
    String::from_utf8_lossy(&restart.stderr)
  );

  let st2 = pact(&["devnet", "status", "--name", "keep", "--json"], &dir, &home);
  let parsed2: serde_json::Value = serde_json::from_slice(&st2.stdout).unwrap();
  assert_eq!(parsed2["devnets"][0]["running"], true);
  assert_eq!(parsed2["devnets"][0]["chains"], 1);
  assert_eq!(parsed2["devnets"][0]["persist"], true);
  let h_after = parsed2["devnets"][0]["height"].as_u64().unwrap_or(0);
  assert_eq!(
    h_after, h_before,
    "expected persisted devnet to resume at exact height {h_before}, got {h_after}"
  );

  // 5. Mining after restart continues cleanly without SQLite txid collisions.
  let mine2 = pact(&["devnet", "mine", "2", "--name", "keep"], &dir, &home);
  assert!(mine2.status.success(), "{}", String::from_utf8_lossy(&mine2.stderr));
  let st3 = pact(&["devnet", "status", "--name", "keep", "--json"], &dir, &home);
  let parsed3: serde_json::Value = serde_json::from_slice(&st3.stdout).unwrap();
  let h_final = parsed3["devnets"][0]["height"].as_u64().unwrap_or(0);
  assert_eq!(
    h_final,
    h_before + 2,
    "expected height to advance cleanly after restart"
  );
}

fn spawn_dev_and_wait(project: &Path, home: &Path, extra_args: &[&str]) -> Result<(Stop, serde_json::Value), String> {
  let mut args = vec!["dev", "--network", "local", "--port", "0"];
  args.extend_from_slice(extra_args);
  let mut child = Stop(
    Command::new(env!("CARGO_BIN_EXE_pact"))
      .args(&args)
      .current_dir(project)
      .env("NO_COLOR", "1")
      .env("PACT_HOME", home)
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::inherit())
      .spawn()
      .map_err(|e| format!("failed to spawn pact dev: {e}"))?,
  );

  let stdout = child.0.stdout.take().ok_or("missing stdout pipe")?;
  let mut reader = BufReader::new(stdout);
  let mut line = String::new();
  let deadline = Instant::now() + Duration::from_secs(15);
  let mut saw_watching = false;
  while Instant::now() < deadline {
    line.clear();
    if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
      break;
    }
    if line.contains("Watching for changes") {
      saw_watching = true;
      break;
    }
  }
  if !saw_watching {
    return Err(format!("expected `pact {}` to reach watching state", args.join(" ")));
  }
  let raw = std::fs::read_to_string(project.join(".pact/dev.json")).map_err(|e| e.to_string())?;
  let dev_json: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
  Ok((child, dev_json))
}

fn http_status(url: &str) -> Result<u16, String> {
  let agent: ureq::Agent = ureq::Agent::config_builder()
    .timeout_global(Some(Duration::from_secs(5)))
    .http_status_as_error(false)
    .build()
    .into();
  agent
    .get(url)
    .call()
    .map(|r| r.status().as_u16())
    .map_err(|e| format!("GET {url}: {e}"))
}

#[test]
fn dev_mounts_graphql_and_explorer_by_default_and_no_indexer_disables_graphql() {
  let dir = scratch("dev-default-indexer").unwrap();
  let home = dir.join("pact-home");
  let project = dir.join("demo");
  let init = pact(&["new", "demo", "--contracts", "--no-git"], &dir, &home);
  assert!(init.status.success(), "{}", String::from_utf8_lossy(&init.stderr));

  let manifest_path = project.join("pact.toml");
  let text = std::fs::read_to_string(&manifest_path).unwrap();
  std::fs::write(&manifest_path, text.replace("chains = \"petersen\"", "chains = 1")).unwrap();

  // Default `pact dev` enables the indexer (`/graphql` -> 200) and mounts `/explorer` (200).
  {
    let (_child, dev_json) = spawn_dev_and_wait(&project, &home, &[]).unwrap();
    let endpoint = dev_json["endpoint"].as_str().expect("endpoint in dev.json");
    assert_eq!(
      dev_json["graphql"].as_str(),
      Some(format!("{endpoint}/graphql").as_str())
    );
    assert_eq!(
      dev_json["explorer"].as_str(),
      Some(format!("{endpoint}/explorer").as_str())
    );
    assert_eq!(http_status(&format!("{endpoint}/graphql")).unwrap(), 200);
    assert_eq!(http_status(&format!("{endpoint}/explorer")).unwrap(), 200);
  }

  // `pact dev --no-indexer` disables `/graphql` (404) while `/explorer` stays 200.
  {
    let (_child, dev_json) = spawn_dev_and_wait(&project, &home, &["--no-indexer"]).unwrap();
    let endpoint = dev_json["endpoint"].as_str().expect("endpoint in dev.json");
    assert!(dev_json.get("graphql").is_none(), "unexpected graphql in {dev_json}");
    assert_eq!(
      dev_json["explorer"].as_str(),
      Some(format!("{endpoint}/explorer").as_str())
    );
    assert_eq!(http_status(&format!("{endpoint}/graphql")).unwrap(), 404);
    assert_eq!(http_status(&format!("{endpoint}/explorer")).unwrap(), 200);
  }
}

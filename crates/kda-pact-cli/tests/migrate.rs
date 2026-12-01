//! Integration tests for `pact migrate` (legacy `pact-toolbox.config.*` -> `pact.toml`).

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch(tag: &str) -> std::io::Result<PathBuf> {
  let id = COUNTER.fetch_add(1, Ordering::Relaxed);
  let dir = std::env::temp_dir().join(format!("pact-migrate-{tag}-{}-{id}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir)?;
  Ok(dir)
}

#[test]
fn migrates_legacy_pact_toolbox_config_and_package_scripts() {
  let dir = scratch("legacy").unwrap();
  std::fs::create_dir_all(dir.join("pact")).unwrap();
  std::fs::write(
    dir.join("pact-toolbox.config.ts"),
    r#"import { defineConfig } from "pact-toolbox";
export default defineConfig({
  contractsDir: "./pact",
  namespace: "todos",
  outDir: "./src/generated",
  networks: {
    local: { port: 8080 },
    testnet: { networkId: "testnet06", rpcUrl: "https://api.testnet.chainweb-community.org" },
  },
});
"#,
  )
  .unwrap();
  std::fs::write(
    dir.join("package.json"),
    r#"{
  "name": "@acme/todos",
  "scripts": {
    "dev": "pact-toolbox start",
    "test": "pact-toolbox test",
    "prelude": "pact-toolbox prelude"
  },
  "devDependencies": {
    "vitest": "^3.0.0"
  }
}
"#,
  )
  .unwrap();

  // Dry run must preview without creating pact.toml.
  let dry = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["migrate", "--dry-run"])
    .current_dir(&dir)
    .output()
    .unwrap();
  assert!(dry.status.success(), "{}", String::from_utf8_lossy(&dry.stderr));
  assert!(!dir.join("pact.toml").exists());

  // Real migration writes valid pact.toml and rewrites package.json scripts.
  let run = Command::new(env!("CARGO_BIN_EXE_pact"))
    .args(["migrate"])
    .current_dir(&dir)
    .output()
    .unwrap();
  assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));

  let manifest_raw = std::fs::read_to_string(dir.join("pact.toml")).unwrap();
  let manifest = kda_pact_project::Manifest::parse("pact.toml", &manifest_raw).unwrap();
  let project = manifest.project.unwrap();
  assert_eq!(project.name, "todos");
  assert_eq!(project.namespace, "todos");
  assert_eq!(manifest.codegen.out, "src/generated");
  assert_eq!(
    manifest.test.js,
    kda_pact_project::TestJs::Runner(kda_pact_project::JsRunner::Vitest)
  );

  let pkg: serde_json::Value =
    serde_json::from_str(&std::fs::read_to_string(dir.join("package.json")).unwrap()).unwrap();
  assert_eq!(pkg["scripts"]["dev"], "pact dev");
  assert_eq!(pkg["scripts"]["test"], "pact test");
  assert!(pkg["scripts"].get("prelude").is_none());

  let _ = std::fs::remove_dir_all(&dir);
}

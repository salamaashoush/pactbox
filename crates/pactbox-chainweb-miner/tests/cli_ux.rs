//! End-to-end CLI UX tests for `pactbox-chainweb-miner`: help grouping,
//! human TTY vs off-TTY/agent/NO_COLOR policy, JSON outputs, and stderr errors.

#[cfg(test)]
mod tests {
  use std::process::Command;

  use pactbox_value::json::Json;

  fn miner() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pactbox-chainweb-miner"))
  }

  #[test]
  fn help_shows_grouped_sections() {
    let out = miner().arg("--help").output().expect("run --help");
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    for section in ["Connection:", "Miner:", "Output:", "Utilities:", "Stratum & On-Demand:"] {
      assert!(text.contains(section), "missing {section} in:\n{text}");
    }
    assert!(text.contains("--color"));
    assert!(text.contains("--quiet"));
    assert!(text.contains("--list-devices"));
    assert!(text.contains("--benchmark"));
  }

  #[test]
  fn print_config_yaml_and_json() {
    let yaml = miner()
      .args(["--print-config", "-w", "cpu"])
      .output()
      .expect("print-config yaml");
    assert!(yaml.status.success());
    let text = String::from_utf8_lossy(&yaml.stdout);
    assert!(text.contains("worker: cpu\n"));
    assert!(!text.contains('\x1b'));

    let json = miner()
      .args(["--print-config", "--json", "-w", "cpu"])
      .output()
      .expect("print-config json");
    assert!(json.status.success());
    let body = String::from_utf8_lossy(&json.stdout);
    let parsed = Json::parse(body.trim()).expect("valid JSON");
    assert_eq!(parsed.get("worker").and_then(Json::as_str), Some("cpu"));
  }

  #[test]
  fn generate_key_plain_rich_and_json() {
    let plain = miner()
      .arg("--generate-key")
      .env("CLAUDECODE", "1")
      .output()
      .expect("generate-key plain");
    assert!(plain.status.success());
    let text = String::from_utf8_lossy(&plain.stdout);
    assert!(text.contains("public:  "));
    assert!(text.contains("private: "));
    assert!(!text.contains('\x1b'));

    let rich = miner()
      .args(["--generate-key", "--color", "always"])
      .output()
      .expect("generate-key rich");
    assert!(rich.status.success());
    let rich_text = String::from_utf8_lossy(&rich.stdout);
    assert!(rich_text.contains("Generated Ed25519 Keypair"));
    assert!(rich_text.contains('\x1b'));

    let json = miner()
      .args(["--generate-key", "--json"])
      .output()
      .expect("generate-key json");
    assert!(json.status.success());
    let parsed = Json::parse(String::from_utf8_lossy(&json.stdout).trim()).expect("valid JSON");
    let pub_key = parsed.get("public").and_then(Json::as_str).expect("public");
    assert_eq!(
      parsed.get("account").and_then(Json::as_str),
      Some(format!("k:{pub_key}").as_str())
    );
  }

  #[test]
  fn list_devices_respects_agent_no_color_and_json() {
    let agent = miner()
      .arg("--list-devices")
      .env("PACT_IN_AGENT_SESSION", "1")
      .env("NO_COLOR", "1")
      .output()
      .expect("list-devices agent");
    assert!(agent.status.success());
    let text = String::from_utf8_lossy(&agent.stdout);
    assert!(text.contains("CPU:"));
    assert!(!text.contains('\x1b'));

    let rich = miner()
      .args(["--list-devices", "--color", "always"])
      .output()
      .expect("list-devices rich");
    assert!(rich.status.success());
    let rich_text = String::from_utf8_lossy(&rich.stdout);
    assert!(rich_text.contains("Mining Devices"));
    assert!(rich_text.contains('\x1b'));

    let json = miner()
      .args(["--list-devices", "--json"])
      .output()
      .expect("list-devices json");
    assert!(json.status.success());
    let parsed = Json::parse(String::from_utf8_lossy(&json.stdout).trim()).expect("valid JSON");
    assert!(parsed.get("cpu").is_some());
    assert!(parsed.get("gpus").and_then(Json::as_array).is_some());
  }

  #[test]
  fn errors_format_for_tty_and_off_tty_stderr() {
    let plain = miner()
      .args(["--config-file", "/nonexistent-pactbox-miner-test.yaml"])
      .env("NO_COLOR", "1")
      .output()
      .expect("missing config plain");
    assert!(!plain.status.success());
    let err = String::from_utf8_lossy(&plain.stderr);
    assert!(err.starts_with("pactbox-chainweb-miner: "), "{err}");
    assert!(!err.contains('\x1b'));

    let rich = miner()
      .args([
        "--config-file",
        "/nonexistent-pactbox-miner-test.yaml",
        "--color",
        "always",
      ])
      .output()
      .expect("missing config rich");
    assert!(!rich.status.success());
    let err = String::from_utf8_lossy(&rich.stderr);
    assert!(err.contains('✗'), "{err}");
    assert!(err.contains('\x1b'), "{err}");
  }
}

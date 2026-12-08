//! End-to-end CLI presentation, help styling, color policy, and agent-mode
//! tests for the `pactbox-chainweb-indexer` binary.

use std::error::Error;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_pactbox-chainweb-indexer");

#[test]
fn help_lists_grouped_flags_and_global_output_options() -> Result<(), Box<dyn Error>> {
  let out = Command::new(BIN).arg("--help").env("NO_COLOR", "1").output()?;
  assert!(out.status.success());
  let stdout = String::from_utf8(out.stdout)?;
  assert!(!stdout.contains('\x1b'), "NO_COLOR help must contain no ANSI: {stdout}");
  for expected in [
    "Network & Source:",
    "Storage & Indexing:",
    "Server:",
    "Output:",
    "--chainweb-version <NETWORK>",
    "--node <URL>",
    "--indexer-database <PATH>",
    "--indexer-floor <HEIGHT>",
    "--from-genesis",
    "--service-interface <ADDR>",
    "--service-port <PORT>",
    "--enable-indexer-rest",
    "--color <WHEN>",
    "-q, --quiet",
  ] {
    assert!(stdout.contains(expected), "missing `{expected}` in help:\n{stdout}");
  }
  Ok(())
}

#[test]
fn version_flag_prints_binary_version() -> Result<(), Box<dyn Error>> {
  let out = Command::new(BIN).arg("--version").output()?;
  assert!(out.status.success());
  let stdout = String::from_utf8(out.stdout)?;
  assert!(stdout.starts_with("pactbox-chainweb-indexer "));
  Ok(())
}

#[test]
fn unknown_network_is_plain_zero_ansi_in_agent_sessions_and_no_color() -> Result<(), Box<dyn Error>> {
  for (env_key, env_val) in [
    ("CLAUDECODE", "1"),
    ("CURSOR_AGENT", "1"),
    ("CODEX_CI", "1"),
    ("PACT_IN_AGENT_SESSION", "1"),
    ("NO_COLOR", "1"),
  ] {
    let out = Command::new(BIN)
      .args([
        "--chainweb-version",
        "not-a-network",
        "--node",
        "http://127.0.0.1:1848",
        "--indexer-database",
        "/tmp/unused.sqlite",
      ])
      .env_remove("CLICOLOR_FORCE")
      .env_remove("FORCE_COLOR")
      .env(env_key, env_val)
      .output()?;
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(
      !stderr.contains('\x1b'),
      "{env_key}={env_val} must emit zero ANSI, got: {stderr:?}"
    );
    assert!(
      stderr.contains("pactbox-chainweb-indexer: unknown network `not-a-network`"),
      "unexpected stderr for {env_key}: {stderr}"
    );
    assert!(stderr.contains("networks: mainnet01, testnet04, testnet06, development, recap-development"));
  }
  Ok(())
}

#[test]
fn color_always_emits_styled_error_glyph_and_try_block() -> Result<(), Box<dyn Error>> {
  let out = Command::new(BIN)
    .args([
      "--color",
      "always",
      "--chainweb-version",
      "not-a-network",
      "--node",
      "http://127.0.0.1:1848",
      "--indexer-database",
      "/tmp/unused.sqlite",
    ])
    .output()?;
  assert!(!out.status.success());
  let stderr = String::from_utf8(out.stderr)?;
  assert!(stderr.contains('\x1b'), "expected ANSI styling with --color always");
  let plain = console::strip_ansi_codes(&stderr);
  assert!(plain.contains("✗ unknown network `not-a-network`"), "got: {plain}");
  assert!(plain.contains("▸ Try"), "got: {plain}");
  assert!(plain.contains("networks:"), "got: {plain}");
  Ok(())
}

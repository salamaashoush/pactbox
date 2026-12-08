//! End-to-end CLI presentation tests for `pactbox-chainweb-node`: help styling,
//! `--color <auto|always|never>` (plus legacy `true`/`false`), coding-agent &
//! `NO_COLOR` suppression, `--quiet`, `--print-config` purity, JSON log purity,
//! compact summaries, and error formatting.

#[cfg(test)]
mod tests {
  use std::path::PathBuf;
  use std::process::Command;

  use pactbox_value::json::Json;

  fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pactbox-chainweb-node"));
    for key in [
      "NO_COLOR",
      "CLICOLOR_FORCE",
      "FORCE_COLOR",
      "CLAUDECODE",
      "CURSOR_AGENT",
      "CODEX_CI",
      "CODEX_SANDBOX",
      "PACT_IN_AGENT_SESSION",
      "CI",
    ] {
      cmd.env_remove(key);
    }
    cmd
  }

  fn has_ansi(text: &str) -> bool {
    text.contains("\x1b[")
  }

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pactbox-chainweb-node-ux-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
  }

  #[test]
  fn help_shows_global_flags_headings_and_obeys_color_policy() {
    let plain = bin().arg("--help").output().expect("run --help");
    assert!(plain.status.success());
    let stdout = String::from_utf8_lossy(&plain.stdout);
    assert!(!has_ansi(&stdout), "piped --help must be ANSI-free:\n{stdout}");
    assert!(stdout.contains("--color <WHEN>"), "{stdout}");
    assert!(stdout.contains("--quiet"), "{stdout}");

    let run_help = bin().args(["run", "--help"]).output().expect("run help");
    assert!(run_help.status.success());
    let run_stdout = String::from_utf8_lossy(&run_help.stdout);
    for heading in [
      "Configuration:",
      "P2P Networking:",
      "Service API:",
      "Mining:",
      "Payload Providers:",
      "Logging:",
      "Global:",
    ] {
      assert!(run_stdout.contains(heading), "missing {heading} in:\n{run_stdout}");
    }

    let styled = bin()
      .args(["--color", "always", "--help"])
      .output()
      .expect("styled --help");
    assert!(styled.status.success());
    let styled_out = String::from_utf8_lossy(&styled.stdout);
    assert!(has_ansi(&styled_out), "expected ANSI with --color always");

    let agent = bin()
      .env("CLAUDECODE", "1")
      .arg("--help")
      .output()
      .expect("agent --help");
    assert!(agent.status.success());
    assert!(!has_ansi(&String::from_utf8_lossy(&agent.stdout)));
  }

  #[test]
  fn print_config_accepts_global_and_legacy_color_flags_without_ansi() {
    let out = bin()
      .args(["--color", "always", "run", "--print-config"])
      .output()
      .expect("print-config");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!has_ansi(&stdout), "--print-config must stay pure YAML");
    assert!(stdout.contains("    color: 'true'\n"), "{stdout}");

    let legacy = bin()
      .args(["run", "--color", "false", "--print-config"])
      .output()
      .expect("legacy color false");
    assert!(legacy.status.success());
    let legacy_out = String::from_utf8_lossy(&legacy.stdout);
    assert!(!has_ansi(&legacy_out));
    assert!(legacy_out.contains("    color: 'false'\n"), "{legacy_out}");
  }

  #[test]
  fn errors_format_cleanly_on_and_off_color() {
    let plain = bin()
      .args(["run", "--chainweb-version", "no-such-net"])
      .output()
      .expect("bad version");
    assert!(!plain.status.success());
    let stderr = String::from_utf8_lossy(&plain.stderr);
    assert!(!has_ansi(&stderr), "piped error must be ANSI-free:\n{stderr}");
    assert!(
      stderr.contains("pactbox-chainweb-node: unknown network no-such-net"),
      "{stderr}"
    );

    let colored = bin()
      .args(["--color", "always", "run", "--chainweb-version", "no-such-net"])
      .output()
      .expect("colored error");
    assert!(!colored.status.success());
    let c_err = String::from_utf8_lossy(&colored.stderr);
    assert!(has_ansi(&c_err), "expected ANSI error with --color always:\n{c_err}");
    assert!(c_err.contains('✗'), "{c_err}");
    assert!(c_err.contains("unknown network no-such-net"), "{c_err}");
  }

  #[test]
  fn compact_renders_rich_summary_and_keeps_json_and_agent_clean() {
    let dir = temp_dir("compact");
    let dir_str = dir.to_str().expect("utf8 path");

    // Rich output via --color always.
    let rich = bin()
      .args([
        "--color",
        "always",
        "compact",
        "--chainweb-version",
        "development",
        "--database-directory",
        dir_str,
      ])
      .output()
      .expect("rich compact");
    assert!(rich.status.success(), "{}", String::from_utf8_lossy(&rich.stderr));
    let rich_out = String::from_utf8_lossy(&rich.stdout);
    assert!(has_ansi(&rich_out), "expected ANSI in rich compact:\n{rich_out}");
    assert!(rich_out.contains("▸"), "{rich_out}");
    assert!(rich_out.contains("Chainweb Compact"), "{rich_out}");
    assert!(rich_out.contains("Database:"), "{rich_out}");
    assert!(rich_out.contains("Not enough history"), "{rich_out}");

    // Quiet suppresses banner even with --color always.
    let quiet = bin()
      .args([
        "--color",
        "always",
        "--quiet",
        "compact",
        "--chainweb-version",
        "development",
        "--database-directory",
        dir_str,
      ])
      .output()
      .expect("quiet compact");
    assert!(quiet.status.success());
    let quiet_out = String::from_utf8_lossy(&quiet.stdout);
    assert!(!quiet_out.contains("Chainweb Compact"), "{quiet_out}");

    // Agent session stays completely free of ANSI and decorative headers.
    let agent = bin()
      .env("CLAUDECODE", "1")
      .args([
        "compact",
        "--chainweb-version",
        "development",
        "--database-directory",
        dir_str,
      ])
      .output()
      .expect("agent compact");
    assert!(agent.status.success());
    let agent_out = String::from_utf8_lossy(&agent.stdout);
    assert!(!has_ansi(&agent_out), "agent output must be ANSI-free:\n{agent_out}");
    assert!(!agent_out.contains("Chainweb Compact"), "{agent_out}");

    // JSON log format stays strictly valid newline-delimited JSON with no ANSI even with --color always.
    let json_run = bin()
      .args([
        "--color",
        "always",
        "compact",
        "--chainweb-version",
        "development",
        "--database-directory",
        dir_str,
        "--log-format",
        "json",
      ])
      .output()
      .expect("json compact");
    assert!(json_run.status.success());
    let json_out = String::from_utf8_lossy(&json_run.stdout);
    assert!(!has_ansi(&json_out), "JSON logs must never contain ANSI:\n{json_out}");
    let lines: Vec<&str> = json_out.lines().filter(|l| !l.trim().is_empty()).collect();
    assert!(!lines.is_empty(), "expected at least one JSON log line");
    for line in lines {
      assert!(Json::parse(line).is_some(), "invalid JSON log line: {line}");
    }

    let _ = std::fs::remove_dir_all(&dir);
  }
}

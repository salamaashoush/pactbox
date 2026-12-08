//! Compiled-in registry of managed `PactBox` Rust toolchain binaries.

use std::fmt;

/// Default GitHub repository hosting unified lockstep releases.
pub const DEFAULT_REPO: &str = "salamaashoush/pactbox";

/// All five release target triples matching `.github/workflows/release.yml`.
pub const SUPPORTED_TARGETS: &[&str] = &[
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
  "x86_64-pc-windows-msvc",
];

/// GitHub `owner/repo` hosting `PactBox` releases (`PACTUP_REPO` overrides).
#[must_use]
pub fn default_repo() -> String {
  std::env::var("PACTUP_REPO")
    .ok()
    .filter(|s| !s.trim().is_empty())
    .unwrap_or_else(|| DEFAULT_REPO.to_owned())
}

/// Archive extension for `target` (`zip` on Windows, `tar.gz` on Unix).
#[must_use]
pub fn archive_ext(target: &str) -> &'static str {
  if target.contains("windows") { "zip" } else { "tar.gz" }
}

/// Unified bundle archive name carrying all five `PactBox` binaries under `bin/`.
#[must_use]
pub fn bundle_asset_name(target: &str) -> String {
  format!("pactbox-{target}.{}", archive_ext(target))
}

/// Individual archive name carrying the `pactup` binary at archive root.
#[must_use]
pub fn pactup_asset_name(target: &str) -> String {
  format!("pactup-{target}.{}", archive_ext(target))
}

/// Executable filename for `pactup` on `target`.
#[must_use]
pub fn pactup_binary_name(target: &str) -> &'static str {
  if target.contains("windows") {
    "pactup.exe"
  } else {
    "pactup"
  }
}

/// Managed `PactBox` toolchain binaries installed and switched by `pactup`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
  Pact,
  ChainwebNode,
  ChainwebMiner,
  ChainwebIndexer,
}

impl Tool {
  pub const ALL: [Self; 4] = [
    Self::Pact,
    Self::ChainwebNode,
    Self::ChainwebMiner,
    Self::ChainwebIndexer,
  ];

  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    match name.trim().to_ascii_lowercase().as_str() {
      "pact" => Some(Self::Pact),
      "chainweb-node" | "node" | "pactbox-chainweb-node" => Some(Self::ChainwebNode),
      "pactbox-chainweb-miner" | "chainweb-miner" | "miner" | "kda-chainweb-miner" => Some(Self::ChainwebMiner),
      "pactbox-chainweb-indexer" | "chainweb-indexer" | "indexer" => Some(Self::ChainwebIndexer),
      _ => None,
    }
  }

  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Pact => "pact",
      Self::ChainwebNode => "chainweb-node",
      Self::ChainwebMiner => "pactbox-chainweb-miner",
      Self::ChainwebIndexer => "pactbox-chainweb-indexer",
    }
  }

  #[must_use]
  pub const fn description(self) -> &'static str {
    match self {
      Self::Pact => "Pact 5 CLI, REPL, test runner, formatter, verifier, devnet & LSP",
      Self::ChainwebNode => "Full Chainweb consensus + Revolution EVM node",
      Self::ChainwebMiner => "CPU/GPU/Stratum proof-of-work mining client",
      Self::ChainwebIndexer => "SQLite GraphQL & chainweb-data REST indexer",
    }
  }

  #[must_use]
  pub fn binary_name(self, target: &str) -> String {
    if target.contains("windows") {
      format!("{}.exe", self.name())
    } else {
      self.name().to_owned()
    }
  }

  /// Expected release archive filename for `target`.
  #[must_use]
  pub fn asset_name(self, target: &str) -> String {
    format!("{}-{target}.{}", self.name(), archive_ext(target))
  }

  /// GitHub `owner/repo` hosting releases for this tool (`PACTUP_REPO` overrides).
  #[must_use]
  pub fn repo(self) -> String {
    let _ = self;
    default_repo()
  }
}

impl fmt::Display for Tool {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.name())
  }
}

/// Preset installation profiles offered by `pactup init`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
  /// All four managed binaries (`pact`, `chainweb-node`, `pactbox-chainweb-miner`, `pactbox-chainweb-indexer`).
  Complete,
  /// Only the `pact` CLI binary.
  Minimal,
}

impl Profile {
  #[must_use]
  pub fn parse(raw: &str) -> Option<Self> {
    match raw.trim().to_ascii_lowercase().as_str() {
      "complete" | "all" | "full" | "default" => Some(Self::Complete),
      "minimal" | "pact" | "cli" => Some(Self::Minimal),
      _ => None,
    }
  }

  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Complete => "complete",
      Self::Minimal => "minimal",
    }
  }

  #[must_use]
  pub fn tools(self) -> Vec<Tool> {
    match self {
      Self::Complete => Tool::ALL.to_vec(),
      Self::Minimal => vec![Tool::Pact],
    }
  }
}

impl fmt::Display for Profile {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.name())
  }
}

/// Parses a comma-separated list of tools (or `all` / `minimal`) into deduplicated `Tool`s.
///
/// # Errors
///
/// Empty list or unknown tool name.
pub fn parse_tool_list(raw: &str) -> Result<Vec<Tool>, String> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return Err("empty tool list; expected `all`, `minimal`, or comma-separated tool names".to_owned());
  }
  if let Some(profile) = Profile::parse(trimmed) {
    return Ok(profile.tools());
  }
  let mut out = Vec::new();
  for part in trimmed.split(',') {
    let token = part.trim();
    if token.is_empty() {
      continue;
    }
    if token.eq_ignore_ascii_case("all") {
      for t in Tool::ALL {
        if !out.contains(&t) {
          out.push(t);
        }
      }
      continue;
    }
    let tool = Tool::parse(token).ok_or_else(|| {
      format!(
        "unknown tool `{token}`; expected one of: all, pact, chainweb-node, pactbox-chainweb-miner, pactbox-chainweb-indexer"
      )
    })?;
    if !out.contains(&tool) {
      out.push(tool);
    }
  }
  if out.is_empty() {
    return Err("no tools selected".to_owned());
  }
  Ok(out)
}

/// Detects the current host target triple matching the five release targets.
///
/// # Errors
///
/// Unsupported OS/architecture combination.
pub fn host_target() -> Result<&'static str, String> {
  if let Ok(overridden) = std::env::var("PACTUP_TARGET") {
    for &t in SUPPORTED_TARGETS {
      if t == overridden {
        return Ok(t);
      }
    }
    return Err(format!(
      "unsupported PACTUP_TARGET `{overridden}`; expected one of: {}",
      SUPPORTED_TARGETS.join(", ")
    ));
  }
  match (std::env::consts::OS, std::env::consts::ARCH) {
    ("macos", "aarch64") => Ok("aarch64-apple-darwin"),
    ("macos", "x86_64") => Ok("x86_64-apple-darwin"),
    ("linux", "x86_64") => Ok("x86_64-unknown-linux-gnu"),
    ("linux", "aarch64") => Ok("aarch64-unknown-linux-gnu"),
    ("windows", "x86_64") => Ok("x86_64-pc-windows-msvc"),
    (os, arch) => Err(format!(
      "no prebuilt release target for {arch}-{os}; supported targets: {}",
      SUPPORTED_TARGETS.join(", ")
    )),
  }
}

//! Compiled-in registry of managed Kadena Rust toolchain binaries.

use std::fmt;

/// Default GitHub repository hosting unified lockstep releases (`editors/README.md`).
pub const DEFAULT_REPO: &str = "salamaashoush/pactbox";

/// All five release target triples matching `editors/README.md`.
pub const SUPPORTED_TARGETS: &[&str] = &[
  "aarch64-apple-darwin",
  "x86_64-apple-darwin",
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
  "x86_64-pc-windows-msvc",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
  Pact,
  ChainwebNode,
  ChainwebMiner,
}

impl Tool {
  pub const ALL: [Self; 3] = [Self::Pact, Self::ChainwebNode, Self::ChainwebMiner];

  #[must_use]
  pub fn parse(name: &str) -> Option<Self> {
    match name {
      "pact" => Some(Self::Pact),
      "chainweb-node" => Some(Self::ChainwebNode),
      "pactbox-chainweb-miner" | "chainweb-miner" | "kda-chainweb-miner" => Some(Self::ChainwebMiner),
      _ => None,
    }
  }

  #[must_use]
  pub const fn name(self) -> &'static str {
    match self {
      Self::Pact => "pact",
      Self::ChainwebNode => "chainweb-node",
      Self::ChainwebMiner => "pactbox-chainweb-miner",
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

  /// Expected release archive filename for `target` (matches `editors/README.md`).
  #[must_use]
  pub fn asset_name(self, target: &str) -> String {
    let ext = if target.contains("windows") { "zip" } else { "tar.gz" };
    format!("{}-{target}.{ext}", self.name())
  }

  /// GitHub `owner/repo` hosting releases for this tool (`PACTUP_REPO` overrides).
  #[must_use]
  pub fn repo(self) -> String {
    let _ = self;
    std::env::var("PACTUP_REPO")
      .ok()
      .filter(|s| !s.trim().is_empty())
      .unwrap_or_else(|| DEFAULT_REPO.to_owned())
  }
}

impl fmt::Display for Tool {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.name())
  }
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

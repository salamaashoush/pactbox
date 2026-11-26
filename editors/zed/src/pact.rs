use std::fs;

use zed_extension_api::{self as zed, LanguageServerId, Result, serde_json, settings::LspSettings};

const SERVER: &str = "pact";
const RELEASES: &str = "salamaashoush/kadena-rs";

#[derive(Default)]
struct PactExtension {
  downloaded: Option<String>,
}

/// The release asset that carries `pact` for a platform: the contract in
/// `editors/README.md`.
fn asset_name(os: zed::Os, arch: zed::Architecture) -> Option<String> {
  let arch = match arch {
    zed::Architecture::Aarch64 => "aarch64",
    zed::Architecture::X8664 => "x86_64",
    zed::Architecture::X86 => return None,
  };
  Some(match os {
    zed::Os::Mac => format!("pact-{arch}-apple-darwin.tar.gz"),
    zed::Os::Linux => format!("pact-{arch}-unknown-linux-gnu.tar.gz"),
    zed::Os::Windows => format!("pact-{arch}-pc-windows-msvc.zip"),
  })
}

fn binary_name(os: zed::Os) -> &'static str {
  match os {
    zed::Os::Windows => "pact.exe",
    zed::Os::Mac | zed::Os::Linux => "pact",
  }
}

impl PactExtension {
  /// The configured binary, else `pact` on the worktree's `PATH`, else the
  /// latest release, downloaded once into the extension's directory.
  fn binary(&mut self, id: &LanguageServerId, worktree: &zed::Worktree, configured: Option<String>) -> Result<String> {
    if let Some(path) = configured {
      return Ok(path);
    }
    if let Some(path) = worktree.which("pact") {
      return Ok(path);
    }
    if let Some(path) = &self.downloaded
      && fs::metadata(path).is_ok_and(|m| m.is_file())
    {
      return Ok(path.clone());
    }
    let path = download(id).map_err(|e| {
      format!(
        "`pact` is not on PATH and could not be downloaded ({e}). Install it with `cargo install --git https://github.com/{RELEASES} kda-pact-cli`, or set lsp.pact.binary.path."
      )
    })?;
    self.downloaded = Some(path.clone());
    Ok(path)
  }
}

fn download(id: &LanguageServerId) -> Result<String> {
  let (os, arch) = zed::current_platform();
  let name = asset_name(os, arch).ok_or("no release is built for this platform")?;
  zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::CheckingForUpdate);
  let release = zed::latest_github_release(
    RELEASES,
    zed::GithubReleaseOptions {
      require_assets: true,
      pre_release: false,
    },
  )?;
  let asset = release
    .assets
    .iter()
    .find(|a| a.name == name)
    .ok_or_else(|| format!("release {} has no asset {name}", release.version))?;
  let dir = format!("pact-{}", release.version);
  let binary = format!("{dir}/{}", binary_name(os));
  if !fs::metadata(&binary).is_ok_and(|m| m.is_file()) {
    zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::Downloading);
    let kind = match os {
      zed::Os::Windows => zed::DownloadedFileType::Zip,
      zed::Os::Mac | zed::Os::Linux => zed::DownloadedFileType::GzipTar,
    };
    zed::download_file(&asset.download_url, &dir, kind)?;
    zed::make_file_executable(&binary)?;
    // Earlier versions are no longer run.
    for entry in fs::read_dir(".").map_err(|e| e.to_string())?.flatten() {
      if entry.file_name().to_str() != Some(dir.as_str()) {
        fs::remove_dir_all(entry.path()).ok();
      }
    }
  }
  zed::set_language_server_installation_status(id, &zed::LanguageServerInstallationStatus::None);
  Ok(binary)
}

impl zed::Extension for PactExtension {
  fn new() -> Self {
    Self::default()
  }

  fn language_server_command(&mut self, id: &LanguageServerId, worktree: &zed::Worktree) -> Result<zed::Command> {
    let binary = LspSettings::for_worktree(SERVER, worktree)
      .ok()
      .and_then(|settings| settings.binary);
    let command = self.binary(id, worktree, binary.as_ref().and_then(|b| b.path.clone()))?;
    let args = binary
      .as_ref()
      .and_then(|b| b.arguments.clone())
      .unwrap_or_else(|| vec!["lsp".to_string()]);
    let mut env = worktree.shell_env();
    if let Some(extra) = binary.and_then(|b| b.env) {
      env.extend(extra);
    }
    Ok(zed::Command { command, args, env })
  }

  fn language_server_workspace_configuration(
    &mut self,
    _id: &LanguageServerId,
    worktree: &zed::Worktree,
  ) -> Result<Option<serde_json::Value>> {
    let settings = LspSettings::for_worktree(SERVER, worktree)
      .ok()
      .and_then(|s| s.settings)
      .unwrap_or_else(|| serde_json::json!({}));
    Ok(Some(serde_json::json!({ "pact": settings })))
  }
}

zed::register_extension!(PactExtension);

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn asset_names_follow_the_release_contract() {
    use zed::{Architecture as A, Os};
    assert_eq!(
      asset_name(Os::Mac, A::Aarch64).unwrap(),
      "pact-aarch64-apple-darwin.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Mac, A::X8664).unwrap(),
      "pact-x86_64-apple-darwin.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Linux, A::X8664).unwrap(),
      "pact-x86_64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Linux, A::Aarch64).unwrap(),
      "pact-aarch64-unknown-linux-gnu.tar.gz"
    );
    assert_eq!(
      asset_name(Os::Windows, A::X8664).unwrap(),
      "pact-x86_64-pc-windows-msvc.zip"
    );
    assert_eq!(asset_name(Os::Linux, A::X86), None);
  }
}

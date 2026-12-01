//! Local installation store: `versions/`, `aliases/`, `bin/`, and atomic archive install.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::github::{Release, ReleasesClient, parse_sha256sums, verify_sha256};
use crate::registry::{Tool, host_target};
use crate::version::Version;

/// On-disk layout for `pactup`.
#[derive(Clone, Debug)]
pub struct Store {
  pub root: PathBuf,
}

impl Store {
  /// Resolves `$PACTUP_DIR` or the platform default (`<data_dir>/pactup`).
  ///
  /// # Errors
  ///
  /// Cannot determine user data directory.
  pub fn default_root() -> Result<Self, String> {
    if let Ok(dir) = std::env::var("PACTUP_DIR")
      && !dir.trim().is_empty()
    {
      return Ok(Self {
        root: PathBuf::from(dir),
      });
    }
    let base = dirs::data_local_dir().ok_or_else(|| "could not determine local data directory".to_owned())?;
    Ok(Self {
      root: base.join("pactup"),
    })
  }

  #[must_use]
  pub fn new(root: PathBuf) -> Self {
    Self { root }
  }

  #[must_use]
  pub fn bin_dir(&self) -> PathBuf {
    self.root.join("bin")
  }

  #[must_use]
  pub fn cache_dir(&self) -> PathBuf {
    self.root.join("cache")
  }

  #[must_use]
  pub fn tool_versions_dir(&self, tool: Tool) -> PathBuf {
    self.root.join("versions").join(tool.name())
  }

  #[must_use]
  pub fn version_dir(&self, tool: Tool, version: &Version) -> PathBuf {
    self.tool_versions_dir(tool).join(version.to_string())
  }

  #[must_use]
  pub fn binary_path(&self, tool: Tool, version: &Version, target: &str) -> PathBuf {
    self.version_dir(tool, version).join(tool.binary_name(target))
  }

  #[must_use]
  pub fn aliases_dir(&self, tool: Tool) -> PathBuf {
    self.root.join("aliases").join(tool.name())
  }

  #[must_use]
  pub fn active_file(&self, tool: Tool) -> PathBuf {
    self.root.join("current").join(tool.name())
  }

  /// Lists all installed versions for `tool`, sorted newest first.
  ///
  /// # Errors
  ///
  /// Filesystem error reading the versions directory.
  pub fn installed(&self, tool: Tool) -> Result<Vec<Version>, String> {
    let dir = self.tool_versions_dir(tool);
    if !dir.is_dir() {
      return Ok(Vec::new());
    }
    let mut versions = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
      let entry = entry.map_err(|e| format!("{}: {e}", dir.display()))?;
      if !entry.path().is_dir() {
        continue;
      }
      if let Some(name) = entry.file_name().to_str()
        && let Ok(v) = Version::parse(name)
      {
        versions.push(v);
      }
    }
    versions.sort_by(|a, b| b.cmp(a));
    Ok(versions)
  }

  /// Reads all aliases (`name -> version`) for `tool`.
  #[must_use]
  pub fn aliases(&self, tool: Tool) -> BTreeMap<String, String> {
    let dir = self.aliases_dir(tool);
    let Ok(entries) = fs::read_dir(&dir) else {
      return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for entry in entries.flatten() {
      let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
        continue;
      };
      if let Ok(target) = fs::read_to_string(entry.path()) {
        let trimmed = target.trim();
        if !trimmed.is_empty() {
          out.insert(name, trimmed.to_owned());
        }
      }
    }
    out
  }

  /// Sets an alias `name -> version` (must be installed).
  ///
  /// # Errors
  ///
  /// Invalid alias name, uninstalled version, or filesystem error.
  pub fn set_alias(&self, tool: Tool, version: &Version, alias: &str) -> Result<(), String> {
    validate_alias(alias)?;
    if !self.version_dir(tool, version).is_dir() {
      return Err(format!("{tool} {version} is not installed"));
    }
    let dir = self.aliases_dir(tool);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(alias);
    fs::write(&path, format!("{version}\n")).map_err(|e| format!("{}: {e}", path.display()))
  }

  /// Removes an alias.
  ///
  /// # Errors
  ///
  /// Missing alias or filesystem error.
  pub fn remove_alias(&self, tool: Tool, alias: &str) -> Result<(), String> {
    validate_alias(alias)?;
    let path = self.aliases_dir(tool).join(alias);
    if !path.exists() {
      return Err(format!("alias `{alias}` does not exist for {tool}"));
    }
    fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))
  }

  /// Resolves an installed version spec (`default`, alias name, `latest`, or exact version).
  ///
  /// # Errors
  ///
  /// Unresolvable spec or version not installed.
  pub fn resolve_installed(&self, tool: Tool, spec: &str) -> Result<Version, String> {
    let trimmed = spec.trim();
    if trimmed == "latest" {
      return self
        .installed(tool)?
        .into_iter()
        .next()
        .ok_or_else(|| format!("no versions of {tool} are installed"));
    }
    let alias_path = self.aliases_dir(tool).join(trimmed);
    if alias_path.is_file() {
      let target = fs::read_to_string(&alias_path).map_err(|e| format!("{}: {e}", alias_path.display()))?;
      let version = Version::parse(&target)?;
      if !self.version_dir(tool, &version).is_dir() {
        return Err(format!(
          "alias `{trimmed}` points to {tool} {version}, which is not installed"
        ));
      }
      return Ok(version);
    }
    let version = Version::parse(trimmed)?;
    if !self.version_dir(tool, &version).is_dir() {
      return Err(format!(
        "{tool} {version} is not installed (run `pactup install {version}` first)"
      ));
    }
    Ok(version)
  }

  /// Activates `version` for `tool` by updating `bin/<binary>` and `current/<tool>`.
  ///
  /// # Errors
  ///
  /// Uninstalled version, missing binary, or symlink/copy failure.
  pub fn activate(&self, tool: Tool, version: &Version) -> Result<PathBuf, String> {
    let target = host_target()?;
    let bin_src = self.binary_path(tool, version, target);
    if !bin_src.is_file() {
      return Err(format!(
        "installed {tool} {version} is missing binary at {}",
        bin_src.display()
      ));
    }
    let bin_dir = self.bin_dir();
    fs::create_dir_all(&bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let link_path = bin_dir.join(tool.binary_name(target));
    if link_path.exists() || link_path.symlink_metadata().is_ok() {
      fs::remove_file(&link_path).map_err(|e| format!("{}: {e}", link_path.display()))?;
    }
    link_binary(&bin_src, &link_path)?;
    let active = self.active_file(tool);
    if let Some(parent) = active.parent() {
      fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::write(&active, format!("{version}\n")).map_err(|e| format!("{}: {e}", active.display()))?;
    Ok(link_path)
  }

  /// Currently active version for `tool`, if any.
  #[must_use]
  pub fn current(&self, tool: Tool) -> Option<Version> {
    let text = fs::read_to_string(self.active_file(tool)).ok()?;
    Version::parse(&text).ok()
  }

  /// Path to the active binary for `tool`, if installed and active.
  ///
  /// # Errors
  ///
  /// Unsupported host target.
  pub fn which(&self, tool: Tool) -> Result<Option<PathBuf>, String> {
    let target = host_target()?;
    let Some(version) = self.current(tool) else {
      return Ok(None);
    };
    let bin = self.binary_path(tool, &version, target);
    Ok(bin.is_file().then_some(bin))
  }

  /// Removes an installed version of `tool`.
  ///
  /// # Errors
  ///
  /// Not installed or filesystem error.
  pub fn uninstall(&self, tool: Tool, version: &Version) -> Result<(), String> {
    let dir = self.version_dir(tool, version);
    if !dir.is_dir() {
      return Err(format!("{tool} {version} is not installed"));
    }
    fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if self.current(tool).as_ref() == Some(version) {
      let _ = fs::remove_file(self.active_file(tool));
      if let Ok(target) = host_target() {
        let _ = fs::remove_file(self.bin_dir().join(tool.binary_name(target)));
      }
    }
    Ok(())
  }

  /// Downloads, verifies against `SHA256SUMS`, extracts, and installs `release` for `tool`.
  ///
  /// # Errors
  ///
  /// Missing asset or `SHA256SUMS`, checksum mismatch, extraction failure, or missing binary.
  pub fn install_release(
    &self,
    client: &ReleasesClient,
    tool: Tool,
    release: &Release,
    target: &str,
  ) -> Result<PathBuf, String> {
    let asset_name = tool.asset_name(target);
    let asset = release.assets.iter().find(|a| a.name == asset_name).ok_or_else(|| {
      format!(
        "release {} has no asset `{asset_name}` for target {target}",
        release.tag
      )
    })?;
    let sums_asset = release.assets.iter().find(|a| a.name == "SHA256SUMS").ok_or_else(|| {
      format!(
        "release {} is missing `SHA256SUMS`; refusing unverified install",
        release.tag
      )
    })?;

    let sums_text = client.fetch_text(&sums_asset.download_url)?;
    let sums = parse_sha256sums(&sums_text)?;
    if !sums.contains_key(&asset_name) {
      return Err(format!(
        "SHA256SUMS in release {} does not list `{asset_name}`",
        release.tag
      ));
    }

    let tmp_root = self.root.join("tmp");
    fs::create_dir_all(&tmp_root).map_err(|e| format!("{}: {e}", tmp_root.display()))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let work = tmp_root.join(format!("{}-{}-{stamp}", tool.name(), release.version));
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    let result = (|| -> Result<PathBuf, String> {
      let archive_path = work.join(&asset_name);
      let actual_sha = client.download_to(&asset.download_url, &archive_path)?;
      verify_sha256(&sums, &asset_name, &actual_sha)?;

      let extract_dir = work.join("extract");
      fs::create_dir_all(&extract_dir).map_err(|e| format!("{}: {e}", extract_dir.display()))?;
      extract_archive(&archive_path, &extract_dir)?;

      let binary_name = tool.binary_name(target);
      let extracted_bin = extract_dir.join(&binary_name);
      if !extracted_bin.is_file() {
        return Err(format!(
          "archive `{asset_name}` did not contain `{binary_name}` at its root"
        ));
      }
      set_executable(&extracted_bin)?;

      let dest_dir = self.version_dir(tool, &release.version);
      if dest_dir.exists() {
        fs::remove_dir_all(&dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
      }
      if let Some(parent) = dest_dir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
      }
      fs::rename(&extract_dir, &dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
      Ok(dest_dir.join(&binary_name))
    })();

    let _ = fs::remove_dir_all(&work);
    result
  }
}

fn validate_alias(alias: &str) -> Result<(), String> {
  if alias.is_empty() || alias.contains('/') || alias.contains('\\') || alias.contains("..") || alias == "latest" {
    return Err(format!("invalid alias name `{alias}`"));
  }
  Ok(())
}

fn extract_archive(archive: &Path, dest: &Path) -> Result<(), String> {
  let is_zip = archive.extension().and_then(|e| e.to_str()) == Some("zip");
  let output = if is_zip && cfg!(windows) {
    Command::new("powershell")
      .args([
        "-NoProfile",
        "-Command",
        &format!(
          "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
          archive.display(),
          dest.display()
        ),
      ])
      .output()
      .map_err(|e| format!("running powershell Expand-Archive: {e}"))?
  } else if is_zip {
    Command::new("unzip")
      .arg("-q")
      .arg("-o")
      .arg(archive)
      .arg("-d")
      .arg(dest)
      .output()
      .map_err(|e| format!("running unzip: {e}"))?
  } else {
    Command::new("tar")
      .arg("-xzf")
      .arg(archive)
      .arg("-C")
      .arg(dest)
      .output()
      .map_err(|e| format!("running tar: {e}"))?
  };
  if !output.status.success() {
    let stderr = String::from_utf8_lossy(&output.stderr);
    return Err(format!("extracting {}: {stderr}", archive.display()));
  }
  Ok(())
}

#[cfg(unix)]
fn set_executable(path: &Path) -> Result<(), String> {
  use std::os::unix::fs::PermissionsExt as _;
  let mut perms = fs::metadata(path)
    .map_err(|e| format!("{}: {e}", path.display()))?
    .permissions();
  perms.set_mode(0o755);
  fs::set_permissions(path, perms).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> Result<(), String> {
  Ok(())
}

#[cfg(unix)]
fn link_binary(src: &Path, dst: &Path) -> Result<(), String> {
  std::os::unix::fs::symlink(src, dst).map_err(|e| format!("symlink {} -> {}: {e}", dst.display(), src.display()))
}

#[cfg(not(unix))]
fn link_binary(src: &Path, dst: &Path) -> Result<(), String> {
  fs::copy(src, dst)
    .map(|_| ())
    .map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))
}

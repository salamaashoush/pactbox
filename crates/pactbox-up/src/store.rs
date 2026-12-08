//! Local installation store: `versions/`, `aliases/`, `bin/`, and atomic archive install.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::github::{Release, ReleasesClient, parse_sha256sums, verify_sha256};
use crate::registry::{Tool, bundle_asset_name, host_target, pactup_asset_name, pactup_binary_name};
use crate::version::Version;

/// On-disk layout for `pactup`.
#[derive(Clone, Debug)]
pub struct Store {
  pub root: PathBuf,
}

impl Store {
  /// Resolves `$PACTUP_DIR`, then `~/.pactup`, falling back to `<data_local_dir>/pactup`.
  ///
  /// # Errors
  ///
  /// Cannot determine user home or data directory.
  pub fn default_root() -> Result<Self, String> {
    if let Ok(dir) = std::env::var("PACTUP_DIR")
      && !dir.trim().is_empty()
    {
      return Ok(Self {
        root: PathBuf::from(dir),
      });
    }
    if let Some(home) = dirs::home_dir() {
      return Ok(Self {
        root: home.join(".pactup"),
      });
    }
    let base = dirs::data_local_dir().ok_or_else(|| "could not determine home or local data directory".to_owned())?;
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

  /// Returns `true` if `self.bin_dir()` appears in the current process `PATH`.
  #[must_use]
  pub fn is_bin_on_path(&self) -> bool {
    let Some(path_os) = std::env::var_os("PATH") else {
      return false;
    };
    let expected = self.bin_dir();
    let expected_canon = fs::canonicalize(&expected).unwrap_or(expected);
    std::env::split_paths(&path_os).any(|entry| {
      let entry_canon = fs::canonicalize(&entry).unwrap_or(entry);
      entry_canon == expected_canon
    })
  }

  /// Returns `true` if at least one version of any managed tool is installed.
  #[must_use]
  pub fn has_any_installed(&self) -> bool {
    Tool::ALL
      .iter()
      .any(|&tool| self.installed(tool).is_ok_and(|vs| !vs.is_empty()))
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

  /// Copies `exe_path` into `<PACTUP_DIR>/bin/pactup` atomically (no-op if already installed there).
  ///
  /// # Errors
  ///
  /// Filesystem error copying or replacing the `pactup` binary.
  pub fn install_self_from_exe(&self, exe_path: &Path, target: &str) -> Result<PathBuf, String> {
    let bin_dir = self.bin_dir();
    fs::create_dir_all(&bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    let dest = bin_dir.join(pactup_binary_name(target));
    if dest.is_file()
      && let (Ok(a), Ok(b)) = (fs::canonicalize(exe_path), fs::canonicalize(&dest))
      && a == b
    {
      return Ok(dest);
    }
    install_executable_atomically(exe_path, &dest)?;
    Ok(dest)
  }

  /// Downloads, verifies against `SHA256SUMS`, and atomically replaces `<PACTUP_DIR>/bin/pactup`.
  ///
  /// # Errors
  ///
  /// Missing release asset or `SHA256SUMS`, checksum mismatch, extraction failure, or I/O error.
  pub fn self_update(&self, client: &ReleasesClient, release: &Release, target: &str) -> Result<PathBuf, String> {
    let pactup_asset = pactup_asset_name(target);
    let bundle_asset = bundle_asset_name(target);
    let (asset_name, in_bin_subdir) = if release.assets.iter().any(|a| a.name == pactup_asset) {
      (pactup_asset, false)
    } else if release.assets.iter().any(|a| a.name == bundle_asset) {
      (bundle_asset, true)
    } else {
      return Err(format!(
        "release {} has no `pactup` or `pactbox` archive for target {target}",
        release.tag
      ));
    };

    let (work, extract_dir) = self.download_and_extract_verified(client, release, &asset_name, "pactup-self")?;
    let result = (|| -> Result<PathBuf, String> {
      let bin_name = pactup_binary_name(target);
      let extracted = if in_bin_subdir {
        extract_dir.join("bin").join(bin_name)
      } else {
        extract_dir.join(bin_name)
      };
      if !extracted.is_file() {
        return Err(format!("archive `{asset_name}` did not contain `{bin_name}`"));
      }
      set_executable(&extracted)?;
      let dest = self.bin_dir().join(bin_name);
      install_executable_atomically(&extracted, &dest)?;
      Ok(dest)
    })();
    let _ = fs::remove_dir_all(&work);
    result
  }

  /// Removes the entire `pactup` store directory (`$PACTUP_DIR`).
  ///
  /// # Errors
  ///
  /// Filesystem error deleting `self.root`.
  pub fn remove_store(&self) -> Result<(), String> {
    if self.root.exists() {
      fs::remove_dir_all(&self.root).map_err(|e| format!("{}: {e}", self.root.display()))?;
    }
    Ok(())
  }

  /// Downloads, verifies against `SHA256SUMS`, extracts, and installs `release` for one `tool`.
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
    let (work, extract_dir) = self.download_and_extract_verified(client, release, &asset_name, tool.name())?;
    let result = (|| -> Result<PathBuf, String> {
      let binary_name = tool.binary_name(target);
      let extracted_bin = extract_dir.join(&binary_name);
      if !extracted_bin.is_file() {
        return Err(format!(
          "archive `{asset_name}` did not contain `{binary_name}` at its root"
        ));
      }
      set_executable(&extracted_bin)?;
      self.commit_extracted_tool(tool, &release.version, &extract_dir, &binary_name)
    })();
    let _ = fs::remove_dir_all(&work);
    result
  }

  /// Installs one or more `tools` from `release`. When installing multiple tools and
  /// the release ships the unified `pactbox-<target>` bundle, downloads and verifies
  /// that single archive once; otherwise falls back to per-tool archives.
  ///
  /// # Errors
  ///
  /// Missing assets, checksum mismatch, extraction failure, or filesystem error.
  pub fn install_tools(
    &self,
    client: &ReleasesClient,
    tools: &[Tool],
    release: &Release,
    target: &str,
  ) -> Result<Vec<(Tool, PathBuf)>, String> {
    if tools.is_empty() {
      return Ok(Vec::new());
    }
    let bundle_name = bundle_asset_name(target);
    let use_bundle = tools.len() > 1 && release.assets.iter().any(|a| a.name == bundle_name);
    if !use_bundle {
      let mut out = Vec::with_capacity(tools.len());
      for &tool in tools {
        let path = self.install_release(client, tool, release, target)?;
        out.push((tool, path));
      }
      return Ok(out);
    }

    let (work, extract_dir) = self.download_and_extract_verified(client, release, &bundle_name, "pactbox-bundle")?;
    let result = (|| -> Result<Vec<(Tool, PathBuf)>, String> {
      let bin_root = if extract_dir.join("bin").is_dir() {
        extract_dir.join("bin")
      } else {
        extract_dir.clone()
      };
      let mut installed = Vec::with_capacity(tools.len());
      for &tool in tools {
        let binary_name = tool.binary_name(target);
        let src = bin_root.join(&binary_name);
        if !src.is_file() {
          return Err(format!("bundle `{bundle_name}` did not contain `bin/{binary_name}`"));
        }
        set_executable(&src)?;
        let stage_dir = work.join(format!("stage-{}", tool.name()));
        fs::create_dir_all(&stage_dir).map_err(|e| format!("{}: {e}", stage_dir.display()))?;
        let staged_bin = stage_dir.join(&binary_name);
        fs::copy(&src, &staged_bin).map_err(|e| format!("{}: {e}", staged_bin.display()))?;
        set_executable(&staged_bin)?;
        let final_bin = self.commit_extracted_tool(tool, &release.version, &stage_dir, &binary_name)?;
        installed.push((tool, final_bin));
      }

      // If `pactup` itself isn't in `bin/` yet and the bundle carries it, install it too.
      let pactup_name = pactup_binary_name(target);
      let pactup_dest = self.bin_dir().join(pactup_name);
      let bundled_pactup = bin_root.join(pactup_name);
      if !pactup_dest.is_file() && bundled_pactup.is_file() {
        set_executable(&bundled_pactup)?;
        let _ = install_executable_atomically(&bundled_pactup, &pactup_dest);
      }

      Ok(installed)
    })();
    let _ = fs::remove_dir_all(&work);
    result
  }

  fn download_and_extract_verified(
    &self,
    client: &ReleasesClient,
    release: &Release,
    asset_name: &str,
    label: &str,
  ) -> Result<(PathBuf, PathBuf), String> {
    let asset = release
      .assets
      .iter()
      .find(|a| a.name == asset_name)
      .ok_or_else(|| format!("release {} has no asset `{asset_name}`", release.tag))?;
    let sums_asset = release.assets.iter().find(|a| a.name == "SHA256SUMS").ok_or_else(|| {
      format!(
        "release {} is missing `SHA256SUMS`; refusing unverified install",
        release.tag
      )
    })?;

    let sums_text = client.fetch_text(&sums_asset.download_url)?;
    let sums = parse_sha256sums(&sums_text)?;
    if !sums.contains_key(asset_name) {
      return Err(format!(
        "SHA256SUMS in release {} does not list `{asset_name}`",
        release.tag
      ));
    }

    let tmp_root = self.root.join("tmp");
    fs::create_dir_all(&tmp_root).map_err(|e| format!("{}: {e}", tmp_root.display()))?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let work = tmp_root.join(format!("{label}-{}-{stamp}", release.version));
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;

    let result = (|| -> Result<PathBuf, String> {
      let archive_path = work.join(asset_name);
      let actual_sha = client.download_to(&asset.download_url, &archive_path)?;
      verify_sha256(&sums, asset_name, &actual_sha)?;

      let extract_dir = work.join("extract");
      fs::create_dir_all(&extract_dir).map_err(|e| format!("{}: {e}", extract_dir.display()))?;
      extract_archive(&archive_path, &extract_dir)?;
      Ok(extract_dir)
    })();

    match result {
      Ok(extract_dir) => Ok((work, extract_dir)),
      Err(err) => {
        let _ = fs::remove_dir_all(&work);
        Err(err)
      },
    }
  }

  fn commit_extracted_tool(
    &self,
    tool: Tool,
    version: &Version,
    stage_dir: &Path,
    binary_name: &str,
  ) -> Result<PathBuf, String> {
    let dest_dir = self.version_dir(tool, version);
    if dest_dir.exists() {
      fs::remove_dir_all(&dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    }
    if let Some(parent) = dest_dir.parent() {
      fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    fs::rename(stage_dir, &dest_dir).map_err(|e| format!("{}: {e}", dest_dir.display()))?;
    Ok(dest_dir.join(binary_name))
  }
}

fn install_executable_atomically(src: &Path, dest: &Path) -> Result<(), String> {
  if let Some(parent) = dest.parent() {
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
  }
  let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
  let tmp = dest.with_extension(format!("tmp-{stamp}"));
  fs::copy(src, &tmp).map_err(|e| format!("copying {} -> {}: {e}", src.display(), tmp.display()))?;
  set_executable(&tmp)?;

  #[cfg(windows)]
  {
    if dest.exists() {
      let backup = dest.with_extension("old");
      let _ = fs::remove_file(&backup);
      let _ = fs::rename(dest, &backup);
    }
  }

  if let Err(err) = fs::rename(&tmp, dest) {
    let _ = fs::remove_file(&tmp);
    return Err(format!("installing {}: {err}", dest.display()));
  }
  Ok(())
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

//! Direct GitHub Releases client with `ETag` caching, `GITHUB_TOKEN` auth,
//! rate-limit pacing, and mandatory `SHA256SUMS` asset verification.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest as _, Sha256};

use crate::version::Version;

const DEFAULT_API_BASE: &str = "https://api.github.com";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
  pub name: String,
  pub download_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
  pub tag: String,
  pub version: Version,
  pub prerelease: bool,
  pub assets: Vec<ReleaseAsset>,
}

/// Direct GitHub Releases API client (no proxy) with disk `ETag` cache.
pub struct ReleasesClient {
  agent: ureq::Agent,
  api_base: String,
  cache_dir: PathBuf,
  token: Option<String>,
}

impl ReleasesClient {
  #[must_use]
  pub fn new(cache_dir: PathBuf) -> Self {
    let api_base = std::env::var("PACTUP_API_BASE")
      .ok()
      .filter(|s| !s.trim().is_empty())
      .unwrap_or_else(|| DEFAULT_API_BASE.to_owned());
    let token = std::env::var("GITHUB_TOKEN").ok().filter(|s| !s.trim().is_empty());
    Self::with_base(cache_dir, &api_base, token)
  }

  #[must_use]
  pub fn with_base(cache_dir: PathBuf, api_base: &str, token: Option<String>) -> Self {
    let agent: ureq::Agent = ureq::Agent::config_builder()
      .http_status_as_error(false)
      .timeout_global(Some(Duration::from_secs(60)))
      .build()
      .into();
    Self {
      agent,
      api_base: api_base.trim_end_matches('/').to_owned(),
      cache_dir,
      token,
    }
  }

  fn cache_path(&self, repo: &str) -> PathBuf {
    let safe = repo.replace('/', "__");
    self.cache_dir.join(format!("releases-{safe}.json"))
  }

  fn load_cache(&self, repo: &str) -> Option<(Option<String>, String)> {
    let text = fs::read_to_string(self.cache_path(repo)).ok()?;
    let val: serde_json::Value = serde_json::from_str(&text).ok()?;
    let etag = val.get("etag").and_then(serde_json::Value::as_str).map(str::to_owned);
    let body = val.get("body").and_then(serde_json::Value::as_str)?.to_owned();
    Some((etag, body))
  }

  fn save_cache(&self, repo: &str, etag: Option<&str>, body: &str) {
    if fs::create_dir_all(&self.cache_dir).is_err() {
      return;
    }
    let payload = serde_json::json!({
      "etag": etag,
      "body": body,
    });
    let _ = fs::write(self.cache_path(repo), payload.to_string());
  }

  /// Fetches releases for `owner/repo` using conditional `If-None-Match` `ETag` caching.
  ///
  /// # Errors
  ///
  /// Network error, rate-limit exhaustion, HTTP failure, or invalid JSON response.
  pub fn list_releases(&self, repo: &str) -> Result<Vec<Release>, String> {
    let url = format!("{}/repos/{repo}/releases?per_page=100", self.api_base);
    let cached = self.load_cache(repo);
    let mut req = self
      .agent
      .get(&url)
      .header("User-Agent", concat!("pactup/", env!("CARGO_PKG_VERSION")))
      .header("Accept", "application/vnd.github+json");
    if let Some(token) = &self.token {
      req = req.header("Authorization", &format!("Bearer {token}"));
    }
    if let Some((Some(etag), _)) = &cached {
      req = req.header("If-None-Match", etag);
    }

    let mut resp = req.call().map_err(|e| format!("GET {url}: {e}"))?;
    let status = resp.status().as_u16();
    let etag = resp
      .headers()
      .get("etag")
      .and_then(|v| v.to_str().ok())
      .map(str::to_owned);
    let remaining = resp
      .headers()
      .get("x-ratelimit-remaining")
      .and_then(|v| v.to_str().ok())
      .and_then(|s| s.parse::<u64>().ok());
    let reset = resp
      .headers()
      .get("x-ratelimit-reset")
      .and_then(|v| v.to_str().ok())
      .and_then(|s| s.parse::<u64>().ok());

    let body = if status == 304 {
      cached
        .map(|(_, body)| body)
        .ok_or_else(|| "GitHub returned 304 Not Modified without a local cache".to_owned())?
    } else if status == 403 || status == 429 {
      if remaining == Some(0) || status == 429 {
        let wait_msg = reset.map_or_else(
          || "try again later or set GITHUB_TOKEN".to_owned(),
          |ts| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let secs = ts.saturating_sub(now);
            format!("resets in {secs}s (unix {ts}); set GITHUB_TOKEN for a higher limit")
          },
        );
        return Err(format!("GitHub API rate limit reached: {wait_msg}"));
      }
      return Err(format!("GET {url}: HTTP {status}"));
    } else if (200..300).contains(&status) {
      let text = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("reading response from {url}: {e}"))?;
      self.save_cache(repo, etag.as_deref(), &text);
      text
    } else {
      let text = resp.body_mut().read_to_string().unwrap_or_default();
      return Err(format!("GET {url}: HTTP {status}: {text}"));
    };

    parse_releases_json(&body)
  }

  /// Downloads `url` into `dest` and returns its lowercase hex SHA-256 digest.
  ///
  /// # Errors
  ///
  /// Network, HTTP status, or filesystem I/O failure.
  pub fn download_to(&self, url: &str, dest: &Path) -> Result<String, String> {
    let mut req = self
      .agent
      .get(url)
      .header("User-Agent", concat!("pactup/", env!("CARGO_PKG_VERSION")));
    if let Some(token) = &self.token {
      req = req.header("Authorization", &format!("Bearer {token}"));
    }
    let mut resp = req.call().map_err(|e| format!("GET {url}: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
      return Err(format!("GET {url}: HTTP {status}"));
    }
    let mut reader = resp.body_mut().as_reader();
    let mut file = fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 32 * 1024];
    loop {
      let n = reader.read(&mut buf).map_err(|e| format!("downloading {url}: {e}"))?;
      if n == 0 {
        break;
      }
      hasher.update(&buf[..n]);
      std::io::Write::write_all(&mut file, &buf[..n]).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    Ok(hex_lower(&hasher.finalize()))
  }

  /// Downloads a UTF-8 text asset (such as `SHA256SUMS`).
  ///
  /// # Errors
  ///
  /// Network or HTTP failure.
  pub fn fetch_text(&self, url: &str) -> Result<String, String> {
    let mut req = self
      .agent
      .get(url)
      .header("User-Agent", concat!("pactup/", env!("CARGO_PKG_VERSION")));
    if let Some(token) = &self.token {
      req = req.header("Authorization", &format!("Bearer {token}"));
    }
    let mut resp = req.call().map_err(|e| format!("GET {url}: {e}"))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
      return Err(format!("GET {url}: HTTP {status}"));
    }
    resp
      .body_mut()
      .read_to_string()
      .map_err(|e| format!("reading {url}: {e}"))
  }
}

/// Parses a standard `sha256sum` file (`<64-hex>  <filename>` or `<64-hex> *<filename>`).
///
/// # Errors
///
/// Malformed line or invalid hex digest.
pub fn parse_sha256sums(text: &str) -> Result<BTreeMap<String, String>, String> {
  let mut out = BTreeMap::new();
  for (idx, raw) in text.lines().enumerate() {
    let line = raw.trim();
    if line.is_empty() || line.starts_with('#') {
      continue;
    }
    let mut parts = line.splitn(2, char::is_whitespace);
    let digest = parts
      .next()
      .ok_or_else(|| format!("SHA256SUMS line {}: missing digest", idx + 1))?
      .to_ascii_lowercase();
    let name = parts
      .next()
      .ok_or_else(|| format!("SHA256SUMS line {}: missing filename", idx + 1))?
      .trim()
      .trim_start_matches('*')
      .trim_start_matches("./");
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
      return Err(format!("SHA256SUMS line {}: invalid SHA-256 hex digest", idx + 1));
    }
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
      return Err(format!("SHA256SUMS line {}: unsafe filename `{name}`", idx + 1));
    }
    out.insert(name.to_owned(), digest);
  }
  Ok(out)
}

/// Verifies `actual_hex` against the expected `SHA256SUMS` entry for `asset_name`.
///
/// # Errors
///
/// Missing entry or digest mismatch.
pub fn verify_sha256(sums: &BTreeMap<String, String>, asset_name: &str, actual_hex: &str) -> Result<(), String> {
  let expected = sums
    .get(asset_name)
    .ok_or_else(|| format!("SHA256SUMS has no entry for `{asset_name}`"))?;
  if !expected.eq_ignore_ascii_case(actual_hex) {
    return Err(format!(
      "SHA-256 mismatch for `{asset_name}`: expected {expected}, got {actual_hex}"
    ));
  }
  Ok(())
}

/// Computes lowercase hex SHA-256 of `bytes`.
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> String {
  hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
  let mut out = String::with_capacity(bytes.len() * 2);
  for &b in bytes {
    use std::fmt::Write as _;
    let _ = write!(out, "{b:02x}");
  }
  out
}

fn parse_releases_json(text: &str) -> Result<Vec<Release>, String> {
  let arr = serde_json::from_str::<serde_json::Value>(text)
    .map_err(|e| format!("invalid GitHub releases JSON: {e}"))?
    .as_array()
    .cloned()
    .ok_or_else(|| "GitHub releases response was not a JSON array".to_owned())?;
  let mut releases = Vec::new();
  for item in arr {
    if item.get("draft").and_then(serde_json::Value::as_bool).unwrap_or(false) {
      continue;
    }
    let Some(tag) = item.get("tag_name").and_then(serde_json::Value::as_str) else {
      continue;
    };
    let Ok(version) = Version::parse(tag) else {
      continue;
    };
    let prerelease = item
      .get("prerelease")
      .and_then(serde_json::Value::as_bool)
      .unwrap_or(false);
    let assets = item
      .get("assets")
      .and_then(serde_json::Value::as_array)
      .into_iter()
      .flatten()
      .filter_map(|a| {
        let name = a.get("name")?.as_str()?.to_owned();
        let download_url = a.get("browser_download_url")?.as_str()?.to_owned();
        Some(ReleaseAsset { name, download_url })
      })
      .collect();
    releases.push(Release {
      tag: tag.to_owned(),
      version,
      prerelease,
      assets,
    });
  }
  releases.sort_by(|a, b| b.version.cmp(&a.version));
  Ok(releases)
}

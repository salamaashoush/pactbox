//! End-to-end integration tests for `kda-pactup`.

#[cfg(test)]
mod tests {
  use std::fs;
  use std::io::{Read as _, Write as _};
  use std::net::TcpListener;
  use std::path::PathBuf;
  use std::process::Command;
  use std::sync::Arc;
  use std::sync::atomic::{AtomicUsize, Ordering};
  use std::thread;
  use std::time::{SystemTime, UNIX_EPOCH};

  use kda_pactup::github::{ReleasesClient, parse_sha256sums, sha256_bytes, verify_sha256};
  use kda_pactup::registry::{Tool, host_target};
  use kda_pactup::shell::{Shell, completions_script, env_script};
  use kda_pactup::store::Store;
  use kda_pactup::version::{Version, discover_version};

  fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("pactup-test-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
  }

  #[test]
  fn version_parsing_and_legacy_rejection() {
    assert_eq!(Version::parse("v0.1.0").unwrap().to_string(), "0.1.0");
    assert_eq!(Version::parse("0.2.0-rc.1").unwrap().to_string(), "0.2.0-rc.1");
    assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.2.0-rc.1").unwrap());
    assert!(Version::parse("0.2.0").unwrap() > Version::parse("0.1.9").unwrap());

    let err4 = Version::parse("4.13.0").unwrap_err();
    assert!(err4.contains("legacy Haskell Pact 4.x"), "got: {err4}");
    let err5 = Version::parse("5.4.1").unwrap_err();
    assert!(err5.contains("legacy Haskell Pact 5.x"), "got: {err5}");
    let err5_short = Version::parse("5.4").unwrap_err();
    assert!(err5_short.contains("legacy Haskell Pact 5.x"), "got: {err5_short}");
  }

  #[test]
  fn version_file_discovery_priority_and_ancestor_walk() {
    let root = temp_dir("discover");
    let nested = root.join("packages/app/src");
    fs::create_dir_all(&nested).unwrap();

    fs::write(root.join("package.json"), r#"{"engines":{"pact":"0.1.0"}}"#).unwrap();
    assert_eq!(discover_version(&nested).unwrap().unwrap().version, "0.1.0");

    fs::write(root.join(".pactrc"), "# comment\n0.1.1\n").unwrap();
    assert_eq!(discover_version(&nested).unwrap().unwrap().version, "0.1.1");

    fs::write(root.join(".pact-version"), "0.1.2\n").unwrap();
    assert_eq!(discover_version(&nested).unwrap().unwrap().version, "0.1.2");

    fs::write(root.join("pact.toml"), "[toolchain]\npact = \"0.1.3\"\n").unwrap();
    assert_eq!(discover_version(&nested).unwrap().unwrap().version, "0.1.3");

    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn sha256sums_verification_and_safety() {
    let payload = b"hello pact binary";
    let digest = sha256_bytes(payload);
    let text = format!("{digest}  pact-aarch64-apple-darwin.tar.gz\n");
    let sums = parse_sha256sums(&text).unwrap();
    verify_sha256(&sums, "pact-aarch64-apple-darwin.tar.gz", &digest).unwrap();

    let bad = verify_sha256(&sums, "pact-aarch64-apple-darwin.tar.gz", &"0".repeat(64)).unwrap_err();
    assert!(bad.contains("SHA-256 mismatch"));

    let missing = verify_sha256(&sums, "other.tar.gz", &digest).unwrap_err();
    assert!(missing.contains("no entry"));

    let traversal = parse_sha256sums(&format!("{digest}  ../evil.tar.gz\n")).unwrap_err();
    assert!(traversal.contains("unsafe filename"));
  }

  #[test]
  fn shell_env_and_completions_generation() {
    let root = PathBuf::from("/tmp/pactup");
    let bin = root.join("bin");
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Pwsh] {
      let script = env_script(shell, &root, &bin, true);
      assert!(script.contains("PACTUP_DIR"));
      assert!(script.contains("pactup use --silent-if-unchanged"));
      assert_ne!(completions_script(shell), "");
    }
  }

  fn spawn_mock_github(
    asset_name: String,
    archive_bytes: Vec<u8>,
    good_sums: String,
    bad_sums: String,
  ) -> (String, Arc<AtomicUsize>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = Arc::clone(&hits);

    let releases_json = serde_json::json!([
      {
        "tag_name": "v0.1.0",
        "draft": false,
        "prerelease": false,
        "assets": [
          { "name": asset_name, "browser_download_url": format!("{base}/dl/{asset_name}") },
          { "name": "SHA256SUMS", "browser_download_url": format!("{base}/dl/SHA256SUMS") }
        ]
      },
      {
        "tag_name": "v0.2.0",
        "draft": false,
        "prerelease": false,
        "assets": [
          { "name": asset_name, "browser_download_url": format!("{base}/dl/{asset_name}") },
          { "name": "SHA256SUMS", "browser_download_url": format!("{base}/dl/SHA256SUMS-bad") }
        ]
      }
    ])
    .to_string();

    let handle = thread::spawn(move || {
      for _ in 0..7 {
        let Ok((mut stream, _)) = listener.accept() else {
          break;
        };
        let mut buf = [0_u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let path = req
          .lines()
          .next()
          .and_then(|l| l.split_whitespace().nth(1))
          .unwrap_or("/");
        let has_etag = req.lines().any(|l| {
          let lower = l.to_ascii_lowercase();
          lower.starts_with("if-none-match:") && lower.contains("\"etag-v1\"")
        });

        if path.starts_with("/repos/test/rate-limited/releases") {
          let resp = "HTTP/1.1 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: 1999999999\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
          let _ = stream.write_all(resp.as_bytes());
        } else if path.starts_with("/repos/") {
          hits_srv.fetch_add(1, Ordering::SeqCst);
          let resp = if has_etag {
            "HTTP/1.1 304 Not Modified\r\nETag: \"etag-v1\"\r\nConnection: close\r\n\r\n".to_owned()
          } else {
            format!(
              "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"etag-v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
              releases_json.len(),
              releases_json
            )
          };
          let _ = stream.write_all(resp.as_bytes());
        } else if path == "/dl/SHA256SUMS" {
          let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            good_sums.len(),
            good_sums
          );
          let _ = stream.write_all(resp.as_bytes());
        } else if path == "/dl/SHA256SUMS-bad" {
          let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            bad_sums.len(),
            bad_sums
          );
          let _ = stream.write_all(resp.as_bytes());
        } else if path == format!("/dl/{asset_name}") {
          let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            archive_bytes.len()
          );
          let _ = stream.write_all(header.as_bytes());
          let _ = stream.write_all(&archive_bytes);
        } else {
          let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
      }
    });
    (base, hits, handle)
  }

  #[test]
  fn end_to_end_github_etag_sha256_install_use_and_tamper_rejection() {
    let tmp = temp_dir("e2e");
    let target = host_target().expect("supported test target");
    let asset_name = Tool::Pact.asset_name(target);
    let binary_name = Tool::Pact.binary_name(target);

    let stage = tmp.join("stage");
    fs::create_dir_all(&stage).unwrap();
    let fake_bin = stage.join(&binary_name);
    fs::write(&fake_bin, "#!/bin/sh\necho 'pact 0.1.0-test'\n").unwrap();
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt as _;
      let mut perms = fs::metadata(&fake_bin).unwrap().permissions();
      perms.set_mode(0o755);
      fs::set_permissions(&fake_bin, perms).unwrap();
    }
    let archive_path = tmp.join(&asset_name);
    let status = Command::new("tar")
      .arg("-czf")
      .arg(&archive_path)
      .arg("-C")
      .arg(&stage)
      .arg(&binary_name)
      .status()
      .expect("run tar");
    assert!(status.success(), "tar failed");

    let archive_bytes = fs::read(&archive_path).unwrap();
    let good_sha = sha256_bytes(&archive_bytes);
    let good_sums = format!("{good_sha}  {asset_name}\n");
    let bad_sums = format!("{}  {asset_name}\n", "a".repeat(64));

    let (base, hits, handle) = spawn_mock_github(asset_name, archive_bytes, good_sums, bad_sums);
    let store = Store::new(tmp.join("store"));
    let client = ReleasesClient::with_base(store.cache_dir(), &base, None);

    let releases1 = client.list_releases("salamaashoush/kadena-rs").unwrap();
    assert_eq!(releases1.len(), 2);
    let releases2 = client.list_releases("salamaashoush/kadena-rs").unwrap();
    assert_eq!(releases1, releases2);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    let rl_err = client.list_releases("test/rate-limited").unwrap_err();
    assert!(rl_err.contains("rate limit"), "got: {rl_err}");

    let rel_good = releases1.iter().find(|r| r.version.to_string() == "0.1.0").unwrap();
    let installed = store.install_release(&client, Tool::Pact, rel_good, target).unwrap();
    assert!(installed.is_file());

    store.set_alias(Tool::Pact, &rel_good.version, "default").unwrap();
    let active_link = store.activate(Tool::Pact, &rel_good.version).unwrap();
    assert_eq!(store.current(Tool::Pact), Some(rel_good.version.clone()));
    assert_eq!(store.which(Tool::Pact).unwrap(), Some(installed));
    assert_eq!(
      store.resolve_installed(Tool::Pact, "default").unwrap(),
      rel_good.version
    );
    assert_eq!(store.resolve_installed(Tool::Pact, "latest").unwrap(), rel_good.version);

    let out = Command::new(&active_link).output().expect("run installed binary");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "pact 0.1.0-test");

    let rel_bad = releases1.iter().find(|r| r.version.to_string() == "0.2.0").unwrap();
    let tamper_err = store.install_release(&client, Tool::Pact, rel_bad, target).unwrap_err();
    assert!(tamper_err.contains("SHA-256 mismatch"), "got: {tamper_err}");
    assert_eq!(store.installed(Tool::Pact).unwrap().len(), 1);

    store.uninstall(Tool::Pact, &rel_good.version).unwrap();
    assert_eq!(store.installed(Tool::Pact).unwrap().len(), 0);
    assert!(store.current(Tool::Pact).is_none());

    let _ = handle.join();
    let _ = fs::remove_dir_all(&tmp);
  }
}

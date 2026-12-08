//! End-to-end integration tests for `pactbox-up`.

#[cfg(test)]
mod tests {
  use std::fs;
  use std::io::{Cursor, Read as _, Write as _};
  use std::net::TcpListener;
  use std::path::PathBuf;
  use std::process::Command;
  use std::sync::Arc;
  use std::sync::atomic::{AtomicUsize, Ordering};
  use std::thread;
  use std::time::{SystemTime, UNIX_EPOCH};

  use pactbox_up::github::{ReleasesClient, parse_sha256sums, sha256_bytes, verify_sha256};
  use pactbox_up::registry::{
    Profile, Tool, bundle_asset_name, host_target, pactup_asset_name, pactup_binary_name, parse_tool_list,
  };
  use pactbox_up::shell::{
    Shell, completions_script, env_script, profile_snippet, remove_profile_block, upsert_profile_block, write_env_files,
  };
  use pactbox_up::store::Store;
  use pactbox_up::version::{Version, discover_version};
  use pactbox_up::wizard::{InitOptions, ResolvedPlan, ShellConfig, execute_plan, prompt_wizard};

  fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("pactup-test-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
  }

  fn write_fake_bin(path: &PathBuf, text: &str) {
    if let Some(parent) = path.parent() {
      fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt as _;
      let mut perms = fs::metadata(path).unwrap().permissions();
      perms.set_mode(0o755);
      fs::set_permissions(path, perms).unwrap();
    }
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
  fn tool_aliases_profiles_and_tool_list_parsing() {
    assert_eq!(Tool::ALL.len(), 4);
    assert_eq!(Tool::parse("pact"), Some(Tool::Pact));
    assert_eq!(Tool::parse("node"), Some(Tool::ChainwebNode));
    assert_eq!(Tool::parse("chainweb-node"), Some(Tool::ChainwebNode));
    assert_eq!(Tool::parse("miner"), Some(Tool::ChainwebMiner));
    assert_eq!(Tool::parse("pactbox-chainweb-miner"), Some(Tool::ChainwebMiner));
    assert_eq!(Tool::parse("indexer"), Some(Tool::ChainwebIndexer));
    assert_eq!(Tool::parse("pactbox-chainweb-indexer"), Some(Tool::ChainwebIndexer));

    assert_eq!(Profile::parse("all"), Some(Profile::Complete));
    assert_eq!(Profile::parse("complete"), Some(Profile::Complete));
    assert_eq!(Profile::parse("minimal"), Some(Profile::Minimal));
    assert_eq!(Profile::Complete.tools(), Tool::ALL.to_vec());
    assert_eq!(Profile::Minimal.tools(), vec![Tool::Pact]);

    assert_eq!(
      parse_tool_list("pact, indexer, pact").unwrap(),
      vec![Tool::Pact, Tool::ChainwebIndexer]
    );
    assert_eq!(parse_tool_list("all").unwrap(), Tool::ALL.to_vec());
    assert!(parse_tool_list("bogus").is_err());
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
  fn shell_env_profile_upsert_and_clean_removal() {
    let root = temp_dir("shell");
    let bin = root.join("bin");
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Pwsh] {
      let script = env_script(shell, &root, &bin, true);
      assert!(script.contains("PACTUP_DIR"));
      assert!(script.contains("pactup use --silent-if-unchanged"));
      let comp = completions_script(shell);
      assert!(comp.contains("init"));
      assert!(comp.contains("update"));
      assert!(comp.contains("show"));
      assert!(comp.contains("self"));
    }

    write_env_files(&root, &bin, true).unwrap();
    assert!(root.join("env").is_file());
    assert!(root.join("env.fish").is_file());
    assert!(root.join("env.ps1").is_file());

    let rc = root.join(".zshrc");
    fs::write(&rc, "export FOO=bar\n").unwrap();
    let snippet = profile_snippet(Shell::Zsh, &root);

    upsert_profile_block(&rc, &snippet).unwrap();
    upsert_profile_block(&rc, &snippet).unwrap();
    let content = fs::read_to_string(&rc).unwrap();
    assert_eq!(content.matches("# >>> pactup >>>").count(), 1);
    assert!(content.contains("export FOO=bar"));

    assert!(remove_profile_block(&rc).unwrap());
    let cleaned = fs::read_to_string(&rc).unwrap();
    assert_eq!(cleaned, "export FOO=bar\n");
    assert!(!remove_profile_block(&rc).unwrap());

    let _ = fs::remove_dir_all(&root);
  }

  #[test]
  fn interactive_wizard_standard_minimal_customize_and_cancel() {
    let root = temp_dir("wizard");
    let store = Store::new(root.clone());
    let base_opts = || InitOptions {
      yes: false,
      profile: Profile::Complete,
      tools: None,
      version: "latest".to_owned(),
      shell_config: ShellConfig::AutoSwitch,
      shell: Shell::Zsh,
      install_self: false,
    };

    // Standard (press Enter -> default option 1)
    let mut out = Vec::new();
    let plan = prompt_wizard(
      base_opts(),
      "aarch64-apple-darwin",
      &store,
      &mut Cursor::new("\n"),
      &mut out,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.tools, Tool::ALL.to_vec());
    assert_eq!(plan.version, "latest");
    assert_eq!(plan.shell_config, ShellConfig::AutoSwitch);

    // Minimal (option 2)
    let mut out = Vec::new();
    let plan = prompt_wizard(
      base_opts(),
      "aarch64-apple-darwin",
      &store,
      &mut Cursor::new("2\n"),
      &mut out,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.tools, vec![Tool::Pact]);

    // Customize (option 3 -> pact,indexer -> 0.1.0 -> n -> then 1 to proceed)
    let mut out = Vec::new();
    let plan = prompt_wizard(
      base_opts(),
      "aarch64-apple-darwin",
      &store,
      &mut Cursor::new("3\npact,indexer\n0.1.0\nn\n1\n"),
      &mut out,
    )
    .unwrap()
    .unwrap();
    assert_eq!(plan.tools, vec![Tool::Pact, Tool::ChainwebIndexer]);
    assert_eq!(plan.version, "0.1.0");
    assert_eq!(plan.shell_config, ShellConfig::Manual);

    // Cancel (option 4)
    let mut out = Vec::new();
    let cancelled = prompt_wizard(
      base_opts(),
      "aarch64-apple-darwin",
      &store,
      &mut Cursor::new("4\n"),
      &mut out,
    )
    .unwrap();
    assert!(cancelled.is_none());

    let _ = fs::remove_dir_all(&root);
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
    write_fake_bin(&stage.join(&binary_name), "#!/bin/sh\necho 'pact 0.1.0-test'\n");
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

    let releases1 = client.list_releases("salamaashoush/pactbox").unwrap();
    assert_eq!(releases1.len(), 2);
    let releases2 = client.list_releases("salamaashoush/pactbox").unwrap();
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

  fn spawn_bundle_mock_server(
    bundle_name: String,
    bundle_bytes: Vec<u8>,
    pactup_name: String,
    pactup_bytes: Vec<u8>,
    sums: String,
  ) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let releases_json = serde_json::json!([
      {
        "tag_name": "v0.1.0",
        "draft": false,
        "prerelease": false,
        "assets": [
          { "name": bundle_name, "browser_download_url": format!("{base}/dl/{bundle_name}") },
          { "name": pactup_name, "browser_download_url": format!("{base}/dl/{pactup_name}") },
          { "name": "SHA256SUMS", "browser_download_url": format!("{base}/dl/SHA256SUMS") }
        ]
      }
    ])
    .to_string();

    let handle = thread::spawn(move || {
      for _ in 0..6 {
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
        let body_bytes: Option<(&str, &[u8])> = if path.starts_with("/repos/") {
          Some(("application/json", releases_json.as_bytes()))
        } else if path == "/dl/SHA256SUMS" {
          Some(("text/plain", sums.as_bytes()))
        } else if path == format!("/dl/{bundle_name}") {
          Some(("application/octet-stream", &bundle_bytes))
        } else if path == format!("/dl/{pactup_name}") {
          Some(("application/octet-stream", &pactup_bytes))
        } else {
          None
        };
        if let Some((ct, bytes)) = body_bytes {
          let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
          );
          let _ = stream.write_all(header.as_bytes());
          let _ = stream.write_all(bytes);
        }
      }
    });
    (base, handle)
  }

  #[test]
  fn unified_bundle_wizard_execution_and_self_update() {
    let tmp = temp_dir("bundle");
    let target = host_target().expect("supported test target");
    let bundle_name = bundle_asset_name(target);
    let pactup_name = pactup_asset_name(target);

    let bundle_stage = tmp.join("bundle_stage");
    for tool in Tool::ALL {
      let bin_path = bundle_stage.join("bin").join(tool.binary_name(target));
      write_fake_bin(&bin_path, &format!("#!/bin/sh\necho '{} 0.1.0'\n", tool.name()));
    }
    write_fake_bin(
      &bundle_stage.join("bin").join(pactup_binary_name(target)),
      "#!/bin/sh\necho 'pactup 0.1.0'\n",
    );
    let bundle_archive = tmp.join(&bundle_name);
    assert!(
      Command::new("tar")
        .args(["-czf"])
        .arg(&bundle_archive)
        .args(["-C"])
        .arg(&bundle_stage)
        .arg("bin")
        .status()
        .expect("tar bundle")
        .success()
    );

    let pactup_stage = tmp.join("pactup_stage");
    write_fake_bin(
      &pactup_stage.join(pactup_binary_name(target)),
      "#!/bin/sh\necho 'pactup 0.1.0-self'\n",
    );
    let pactup_archive = tmp.join(&pactup_name);
    assert!(
      Command::new("tar")
        .args(["-czf"])
        .arg(&pactup_archive)
        .args(["-C"])
        .arg(&pactup_stage)
        .arg(pactup_binary_name(target))
        .status()
        .expect("tar pactup")
        .success()
    );

    let bundle_bytes = fs::read(&bundle_archive).unwrap();
    let pactup_bytes = fs::read(&pactup_archive).unwrap();
    let sums = format!(
      "{}  {bundle_name}\n{}  {pactup_name}\n",
      sha256_bytes(&bundle_bytes),
      sha256_bytes(&pactup_bytes)
    );

    let (base, handle) = spawn_bundle_mock_server(bundle_name, bundle_bytes, pactup_name, pactup_bytes, sums);
    let store = Store::new(tmp.join("store"));
    let client = ReleasesClient::with_base(store.cache_dir(), &base, None);
    let plan = ResolvedPlan {
      tools: Tool::ALL.to_vec(),
      version: "latest".to_owned(),
      shell_config: ShellConfig::Manual,
      shell: Shell::Zsh,
      install_self: false,
    };

    let mut out = Vec::new();
    let summary = execute_plan(&store, &client, &plan, target, &mut out).unwrap();
    assert_eq!(summary.version.to_string(), "0.1.0");
    assert_eq!(summary.installed.len(), 4);
    for tool in Tool::ALL {
      assert_eq!(store.current(tool).unwrap().to_string(), "0.1.0");
      assert!(store.bin_dir().join(tool.binary_name(target)).exists());
    }
    assert!(store.bin_dir().join(pactup_binary_name(target)).is_file());
    assert!(store.root.join("env").is_file());

    let releases = client.list_releases("salamaashoush/pactbox").unwrap();
    let updated_pactup = store.self_update(&client, &releases[0], target).unwrap();
    let out = Command::new(&updated_pactup).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "pactup 0.1.0-self");

    let _ = handle.join();
    let _ = fs::remove_dir_all(&tmp);
  }
}

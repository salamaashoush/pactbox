//! Deploys signed by keys this process does not hold in the manifest: a
//! keystore key, an external signer program, and two signers offline.

use std::path::{Path, PathBuf};

use kda_pact_api::{KeyFile, SigData, add_sigs, combine_sigs};
use kda_pact_crypto::{KdfParams, ed25519_public_key, encode_base16};
use kda_pact_network::{ChainGraph, Miner, MiningPolicy};
use kda_pact_project::{
  DeployOptions, Key, Keystore, PlanInput, PlanOptions, ProjectFiles, Report, Secrets, Status, TargetModules, deploy,
  scaffold,
};
use kda_pact_server::{AccessLog, MiningMode, NodeConfig, spawn_node};

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

/// What a local network with the prelude has, and no dependencies.
fn input() -> Fallible<PlanInput> {
  Ok(PlanInput {
    target: TargetModules::development(&kda_pact_network::prelude())?,
    dependencies: Vec::new(),
  })
}

fn serve() -> Fallible<String> {
  let config = NodeConfig {
    port: 0,
    graph: ChainGraph::parse("1").ok_or("no graph of one chain")?,
    network_id: "development".to_owned(),
    genesis: true,
    mining: MiningMode::OnDemand(MiningPolicy::devnet()),
    miner: Miner::none(),
    packages: kda_pact_network::prelude(),
    indexer: None,
    header_stream: false,
    persist_dir: None,
    post_quantum: false,
  };
  Ok(format!("http://{}", spawn_node(&config, AccessLog::Stdout)?))
}

fn scratch(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("kda-pact-signers-{}-{name}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  dir
}

/// `pact new todos` on one chain, with `signers` for its local network
/// and `keys` for its admin keyset.
fn project(name: &str, keys: &str, signers: &str) -> Fallible<PathBuf> {
  let dir = scratch(name);
  for file in scaffold("todos")? {
    let path = dir.join(&file.path);
    std::fs::create_dir_all(path.parent().ok_or("a file at the root")?)?;
    let contents = file
      .contents
      .replace("chains = \"petersen\"", "chains = 1")
      .replace("keys = [\"deployer\"]", &format!("keys = {keys}"))
      .replace("deployer = { dev = \"alice\" }", signers);
    std::fs::write(path, contents)?;
  }
  Ok(dir)
}

fn run(
  root: &Path,
  url: &str,
  plan: PlanOptions,
  keystore: &dyn Fn(&str, bool) -> Result<Key, String>,
) -> Fallible<Report> {
  let files = ProjectFiles::load(root)?;
  let options = DeployOptions {
    plan,
    url: Some(url.to_owned()),
    ..DeployOptions::default()
  };
  Ok(deploy(
    &files,
    "local",
    &options,
    &Secrets {
      env: &|_| None,
      keystore,
    },
    input()?,
  )?)
}

fn no_keystore(name: &str, _: bool) -> Result<Key, String> {
  Err(format!("no keystore key {name}"))
}

fn installed(report: &Report) -> bool {
  report
    .outcomes
    .iter()
    .any(|o| o.step == "pact/todos.pact" && o.status == Status::Done && o.action == "install")
}

fn public(secret: &[u8; 32]) -> String {
  encode_base16(&ed25519_public_key(secret))
}

#[test]
fn a_keystore_key_signs_once_unlocked() {
  let url = serve().unwrap();
  let secret = [3u8; 32];
  let cheap = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };
  let store = Keystore::with_params(scratch("keys"), cheap);
  store.create("deployer", &secret, "pass").unwrap();
  let root = project("keystore", "[\"deployer\"]", "deployer = { keystore = \"deployer\" }").unwrap();
  let keystore = |name: &str, publics_only: bool| -> Result<Key, String> {
    let public = store.public(name).map_err(|e| e.to_string())?;
    let secret = if publics_only {
      None
    } else {
      Some(store.unlock(name, "pass").map_err(|e| e.to_string())?)
    };
    Ok(Key {
      public,
      secret,
      external: None,
    })
  };
  let report = run(&root, &url, PlanOptions::default(), &keystore).unwrap();
  assert!(report.complete() && installed(&report), "{:#?}", report.outcomes);
}

#[cfg(unix)]
#[test]
fn an_external_signer_signs_over_its_protocol() {
  use std::os::unix::fs::PermissionsExt as _;
  let url = serve().unwrap();
  let secret = [4u8; 32];
  let dir = scratch("external-signer");
  std::fs::create_dir_all(&dir).unwrap();
  let key_file = dir.join("deployer.yaml");
  std::fs::write(
    &key_file,
    format!(
      "public: \"{}\"\nsecret: \"{}\"\n",
      public(&secret),
      encode_base16(&secret)
    ),
  )
  .unwrap();
  let program = dir.join("signer");
  std::fs::write(
    &program,
    format!(
      "#!/bin/sh\nPACT_SIGNER_KEY_FILE='{}' exec '{}' \"$@\"\n",
      key_file.display(),
      env!("CARGO_BIN_EXE_pact-keyfile-signer")
    ),
  )
  .unwrap();
  std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
  let signer = format!(
    "deployer = {{ external = \"{}\", public = \"{}\" }}",
    program.display(),
    public(&secret)
  );
  let root = project("external", "[\"deployer\"]", &signer).unwrap();
  let report = run(&root, &url, PlanOptions::default(), &no_keystore).unwrap();
  assert!(report.complete() && installed(&report), "{:#?}", report.outcomes);
}

/// The signature data in `path` signed by `key`, as `pact sign` signs it.
fn signed(path: &Path, key: &[u8; 32]) -> Fallible<SigData> {
  let data = SigData::from_yaml(&std::fs::read_to_string(path)?)?;
  let key = KeyFile {
    public: ed25519_public_key(key),
    secret: *key,
  };
  Ok(SigData::from_yaml(&add_sigs(data, &[key], true)?)?)
}

#[test]
fn two_signers_sign_offline_and_the_next_run_sends() {
  let url = serve().unwrap();
  let (first, second) = ([5u8; 32], [6u8; 32]);
  let signers = format!(
    "deployer = {{ env = \"DEPLOYER_SECRET_KEY\", public = \"{}\" }}\nsecond = {{ env = \"SECOND_SECRET_KEY\", public = \"{}\" }}",
    public(&first),
    public(&second)
  );
  let root = project("offline", "[\"deployer\", \"second\"]", &signers).unwrap();
  let offline = PlanOptions {
    offline_sign: true,
    ..PlanOptions::default()
  };

  let first_run = run(&root, &url, offline.clone(), &no_keystore).unwrap();
  assert!(first_run.ok() && !first_run.complete());
  let waiting = first_run.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!((waiting.status, waiting.action), (Status::Waiting, "install"));
  let pending = root.join(".pact/deployments/local/pending/pact_todos_pact-0.yaml");
  assert_eq!(waiting.detail, format!("signatures needed in {}", pending.display()));

  let copy = root.join("copy.yaml");
  std::fs::copy(&pending, &copy).unwrap();
  let by_first = signed(&pending, &first).unwrap();
  std::fs::write(&pending, by_first.to_yaml()).unwrap();
  let half = run(&root, &url, offline.clone(), &no_keystore).unwrap();
  let still = half.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!(still.status, Status::Waiting);
  assert_eq!(
    still.detail,
    format!("1 of 3 signatures still missing in {}", pending.display())
  );
  assert_eq!(half.sent(), 0);

  let by_second = signed(&copy, &second).unwrap();
  let both = combine_sigs(&[by_first, by_second], true).unwrap();
  std::fs::write(&pending, both).unwrap();
  let last = run(&root, &url, offline.clone(), &no_keystore).unwrap();
  assert!(last.complete(), "{:#?}", last.outcomes);
  let sent = last.outcomes.iter().find(|o| o.step == "pact/todos.pact").unwrap();
  assert_eq!((sent.status, sent.detail.as_str()), (Status::Done, "signed offline"));
  assert_eq!(last.sent(), 1);
  let again = run(&root, &url, offline, &no_keystore).unwrap();
  assert_eq!(again.sent(), 0, "{:#?}", again.outcomes);
}

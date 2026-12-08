//! On-chain sources through a node's `/local`, from a `pact server
//! --chains` started here: its prelude holds mainnet's `util` and `kip`
//! modules, and a module deployed to one chain shows how answers group.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pactbox_chainweb_sync::NodeApi;
use pactbox_crypto::decode_base16;
use pactbox_network::genesis::ACCOUNTS;
use pactbox_network::{ChainGraph, ChainId, Miner, MiningPolicy, Tx};
use pactbox_packages::{Cache, Fetch, Fetcher, Mode, resolve};
use pactbox_project::{Chains, MANIFEST, Manifest};
use pactbox_server::{AccessLog, MiningMode, NodeConfig, spawn_node};

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pactbox-packages-chain-{name}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  dir
}

/// A twenty-chain development node with genesis and the prelude.
fn node(dir: &std::path::Path) -> String {
  let config = NodeConfig {
    port: 0,
    graph: ChainGraph::twenty(),
    network_id: "development".to_owned(),
    genesis: true,
    mining: MiningMode::OnDemand(MiningPolicy::immediate()),
    miner: Miner::none(),
    packages: pactbox_network::prelude(),
    indexer: None,
    header_stream: false,
    persist_dir: None,
    post_quantum: false,
  };
  let log = AccessLog::file(dir).unwrap_or_else(|e| panic!("{e}"));
  let addr = spawn_node(&config, log).unwrap_or_else(|e| panic!("{e}"));
  format!("http://{addr}")
}

fn source(path: &str) -> String {
  std::fs::read_to_string(format!(
    "{}/../pactbox-network/packages/{path}",
    env!("CARGO_MANIFEST_DIR")
  ))
  .unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Deploys `code` to `chain` only, signed by `sender00`, and waits for it.
fn deploy_on(url: &str, chain: ChainId, code: &str) {
  let operator = ACCOUNTS[0];
  let secret: [u8; 32] = decode_base16(operator.secret_key.as_bytes())
    .ok()
    .and_then(|b| b.try_into().ok())
    .unwrap_or_else(|| panic!("a 32-byte key"));
  let now = SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
  let tx = Tx::exec(code)
    .sender(operator.name)
    .signed_by(operator.public_key, secret, Vec::new());
  let command = tx.command(&tx.payload("development", chain, now, "deploy-on"));
  let mut api = NodeApi::new(url, "development");
  let keys = api.send(chain, &[command]).unwrap_or_else(|e| panic!("{e}"));
  for _ in 0..100 {
    if !api.poll(chain, &keys).unwrap_or_else(|e| panic!("{e}")).is_empty() {
      return;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  panic!("not mined");
}

#[test]
fn a_nodes_modules_are_fetched_per_chain_grouped_by_hash_and_cached() {
  let dir = temp_dir("fetch");
  let url = node(&dir);
  deploy_on(
    &url,
    ChainId(3),
    "(namespace 'free) (module only-here G (defcap G () true))",
  );
  let cache = Cache::new(dir.join("cache"));
  let mut fetch = Fetcher::new(cache.clone(), BTreeMap::from([("development".to_owned(), url)]));
  let modules = ["util.guards", "kip.account-protocols-v1", "free.only-here"].map(str::to_owned);
  let fetched = fetch.chain("development", &modules).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(fetched.len(), 3);
  for (m, path) in fetched
    .iter()
    .zip(["util/guards.pact", "kip/account-protocols-v1.pact"])
  {
    assert_eq!(m.chains, Chains::All, "{}", m.name);
    assert_eq!(m.code, source(path).trim_end(), "{}", m.name);
    let cached = std::fs::read_to_string(cache.module_path("development", &m.name, &m.hash));
    assert_eq!(cached.ok().as_deref(), Some(m.code.as_str()));
  }
  assert_eq!(fetched[2].chains, Chains::Only(vec![ChainId(3)]));
  let e = fetch.chain("development", &["free.nowhere".to_owned()]).err();
  assert_eq!(e.as_deref(), Some("free.nowhere is on no chain of development"));
  let e = fetch.chain("testnet04", &["util.guards".to_owned()]).err();
  assert!(e.is_some_and(|e| e.starts_with("no node for `testnet04`")));
}

#[test]
fn an_on_chain_dependency_locks_the_hashes_the_node_gave() {
  let dir = temp_dir("resolve");
  let url = node(&dir);
  let project = dir.join("project");
  let text = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n\n[dependencies]\nguards = { chain = \"development\", modules = [\"util.guards\"] }\n";
  std::fs::create_dir_all(&project).unwrap_or_else(|e| panic!("{e}"));
  std::fs::write(project.join(MANIFEST), text).unwrap_or_else(|e| panic!("{e}"));
  let manifest = Manifest::parse(MANIFEST, text).unwrap_or_else(|e| panic!("{e}"));
  let mut fetch = Fetcher::new(
    Cache::new(dir.join("cache")),
    BTreeMap::from([("development".to_owned(), url)]),
  );
  let r = resolve(&project, &manifest, None, &mut fetch, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let guards = r.lock.package("guards").unwrap_or_else(|| panic!("locked"));
  assert_eq!(guards.modules.len(), 1);
  assert_eq!(guards.modules[0].chains, Chains::All);
  let again = resolve(&project, &manifest, Some(&r.lock), &mut fetch, &Mode::Locked).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(again.lock, r.lock);
}

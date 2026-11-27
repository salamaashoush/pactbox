//! `[networks.local] packages` on a local network: a path package with a
//! declared keyset installed after the prelude it uses, and an on-chain
//! dependency installed from its code when the prelude is off.

use std::path::{Path, PathBuf};

use kda_pact_api::{CommandResult, LocalOptions, PactResult};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{ChainGraph, ChainId, ChainwebVersion, LocalResult, Network, NetworkConfig, Tx, prelude};
use kda_pact_packages::{Checkout, Fetch, FetchedModule, Mode, local_packages, resolve};
use kda_pact_project::{Chains, GitPin, MANIFEST, Manifest};
use kda_pact_value::PactValue;

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("kda-pact-packages-local-{name}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  dir
}

fn write(path: &Path, text: &str) {
  if let Some(dir) = path.parent() {
    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
  }
  std::fs::write(path, text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
}

/// Serves `util.guards` from this repository's `packages/` as a network
/// would.
struct Guards;

impl Fetch for Guards {
  fn git(&mut self, url: &str, _: &GitPin) -> Result<Checkout, String> {
    Err(format!("offline: {url}"))
  }

  fn chain(&mut self, _: &str, _: &[String]) -> Result<Vec<FetchedModule>, String> {
    let code = std::fs::read_to_string(format!(
      "{}/../../packages/util/guards.pact",
      env!("CARGO_MANIFEST_DIR")
    ))
    .map_err(|e| e.to_string())?;
    Ok(vec![FetchedModule {
      name: "util.guards".to_owned(),
      hash: "mainnet-hash".to_owned(),
      code: code.trim_end().to_owned(),
      chains: Chains::All,
    }])
  }
}

fn network(packages: Vec<kda_pact_network::LocalPackage>) -> Network {
  Network::new(NetworkConfig {
    version: ChainwebVersion::development_with(ChainGraph::petersen()),
    packages,
    ..NetworkConfig::development()
  })
  .unwrap_or_else(|e| panic!("{e}"))
}

fn local(net: &mut Network, code: &str) -> PactValue {
  let command = net
    .command(ChainId(2), &Tx::exec(code))
    .unwrap_or_else(|e| panic!("{e}"));
  match net.local(ChainId(2), &command, LocalOptions::default()) {
    Ok(LocalResult::Legacy(CommandResult {
      result: PactResult::Success(v),
      ..
    })) => v,
    other => panic!("{code}: {other:?}"),
  }
}

#[test]
fn a_path_package_installs_after_the_prelude_with_its_keyset_defined() {
  let root = temp_dir("path");
  write(
    &root.join("lib").join(MANIFEST),
    "[package]\nname = \"lib\"\nversion = \"1.0.0\"\nnamespace = \"mylib\"\ncontracts = [\"*.pact\"]\n\n[package.keysets]\nadmin = \"admin\"\n\n[package.data]\nns = \"namespace\"\n",
  );
  write(
    &root.join("lib/lib.pact"),
    "(namespace (read-msg 'ns))\n(module lib \"mylib.admin\"\n  (use util.guards)\n  (defun later:guard () (after-date (time \"2030-01-01T00:00:00Z\"))))\n(read-msg 'ns)\n",
  );
  let text = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n\n[dependencies]\nlib = { path = \"lib\" }\n";
  write(&root.join(MANIFEST), text);
  let manifest = Manifest::parse(MANIFEST, text).unwrap_or_else(|e| panic!("{e}"));
  let r = resolve(&root, &manifest, None, &mut Guards, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  let packages = local_packages(&r, &["lib".to_owned()], &prelude()).unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(packages.len(), 1);
  assert_eq!(
    packages[0].keysets.iter().map(ToString::to_string).collect::<Vec<_>>(),
    ["mylib.admin"]
  );
  let mut all = prelude();
  all.extend(packages);
  let mut net = network(all);
  let keyset = local(&mut net, "(describe-keyset \"mylib.admin\")");
  assert_eq!(
    keyset.to_stable_json(),
    format!("{{\"pred\":\"keys-all\",\"keys\":[\"{}\"]}}", ACCOUNTS[0].public_key)
  );
  assert!(matches!(local(&mut net, "(mylib.lib.later)"), PactValue::Guard(_)));
  let e = local_packages(&r, &["lib".to_owned()], &[]).err();
  assert!(
    e.is_some_and(|e| e.contains("util.guards")),
    "without the prelude lib cannot lower"
  );
}

#[test]
fn without_the_prelude_an_on_chain_dependency_installs_from_its_code() {
  let root = temp_dir("chain");
  let text = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = [\"*.pact\"]\n\n[dependencies]\nguards = { chain = \"mainnet01\", modules = [\"util.guards\"] }\n";
  write(&root.join(MANIFEST), text);
  let manifest = Manifest::parse(MANIFEST, text).unwrap_or_else(|e| panic!("{e}"));
  let r = resolve(&root, &manifest, None, &mut Guards, &Mode::Normal).unwrap_or_else(|e| panic!("{e}"));
  assert!(
    local_packages(&r, &["guards".to_owned()], &prelude())
      .unwrap_or_else(|e| panic!("{e}"))
      .is_empty()
  );
  let packages = local_packages(&r, &["guards".to_owned()], &[]).unwrap_or_else(|e| panic!("{e}"));
  let mut net = network(packages);
  let hash = local(&mut net, "(at 'hash (describe-module \"util.guards\"))");
  assert!(matches!(hash, PactValue::String(_)));
}

//! `[networks.local] packages` on a local network: a path package with a
//! declared keyset installed after the prelude it uses, and an on-chain
//! dependency installed from its code when the prelude is off.

use std::path::{Path, PathBuf};

use pactbox_api::{CommandResult, LocalOptions, PactResult};
use pactbox_network::genesis::ACCOUNTS;
use pactbox_network::{ChainGraph, ChainId, ChainwebVersion, LocalResult, Network, NetworkConfig, Tx, prelude};
use pactbox_packages::{
  Checkout, Fetch, FetchedModule, Mode, PackageHost, local_packages, plan_input, resolve, write_lock,
};
use pactbox_project::{Chains, GitPin, MANIFEST, Manifest};
use pactbox_repl::check::{Host, analyze};
use pactbox_value::{ModuleName, NamespaceName, PactValue, Text};

fn temp_dir(name: &str) -> PathBuf {
  let dir = std::env::temp_dir().join(format!("pactbox-packages-local-{name}-{}", std::process::id()));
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
      "{}/../pactbox-network/packages/util/guards.pact",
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

fn network(packages: Vec<pactbox_network::LocalPackage>) -> Network {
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

#[test]
fn a_package_whose_modules_are_all_in_the_prelude_is_skipped() {
  let root = temp_dir("prelude-skip");
  let account_protocols = std::fs::read_to_string(format!(
    "{}/../pactbox-network/packages/kip/account-protocols-v1.pact",
    env!("CARGO_MANIFEST_DIR")
  ))
  .unwrap();
  write(
    &root.join("kip").join(MANIFEST),
    "[package]\nname = \"kip\"\nversion = \"1.0.0\"\nnamespace = \"kip\"\ncontracts = [\"*.pact\"]\n",
  );
  write(&root.join("kip/account-protocols-v1.pact"), &account_protocols);
  let text =
    "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = []\n\n[dependencies]\nkip = { path = \"kip\" }\n";
  write(&root.join(MANIFEST), text);
  let manifest = Manifest::parse(MANIFEST, text).unwrap();
  let r = resolve(&root, &manifest, None, &mut Guards, &Mode::Normal).unwrap();

  assert!(
    local_packages(&r, &["kip".to_owned()], &prelude()).unwrap().is_empty(),
    "a package whose modules are all in the prelude should be skipped"
  );
  let without_prelude = local_packages(&r, &["kip".to_owned()], &[]).unwrap();
  assert_eq!(without_prelude.len(), 1);
  let mut net = network(without_prelude);
  let hash = local(&mut net, "(at 'hash (describe-module \"kip.account-protocols-v1\"))");
  assert!(matches!(hash, PactValue::String(_)));
}

#[test]
fn a_multi_module_package_with_coin_keysets_upgrade_and_deploy_steps_installs_and_analyzes() {
  let root = temp_dir("marmalade-like");
  let account_protocols = std::fs::read_to_string(format!(
    "{}/../pactbox-network/packages/kip/account-protocols-v1.pact",
    env!("CARGO_MANIFEST_DIR")
  ))
  .unwrap();
  // `kip` has one interface already in `prelude` and one new interface.
  write(
    &root.join("kip").join(MANIFEST),
    "[package]\nname = \"kip\"\nversion = \"1.0.0\"\nnamespace = \"kip\"\ncontracts = [\"*.pact\"]\n",
  );
  write(&root.join("kip/account-protocols-v1.pact"), &account_protocols);
  write(
    &root.join("kip/poly-fungible-v3.pact"),
    "(namespace 'kip)\n(interface poly-fungible-v3\n  (defun total-supply:decimal (id:string)))\n",
  );

  // `marmalade-v2` depends on `kip`, references `coin` + `fungible-v2`, defines
  // `[package.keysets]`, uses `(if (read-msg 'upgrade) ...)`, and declares
  // `[[package.deploy]]` init steps (one with leading comment + `(namespace ...)`
  // and `data` override, one without leading `(namespace ...)`, and one upgrade-only).
  write(
    &root.join("marmalade-v2").join(MANIFEST),
    r#"
[package]
name = "marmalade-v2"
version = "2.0.0"
namespace = "marmalade-v2"
contracts = ["pact/*.pact"]

[package.keysets]
marmalade-contract-admin = "admin"

[package.data]
ns = "namespace"
admin_ks = "keyset:marmalade-contract-admin"

[package.dependencies]
kip = { path = "../kip" }

[[package.deploy]]
name = "manager-init"
code-file = "scripts/init.pact"
data = { init_flag = true, upgrade = true }
when = "once"

[[package.deploy]]
name = "post-init"
code = "(enforce (policy-manager.is-init) \"not initialized\")"
when = "once"

[[package.deploy]]
name = "upgrade-only"
code = "(enforce false \"must not run on install\")"
when = "upgrade"
"#,
  );
  write(
    &root.join("marmalade-v2/pact/ledger.pact"),
    r#"
(namespace (read-msg 'ns))
(module ledger GOVERNANCE
  (implements kip.poly-fungible-v3)
  (use coin)
  (use fungible-v2)
  (defcap GOVERNANCE ()
    (enforce-guard "marmalade-v2.marmalade-contract-admin"))
  (defschema token-schema
    id:string
    supply:decimal)
  (deftable tokens:{token-schema})
  (defun total-supply:decimal (id:string)
    (at 'supply (read tokens id)))
  (defun token-count:integer ()
    (length (keys tokens)))
  (defun coin-precision:integer ()
    (coin.precision))
)
(if (read-msg 'upgrade)
  ["upgrade complete"]
  [(create-table tokens)])
"#,
  );
  write(
    &root.join("marmalade-v2/pact/policy-manager.pact"),
    r#"
(namespace (read-msg 'ns))
(module policy-manager GOVERNANCE
  (use coin)
  (use marmalade-v2.ledger)
  (defcap GOVERNANCE ()
    (enforce-guard "marmalade-v2.marmalade-contract-admin"))
  (defschema cfg
    initialized:bool
    admin:string)
  (deftable configs:{cfg})
  (defun init:string (flag:bool admin:string)
    (with-capability (GOVERNANCE)
      (insert configs "default" { "initialized": flag, "admin": admin })))
  (defun is-init:bool ()
    (at 'initialized (read configs "default")))
  (defun admin-name:string ()
    (at 'admin (read configs "default")))
)
(if (read-msg 'upgrade)
  ["upgrade complete"]
  [(create-table configs)])
"#,
  );
  write(
    &root.join("marmalade-v2/scripts/init.pact"),
    r#"
;; Initialize policy manager with overridden step data + merged base data.
(namespace (read-string 'ns))
(enforce (read-msg 'upgrade) "step data must override default upgrade=false")
(marmalade-v2.policy-manager.init (read-msg 'init_flag) (read-string 'admin_ks))
"#,
  );

  let text = "[project]\nname = \"app\"\nnamespace = \"free\"\ncontracts = []\n\n[dependencies]\nmarmalade-v2 = { path = \"marmalade-v2\" }\n";
  write(&root.join(MANIFEST), text);
  let manifest = Manifest::parse(MANIFEST, text).unwrap();
  let r = resolve(&root, &manifest, None, &mut Guards, &Mode::Normal).unwrap();

  // 1. local_packages skips `kip.account-protocols-v1` (already in prelude),
  //    installs `kip.poly-fungible-v3` and `marmalade-v2`, injects `upgrade: false`,
  //    merges step data on top of base, and respects leading `(namespace ...)`.
  let packages = local_packages(&r, &["marmalade-v2".to_owned()], &prelude()).unwrap();
  assert_eq!(packages.len(), 2, "{packages:#?}");
  assert_eq!(packages[0].namespace.0.as_ref(), "kip");
  assert_eq!(packages[0].files.len(), 1);
  assert!(packages[0].files[0].name.ends_with("poly-fungible-v3.pact"));

  let marm = &packages[1];
  assert_eq!(marm.namespace.0.as_ref(), "marmalade-v2");
  assert_eq!(
    marm.keysets.iter().map(ToString::to_string).collect::<Vec<_>>(),
    ["marmalade-v2.marmalade-contract-admin"]
  );
  // 2 contracts + 2 non-upgrade deploy steps (`upgrade-only` excluded).
  assert_eq!(marm.files.len(), 4);
  let init_file = marm.files.iter().find(|f| f.name.ends_with("manager-init")).unwrap();
  assert!(
    !init_file.code.starts_with("(namespace \"marmalade-v2\")\n"),
    "leading comment + (namespace ...) must not get a duplicate prefix: {}",
    init_file.code
  );
  let post_file = marm.files.iter().find(|f| f.name.ends_with("post-init")).unwrap();
  assert!(
    post_file.code.starts_with("(namespace \"marmalade-v2\")\n"),
    "step without leading (namespace ...) should get home namespace prepended: {}",
    post_file.code
  );

  // 2. Installing prelude + packages into a live Network succeeds end-to-end.
  let mut all = prelude();
  all.extend(packages);
  let mut net = network(all);
  assert_eq!(
    local(&mut net, "(marmalade-v2.policy-manager.is-init)").to_stable_json(),
    "true"
  );
  assert_eq!(
    local(&mut net, "(marmalade-v2.policy-manager.admin-name)").to_stable_json(),
    "\"marmalade-v2.marmalade-contract-admin\""
  );
  assert_eq!(
    local(&mut net, "(marmalade-v2.ledger.token-count)").to_stable_json(),
    "{\"int\":0}"
  );
  assert_eq!(
    local(&mut net, "(marmalade-v2.ledger.coin-precision)").to_stable_json(),
    "{\"int\":12}"
  );

  // 3. PackageHost::new seeds genesis + prelude so packages referencing `coin`
  //    and `fungible-v2` lower cleanly and expose both genesis and package modules.
  let host = PackageHost::new(&r).unwrap();
  assert!(host.module(&ModuleName::new("coin", None)).is_some());
  assert!(host.module(&ModuleName::new("fungible-v2", None)).is_some());
  assert!(
    host
      .module(&ModuleName::new(
        "poly-fungible-v3",
        Some(NamespaceName(Text::from("kip")))
      ))
      .is_some()
  );
  assert!(
    host
      .module(&ModuleName::new(
        "ledger",
        Some(NamespaceName(Text::from("marmalade-v2")))
      ))
      .is_some()
  );
  assert!(
    host
      .module(&ModuleName::new(
        "policy-manager",
        Some(NamespaceName(Text::from("marmalade-v2")))
      ))
      .is_some()
  );

  // 4. Static analysis (as used by `pact check` and `pact codegen`) of a consumer
  //    contract importing `coin`, `kip.poly-fungible-v3`, and `marmalade-v2.*`
  //    succeeds with zero diagnostics and produces the expected module interface.
  let consumer = r#"
(namespace "free")
(module nft-app G
  (defcap G () true)
  (use coin)
  (use marmalade-v2.ledger)
  (use marmalade-v2.policy-manager)
  (defun status:bool ()
    (and (marmalade-v2.policy-manager.is-init) (= (coin.precision) 12)))
  (defun supply:decimal (id:string)
    (marmalade-v2.ledger.total-supply id))
)
"#;
  let found = analyze("nft-app.pact", consumer, &host);
  assert!(found.diagnostics.is_empty(), "{:#?}", found.diagnostics);
  assert_eq!(found.modules.len(), 1);
  assert_eq!(found.modules[0].interface.name.to_string(), "free.nft-app");
  let member_names: Vec<&str> = found.modules[0]
    .interface
    .members
    .iter()
    .map(|m| m.name.as_ref())
    .collect();
  assert_eq!(member_names, ["G", "status", "supply"]);
}

fn write_remote_deployed_fixtures(root: &Path) -> Manifest {
  write(
    &root.join("kip").join(MANIFEST),
    r#"
[package]
name = "kip"
version = "1.0.0"
namespace = "kip"
contracts = ["*.pact"]

[package.deployed.mainnet01]
namespace = "kip"
chains = "all"

[package.deployed.testnet06]
namespace = "kip-test"
chains = "all"
"#,
  );
  write(
    &root.join("kip/poly-fungible-v3.pact"),
    "(namespace 'kip)\n(interface poly-fungible-v3 (defun total-supply:decimal (id:string)))\n",
  );
  write(
    &root.join("marmalade-v2").join(MANIFEST),
    r#"
[package]
name = "marmalade-v2"
version = "2.0.0"
namespace = "marmalade-v2"
contracts = ["*.pact"]

[package.dependencies]
kip = { path = "../kip" }

[package.deployed.mainnet01]
namespace = "marmalade-v2"
chains = "all"

[package.deployed.testnet06]
namespace = "marmalade-test"
chains = "all"
"#,
  );
  write(
    &root.join("marmalade-v2/ledger.pact"),
    r"
(namespace 'marmalade-v2)
(module ledger G
  (implements kip.poly-fungible-v3)
  (use coin)
  (defcap G () true)
  (defun total-supply:decimal (id:string) 0.0))
",
  );

  let text = r#"
[project]
name = "app"
namespace = "free"
contracts = []

[dependencies]
marmalade-v2 = { path = "marmalade-v2" }

[networks.mainnet]
url = "https://api.chainweb.com"
network-id = "mainnet01"
chains = [8]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.mainnet.signers]
payer = { env = "KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet06"
chains = [8]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.testnet.signers]
payer = { env = "KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }

[networks.testnet-bound]
url = "https://api.testnet.chainweb.com"
network-id = "testnet06"
chains = [8]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }
bind = { "marmalade-v2" = "my-marmalade" }

[networks.testnet-bound.signers]
payer = { env = "KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }
"#;
  write(&root.join(MANIFEST), text);
  Manifest::parse(MANIFEST, text).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn plan_input_loads_deployed_packages_on_remote_networks() {
  let root = temp_dir("remote-deployed");
  let manifest = write_remote_deployed_fixtures(&root);
  let r = resolve(&root, &manifest, None, &mut Guards, &Mode::Normal).unwrap();
  write_lock(&root, &r.lock).unwrap();

  let mainnet = plan_input(&root, &manifest, "mainnet").unwrap();
  assert!(mainnet.dependencies.is_empty());
  assert!(mainnet.target.contains(&ModuleName::new(
    "poly-fungible-v3",
    Some(NamespaceName(Text::from("kip")))
  )));
  assert!(mainnet.target.contains(&ModuleName::new(
    "ledger",
    Some(NamespaceName(Text::from("marmalade-v2")))
  )));

  let testnet = plan_input(&root, &manifest, "testnet").unwrap();
  assert!(testnet.dependencies.is_empty());
  assert!(testnet.target.contains(&ModuleName::new(
    "poly-fungible-v3",
    Some(NamespaceName(Text::from("kip-test")))
  )));
  assert!(testnet.target.contains(&ModuleName::new(
    "ledger",
    Some(NamespaceName(Text::from("marmalade-test")))
  )));
  assert!(!testnet.target.contains(&ModuleName::new(
    "ledger",
    Some(NamespaceName(Text::from("marmalade-v2")))
  )));

  // When a package is bound on a remote network, it is deployed as a dependency
  // rather than pre-populated into `target`.
  let bound = plan_input(&root, &manifest, "testnet-bound").unwrap();
  assert!(bound.target.contains(&ModuleName::new(
    "poly-fungible-v3",
    Some(NamespaceName(Text::from("kip-test")))
  )));
  assert!(!bound.target.contains(&ModuleName::new(
    "ledger",
    Some(NamespaceName(Text::from("marmalade-test")))
  )));
  assert_eq!(bound.dependencies.len(), 1);
  assert_eq!(bound.dependencies[0].package, "marmalade-v2");
}

//! `pact.toml` as `docs/plans/project-and-deploy.md` section 2.0 writes it,
//! and the errors a wrong one gets.

use pactbox_api::Scheme;
use pactbox_chainweb_version::ChainId;
use pactbox_project::{
  Chains, Code, Codegen, CodegenRuntime, Data, DataSource, Dependency, GitPin, JsRunner, Manifest, Mining,
  NamespaceTarget, NetworkKind, Predicate, SignerSource, TargetId, TestJs, When, ZkConfig, scaffold,
};
use pactbox_value::json::Json;

fn parse(text: &str) -> Manifest {
  match Manifest::parse("pact.toml", text) {
    Ok(m) => m,
    Err(e) => panic!("{e}"),
  }
}

fn errors(text: &str) -> Vec<String> {
  match Manifest::parse("pact.toml", text) {
    Ok(m) => panic!("parsed: {m:?}"),
    Err(e) => e.0.iter().map(ToString::to_string).collect(),
  }
}

const PROJECT: &str = r#"
[project]
name = "app"
namespace = "app"
contracts = ["pact/**/*.pact"]
"#;

#[test]
fn the_scaffold_manifest_parses() {
  let files = scaffold("todos").unwrap();
  let manifest = files.iter().find(|f| f.path == "pact.toml").unwrap();
  let m = parse(&manifest.contents);
  let project = m.project.unwrap();
  assert_eq!((project.name.as_str(), project.namespace.as_str()), ("todos", "todos"));
  assert_eq!(project.tests, ["pact/**/*.repl"]);
  assert_eq!(project.upgrade_key, "upgrade");
  assert_eq!(m.keysets["admin"].keys, ["deployer"]);
  assert_eq!(m.keysets["admin"].pred, Predicate::KeysAll);
  let local = &m.networks["local"];
  let NetworkKind::Local(l) = &local.kind else {
    panic!("{local:?}")
  };
  assert_eq!(l.chains.name(), "petersen");
  assert_eq!((l.port, l.mining), (1848, Mining::OnDemand));
  assert_eq!(
    l.accounts
      .iter()
      .map(|a| (a.name.as_str(), a.scheme))
      .collect::<Vec<_>>(),
    [("alice", Scheme::Ed25519), ("bob", Scheme::Ed25519)]
  );
  assert!(!l.post_quantum);
  assert_eq!(local.namespace, NamespaceTarget::Name("todos".to_owned()));
  assert_eq!(local.signers["deployer"], SignerSource::Dev("alice".to_owned()));
}

#[test]
fn the_design_example_parses() {
  let m = parse(
    r#"
[project]
name = "todos"
contracts = ["pact/**/*.pact"]
tests = ["pact/**/*.repl"]
namespace = "app"

[toolchain]
pact = "0.4"

[dependencies]
marmalade = { git = "https://github.com/kda-community/marmalade", rev = "0404eb7" }
mylib = { path = "../mylib" }
guards = { chain = "mainnet01", modules = ["util.guards"] }

[keysets.admin]
keys = ["deployer"]
pred = "keys-all"

[networks.local]
chains = "petersen"
genesis = "development"
port = 8080
mining = "on-demand"
accounts = ["alice", "bob"]
packages = ["marmalade"]
namespace = { principal = "admin" }

[networks.local.signers]
deployer = { dev = "alice" }

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0, 1]
namespace = { principal = "admin" }
gas-payer = { account = "k:5b4c", signer = "deployer" }
gas-price = "0.00000001"

[networks.testnet.signers]
deployer = { keystore = "testnet-deployer" }

[networks.testnet.bind]
marmalade-v2 = { principal = "admin" }

[[deploy]]
name = "seed"
code-file = "deploy/seed.pact"
data-file = "deploy/seed.yaml"
after = ["todos"]
when = "once"
check = "(app.todos.seeded)"
signers = [{ name = "deployer" }]
"#,
  );
  assert_eq!(
    m.dependencies["marmalade"],
    Dependency::Git {
      url: "https://github.com/kda-community/marmalade".to_owned(),
      pin: GitPin::Rev("0404eb7".to_owned()),
      path: None,
    }
  );
  assert_eq!(m.dependencies["mylib"], Dependency::Path("../mylib".to_owned()));
  assert_eq!(
    m.dependencies["guards"],
    Dependency::Chain {
      network: "mainnet01".to_owned(),
      modules: vec!["util.guards".to_owned()],
    }
  );
  let testnet = &m.networks["testnet"];
  let NetworkKind::Remote(r) = &testnet.kind else {
    panic!("{testnet:?}")
  };
  assert_eq!(r.network_id, "testnet04");
  assert_eq!(r.chains, Chains::Only(vec![ChainId(0), ChainId(1)]));
  assert_eq!(testnet.gas_payer.as_ref().map(|g| g.signer.as_str()), Some("deployer"));
  assert_eq!(
    testnet.gas_price.as_ref().map(ToString::to_string).as_deref(),
    Some("0.00000001")
  );
  assert_eq!(
    testnet.bind["marmalade-v2"],
    NamespaceTarget::Principal {
      keyset: "admin".to_owned()
    }
  );
  let NetworkKind::Local(l) = &m.networks["local"].kind else {
    panic!()
  };
  assert_eq!((l.port, l.packages.as_slice()), (8080, &["marmalade".to_owned()][..]));
  let seed = &m.deploy[0];
  assert_eq!(seed.code, Code::File("deploy/seed.pact".to_owned()));
  assert_eq!(seed.data, Some(Data::File("deploy/seed.yaml".to_owned())));
  assert_eq!((seed.when, &seed.chains), (When::Once, &Chains::All));
  assert_eq!(seed.signers[0].name, "deployer");
  assert_eq!(seed.signers[0].caps, [] as [std::string::String; 0]);
}

#[test]
fn a_package_manifest_parses() {
  let m = parse(
    r#"
[package]
name = "marmalade"
version = "2.1.0"
namespace = "marmalade-v2"
contracts = ["pact/ledger/*.pact", "pact/policy-manager/*.pact"]

[package.keysets]
marmalade-contract-admin = "admin"

[package.data]
ns = "namespace"
admin_keyset = "keyset:marmalade-contract-admin"
fee = { value = { decimal = "0.5" } }

[[package.deploy]]
name = "policy-init"
code-file = "pact/policy-manager/manager-init.pact"
when = "install"

[package.deployed.mainnet01]
namespace = "marmalade-v2"
chains = "all"

[package.dependencies]
kip = { git = "https://github.com/acme/marmalade", tag = "v2.1.0", path = "pact/kip" }
"#,
  );
  assert!(m.project.is_none());
  let p = m.package.unwrap();
  assert_eq!(p.keysets["marmalade-contract-admin"], "admin");
  assert_eq!(p.data["ns"], DataSource::Namespace);
  assert_eq!(
    p.data["admin_keyset"],
    DataSource::Keyset("marmalade-contract-admin".to_owned())
  );
  let decimal = Json::Object([("decimal".to_owned(), Json::String("0.5".to_owned()))].into());
  assert_eq!(p.data["fee"], DataSource::Value(decimal));
  assert_eq!(p.deploy[0].when, When::Install);
  assert_eq!(p.deployed["mainnet01"].chains, Chains::All);
  assert_eq!(
    p.dependencies["kip"],
    Dependency::Git {
      url: "https://github.com/acme/marmalade".to_owned(),
      pin: GitPin::Tag("v2.1.0".to_owned()),
      path: Some("pact/kip".to_owned()),
    }
  );
}

#[test]
fn inline_deploy_data_becomes_message_data() {
  let m = parse(&format!(
    "{PROJECT}\n[[deploy]]\nname = \"seed\"\ncode = \"(app.todos.seed (read-msg 'n))\"\ndata = {{ n = 3, names = [\"a\"], on = true }}\nwhen = \"always\"\nchains = [2]\n"
  ));
  let step = &m.deploy[0];
  assert_eq!(step.code, Code::Inline("(app.todos.seed (read-msg 'n))".to_owned()));
  let data = Json::Object(
    [
      ("n".to_owned(), Json::Number("3".to_owned())),
      ("names".to_owned(), Json::Array(vec![Json::String("a".to_owned())])),
      ("on".to_owned(), Json::Bool(true)),
    ]
    .into(),
  );
  assert_eq!(step.data, Some(Data::Inline(data)));
  assert_eq!(
    (step.when, &step.chains),
    (When::Always, &Chains::Only(vec![ChainId(2)]))
  );
}

#[test]
fn syntax_errors_are_located() {
  assert_eq!(
    errors("[project]\nname = \"app\nnamespace = 1\n"),
    ["pact.toml:2:12: invalid basic string, expected `\"`"]
  );
}

#[test]
fn codegen_says_where_and_which_dependency_modules() {
  let m = parse(&format!(
    "{PROJECT}\n[codegen]\nout = \"web/src/pact\"\nmodules = [\"coin\", \"util.guards\"]\nruntime = \"node\"\n"
  ));
  assert_eq!(
    m.codegen,
    Codegen {
      out: "web/src/pact".to_owned(),
      modules: vec!["coin".to_owned(), "util.guards".to_owned()],
      runtime: CodegenRuntime::Node,
    }
  );
  assert_eq!(parse(PROJECT).codegen, Codegen::default());
  assert_eq!(
    errors(&format!("{PROJECT}\n[codegen]\nout = \"../web\"\n")),
    ["pact.toml:8:7: codegen.out: expected a path relative to pact.toml that stays inside its directory"]
  );
}

#[test]
fn unknown_keys_name_the_expected_ones() {
  assert_eq!(
    errors(&format!("{PROJECT}colour = \"blue\"\n")),
    [
      "pact.toml:6:1: project.colour: unknown key; expected `name`, `namespace`, `contracts`, `tests`, `upgrade-key`, `target`, `targets`"
    ]
  );
  assert_eq!(
    errors(&format!("{PROJECT}\n[workspace]\n")),
    [
      "pact.toml:7:2: workspace: unknown key; expected `project`, `package`, `toolchain`, `codegen`, `test`, `language`, `zk`, `target`, `dependencies`, `keysets`, `deploy`, `networks`"
    ]
  );
}

#[test]
fn a_manifest_needs_a_project_or_a_package() {
  assert_eq!(
    errors("[toolchain]\npact = \"0.4\"\n"),
    ["pact.toml:1:1: expected a [project] table, a [package] table, or both"]
  );
}

#[test]
fn missing_keys_and_wrong_types() {
  assert_eq!(
    errors("[project]\nname = 3\ncontracts = \"pact\"\n"),
    [
      "pact.toml:1:1: project: missing `namespace`",
      "pact.toml:2:8: project.name: expected a string, found an integer",
      "pact.toml:3:13: project.contracts: expected an array, found a string",
    ]
  );
}

#[test]
fn paths_stay_inside_the_project() {
  assert_eq!(
    errors("[project]\nname = \"app\"\nnamespace = \"app\"\ncontracts = [\"../other/*.pact\"]\n"),
    ["pact.toml:4:14: project.contracts[0]: expected a path relative to pact.toml that stays inside its directory"]
  );
}

#[test]
fn secrets_have_no_place_in_the_manifest() {
  let text = format!(
    "{PROJECT}\n[keysets.admin]\nkeys = [\"deployer\"]\n\n[networks.local]\nchains = 1\nnamespace = \"free\"\n\n[networks.local.signers]\ndeployer = {{ dev = \"sender00\", secret-key = \"251a\" }}\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:15:32: networks.local.signers.deployer.secret-key: pact.toml holds no secrets: give a signer `{ env = \"VAR\" }` or `{ keystore = \"NAME\" }`"
    ]
  );
}

#[test]
fn keysets_name_signers_not_keys() {
  let key = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca";
  assert_eq!(
    errors(&format!(
      "{PROJECT}\n[keysets.admin]\nkeys = [\"{key}\"]\npred = \"all\"\n"
    )),
    [
      "pact.toml:8:9: keysets.admin.keys[0]: name a signer; each network's `signers` gives its key",
      "pact.toml:9:8: keysets.admin.pred: expected keys-all, keys-any, keys-2, or a qualified predicate function",
    ]
  );
}

const KEYSET: &str = "\n[keysets.admin]\nkeys = [\"deployer\"]\n";

#[test]
fn remote_networks_are_checked_against_their_chains() {
  let text = format!(
    "{PROJECT}{KEYSET}\n[networks.testnet]\nurl = \"https://api.testnet.chainweb.com\"\nnetwork-id = \"testnet04\"\nchains = [0, 25]\nnamespace = {{ principal = \"admin\" }}\ngas-payer = {{ account = \"k:5b4c\", signer = \"deployer\" }}\n\n[networks.testnet.signers]\ndeployer = {{ keystore = \"testnet-deployer\" }}\n"
  );
  assert_eq!(
    errors(&text),
    ["pact.toml:13:14: networks.testnet.chains[1]: expected a chain id of testnet04, 0 to 19"]
  );
}

#[test]
fn remote_networks_need_a_namespace_and_a_gas_payer() {
  let text = format!(
    "{PROJECT}{KEYSET}\n[networks.testnet]\nurl = \"api.testnet.chainweb.com\"\nnetwork-id = \"testnet04\"\nport = 8080\n\n[networks.testnet.signers]\ndeployer = {{ dev = \"sender00\" }}\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:10:1: networks.testnet: missing `namespace`",
      "pact.toml:10:1: networks.testnet: missing `gas-payer`: deploys to a remote network pay for gas",
      "pact.toml:11:7: networks.testnet.url: expected an http:// or https:// URL",
      "pact.toml:13:8: networks.testnet.port: only a local network has `port`",
      "pact.toml:16:20: networks.testnet.signers.deployer.dev: a development account signs only on a local network",
    ]
  );
}

#[test]
fn local_networks_are_checked() {
  let text = format!(
    "{PROJECT}{KEYSET}\n[networks.local]\nchains = 7\nmining = \"often\"\nnetwork-id = \"development\"\nnamespace = {{ principal = \"ops\" }}\npackages = [\"marmalade\"]\ngas-price = 0.00000001\n\n[networks.local.signers]\ndeployer = {{ dev = \"carol\" }}\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:11:10: networks.local.chains: expected 1, 2, 3, 10 or 20, or singleton, pair, triangle, petersen or twenty",
      "pact.toml:12:10: networks.local.mining: expected on-demand or manual",
      "pact.toml:13:14: networks.local.network-id: only a remote network, one with a `url`, has `network-id`",
      "pact.toml:14:27: networks.local.namespace.principal: `ops` is not in [keysets]",
      "pact.toml:15:13: networks.local.packages[0]: `marmalade` is not in [dependencies]",
      "pact.toml:16:13: networks.local.gas-price: a TOML float loses digits; write the price as a string, \"0.00000001\"",
    ]
  );
}

#[test]
fn development_signers_are_development_accounts() {
  let local = |accounts: &str, dev: &str| {
    format!(
      "{PROJECT}{KEYSET}\n[networks.local]\nchains = 1\naccounts = [{accounts}]\nnamespace = \"free\"\n\n[networks.local.signers]\ndeployer = {{ dev = \"{dev}\" }}\n"
    )
  };
  assert_eq!(
    errors(&local("\"alice\"", "carol")),
    [
      "pact.toml:16:20: networks.local.signers.deployer.dev: `carol` is neither sender00 to sender09 nor one of this network's `accounts`"
    ]
  );
  assert_eq!(
    errors(&local("\"sender01\"", "sender01")),
    ["pact.toml:12:12: networks.local.accounts: `sender01` is a genesis account already"]
  );
  parse(&local("\"alice\"", "alice"));
  parse(&local("\"alice\"", "sender05"));
}

#[test]
fn a_post_quantum_network_has_slh_dsa_accounts() {
  let local = |extra: &str, accounts: &str| {
    format!(
      "{PROJECT}{KEYSET}\n[networks.local]\nchains = 1\n{extra}accounts = [{accounts}]\nnamespace = \"free\"\n\n[networks.local.signers]\ndeployer = {{ dev = \"carol\" }}\n"
    )
  };
  let pq = "\"alice\", { name = \"carol\", scheme = \"SLH-DSA-SHA2-128s\" }";
  let m = parse(&local("post-quantum = true\n", pq));
  let NetworkKind::Local(l) = &m.networks["local"].kind else {
    panic!()
  };
  assert!(l.post_quantum);
  assert_eq!(
    l.accounts
      .iter()
      .map(|a| (a.name.as_str(), a.scheme))
      .collect::<Vec<_>>(),
    [
      ("alice", Scheme::Ed25519),
      ("carol", Scheme::SlhDsa(pactbox_crypto::SlhDsa::Sha128s))
    ]
  );
  assert_eq!(
    errors(&local("", pq)),
    [
      "pact.toml:12:22: networks.local.accounts[1]: `carol` is an SLH-DSA-SHA2-128s account, which needs `post-quantum = true`"
    ]
  );
  assert_eq!(
    errors(&local(
      "post-quantum = true\n",
      "{ name = \"carol\", scheme = \"WebAuthn\" }"
    )),
    [
      "pact.toml:13:40: networks.local.accounts[0].scheme: `WebAuthn` is not a signing scheme: ED25519, ED448, SLH-DSA-SHA2-128s, SLH-DSA-SHA2-192s, SLH-DSA-SHA2-256s"
    ]
  );
}

#[test]
fn every_network_signs_for_every_keyset_and_step() {
  let text = format!(
    "{PROJECT}{KEYSET}\n[[deploy]]\nname = \"seed\"\ncode = \"(app.todos.seed)\"\nsigners = [{{ name = \"seeder\" }}]\n\n[networks.local]\nchains = 1\nnamespace = \"free\"\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:15:1: networks.local.signers: no signer `deployer`, which keyset `admin` names",
      "pact.toml:15:1: networks.local.signers: no signer `seeder`, which deploy step `seed` names",
    ]
  );
}

#[test]
fn dependencies_are_pinned_and_have_one_source() {
  let text = format!(
    "{PROJECT}\n[dependencies]\nmarmalade = {{ git = \"https://github.com/acme/marmalade\" }}\nboth = {{ path = \"../x\", chain = \"mainnet01\" }}\nguards = {{ chain = \"mainnet01\", rev = \"abc\", modules = [\"util.guards\"] }}\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:8:13: dependencies.marmalade: a git dependency is pinned: add `rev = \"<commit>\"` or `tag = \"<tag>\"`",
      "pact.toml:9:17: dependencies.both.path: an on-chain dependency has no `path`",
      "pact.toml:10:39: dependencies.guards.rev: an on-chain dependency is pinned by module hash in pact.lock, not by `rev`",
    ]
  );
}

#[test]
fn deploy_steps_are_checked() {
  let text = format!(
    "{PROJECT}\n[[deploy]]\nname = \"seed\"\ncode = \"(a)\"\ncode-file = \"seed.pact\"\ndata = {{ fee = 1.5 }}\nwhen = \"later\"\n\n[[deploy]]\nname = \"seed\"\ncode = \"(b)\"\n"
  );
  assert_eq!(
    errors(&text),
    [
      "pact.toml:10:13: deploy[0].code-file: give `code` or `code-file`, not both",
      "pact.toml:11:16: deploy[0].data.fee: a TOML float loses digits; write a decimal as { decimal = \"1.5\" }",
      "pact.toml:12:8: deploy[0].when: expected install, upgrade, once or always",
      "pact.toml:14:1: deploy[1]: another deploy step is named `seed`",
    ]
  );
}

#[test]
fn test_section_parses_and_checks_errors() {
  let default_manifest = parse(PROJECT);
  assert_eq!(default_manifest.test.js, TestJs::Auto);

  let vitest = parse(&format!("{PROJECT}\n[test]\njs = \"vitest\"\n"));
  assert_eq!(vitest.test.js, TestJs::Runner(JsRunner::Vitest));

  let rstest = parse(&format!("{PROJECT}\n[test]\njs = \"rstest\"\n"));
  assert_eq!(rstest.test.js, TestJs::Runner(JsRunner::Rstest));

  let disabled = parse(&format!("{PROJECT}\n[test]\njs = false\n"));
  assert_eq!(disabled.test.js, TestJs::Disabled);

  let bad_true = errors(&format!("{PROJECT}\n[test]\njs = true\n"));
  assert_eq!(
    bad_true,
    ["pact.toml:8:6: test.js: expected \"vitest\", \"rstest\" or false"]
  );

  let bad_runner = errors(&format!("{PROJECT}\n[test]\njs = \"jest\"\n"));
  assert_eq!(
    bad_runner,
    ["pact.toml:8:6: test.js: expected \"vitest\", \"rstest\" or false"]
  );
}

#[test]
fn test_section_names_a_target_network_and_a_devnet() {
  let networks = r#"
[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = 2
namespace = "app"

[networks.local.signers]
deployer = { dev = "sender00" }

[networks.testnet]
url = "https://api.example.com"
network-id = "testnet06"
namespace = { principal = "admin" }
gas-payer = { account = "k:00", signer = "deployer" }

[networks.testnet.signers]
deployer = { env = "DEPLOYER_SECRET_KEY" }
"#;
  let none = parse(&format!("{PROJECT}{networks}"));
  assert_eq!((none.test.network, none.test.node), (None, None));

  let chosen = parse(&format!(
    "{PROJECT}\n[test]\nnetwork = \"testnet\"\nnode = \"http://127.0.0.1:1848\"\n{networks}"
  ));
  assert_eq!(chosen.test.network.as_deref(), Some("testnet"));
  assert_eq!(chosen.test.node.as_deref(), Some("http://127.0.0.1:1848"));

  let unknown = errors(&format!("{PROJECT}\n[test]\nnetwork = \"mainnet\"\n{networks}"));
  assert_eq!(
    unknown,
    ["pact.toml:8:11: test.network: no network `mainnet` in [networks]"]
  );

  let not_a_url = errors(&format!("{PROJECT}\n[test]\nnode = \"devnet\"\n{networks}"));
  assert_eq!(
    not_a_url,
    ["pact.toml:8:8: test.node: expected the URL of a running devnet: http://127.0.0.1:1848"]
  );
}

#[test]
fn minimal_manifest_defaults_to_kadena_with_no_zk_or_target_config() {
  let m = parse(PROJECT);
  let project = m.project.unwrap();
  assert_eq!(project.target, TargetId::kadena());
  assert_eq!(project.targets, [] as [TargetId; 0]);
  assert_eq!(m.zk, None);
  assert!(m.target_config.is_empty());
}

#[test]
fn multi_target_midnight_manifest_parses_without_namespace() {
  let m = parse(
    r#"
[project]
name = "private-vault"
target = "midnight"
targets = ["midnight", "zk-circuit"]
contracts = ["pact/**/*.pact"]

[zk]
system = "midnight-plonk"
verifier-mode = "pure-pact"
merkle-depth = 32

[target.midnight]
compact-version = "0.14"
network = "testnet"
batch-size = 16
deterministic = true
features = ["shielded", "nullifiers"]
prover = { url = "http://localhost:6300", timeout = 30 }
"#,
  );
  let project = m.project.unwrap();
  assert_eq!(project.name, "private-vault");
  assert_eq!(project.namespace, "");
  assert_eq!(project.target, TargetId::midnight());
  assert_eq!(project.targets, vec![TargetId::midnight(), TargetId::zk_circuit()]);
  assert_eq!(
    m.zk,
    Some(ZkConfig {
      system: Some("midnight-plonk".to_owned()),
      verifier_mode: Some("pure-pact".to_owned()),
      merkle_depth: Some(32),
    })
  );
  let midnight = m
    .target_config
    .get(&TargetId::midnight())
    .expect("midnight target config");
  assert_eq!(midnight["compact-version"], serde_json::json!("0.14"));
  assert_eq!(midnight["network"], serde_json::json!("testnet"));
  assert_eq!(midnight["batch-size"], serde_json::json!(16));
  assert_eq!(midnight["deterministic"], serde_json::json!(true));
  assert_eq!(midnight["features"], serde_json::json!(["shielded", "nullifiers"]));
  assert_eq!(
    midnight["prover"],
    serde_json::json!({ "url": "http://localhost:6300", "timeout": 30 })
  );
}

#[test]
fn kadena_target_still_requires_namespace() {
  assert_eq!(
    errors(
      r#"
[project]
name = "app"
target = "kadena"
contracts = ["pact/**/*.pact"]
"#
    ),
    ["pact.toml:2:1: project: missing `namespace`"]
  );
}

#[test]
fn secrets_in_target_config_are_rejected() {
  let text = r#"
[project]
name = "private-vault"
target = "midnight"
contracts = ["pact/**/*.pact"]

[target.midnight]
secret-key = "deadbeef"
prover = { api-password = "s3cr3t" }
"#;
  assert_eq!(
    errors(text),
    [
      "pact.toml:8:1: target.midnight.secret-key: pact.toml holds no secrets: give a signer `{ env = \"VAR\" }` or `{ keystore = \"NAME\" }`",
      "pact.toml:9:12: target.midnight.prover.api-password: pact.toml holds no secrets: give a signer `{ env = \"VAR\" }` or `{ keystore = \"NAME\" }`",
    ]
  );
}

#[test]
fn zk_config_validates_merkle_depth_range() {
  let text = format!("{PROJECT}\n[zk]\nmerkle-depth = 300\n");
  assert_eq!(
    errors(&text),
    ["pact.toml:8:16: zk.merkle-depth: expected a merkle depth, 1 to 64"]
  );
}

#[test]
fn kadena_zk_target_requires_namespace_and_zk_config_validates_fields() {
  // `kadena-zk` deploys to Kadena L1, so `namespace` is required.
  assert_eq!(
    errors(
      r#"
[project]
name = "app"
target = "kadena-zk"
contracts = ["pact/**/*.pact"]
"#
    ),
    ["pact.toml:2:1: project: missing `namespace`"]
  );

  // Listing `kadena-zk` in `targets` also requires `namespace`.
  assert_eq!(
    errors(
      r#"
[project]
name = "app"
target = "midnight"
targets = ["midnight", "kadena-zk"]
contracts = ["pact/**/*.pact"]
"#
    ),
    ["pact.toml:2:1: project: missing `namespace`"]
  );

  // Invalid `[zk]` fields are rejected.
  let bad_zk = format!("{PROJECT}\n[zk]\nsystem = \"fake-prover\"\nverifier-mode = \"on-chain\"\nmerkle-depth = 0\n");
  assert_eq!(
    errors(&bad_zk),
    [
      "pact.toml:8:10: zk.system: unknown zk system; expected \"groth16-bn254\", \"ultrahonk-bn254\", or \"midnight-plonk\"",
      "pact.toml:9:17: zk.verifier-mode: expected \"pure-pact\" or \"chainweb-plugin\"",
      "pact.toml:10:16: zk.merkle-depth: expected a merkle depth, 1 to 64",
    ]
  );

  // Valid `[zk]` configuration with `chainweb-plugin` and boundary depth 64 succeeds.
  let good_zk =
    format!("{PROJECT}\n[zk]\nsystem = \"groth16-bn254\"\nverifier-mode = \"chainweb-plugin\"\nmerkle-depth = 64\n");
  let m = parse(&good_zk);
  assert_eq!(
    m.zk,
    Some(ZkConfig {
      system: Some("groth16-bn254".to_owned()),
      verifier_mode: Some("chainweb-plugin".to_owned()),
      merkle_depth: Some(64),
    })
  );
}

#[test]
fn language_config_defaults_and_overrides_across_targets() {
  use pactbox_ir::LowerOptions;
  use pactbox_project::LanguageConfig;
  use pactbox_syntax::ParseOptions;

  // 1. Standard `kadena` target defaults to strict Pact 5.4.1 (both false).
  let kadena = parse(PROJECT);
  assert_eq!(kadena.language, LanguageConfig::default());
  assert_eq!(kadena.parse_options(), ParseOptions::default());
  assert_eq!(kadena.lower_options(), LowerOptions::default());

  // 2. Standard `kadena` target can explicitly opt into `[language]` flags.
  let kadena_opt_in = parse(&format!(
    "{PROJECT}\n[language]\nextended-types = true\nsyntax-sugars = false\n"
  ));
  assert_eq!(
    kadena_opt_in.language,
    LanguageConfig {
      extended_types: Some(true),
      syntax_sugars: Some(false),
    }
  );
  assert_eq!(
    kadena_opt_in.parse_options(),
    ParseOptions {
      extended_types: true,
      syntax_sugars: false,
    }
  );
  assert_eq!(
    kadena_opt_in.lower_options(),
    LowerOptions {
      allow_recursion: false,
      extended_types: true,
      syntax_sugars: false,
    }
  );

  // 3. `midnight` target automatically enables extended types and syntax sugars.
  let midnight = parse(
    r#"
[project]
name = "vault"
target = "midnight"
contracts = ["pact/**/*.pact"]
"#,
  );
  assert_eq!(midnight.parse_options(), ParseOptions::extended());
  assert_eq!(midnight.lower_options(), LowerOptions::extended());

  // 4. `kadena-zk` target automatically enables extended types and syntax sugars.
  let kadena_zk = parse(
    r#"
[project]
name = "vault"
namespace = "free"
target = "kadena-zk"
contracts = ["pact/**/*.pact"]
"#,
  );
  assert_eq!(kadena_zk.parse_options(), ParseOptions::extended());
  assert_eq!(kadena_zk.lower_options(), LowerOptions::extended());

  // 5. `midnight` target honors explicit `false` overrides in `[language]`.
  let midnight_strict = parse(
    r#"
[project]
name = "vault"
target = "midnight"
contracts = ["pact/**/*.pact"]

[language]
extended-types = false
syntax-sugars = false
"#,
  );
  assert_eq!(midnight_strict.parse_options(), ParseOptions::default());
  assert_eq!(midnight_strict.lower_options(), LowerOptions::default());

  // 6. Invalid types and unknown keys in `[language]` are rejected.
  assert_eq!(
    errors(&format!(
      "{PROJECT}\n[language]\nextended-types = \"yes\"\nunknown-flag = true\n"
    )),
    [
      "pact.toml:8:18: language.extended-types: expected true or false, found a string",
      "pact.toml:9:1: language.unknown-flag: unknown key; expected `extended-types`, `syntax-sugars`",
    ]
  );
}

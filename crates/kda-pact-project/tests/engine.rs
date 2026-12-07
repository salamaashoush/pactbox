//! The engine resuming what an interrupted run left: a command prepared
//! and never seen landing is polled for first, and sent again unchanged
//! when the chain does not have it.

use std::collections::BTreeMap;

use kda_chainweb_version::ChainId;
use kda_pact_api::{Command, CommandResult};
use kda_pact_project::{
  Engine, Journal, KeyRing, Manifest, Next, Plan, PlanInput, PlanOptions, ProjectFiles, Record, Request, Response,
  SourceFile, Status, dev_accounts,
};
use kda_pact_value::Time;

const MANIFEST: &str = r#"
[project]
name = "todos"
namespace = "free"
contracts = []

[networks.local]
chains = 1
namespace = "free"
"#;

type Fallible<T> = Result<T, Box<dyn std::error::Error>>;

fn plan() -> Fallible<Plan> {
  plan_with(PlanOptions::default())
}

fn plan_with(options: PlanOptions) -> Fallible<Plan> {
  let manifest = Manifest::parse("pact.toml", MANIFEST)?;
  let net = manifest.networks.get("local").ok_or("no local network")?;
  let mut keys = KeyRing::load("todos", net, false, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })?;
  for a in dev_accounts("todos", net) {
    keys.insert(a.name.clone(), a.key());
  }
  let files = ProjectFiles {
    root: std::env::temp_dir(),
    manifest,
    contracts: Vec::new(),
    steps: BTreeMap::new(),
  };
  Ok(Plan::build(&files, "local", &keys, options, PlanInput::default())?)
}

#[test]
fn a_plan_goes_to_the_chains_its_node_serves() -> Fallible<()> {
  assert_eq!(plan()?.chains, [ChainId(0)]);
  let served = vec![ChainId(0), ChainId(7), ChainId(19)];
  let plan = plan_with(PlanOptions {
    chains: Some(served.clone()),
    ..PlanOptions::default()
  })?;
  assert_eq!(plan.chains, served);
  assert!(!plan.steps.is_empty());
  for step in &plan.steps {
    assert_eq!(step.chains, served, "step {}", step.name);
  }
  Ok(())
}

fn interrupted(command: &Command) -> Journal {
  Journal {
    records: vec![
      Record::Network {
        network_id: "development".to_owned(),
        genesis: "g".to_owned(),
      },
      Record::Prepared {
        step: "namespace".to_owned(),
        chain: ChainId(0),
        digest: "d".to_owned(),
        key: command.hash,
        command: command.to_json(),
        expires: i64::MAX,
      },
    ],
  }
}

fn landed(command: &Command) -> Fallible<CommandResult> {
  Ok(CommandResult::from_json(format!(
    r#"{{"reqKey":"{}","txId":1,"result":{{"status":"success","data":"Namespace defined: free"}},"gas":10,"logs":null,"metaData":null,"continuation":null}}"#,
    command.hash
  ))?)
}

fn now() -> Time {
  Time::from_posix_micros(1_700_000_000_000_000)
}

#[test]
fn a_prepared_command_is_polled_for_first() {
  let command = Command::new("{\"nonce\":\"x\"}".to_owned(), Vec::new());
  let mut engine = Engine::new(plan().unwrap(), interrupted(&command), false, now());
  let Next::Request(Request::Poll { chain, keys, .. }) = engine.next(now()) else {
    panic!("expected a poll");
  };
  assert_eq!((chain, keys), (ChainId(0), vec![command.hash]));
  engine.answer(Response::Polled(Ok(vec![landed(&command).unwrap()])));
  let Next::Request(Request::Local { command: probe, .. }) = engine.next(now()) else {
    panic!("expected the step's probe");
  };
  assert!(probe.cmd.contains("(describe-namespace \\\"free\\\")"), "{}", probe.cmd);
  let records = engine.take_records();
  assert!(
    records
      .iter()
      .any(|r| matches!(r, Record::Result { key, ok: true, .. } if *key == command.hash)),
    "{records:?}"
  );
}

#[test]
fn a_prepared_command_the_chain_lacks_is_sent_again_unchanged() {
  let command = Command::new("{\"nonce\":\"y\"}".to_owned(), Vec::new());
  let mut engine = Engine::new(plan().unwrap(), interrupted(&command), false, now());
  assert!(matches!(engine.next(now()), Next::Request(Request::Poll { .. })));
  engine.answer(Response::Polled(Ok(Vec::new())));
  let Next::Request(Request::Send { command: resent, .. }) = engine.next(now()) else {
    panic!("expected the command again");
  };
  assert_eq!(resent, command);
  engine.answer(Response::Sent(Ok(vec![command.hash])));
  let Next::Request(Request::Poll { keys, .. }) = engine.next(now()) else {
    panic!("expected a poll for it");
  };
  assert_eq!(keys, vec![command.hash]);
}

const ZK_CONTRACT: &str = r#"(module vault GOVERNANCE
  (defcap GOVERNANCE () true)
  (defun commit-secret:integer (nonce:integer)
    (zk.commit (zk.witness "secret") nonce))
)
"#;

#[test]
fn remote_deploy_refuses_raw_zk_contract() {
  let manifest_text = r#"
[project]
name = "vault"
namespace = "free"
contracts = ["pact/vault.pact"]

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.testnet.signers]
payer = { env = "TESTNET_KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }
"#;
  let manifest = Manifest::parse("pact.toml", manifest_text).unwrap();
  let net = manifest.networks.get("testnet").unwrap();
  let keys = KeyRing::load("vault", net, true, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })
  .unwrap();
  let files = ProjectFiles {
    root: std::env::temp_dir(),
    manifest,
    contracts: vec![SourceFile {
      path: "pact/vault.pact".to_owned(),
      text: ZK_CONTRACT.to_owned(),
    }],
    steps: BTreeMap::new(),
  };
  let plan = Plan::build(&files, "testnet", &keys, PlanOptions::default(), PlanInput::default()).unwrap();
  let mut engine = Engine::new(plan, Journal::default(), false, now());
  let Next::Done(report) = engine.next(now()) else {
    panic!("expected immediate refusal before any remote RPC");
  };
  assert!(!report.ok());
  assert_eq!(report.outcomes.len(), 1);
  let outcome = &report.outcomes[0];
  assert_eq!(outcome.step, "pact/vault.pact");
  assert_eq!(outcome.status, Status::Refused);
  assert!(outcome.detail.contains("zk.*"), "{}", outcome.detail);
  assert!(
    outcome.detail.contains("pact build --target kadena"),
    "{}",
    outcome.detail
  );
}

#[test]
fn local_deploy_is_not_blocked_by_remote_zk_guard() {
  let manifest_text = r#"
[project]
name = "vault"
namespace = "free"
contracts = ["pact/vault.pact"]

[networks.local]
chains = 1
namespace = "free"
"#;
  let manifest = Manifest::parse("pact.toml", manifest_text).unwrap();
  let net = manifest.networks.get("local").unwrap();
  let mut keys = KeyRing::load("vault", net, false, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })
  .unwrap();
  for a in dev_accounts("vault", net) {
    keys.insert(a.name.clone(), a.key());
  }
  let files = ProjectFiles {
    root: std::env::temp_dir(),
    manifest,
    contracts: vec![SourceFile {
      path: "pact/vault.pact".to_owned(),
      text: ZK_CONTRACT.to_owned(),
    }],
    steps: BTreeMap::new(),
  };
  let plan = Plan::build(&files, "local", &keys, PlanOptions::default(), PlanInput::default()).unwrap();
  let mut engine = Engine::new(plan, Journal::default(), false, now());
  // On a local network, Engine proceeds into normal binding (not the remote ZK refusal).
  if let Next::Done(report) = engine.next(now()) {
    for outcome in &report.outcomes {
      assert!(
        !outcome.detail.contains("pact build --target kadena"),
        "local deploy should not trigger remote ZK guard: {}",
        outcome.detail
      );
    }
  }
}

fn run_remote_plan(manifest_text: &str, contract_source: &str) -> kda_pact_project::Report {
  let manifest = Manifest::parse("pact.toml", manifest_text).unwrap_or_else(|e| panic!("manifest parse: {e}"));
  let net = manifest
    .networks
    .get("testnet")
    .unwrap_or_else(|| panic!("missing testnet"));
  let keys = KeyRing::load("vault", net, true, false, &|_| None, &|_, _| {
    Err("no keystore".to_owned())
  })
  .unwrap_or_else(|e| panic!("keyring: {e}"));
  let mut steps = BTreeMap::new();
  for step in &manifest.deploy {
    if let kda_pact_project::Code::Inline(code) = &step.code {
      steps.insert(step.name.clone(), (code.clone(), None));
    }
  }
  let files = ProjectFiles {
    root: std::env::temp_dir(),
    manifest,
    contracts: vec![SourceFile {
      path: "pact/vault.pact".to_owned(),
      text: contract_source.to_owned(),
    }],
    steps,
  };
  let plan = Plan::build(&files, "testnet", &keys, PlanOptions::default(), PlanInput::default())
    .unwrap_or_else(|e| panic!("plan build: {e}"));
  let mut engine = Engine::new(plan, Journal::default(), false, now());
  let Next::Done(report) = engine.next(now()) else {
    panic!("expected immediate refusal before any remote RPC");
  };
  report
}

#[test]
fn remote_deploy_refuses_comment_obfuscated_use_zk_hooks_tx_steps_and_non_kadena_targets() {
  let base_net = r#"
[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.testnet.signers]
payer = { env = "TESTNET_KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }
"#;
  let plain_contract = "(module vault G (defcap G () true) (defun ok:integer () 1))";

  // 1. Comment-obfuscated `(use ; comment\n zk)` in contract source.
  let manifest_plain =
    format!("[project]\nname = \"vault\"\nnamespace = \"free\"\ncontracts = [\"pact/vault.pact\"]\n{base_net}");
  let comment_use_zk = "(module vault G (use ; sneaky\n zk) (defcap G () true) (defun f:integer () 1))";
  let r1 = run_remote_plan(&manifest_plain, comment_use_zk);
  assert!(!r1.ok());
  assert!(r1.outcomes.iter().any(|o| o.status == Status::Refused));

  // 2. `on_install` hook referencing `zk.*`.
  let manifest_install = format!(
    "{manifest_plain}\n[[deploy]]\nname = \"init\"\nafter = [\"vault\"]\nwhen = \"install\"\ncode = \"(zk.checkpoint)\"\n"
  );
  let r2 = run_remote_plan(&manifest_install, plain_contract);
  assert!(!r2.ok());
  assert!(
    r2.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("on_install")),
    "{:?}",
    r2.outcomes
  );

  // 3. `StepKind::Transaction` referencing `zk.*` in `code` or `check`.
  let manifest_tx_code =
    format!("{manifest_plain}\n[[deploy]]\nname = \"tx-zk\"\nwhen = \"once\"\ncode = \"(zk.commit 1 2)\"\n");
  let r3 = run_remote_plan(&manifest_tx_code, plain_contract);
  assert!(!r3.ok());
  assert!(
    r3.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.step == "tx-zk"),
    "{:?}",
    r3.outcomes
  );

  let manifest_tx_check = format!(
    "{manifest_plain}\n[[deploy]]\nname = \"tx-check\"\nwhen = \"once\"\ncode = \"1\"\ncheck = \"(zk.checkpoint)\"\n"
  );
  let r4 = run_remote_plan(&manifest_tx_check, plain_contract);
  assert!(!r4.ok());
  assert!(
    r4.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.step == "tx-check"),
    "{:?}",
    r4.outcomes
  );

  // 4. Project targeting `kadena-zk` on a remote Kadena deploy.
  let manifest_kadena_zk = format!(
    "[project]\nname = \"vault\"\nnamespace = \"free\"\ntarget = \"kadena-zk\"\ncontracts = [\"pact/vault.pact\"]\n{base_net}"
  );
  let r5 = run_remote_plan(&manifest_kadena_zk, plain_contract);
  assert!(!r5.ok());
  assert!(
    r5.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("kadena-zk")),
    "{:?}",
    r5.outcomes
  );

  // 5. Module declaring `@model [(target 'midnight)]` without calling `zk.*`.
  let midnight_model = "(module vault G @model [(target 'midnight)] (defcap G () true) (defun ok:integer () 1))";
  let r6 = run_remote_plan(&manifest_plain, midnight_model);
  assert!(!r6.ok());
  assert!(
    r6.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("midnight")),
    "{:?}",
    r6.outcomes
  );

  // 6. A function declaring `@model [(zk)]` without calling `zk.*`.
  let zk_model = "(module vault G (defcap G () true) (defun ok:integer (x:integer) @model [(zk)] x))";
  let r7 = run_remote_plan(&manifest_plain, zk_model);
  assert!(!r7.ok());
  assert!(
    r7.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("declares ZK `@model` directives")),
    "{:?}",
    r7.outcomes
  );
}

#[test]
fn remote_deploy_refuses_language_extensions_and_extended_forms() {
  let base_net = r#"
[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.testnet.signers]
payer = { env = "TESTNET_KEY", public = "368820f80c324bbc7c2b0610688a7da43e39f91d118732671cd9c7500ff43cca" }
"#;
  let manifest_extended = format!(
    "[project]\nname = \"vault\"\nnamespace = \"free\"\ncontracts = [\"pact/vault.pact\"]\n\
     [language]\nextended-types = true\nsyntax-sugars = true\n{base_net}"
  );
  let extended_contract = "\
(module vault G
  (defcap G () true)
  (defledger counter:counter)
  (definit () (ledger.inc counter 1))
  (defcircuit bump:u64 (delta:u64)
    (ledger.inc counter delta)
    (ledger.read counter)))
";
  let r = run_remote_plan(&manifest_extended, extended_contract);
  assert!(!r.ok());
  assert!(
    r.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("pact build --target kadena")),
    "{:?}",
    r.outcomes
  );
  assert!(
    r.outcomes
      .iter()
      .any(|o| o.status == Status::Refused && o.detail.contains("defledger")),
    "{:?}",
    r.outcomes
  );
}

#[test]
fn accept_all_breaking_still_refuses_on_remote_network() {
  let manifest_text = r#"
[project]
name = "vault"
namespace = "free"
contracts = ["pact/vault.pact"]

[networks.testnet]
url = "https://api.testnet.chainweb.com"
network-id = "testnet04"
chains = [0]
namespace = "free"
gas-payer = { account = "k:payer", signer = "payer" }

[networks.testnet.signers]
payer = { env = "TESTNET_KEY", public = "4cb5abf6ad79fbf5abbccafcc269d85cd2651ed4b885b5869f241aedf0a5ba29" }
"#;
  let old_code = "(module vault G (defcap G () true) (defun ping:string (x:string) x))";
  let new_code = "(module vault G (defcap G () true) (defun ping:string (x:string y:integer) x))";
  let manifest = Manifest::parse("pact.toml", manifest_text).unwrap();
  let net = manifest.networks.get("testnet").unwrap();
  let keys = KeyRing::load(
    "vault",
    net,
    false,
    false,
    &|_| Some("0000000000000000000000000000000000000000000000000000000000000001".to_owned()),
    &|_, _| Err("no keystore".to_owned()),
  )
  .unwrap();
  let files = ProjectFiles {
    root: std::env::temp_dir(),
    manifest,
    contracts: vec![SourceFile {
      path: "pact/vault.pact".to_owned(),
      text: new_code.to_owned(),
    }],
    steps: BTreeMap::new(),
  };
  let plan = Plan::build(&files, "testnet", &keys, PlanOptions::default(), PlanInput::default()).unwrap();
  assert!(!plan.local);
  let mut engine = Engine::new(plan, Journal::default(), false, now()).with_accept_all_breaking(true);
  let Next::Request(Request::Local { command, .. }) = engine.next(now()) else {
    panic!("expected describe-module check request");
  };
  assert!(
    command.cmd.contains("(describe-module \\\"free.vault\\\")"),
    "{}",
    command.cmd
  );
  let described = CommandResult::from_json(format!(
    r#"{{"reqKey":"{}","txId":1,"result":{{"status":"success","data":{{"name":"free.vault","hash":"oldhash","code":{},"interfaces":[],"blessed":[]}}}},"gas":1,"logs":null,"metaData":null,"continuation":null}}"#,
    command.hash,
    serde_json::to_string(old_code).unwrap()
  ))
  .unwrap();
  engine.answer(Response::Local(Ok(Box::new(described))));
  let Next::Done(report) = engine.next(now()) else {
    panic!("expected remote breaking upgrade to be refused even with accept_all_breaking");
  };
  assert!(!report.ok());
  assert_eq!(report.outcomes.len(), 1);
  assert_eq!(report.outcomes[0].status, Status::Refused);
  assert!(
    report.outcomes[0].detail.contains("would break its callers"),
    "{}",
    report.outcomes[0].detail
  );
}

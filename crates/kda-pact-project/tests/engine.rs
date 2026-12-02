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
  Ok(Plan::build(
    &files,
    "local",
    &keys,
    PlanOptions::default(),
    PlanInput::default(),
  )?)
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

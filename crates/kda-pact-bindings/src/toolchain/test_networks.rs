//! The networks the playground leases to its preview's tests, as `pact
//! test`'s host leases its workers: the files' project deployed on a fresh
//! network of its local network, as the playground's own node starts, and a
//! fork of that per worker, reset for each file. The playground's node, its
//! saved chain and its transaction log never see them.

use std::collections::BTreeMap;

use kda_pact_crypto::{blake2b_256, encode_base16};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{Fork, NetworkError, NetworkSnapshot};
use kda_pact_project::{Journal, ProjectFiles, Status, deploy_in_process, dev_accounts};
use serde_json::{Value, json};

/// What every worker's fork is made from.
pub(crate) struct TestBase {
  snapshot: NetworkSnapshot,
  /// The digest of the manifest and contracts it was deployed from.
  sources: String,
  /// The lease's description of the network, without the worker's own part.
  pub(crate) info: Value,
}

impl TestBase {
  pub(crate) fn fork(&self) -> Result<Fork, NetworkError> {
    Fork::of(&self.snapshot)
  }

  pub(crate) fn deployed_from(&self, sources: &str) -> bool {
    self.sources == sources
  }
}

/// A digest of what a deploy of the files' project reads: the manifest and
/// the contracts, so editing a test or the app keeps the forks.
pub(crate) fn sources(files: &BTreeMap<String, String>) -> String {
  let mut read = String::new();
  if let Ok(project) = ProjectFiles::from_memory(files) {
    read.push_str(files.get(kda_pact_project::MANIFEST).map_or("", String::as_str));
    for contract in &project.contracts {
      read.push('\0');
      read.push_str(&contract.path);
      read.push('\0');
      read.push_str(&contract.text);
    }
  }
  encode_base16(&blake2b_256(read.as_bytes()))
}

/// Deploys the files' project to a fresh network of its first local
/// network, with that network's development keys, its clock caught up to
/// the wall clock `now_micros`.
pub(crate) fn base(files: &BTreeMap<String, String>, now_micros: i64, post_quantum: bool) -> Result<TestBase, String> {
  let mut fresh = None;
  let (devnet, project, name, keys) = super::playground::prepare(&mut fresh, files, "", post_quantum)?;
  super::serve::catch_up(&mut devnet.network, now_micros).map_err(|e| e.to_string())?;
  let plan = super::playground::build_plan(&project, &name, &keys, None)?;
  let (report, _) = deploy_in_process(&mut devnet.network, plan, Journal::default(), &keys, &mut |_| {});
  if let Some(failed) = report
    .outcomes
    .iter()
    .find(|o| matches!(o.status, Status::Failed | Status::Refused))
  {
    return Err(format!(
      "the project did not deploy for its tests: `{}` (chain {}): {}",
      failed.step, failed.chain, failed.detail
    ));
  }
  let snapshot = devnet
    .network
    .snapshot()
    .ok_or_else(|| "the test network must be in memory".to_owned())?;
  let net = &project.manifest.networks[&name];
  let project_name = project.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let home = project.manifest.project.as_ref().map(|p| p.namespace.clone());
  let mut bindings = BTreeMap::new();
  if super::marmalade::is_needed(&project.manifest) {
    bindings.insert("kip".to_owned(), "kip".to_owned());
    bindings.insert("marmalade-v2".to_owned(), "marmalade-v2".to_owned());
  }
  if let (Some(home), Some(ns)) = (&home, &report.namespace) {
    bindings.insert(home.clone(), ns.clone());
  }
  let mut accounts: Vec<Value> = ACCOUNTS
    .iter()
    .map(|a| json!({ "name": a.name, "account": a.name, "public": a.public_key, "secret": a.secret_key, "scheme": "ED25519", "keysetKey": a.public_key }))
    .collect();
  for dev in dev_accounts(project_name, net) {
    if !ACCOUNTS.iter().any(|a| a.name == dev.name) {
      accounts.push(json!({
        "name": dev.name,
        "account": dev.account,
        "keysetKey": dev.keyset_key(),
        "public": dev.public,
        "secret": dev.secret,
        "scheme": dev.scheme.name(),
      }));
    }
  }
  let chains: Vec<u32> = devnet.network.chains().iter().map(|c| c.id().0).collect();
  Ok(TestBase {
    snapshot,
    sources: sources(files),
    info: json!({
      "networkId": "development",
      "chains": chains,
      "homeNamespace": home,
      "namespace": report.namespace,
      "bindings": bindings,
      "accounts": accounts,
      "capabilities": { "snapshot": true, "time": true, "mine": true },
    }),
  })
}

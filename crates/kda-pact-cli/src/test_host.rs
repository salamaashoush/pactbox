//! The network host a JS test runner's global setup starts (section 3 of
//! `docs/plans/js-testing-and-bundlers.md`), for the network the tests
//! target. One of `pact.toml`'s networks is the target, and its kind decides
//! how each worker gets a network of its own:
//!
//! - A local network: the project deployed once in process, and a fork of
//!   it per worker, reset to the deployed state for each file and
//!   snapshotted around each test.
//! - A local network a running `pact devnet` serves (`node`): the project
//!   deployed to it over HTTP, and that one network shared by every worker,
//!   so the runner runs files one at a time; it is reverted to the deployed
//!   state for each file through its `/dev/*` routes.
//! - A local network a node without `/dev/*` routes serves (`node`), such
//!   as Haskell chainweb-node in development mode: the remote network its
//!   `/info` describes.
//! - A remote network: each worker deploys the project into a principal
//!   namespace of a key it makes, paying with an account the network's
//!   funding source fills or with the network's gas payer. Nothing is
//!   reverted, and tests that need snapshots or time are skipped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kda_chainweb_sync::NodeApi;
use kda_chainweb_version::{ChainGraph, ChainId, ChainwebVersion, ForkHeight};
use kda_pact_accounts::{Context, FundSource, Outcome, drive, fund};
use kda_pact_api::{PactResult, Scheme, SigData, SigningKey};
use kda_pact_crypto::{encode_base16, generate_ed25519_keypair};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{BlockTime, Miner, Mining, MiningPolicy, Network, NetworkConfig, NetworkSnapshot, prelude};
use kda_pact_num::Decimal;
use kda_pact_project::{
  Chains, DeployOptions, Genesis, Journal, KeyRing, LocalNetwork, NamespaceTarget, NetworkKind, Plan, PlanOptions,
  ProjectFiles, RemoteNetwork, Report, Secrets, Status, WORKER_KEY_VAR, WorkerGas, deploy, deploy_in_process,
  dev_accounts, find_root, worker_manifest,
};
use kda_pact_server::{BlockingHost, Capabilities, Forks, HostAccount, HostInfo, Worker, WorkerLease, Workers};
use kda_pact_value::json::Json;

use crate::codegen::{SyncOptions, sync_project};

/// Which network the tests run on, as the runner's plugin and `pact test`
/// ask; what is absent comes from `[test]` in `pact.toml`.
#[derive(Clone, Debug, Default)]
pub struct TestTarget {
  /// A network of `pact.toml`.
  pub network: Option<String>,
  /// A running devnet serving that (local) network.
  pub node: Option<String>,
  /// The chain graph a local network is forked with instead of its own.
  pub chains: Option<String>,
}

/// What a deploy to a remote network funds each worker's accounts with, per
/// chain; under the testnet faucet's limit of 100 a request.
const WORKER_FUNDS: &str = "20.0";

enum Kind {
  Forks {
    base: Box<NetworkSnapshot>,
    journal: Journal,
  },
  Devnet {
    url: String,
    start: u64,
  },
  /// Per-worker deploys; `node` is the plain node a local network was
  /// attached to, whose `/info` stands in for a remote network.
  Remote {
    node: Option<String>,
  },
}

/// A running test host for one project and target.
pub struct TestHost {
  root: PathBuf,
  network: String,
  kind: Kind,
  host: BlockingHost,
  revision: u64,
}

impl TestHost {
  /// Loads `pact.toml` at or above `root`, deploys the project as `target`
  /// asks, writes stale generated code, and starts the host.
  ///
  /// # Errors
  ///
  /// No manifest, no such network, a deploy or codegen failure, an
  /// unreachable devnet, or the control port not binding.
  pub fn start(root: &Path, target: &TestTarget) -> Result<Self, String> {
    let root = find_root(root).ok_or_else(|| format!("no pact.toml in {} or above it", root.display()))?;
    let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
    let network = target_network(&files, target.network.as_deref())?;
    let node = target.node.clone().or_else(|| files.manifest.test.node.clone());
    let net = &files.manifest.networks[&network];
    let (kind, host) = match (&net.kind, node) {
      (NetworkKind::Local(local), None) => {
        let chains = target.chains.as_deref().map(crate::parse_graph).transpose()?;
        let graph = chains.clone().unwrap_or_else(|| local.chains.clone());
        let mut base = base_network(&root, local, &graph)?;
        let (namespace, journal) = deploy_forked(&files, &network, &mut base, Journal::default())?;
        let base = base
          .snapshot()
          .ok_or_else(|| "the test network must be in memory".to_owned())?;
        let info = local_info(&files, &network, graph.chains().map(|c| c.0).collect(), namespace);
        let host = BlockingHost::start(Arc::new(Forks(base.clone())), info).map_err(|e| e.to_string())?;
        (
          Kind::Forks {
            base: Box::new(base),
            journal,
          },
          host,
        )
      },
      (NetworkKind::Local(_), Some(url)) => {
        let url = url.trim_end_matches('/').to_owned();
        if let Some((attached, remote)) = plain_node(&files, &network, &url)? {
          let workers = Remote::new(&attached, &network, &remote, account_names(&files))?;
          let info = workers.info();
          let host = BlockingHost::start(Arc::new(workers), info).map_err(|e| e.to_string())?;
          codegen(&files)?;
          return Ok(Self {
            root,
            network,
            kind: Kind::Remote { node: Some(url) },
            host,
            revision: 1,
          });
        }
        let (chains, namespace, start) = deploy_devnet(&files, &network, &url)?;
        let info = local_info(&files, &network, chains, namespace);
        let workers = Arc::new(Devnet {
          url: url.clone(),
          start,
        });
        let host = BlockingHost::start(workers, info).map_err(|e| e.to_string())?;
        (Kind::Devnet { url, start }, host)
      },
      (NetworkKind::Remote(_), Some(_)) => {
        return Err(format!(
          "`node` attaches a running devnet to a local network; `{network}` is remote"
        ));
      },
      (NetworkKind::Remote(remote), None) => {
        let workers = Remote::new(&files, &network, remote, account_names(&files))?;
        let info = workers.info();
        let host = BlockingHost::start(Arc::new(workers), info).map_err(|e| e.to_string())?;
        (Kind::Remote { node: None }, host)
      },
    };
    codegen(&files)?;
    Ok(Self {
      root,
      network,
      kind,
      host,
      revision: 1,
    })
  }

  /// The JSON handle global setup gives the workers.
  #[must_use]
  pub fn handle(&self) -> String {
    self.host.handle_json()
  }

  /// Deploys the project again after a change: upgrades the forks' base,
  /// the devnet, or, for a remote network, drops every worker's deploy so
  /// the next lease deploys afresh; then writes changed generated code.
  /// Answers `{ revision, namespace, changedFiles }`.
  ///
  /// # Errors
  ///
  /// The manifest not loading, a deploy or codegen failure.
  pub fn redeploy(&mut self) -> Result<String, String> {
    let files = ProjectFiles::load(&self.root).map_err(|e| e.to_string())?;
    let network = self.network.clone();
    let namespace = match &mut self.kind {
      Kind::Forks { base, journal } => {
        let mut upgraded = base.to_network();
        let (namespace, next) = deploy_forked(&files, &network, &mut upgraded, journal.clone())?;
        let next_base = upgraded
          .snapshot()
          .ok_or_else(|| "the test network must be in memory".to_owned())?;
        self
          .host
          .redeploy(Arc::new(Forks(next_base.clone())), namespace.clone());
        **base = next_base;
        *journal = next;
        namespace
      },
      Kind::Devnet { url, start } => {
        dev_post(url, "/dev/revert", &format!("{{\"id\":{start}}}"))?;
        let (_, namespace, next) = deploy_devnet(&files, &network, url)?;
        *start = next;
        self.host.redeploy(
          Arc::new(Devnet {
            url: url.clone(),
            start: next,
          }),
          namespace.clone(),
        );
        namespace
      },
      Kind::Remote { node } => {
        let workers = if let Some(url) = node {
          let (attached, remote) = plain_node(&files, &network, url)?
            .ok_or_else(|| format!("{url} serves /dev/* routes now; start the tests again"))?;
          Remote::new(&attached, &network, &remote, account_names(&files))?
        } else {
          let NetworkKind::Remote(remote) = &files.manifest.networks[&network].kind else {
            return Err(format!("network `{network}` is no longer remote"));
          };
          Remote::new(&files, &network, remote, account_names(&files))?
        };
        self.host.redeploy(Arc::new(workers), None);
        None
      },
    };
    let changed = codegen(&files)?;
    self.revision += 1;
    let mut out = BTreeMap::new();
    out.insert("revision".to_owned(), Json::Number(self.revision.to_string()));
    out.insert("namespace".to_owned(), namespace.map_or(Json::Null, Json::String));
    out.insert(
      "changedFiles".to_owned(),
      Json::Array(changed.into_iter().map(Json::String).collect()),
    );
    Ok(Json::Object(out).to_text())
  }

  /// Stops the control server and every worker's network.
  pub fn close(&mut self) {
    self.host.close();
  }
}

/// The network the tests target: the one asked for, `[test] network`, or
/// the first local network.
fn target_network(files: &ProjectFiles, asked: Option<&str>) -> Result<String, String> {
  if let Some(name) = asked
    .map(ToOwned::to_owned)
    .or_else(|| files.manifest.test.network.clone())
  {
    return if files.manifest.networks.contains_key(&name) {
      Ok(name)
    } else {
      Err(format!("pact.toml has no network `{name}`"))
    };
  }
  files
    .manifest
    .networks
    .iter()
    .find(|(_, net)| matches!(net.kind, NetworkKind::Local(_)))
    .map(|(name, _)| name.clone())
    .ok_or_else(|| "pact.toml has no local network to test on: add one, or name a network in [test]".to_owned())
}

fn codegen(files: &ProjectFiles) -> Result<Vec<String>, String> {
  if files.manifest.project.is_none() || files.contracts.is_empty() {
    return Ok(Vec::new());
  }
  let (ok, changed) = sync_project(
    files,
    &SyncOptions {
      out_override: None,
      declared_only: false,
      runtime: None,
      check: false,
      verbose: false,
    },
  )?;
  if ok {
    let out = files.root.join(&files.manifest.codegen.out);
    Ok(
      changed
        .iter()
        .map(|path| out.join(path).display().to_string())
        .collect(),
    )
  } else {
    Err("codegen failed; see the errors above".to_owned())
  }
}

/// The local network a fork is made from: on-demand mining with no batching
/// delay, so a command's block is sealed as it arrives, on the wall clock.
fn base_network(root: &Path, local: &LocalNetwork, graph: &ChainGraph) -> Result<Network, String> {
  let genesis = local.genesis == Genesis::Development;
  let base_prelude = if genesis && local.prelude {
    prelude()
  } else {
    Vec::new()
  };
  let mut packages = base_prelude.clone();
  if !local.packages.is_empty() {
    let resolution = kda_pact_packages::locked(root)?
      .ok_or_else(|| "the local network's packages need pact.lock; run `pact update`".to_owned())?;
    packages.extend(kda_pact_packages::local_packages(
      &resolution,
      &local.packages,
      &base_prelude,
    )?);
  }
  let version = ChainwebVersion {
    name: "development".to_owned(),
    ..ChainwebVersion::development_with(graph.clone())
  };
  Network::new(NetworkConfig {
    version: if local.post_quantum {
      version.with_chainweb33(ForkHeight::Genesis)
    } else {
      version
    },
    genesis,
    mining: Mining::OnDemand(MiningPolicy::immediate()),
    block_time: BlockTime::WallClock,
    miner: Miner::none(),
    packages,
    ..NetworkConfig::development()
  })
  .map_err(|e| e.to_string())
}

fn dev_keys(files: &ProjectFiles, network: &str) -> Result<KeyRing, String> {
  let net = &files.manifest.networks[network];
  let project = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut keys = KeyRing::load(project, net, false, false, &|var| std::env::var(var).ok(), &|key, _| {
    Err(format!("keystore key `{key}` is not available to tests"))
  })
  .map_err(|e| e.to_string())?;
  for account in dev_accounts(project, net) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  Ok(keys)
}

fn failure(report: &Report) -> Option<String> {
  report
    .outcomes
    .iter()
    .find(|o| matches!(o.status, Status::Failed | Status::Refused))
    .map(|o| format!("deploy failed at `{}` (chain {}): {}", o.step, o.chain, o.detail))
}

fn deploy_forked(
  files: &ProjectFiles,
  network: &str,
  net: &mut Network,
  mut journal: Journal,
) -> Result<(Option<String>, Journal), String> {
  let keys = dev_keys(files, network)?;
  let input = kda_pact_packages::plan_input(&files.root, &files.manifest, network)?;
  let plan = Plan::build(files, network, &keys, PlanOptions::default(), input).map_err(|e| e.to_string())?;
  let (report, records) = deploy_in_process(net, plan, journal.clone(), &keys, &mut |_| {});
  if let Some(e) = failure(&report) {
    return Err(e);
  }
  journal.records.extend(records);
  Ok((report.namespace, journal))
}

/// Where a test deploy keeps its journal, apart from the project's own.
fn test_journal(root: &Path, network: &str) -> PathBuf {
  root.join(".pact").join("test").join("deployments").join(network)
}

fn dev_post(url: &str, path: &str, body: &str) -> Result<serde_json::Value, String> {
  crate::devnet::http_json("POST", url, path, Some(body))
}

/// `files` with `network` turned into the remote network the node at `url`
/// is, when that node has no `/dev/*` routes; `None` for a `pact devnet`.
fn plain_node(files: &ProjectFiles, network: &str, url: &str) -> Result<Option<(ProjectFiles, RemoteNetwork)>, String> {
  let (status, _) = crate::devnet::http_request("GET", url, "/dev/info", None)
    .map_err(|e| format!("no node answers at {url} (start one with `pact devnet start`): {e}"))?;
  if status != 404 {
    return Ok(None);
  }
  let about = crate::devnet::http_json("GET", url, "/info", None)
    .map_err(|e| format!("{url} answers neither /dev/info nor /info: {e}"))?;
  let network_id = about["nodeVersion"]
    .as_str()
    .ok_or_else(|| format!("{url}/info names no nodeVersion"))?
    .to_owned();
  let mut chains: Vec<ChainId> = about["nodeChains"]
    .as_array()
    .map(|ids| {
      ids
        .iter()
        .filter_map(|c| c.as_str().and_then(|c| c.parse().ok()).map(ChainId))
        .collect()
    })
    .unwrap_or_default();
  chains.sort_unstable();
  if chains.is_empty() {
    return Err(format!("{url}/info lists no chains"));
  }
  let remote = RemoteNetwork {
    url: url.to_owned(),
    network_id,
    chains: Chains::Only(chains),
  };
  let mut attached = files.clone();
  let net = attached
    .manifest
    .networks
    .get_mut(network)
    .ok_or_else(|| format!("pact.toml has no network `{network}`"))?;
  net.kind = NetworkKind::Remote(remote.clone());
  Ok(Some((attached, remote)))
}

/// The names local networks give their development accounts, which every
/// remote worker gets fresh accounts under, so a test reads `accounts.alice`
/// on every target.
fn account_names(files: &ProjectFiles) -> Vec<String> {
  let mut names: Vec<String> = Vec::new();
  for net in files.manifest.networks.values() {
    if let NetworkKind::Local(local) = &net.kind {
      for account in &local.accounts {
        if !names.contains(&account.name) {
          names.push(account.name.clone());
        }
      }
    }
  }
  names
}

/// Deploys to the devnet at `url` and snapshots the result: its chains, the
/// project's namespace and the snapshot a lease returns to.
fn deploy_devnet(files: &ProjectFiles, network: &str, url: &str) -> Result<(Vec<u32>, Option<String>, u64), String> {
  let about = crate::devnet::http_json("GET", url, "/dev/info", None)
    .map_err(|e| format!("no devnet answers at {url} (start one with `pact devnet start`): {e}"))?;
  let chains: Vec<u32> = about["chains"]
    .as_array()
    .map(|ids| {
      ids
        .iter()
        .filter_map(|c| c.as_u64().and_then(|c| u32::try_from(c).ok()))
        .collect()
    })
    .unwrap_or_default();
  let options = DeployOptions {
    url: Some(url.to_owned()),
    journal: Some(test_journal(&files.root, network)),
    ..DeployOptions::default()
  };
  let input = kda_pact_packages::plan_input(&files.root, &files.manifest, network)?;
  let report = deploy(files, network, &options, &crate::deploy::secrets(), input).map_err(|e| e.to_string())?;
  if let Some(e) = failure(&report) {
    return Err(e);
  }
  let start = dev_post(url, "/dev/snapshot", "{}")
    .map_err(|e| format!("the devnet at {url} takes no snapshots, which tests need: {e}"))?["id"]
    .as_u64()
    .ok_or_else(|| format!("the devnet at {url} answered /dev/snapshot without an id"))?;
  Ok((chains, report.namespace, start))
}

fn host_account(name: &str, account: &str, public: &str, secret: &str) -> HostAccount {
  HostAccount {
    name: name.to_owned(),
    account: account.to_owned(),
    public: public.to_owned(),
    secret: secret.to_owned(),
    scheme: Scheme::Ed25519,
  }
}

fn genesis_accounts() -> Vec<HostAccount> {
  ACCOUNTS
    .iter()
    .map(|a| host_account(a.name, a.name, a.public_key, a.secret_key))
    .collect()
}

fn local_info(files: &ProjectFiles, network: &str, chains: Vec<u32>, namespace: Option<String>) -> HostInfo {
  let net = &files.manifest.networks[network];
  let project = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let home_namespace = files.manifest.project.as_ref().map(|p| p.namespace.clone());
  let mut bindings = BTreeMap::new();
  if let Ok(Some(resolution)) = kda_pact_packages::locked(&files.root) {
    for pkg in &resolution.packages {
      if let Some(meta) = &pkg.package {
        bindings
          .entry(meta.namespace.clone())
          .or_insert_with(|| meta.namespace.clone());
      }
    }
  }
  if let (Some(home), Some(ns)) = (&home_namespace, &namespace) {
    bindings.insert(home.clone(), ns.clone());
  }
  for (alias, target) in &net.bind {
    if let NamespaceTarget::Name(n) = target {
      bindings.insert(alias.clone(), n.clone());
    }
  }
  let mut accounts = genesis_accounts();
  for dev in dev_accounts(project, net) {
    if !accounts.iter().any(|a| a.name == dev.name) {
      accounts.push(HostAccount {
        name: dev.name,
        account: dev.account,
        public: dev.public,
        secret: dev.secret,
        scheme: dev.scheme,
      });
    }
  }
  HostInfo {
    network_id: "development".to_owned(),
    chains,
    home_namespace,
    namespace,
    bindings,
    accounts,
    capabilities: Capabilities::ALL,
  }
}

/// A running devnet every worker shares. Files run one at a time, so each
/// lease, a worker's first or a later one, starts from the deployed state.
struct Devnet {
  url: String,
  start: u64,
}

struct DevnetWorker {
  url: String,
  start: u64,
}

impl Worker for DevnetWorker {
  fn lease(&self) -> WorkerLease {
    WorkerLease {
      url: self.url.clone(),
      start: Some(kda_pact_network::SnapshotId(self.start)),
      namespace: None,
      bindings: BTreeMap::new(),
      accounts: None,
      fresh_accounts: Vec::new(),
    }
  }

  fn reset(&mut self) -> Result<(), String> {
    dev_post(&self.url, "/dev/revert", &format!("{{\"id\":{}}}", self.start)).map(|_| ())
  }
}

impl Workers for Devnet {
  fn make(&self, _: &str, _: u64, _: &HostInfo) -> Result<Box<dyn Worker>, String> {
    let mut worker = DevnetWorker {
      url: self.url.clone(),
      start: self.start,
    };
    worker.reset()?;
    Ok(Box::new(worker))
  }
}

/// A remote network each worker deploys the project to on its own.
struct Remote {
  files: ProjectFiles,
  network: String,
  network_def: RemoteNetwork,
  chains: Vec<ChainId>,
  gas: WorkerGas,
  /// The accounts each worker gets: the names a local network gives its
  /// development accounts, so a test reads `accounts.alice` everywhere.
  names: Vec<String>,
}

impl Remote {
  fn new(files: &ProjectFiles, network: &str, remote: &RemoteNetwork, names: Vec<String>) -> Result<Self, String> {
    let chains = match &remote.chains {
      Chains::Only(ids) => ids.clone(),
      Chains::All => ChainwebVersion::by_name(&remote.network_id)
        .map(|v| v.graph.chains().collect())
        .ok_or_else(|| {
          format!(
            "network `{network}`: `{}` is not a network this toolchain knows; list its `chains`",
            remote.network_id
          )
        })?,
    };
    let gas = if FundSource::of(&remote.network_id).map_err(|e| e.to_string())?.is_some() {
      WorkerGas::Own
    } else {
      WorkerGas::Network
    };
    Ok(Self {
      files: files.clone(),
      network: network.to_owned(),
      network_def: remote.clone(),
      chains,
      gas,
      names,
    })
  }

  fn info(&self) -> HostInfo {
    HostInfo {
      network_id: self.network_def.network_id.clone(),
      chains: self.chains.iter().map(|c| c.0).collect(),
      home_namespace: self.files.manifest.project.as_ref().map(|p| p.namespace.clone()),
      namespace: None,
      bindings: BTreeMap::new(),
      accounts: self.shared_accounts(),
      capabilities: Capabilities::NONE,
    }
  }

  /// The development network's genesis accounts, whose keys are public
  /// and whose operator funds new accounts there.
  fn shared_accounts(&self) -> Vec<HostAccount> {
    if self.network_def.network_id == "development" {
      genesis_accounts()
    } else {
      Vec::new()
    }
  }

  fn api(&self) -> NodeApi {
    NodeApi::new(&self.network_def.url, &self.network_def.network_id)
  }

  /// Funds `account` (a `k:` account) on `chain` from the network's source.
  fn fund(&self, api: &mut NodeApi, chain: ChainId, account: &str) -> Result<(), String> {
    let (source, keys) = match crate::account::operator(&self.network_def.network_id)? {
      Some((from, key)) => (
        FundSource::Account {
          account: from,
          public: key.keyset_key(),
          keys: vec![key],
        },
        None::<SigningKey>,
      ),
      None => (
        FundSource::of(&self.network_def.network_id)
          .map_err(|e| e.to_string())?
          .ok_or_else(|| format!("network `{}` funds no account", self.network))?,
        None,
      ),
    };
    let amount = Decimal::read_haskell(WORKER_FUNDS).ok_or_else(|| "the worker funding amount".to_owned())?;
    let cx = Context::new(&self.network_def.network_id);
    let mut flow = fund(&cx, chain, source, account, None, amount, now_ms()).map_err(|e| e.to_string())?;
    let outcome = drive(&mut flow, api, &mut |data: &SigData| match &keys {
      Some(key) => {
        let mut data = data.clone();
        data.add_sig(key);
        Ok(data)
      },
      None => Err("no key to sign the funding with".to_owned()),
    })
    .map_err(|e| format!("funding {account} on chain {}: {e}", chain.0))?;
    match outcome {
      Outcome::Result(r) => match &r.result {
        PactResult::Success(_) => Ok(()),
        PactResult::Failure(e) => Err(format!("funding {account} on chain {}: {}", chain.0, e.message)),
      },
      _ => Ok(()),
    }
  }
}

struct RemoteWorker {
  url: String,
  namespace: Option<String>,
  accounts: Vec<HostAccount>,
  fresh: Vec<String>,
}

impl Worker for RemoteWorker {
  fn lease(&self) -> WorkerLease {
    WorkerLease {
      url: self.url.clone(),
      start: None,
      namespace: self.namespace.clone(),
      bindings: BTreeMap::new(),
      accounts: Some(self.accounts.clone()),
      fresh_accounts: self.fresh.clone(),
    }
  }

  fn reset(&mut self) -> Result<(), String> {
    Ok(())
  }
}

fn fresh_key() -> Result<(String, String), String> {
  let pair = generate_ed25519_keypair().map_err(|e| format!("no randomness for a key: {e}"))?;
  Ok((encode_base16(&pair.public), encode_base16(&pair.secret)))
}

fn now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Workers for Remote {
  fn make(&self, worker: &str, generation: u64, _: &HostInfo) -> Result<Box<dyn Worker>, String> {
    let (public, secret) = fresh_key()?;
    let mut accounts = self.shared_accounts();
    accounts.push(host_account("deployer", &format!("k:{public}"), &public, &secret));
    let first = self.chains.first().copied().unwrap_or(ChainId(0));
    let mut funding: Vec<(ChainId, String)> = self.chains.iter().map(|c| (*c, format!("k:{public}"))).collect();
    for name in &self.names {
      let (public, secret) = fresh_key()?;
      let account = format!("k:{public}");
      funding.push((first, account.clone()));
      accounts.push(host_account(name, &account, &public, &secret));
    }
    if self.gas == WorkerGas::Own {
      // Each funding waits for its block; sent one after another they cost
      // a block each, which is minutes a worker on a public network.
      std::thread::scope(|scope| {
        let running: Vec<_> = funding
          .iter()
          .map(|(chain, account)| scope.spawn(move || self.fund(&mut self.api(), *chain, account)))
          .collect();
        running
          .into_iter()
          .map(|t| t.join().unwrap_or_else(|_| Err("a funding thread panicked".to_owned())))
          .collect::<Result<Vec<()>, String>>()
      })?;
    }
    let mut files = self.files.clone();
    files.manifest = worker_manifest(&self.files.manifest, &self.network, &public, self.gas)?;
    let options = DeployOptions {
      journal: Some(test_journal(&files.root, &self.network).join(format!("{worker}-{generation}-{}", &public[..16]))),
      ..DeployOptions::default()
    };
    let user = crate::deploy::secrets();
    let env = |var: &str| {
      if var == WORKER_KEY_VAR {
        Some(secret.clone())
      } else {
        (user.env)(var)
      }
    };
    let secrets = Secrets {
      env: &env,
      keystore: user.keystore,
    };
    let input = kda_pact_packages::plan_input(&files.root, &files.manifest, &self.network)?;
    let report = deploy(&files, &self.network, &options, &secrets, input).map_err(|e| e.to_string())?;
    if let Some(e) = failure(&report) {
      return Err(e);
    }
    Ok(Box::new(RemoteWorker {
      url: self.network_def.url.clone(),
      namespace: report.namespace,
      accounts,
      fresh: if self.gas == WorkerGas::Own {
        self.names.clone()
      } else {
        Vec::new()
      },
    }))
  }
}

#[cfg(test)]
mod tests {
  use kda_pact_network::ChainGraph;
  use kda_pact_server::{AccessLog, MiningMode, NodeConfig, NodeHandle, spawn_dev_node};
  use serde_json::Value;

  use super::*;

  const COUNTER: &str = "(namespace \"home\")\n(module counter GOV\n  (defcap GOV () (enforce-keyset \"home.admin\"))\n  (defun version:integer () 1))\n";

  fn devnet() -> NodeHandle {
    let config = NodeConfig {
      port: 0,
      graph: ChainGraph::pair(),
      network_id: "development".to_owned(),
      genesis: true,
      mining: MiningMode::OnDemand(MiningPolicy::immediate()),
      miner: Miner::none(),
      packages: prelude(),
      indexer: None,
      header_stream: false,
      persist_dir: None,
      post_quantum: false,
    };
    spawn_dev_node(&config, AccessLog::Off).unwrap().0
  }

  fn project(tag: &str, url: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pact-test-host-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("pact")).unwrap();
    std::fs::write(
      dir.join("pact.toml"),
      format!(
        r#"[project]
name = "hosted"
namespace = "home"
contracts = ["pact/**/*.pact"]

[keysets.admin]
keys = ["deployer"]

[networks.local]
chains = "pair"
accounts = ["alice"]
namespace = {{ principal = "admin" }}

[networks.local.signers]
deployer = {{ dev = "alice" }}

[networks.remote]
url = "{url}"
network-id = "development"
chains = [0, 1]
namespace = {{ principal = "admin" }}
gas-payer = {{ account = "k:unused", signer = "deployer" }}

[networks.remote.signers]
deployer = {{ env = "PACT_TEST_HOST_UNUSED_KEY" }}
"#
      ),
    )
    .unwrap();
    std::fs::write(dir.join("pact/counter.pact"), COUNTER).unwrap();
    dir
  }

  /// A node answering `/info` and 404 for `/dev/info`, as Haskell
  /// chainweb-node does, for `requests` requests.
  fn plain_node_stub(requests: usize) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
      for stream in listener.incoming().take(requests) {
        let mut stream = stream.unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let (status, body) = if line.starts_with("GET /info ") {
          ("200 OK", r#"{"nodeVersion":"development","nodeChains":["1","0","10"]}"#)
        } else {
          ("404 Not Found", "")
        };
        write!(
          stream,
          "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
          body.len()
        )
        .unwrap();
      }
    });
    url
  }

  #[test]
  fn a_node_without_dev_routes_stands_in_for_a_remote_network() {
    let url = plain_node_stub(2);
    let root = project("plain", &url);
    let files = ProjectFiles::load(&root).unwrap();
    let (attached, remote) = plain_node(&files, "local", &url).unwrap().unwrap();
    assert_eq!(remote.network_id, "development");
    assert_eq!(remote.chains, Chains::Only(vec![ChainId(0), ChainId(1), ChainId(10)]));
    assert!(matches!(&attached.manifest.networks["local"].kind, NetworkKind::Remote(r) if r.url == url));
    assert_eq!(account_names(&files), vec!["alice".to_owned()]);
    let _ = std::fs::remove_dir_all(&root);
  }

  #[test]
  fn a_pact_devnet_is_not_a_plain_node() {
    let node = devnet();
    let url = format!("http://{}", node.addr());
    let root = project("devnet-probe", &url);
    let files = ProjectFiles::load(&root).unwrap();
    assert!(plain_node(&files, "local", &url).unwrap().is_none());
    node.shutdown();
    let _ = std::fs::remove_dir_all(&root);
  }

  fn lease(host: &TestHost, worker: &str) -> Value {
    let handle: Value = serde_json::from_str(&host.handle()).unwrap();
    let control = handle["control"].as_str().unwrap();
    crate::devnet::http_json("POST", control, "/lease", Some(&format!("{{\"worker\":\"{worker}\"}}"))).unwrap()
  }

  fn height(url: &str) -> u64 {
    let cut = crate::devnet::http_json("GET", url, "/chainweb/0.0/development/cut", None).unwrap();
    cut["height"].as_u64().unwrap()
  }

  #[test]
  fn a_devnet_target_is_shared_and_reverted_for_each_lease() {
    let node = devnet();
    let url = format!("http://{}", node.addr());
    let dir = project("devnet", &url);
    let target = TestTarget {
      node: Some(url.clone()),
      ..TestTarget::default()
    };
    let host = TestHost::start(&dir, &target).unwrap();
    let handle: Value = serde_json::from_str(&host.handle()).unwrap();
    assert_eq!(
      handle["capabilities"],
      serde_json::json!({ "snapshot": true, "time": true, "mine": true })
    );
    assert!(handle["namespace"].as_str().unwrap().starts_with("n_"));

    let first = lease(&host, "1");
    assert_eq!(first["url"], url.as_str());
    assert!(first["baseSnapshot"].is_u64());
    let deployed = height(&url);
    let (status, _) = crate::devnet::http_request("POST", &url, "/make-blocks", Some(r#"{"0":3,"1":3}"#)).unwrap();
    assert_eq!(status, 200);
    assert!(height(&url) > deployed);
    let second = lease(&host, "2");
    assert_eq!(second["url"], url.as_str());
    assert_eq!(height(&url), deployed);

    drop(host);
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn a_remote_target_deploys_each_worker_into_its_own_namespace() {
    let node = devnet();
    let url = format!("http://{}", node.addr());
    let dir = project("remote", &url);
    let target = TestTarget {
      network: Some("remote".to_owned()),
      ..TestTarget::default()
    };
    let host = TestHost::start(&dir, &target).unwrap();
    let handle: Value = serde_json::from_str(&host.handle()).unwrap();
    assert_eq!(
      handle["capabilities"],
      serde_json::json!({ "snapshot": false, "time": false, "mine": false })
    );
    assert_eq!(handle["namespace"], Value::Null);

    let one = lease(&host, "1");
    let two = lease(&host, "2");
    let ns = |lease: &Value| lease["namespace"].as_str().unwrap().to_owned();
    assert!(ns(&one).starts_with("n_"), "{one}");
    assert!(ns(&two).starts_with("n_"), "{two}");
    assert_ne!(ns(&one), ns(&two));
    assert_eq!(one["bindings"]["home"], ns(&one).as_str());
    assert_eq!(one["baseSnapshot"], Value::Null);
    let names: Vec<&str> = one["accounts"]
      .as_array()
      .unwrap()
      .iter()
      .map(|a| a["name"].as_str().unwrap())
      .collect();
    assert!(names.contains(&"alice") && names.contains(&"deployer") && names.contains(&"sender00"));
    assert_eq!(one["freshAccounts"], serde_json::json!(["alice"]));
    let alice = |lease: &Value| {
      lease["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "alice")
        .unwrap()["account"]
        .clone()
    };
    assert_ne!(alice(&one), alice(&two));
    assert_eq!(lease(&host, "1")["namespace"], ns(&one).as_str());

    drop(host);
    node.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
  }
}

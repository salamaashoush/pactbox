//! Node-only `TestHost` napi export: loads a Pact project, deploys once
//! in-process onto a local network, writes changed codegen files, and serves
//! per-worker isolated forks via [`kda_pact_server::BlockingHost`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kda_chainweb_version::{ChainGraph, ChainwebVersion};
use kda_pact_codegen::{HEADER, Options as CodegenOptions, project::generate};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_network::{BlockTime, Miner, Mining, MiningPolicy, Network, NetworkConfig, NetworkSnapshot, prelude};
use kda_pact_packages::PackageHost;
use kda_pact_project::{
  Chains, CodegenRuntime, Genesis, Journal, KeyRing, LocalNetwork, NamespaceTarget, NetworkKind, Plan, PlanOptions,
  ProjectFiles, Record, Status, deploy_in_process, dev_accounts, find_root,
};
use kda_pact_repl::check::{Disk, Host as CheckHost};
use kda_pact_server::{BlockingHost, HostAccount, HostInfo};
use kda_pact_value::json::Json;
use napi::Error;
use napi_derive::napi;

/// A running test-network host owned by global setup in a JS test runner.
#[napi(js_name = "TestHost")]
pub struct TestHost {
  root: PathBuf,
  network_name: String,
  chains_override: Option<ChainGraph>,
  base_snapshot: NetworkSnapshot,
  journal: Journal,
  host: BlockingHost,
  revision: u64,
}

#[napi]
impl TestHost {
  /// Loads `pact.toml` at or above `root`, deploys the project once in-process,
  /// writes any stale codegen files, and starts a loopback [`BlockingHost`].
  ///
  /// # Errors
  ///
  /// Missing manifest, invalid network/chains, compile/deploy failure, or port bind error.
  #[napi(factory)]
  pub fn start(root: String, network: Option<String>, chains: Option<String>) -> napi::Result<Self> {
    let start_dir = PathBuf::from(root);
    let project_root = find_root(&start_dir)
      .ok_or_else(|| Error::from_reason(format!("no pact.toml in {} or above it", start_dir.display())))?;
    let chains_override = chains
      .map(|s| parse_graph(&s))
      .transpose()
      .map_err(Error::from_reason)?;

    let files = ProjectFiles::load(&project_root).map_err(|e| Error::from_reason(e.to_string()))?;
    let (network_name, net_cfg, local) = resolve_local(&files, network).map_err(Error::from_reason)?;
    let graph = chains_override.clone().unwrap_or_else(|| local.chains.clone());

    let mut net = build_base_network(&project_root, local, &graph).map_err(Error::from_reason)?;
    let (namespace, journal) =
      run_deploy(&files, &network_name, net_cfg, &mut net, Journal::default()).map_err(Error::from_reason)?;
    let _ = run_codegen(&files).map_err(Error::from_reason)?;

    let base_snapshot = net
      .snapshot()
      .ok_or_else(|| Error::from_reason("base test network must be in memory"))?;
    let info = build_host_info(&files, net_cfg, &graph, namespace, &journal);
    let host = BlockingHost::start(base_snapshot.clone(), info).map_err(|e| Error::from_reason(e.to_string()))?;

    Ok(Self {
      root: project_root,
      network_name,
      chains_override,
      base_snapshot,
      journal,
      host,
      revision: 1,
    })
  }

  /// JSON handle `{ control, networkId, chains, namespace, accounts }` passed
  /// to test workers.
  #[napi]
  pub fn handle(&self) -> String {
    self.host.handle_json()
  }

  /// Reloads the project from disk, upgrades the base network in-process,
  /// updates any changed codegen files, and drops old worker forks so the next
  /// lease forks fresh from the updated base. Returns JSON
  /// `{ revision, namespace, changedFiles }`.
  ///
  /// # Errors
  ///
  /// Manifest load, compile, deploy/upgrade, or codegen failure.
  #[napi]
  pub fn redeploy(&mut self) -> napi::Result<String> {
    let files = ProjectFiles::load(&self.root).map_err(|e| Error::from_reason(e.to_string()))?;
    let (network_name, net_cfg, local) =
      resolve_local(&files, Some(self.network_name.clone())).map_err(Error::from_reason)?;
    let graph = self.chains_override.clone().unwrap_or_else(|| local.chains.clone());

    let mut net = self.base_snapshot.to_network();
    let (namespace, journal) =
      run_deploy(&files, &network_name, net_cfg, &mut net, self.journal.clone()).map_err(Error::from_reason)?;
    let changed_files = run_codegen(&files).map_err(Error::from_reason)?;

    let new_base = net
      .snapshot()
      .ok_or_else(|| Error::from_reason("base test network must be in memory"))?;
    self.host.redeploy(new_base.clone(), namespace.clone());
    self.base_snapshot = new_base;
    self.journal = journal;
    self.revision += 1;

    let mut map = BTreeMap::new();
    map.insert("revision".to_owned(), Json::Number(self.revision.to_string()));
    map.insert("namespace".to_owned(), namespace.map_or(Json::Null, Json::String));
    map.insert(
      "changedFiles".to_owned(),
      Json::Array(changed_files.into_iter().map(Json::String).collect()),
    );
    map.insert("chains".to_owned(), Json::Number(graph.order().to_string()));
    Ok(Json::Object(map).to_text())
  }

  /// Shuts down the control server and every leased worker network.
  #[napi]
  pub fn close(&mut self) {
    self.host.close();
  }
}

fn parse_graph(spec: &str) -> Result<ChainGraph, String> {
  match spec.trim().to_ascii_lowercase().as_str() {
    "1" | "singleton" => Ok(ChainGraph::singleton()),
    "2" | "pair" => Ok(ChainGraph::pair()),
    "3" | "triangle" => Ok(ChainGraph::triangle()),
    "10" | "petersen" => Ok(ChainGraph::petersen()),
    "20" | "twenty" => Ok(ChainGraph::twenty()),
    other => Err(format!(
      "unknown chain graph `{other}` (expected 1, 2, 3, 10, 20, singleton, pair, triangle, petersen or twenty)"
    )),
  }
}

fn resolve_local(
  files: &ProjectFiles,
  wanted: Option<String>,
) -> Result<(String, &kda_pact_project::Network, &LocalNetwork), String> {
  if let Some(name) = wanted {
    let net = files
      .manifest
      .networks
      .get(&name)
      .ok_or_else(|| format!("pact.toml has no network `{name}`"))?;
    let NetworkKind::Local(local) = &net.kind else {
      return Err(format!("network `{name}` is not a local network"));
    };
    return Ok((name, net, local));
  }
  files
    .manifest
    .networks
    .iter()
    .find_map(|(name, net)| match &net.kind {
      NetworkKind::Local(local) => Some((name.clone(), net, local)),
      NetworkKind::Remote(_) => None,
    })
    .ok_or_else(|| "pact.toml has no local network".to_owned())
}

fn build_base_network(root: &Path, local: &LocalNetwork, graph: &ChainGraph) -> Result<Network, String> {
  let genesis = local.genesis == Genesis::Development;
  let base_prelude = if genesis && local.prelude {
    prelude()
  } else {
    Vec::new()
  };
  let mut packages = base_prelude.clone();
  if !local.packages.is_empty() {
    let resolution = kda_pact_packages::locked(root)?
      .ok_or_else(|| "[networks.local] packages need pact.lock; run `pact update`".to_owned())?;
    packages.extend(kda_pact_packages::local_packages(
      &resolution,
      &local.packages,
      &base_prelude,
    )?);
  }
  Network::new(NetworkConfig {
    version: ChainwebVersion {
      name: "development".to_owned(),
      ..ChainwebVersion::development_with(graph.clone())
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

fn run_deploy(
  files: &ProjectFiles,
  network_name: &str,
  net_cfg: &kda_pact_project::Network,
  net: &mut Network,
  mut journal: Journal,
) -> Result<(Option<String>, Journal), String> {
  let project_name = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let mut keys = KeyRing::load(
    project_name,
    net_cfg,
    false,
    false,
    &|var| std::env::var(var).ok(),
    &|key, _| Err(format!("keystore key `{key}` is not available in test host")),
  )
  .map_err(|e| e.to_string())?;
  for account in dev_accounts(project_name, net_cfg) {
    keys.insert(format!("development account {}", account.name), account.key());
  }
  let input = kda_pact_packages::plan_input(&files.root, &files.manifest, network_name)?;
  let plan = Plan::build(files, network_name, &keys, PlanOptions::default(), input).map_err(|e| e.to_string())?;
  let (report, records) = deploy_in_process(net, plan, journal.clone(), &keys, &mut |_| {});
  if let Some(failed) = report
    .outcomes
    .iter()
    .find(|o| matches!(o.status, Status::Failed | Status::Refused))
  {
    return Err(format!(
      "deploy failed at `{}` (chain {}): {}",
      failed.step, failed.chain, failed.detail
    ));
  }
  journal.records.extend(records);
  Ok((report.namespace, journal))
}

fn run_codegen(files: &ProjectFiles) -> Result<Vec<String>, String> {
  if files.manifest.project.is_none() || files.contracts.is_empty() {
    return Ok(Vec::new());
  }
  let resolution = kda_pact_packages::locked(&files.root)?;
  let packages = resolution
    .as_ref()
    .map(PackageHost::new)
    .transpose()
    .map_err(|e| format!("packages: {e}"))?;
  let bound: BTreeSet<String> = resolution
    .iter()
    .flat_map(|r| &r.packages)
    .filter_map(|p| Some(p.package.as_ref()?.namespace.clone()))
    .collect();
  let host: &dyn CheckHost = packages.as_ref().map_or(&Disk, |p| p);
  let options = CodegenOptions {
    declared_only: false,
    runtime: files.manifest.codegen.runtime,
  };
  let (generated, errors) = generate(files, host, &bound, options);
  if !errors.is_empty() {
    let msgs: Vec<String> = errors.into_iter().map(|e| e.to_string()).collect();
    return Err(msgs.join("\n"));
  }
  let out_dir = files.root.join(&files.manifest.codegen.out);
  let mut changed = Vec::new();
  for (rel, text) in &generated {
    let path = out_dir.join(rel);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
      continue;
    }
    if let Some(parent) = path.parent() {
      std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    changed.push(path.display().to_string());
  }
  // Remove stale generated files no longer produced.
  if let Ok(entries) = std::fs::read_dir(&out_dir) {
    for entry in entries.flatten() {
      let path = entry.path();
      let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        continue;
      };
      if !generated.contains_key(name) && std::fs::read_to_string(&path).is_ok_and(|s| s.starts_with(HEADER)) {
        let _ = std::fs::remove_file(&path);
        changed.push(path.display().to_string());
      }
    }
  }
  Ok(changed)
}

fn build_host_info(
  files: &ProjectFiles,
  net_cfg: &kda_pact_project::Network,
  graph: &ChainGraph,
  namespace: Option<String>,
  journal: &Journal,
) -> HostInfo {
  let project_name = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let home_namespace = files.manifest.project.as_ref().map(|p| p.namespace.clone());
  let mut bindings = journal.namespaces();
  if let (Some(home), Some(ns)) = (&home_namespace, &namespace) {
    bindings.entry(home.clone()).or_insert_with(|| ns.clone());
  }
  for (alias, target) in &net_cfg.bind {
    if let NamespaceTarget::Name(n) = target {
      bindings.entry(alias.clone()).or_insert_with(|| n.clone());
    }
  }
  let mut accounts: Vec<HostAccount> = ACCOUNTS
    .iter()
    .map(|a| HostAccount {
      name: a.name.to_owned(),
      account: a.name.to_owned(),
      public: a.public_key.to_owned(),
      secret: a.secret_key.to_owned(),
    })
    .collect();
  for dev in dev_accounts(project_name, net_cfg) {
    if !accounts.iter().any(|a| a.name == dev.name) {
      accounts.push(HostAccount {
        name: dev.name,
        account: dev.account,
        public: dev.public,
        secret: dev.secret,
      });
    }
  }
  HostInfo {
    network_id: "development".to_owned(),
    chains: graph.chains().map(|c| c.0).collect(),
    home_namespace,
    namespace,
    bindings,
    accounts,
  }
}

/// Reads `pact.toml` at or above `root` and returns JSON metadata used by
/// `@pact-toolbox/unplugin`: networks (with URLs, chain ids, and resolved
/// namespace bindings including principal namespaces from committed deploy
/// journals), codegen settings, contract globs, and every development secret
/// key (both the 10 genesis keys and every project-derived dev key) for
/// production bundle secret scanning.
///
/// # Errors
///
/// Missing or invalid `pact.toml`.
#[napi(js_name = "projectInfo")]
pub fn project_info(root: String) -> napi::Result<String> {
  let start_dir = PathBuf::from(root);
  let project_root = find_root(&start_dir)
    .ok_or_else(|| Error::from_reason(format!("no pact.toml in {} or above it", start_dir.display())))?;
  let files = ProjectFiles::load(&project_root).map_err(|e| Error::from_reason(e.to_string()))?;
  let project_name = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let home_namespace = files.manifest.project.as_ref().map(|p| p.namespace.clone());
  let contracts: Vec<Json> = files
    .manifest
    .project
    .as_ref()
    .map_or_else(Vec::new, |p| p.contracts.iter().cloned().map(Json::String).collect());

  let mut secrets: BTreeSet<String> = ACCOUNTS.iter().map(|a| a.secret_key.to_owned()).collect();
  let mut networks_map = BTreeMap::new();

  for (net_name, net_cfg) in &files.manifest.networks {
    for dev in dev_accounts(project_name, net_cfg) {
      secrets.insert(dev.secret);
    }
    networks_map.insert(
      net_name.clone(),
      build_network_entry(&project_root, net_name, net_cfg, home_namespace.as_deref()),
    );
  }

  let mut out = BTreeMap::new();
  out.insert("root".to_owned(), Json::String(project_root.display().to_string()));
  out.insert("name".to_owned(), Json::String(project_name.to_owned()));
  out.insert(
    "homeNamespace".to_owned(),
    home_namespace.map_or(Json::Null, Json::String),
  );
  out.insert(
    "codegenOut".to_owned(),
    Json::String(files.manifest.codegen.out.clone()),
  );
  out.insert(
    "codegenRuntime".to_owned(),
    Json::String(
      match files.manifest.codegen.runtime {
        CodegenRuntime::Wasm => "wasm",
        CodegenRuntime::Node => "node",
      }
      .to_owned(),
    ),
  );
  out.insert("contracts".to_owned(), Json::Array(contracts));
  out.insert("networks".to_owned(), Json::Object(networks_map));
  out.insert(
    "devSecrets".to_owned(),
    Json::Array(secrets.into_iter().map(Json::String).collect()),
  );
  Ok(Json::Object(out).to_text())
}

fn build_network_entry(
  project_root: &Path,
  net_name: &str,
  net_cfg: &kda_pact_project::Network,
  home_namespace: Option<&str>,
) -> Json {
  let (local, network_id, url, chains) = match &net_cfg.kind {
    NetworkKind::Local(l) => (
      true,
      "development".to_owned(),
      format!("http://127.0.0.1:{}", l.port),
      l.chains.chains().map(|c| c.0).collect::<Vec<_>>(),
    ),
    NetworkKind::Remote(r) => {
      let chains = match &r.chains {
        Chains::Only(ids) => ids.iter().map(|c| c.0).collect(),
        Chains::All => {
          ChainwebVersion::by_name(&r.network_id).map_or_else(|| vec![0], |v| v.graph.chains().map(|c| c.0).collect())
        },
      };
      (false, r.network_id.clone(), r.url.clone(), chains)
    },
  };
  let journal = load_journal(project_root, net_name, local);
  let journal_ns = journal.as_ref().map(Journal::namespaces).unwrap_or_default();
  let resolved_ns = resolve_namespace(home_namespace, &net_cfg.namespace, journal.as_ref(), &journal_ns);
  let mut bindings = BTreeMap::new();
  for (alias, target) in &journal_ns {
    bindings.insert(alias.clone(), Json::String(target.clone()));
  }
  if let (Some(home), Some(ns)) = (home_namespace, &resolved_ns) {
    bindings.insert(home.to_owned(), Json::String(ns.clone()));
  }
  for (alias, target) in &net_cfg.bind {
    match target {
      NamespaceTarget::Name(n) => {
        bindings.insert(alias.clone(), Json::String(n.clone()));
      },
      NamespaceTarget::Principal { .. } => {
        if let Some(resolved) = journal_ns.get(alias) {
          bindings.insert(alias.clone(), Json::String(resolved.clone()));
        }
      },
    }
  }
  let mut entry = BTreeMap::new();
  entry.insert("name".to_owned(), Json::String(net_name.to_owned()));
  entry.insert("local".to_owned(), Json::Bool(local));
  entry.insert("networkId".to_owned(), Json::String(network_id));
  entry.insert("url".to_owned(), Json::String(url));
  entry.insert(
    "chains".to_owned(),
    Json::Array(chains.into_iter().map(|c| Json::Number(c.to_string())).collect()),
  );
  entry.insert("namespace".to_owned(), resolved_ns.map_or(Json::Null, Json::String));
  entry.insert("bindings".to_owned(), Json::Object(bindings));
  Json::Object(entry)
}

fn load_journal(root: &Path, network: &str, local: bool) -> Option<Journal> {
  let dir = if local {
    root.join(".pact").join("deployments").join(network)
  } else {
    root.join("deployments").join(network)
  };
  let raw = std::fs::read_to_string(dir.join("journal.jsonl")).ok()?;
  Journal::parse(&raw).ok()
}

fn resolve_namespace(
  home: Option<&str>,
  target: &NamespaceTarget,
  journal: Option<&Journal>,
  journal_ns: &BTreeMap<String, String>,
) -> Option<String> {
  match target {
    NamespaceTarget::Name(n) => Some(n.clone()),
    NamespaceTarget::Principal { .. } => {
      if let Some(h) = home
        && let Some(resolved) = journal_ns.get(h)
      {
        return Some(resolved.clone());
      }
      // Fallback for journals recorded before `Record::Namespaces` existed.
      let journal = journal?;
      for record in journal.records.iter().rev() {
        if let Record::Result {
          step, ok: true, result, ..
        } = record
          && step == "namespace"
          && let Some(ns) = extract_principal_namespace(result)
        {
          return Some(ns);
        }
      }
      None
    },
  }
}

fn extract_principal_namespace(result: &str) -> Option<String> {
  for token in result.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-') {
    if token.starts_with("n_") && token.len() > 4 {
      return Some(token.to_owned());
    }
  }
  None
}

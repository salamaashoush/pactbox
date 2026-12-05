//! Node-only exports: the test host global setup starts
//! ([`kda_pact_cli::test_host`]), and the project metadata the bundler
//! plugins read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kda_chainweb_version::ChainwebVersion;
use kda_pact_cli::test_host::{TestHost as Host, TestTarget};
use kda_pact_network::genesis::ACCOUNTS;
use kda_pact_project::{
  Chains, CodegenRuntime, Journal, NamespaceTarget, NetworkKind, ProjectFiles, Record, dev_accounts, find_root,
};
use kda_pact_value::json::Json;
use napi::Error;
use napi_derive::napi;

/// A running test-network host owned by global setup in a JS test runner.
#[napi(js_name = "TestHost")]
pub struct TestHost {
  host: Host,
}

#[napi]
impl TestHost {
  /// Starts the host for the project at or above `root`, testing on
  /// `network` (or `[test] network`, or the first local network), attached
  /// to the devnet at `node` when given, with local forks on `chains`.
  ///
  /// # Errors
  ///
  /// What [`Host::start`] refuses.
  #[napi(factory)]
  pub fn start(
    root: String,
    network: Option<String>,
    node: Option<String>,
    chains: Option<String>,
  ) -> napi::Result<Self> {
    let target = TestTarget { network, node, chains };
    Host::start(&PathBuf::from(root), &target)
      .map(|host| Self { host })
      .map_err(Error::from_reason)
  }

  /// JSON handle passed to test workers.
  #[napi]
  pub fn handle(&self) -> String {
    self.host.handle()
  }

  /// Deploys again after a change; JSON `{ revision, namespace, changedFiles }`.
  ///
  /// # Errors
  ///
  /// What [`Host::redeploy`] refuses.
  #[napi]
  pub fn redeploy(&mut self) -> napi::Result<String> {
    self.host.redeploy().map_err(Error::from_reason)
  }

  /// Shuts down the control server and every leased worker network.
  #[napi]
  pub fn close(&mut self) {
    self.host.close();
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
  let optional = |value: &Option<String>| value.clone().map_or(Json::Null, Json::String);
  let mut test = BTreeMap::new();
  test.insert("network".to_owned(), optional(&files.manifest.test.network));
  test.insert("node".to_owned(), optional(&files.manifest.test.node));
  out.insert("test".to_owned(), Json::Object(test));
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

//! `pact dev`: the project's local network started in process as `pact
//! server --chains` starts it, the project deployed to it with the same
//! engine `pact deploy` uses, its endpoint and development accounts
//! printed and written to `.pact/dev.json`, and a redeploy whenever a
//! project file changes, upgrades going through module governance as on
//! any network.

use std::process::ExitCode;
use std::time::Duration;

use clap::Args;
use kda_pact_network::{Miner, MiningPolicy};
use kda_pact_project::{
  DeployOptions, Genesis, Mining, NetworkKind, ProjectFiles, Report, dev_accounts, find_root, stamps,
};
use kda_pact_server::{AccessLog, MiningMode, NodeConfig, spawn_node};
use serde_json::json;

use crate::deploy::{network, print};
use crate::style::Style;

/// How often project files are checked for changes.
const WATCH: Duration = Duration::from_millis(300);

#[derive(Args)]
pub(crate) struct DevArgs {
  /// The local network in pact.toml; needed when it has more than one.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,
}

pub(crate) fn run(args: &DevArgs, style: Style) -> ExitCode {
  match start(args, style) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact: {e}");
      ExitCode::FAILURE
    },
  }
}

fn start(args: &DevArgs, style: Style) -> Result<(), String> {
  let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
  let root = find_root(&cwd).ok_or_else(|| format!("no pact.toml in {} or above it", cwd.display()))?;
  let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
  let name = network(&files.manifest, args.network.as_deref(), true)?;
  let net = files.manifest.networks[&name].clone();
  let NetworkKind::Local(local) = &net.kind else {
    return Err(format!("network `{name}` is not a local network"));
  };
  let genesis = local.genesis == Genesis::Development;
  let prelude = if genesis && local.prelude {
    kda_pact_network::prelude()
  } else {
    Vec::new()
  };
  let mut packages = prelude.clone();
  if !local.packages.is_empty() {
    let resolution =
      kda_pact_packages::locked(&root)?.ok_or("[networks.local] packages need pact.lock; run `pact update`")?;
    packages.extend(kda_pact_packages::local_packages(
      &resolution,
      &local.packages,
      &prelude,
    )?);
  }
  let config = NodeConfig {
    port: local.port,
    graph: local.chains.clone(),
    network_id: "development".to_owned(),
    genesis,
    mining: match local.mining {
      Mining::OnDemand => MiningMode::OnDemand(MiningPolicy::devnet()),
      Mining::Manual => MiningMode::Manual,
    },
    miner: Miner::none(),
    packages,
  };
  let logs = root.join(".pact");
  std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
  let log = AccessLog::file(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
  let addr = spawn_node(&config, log).map_err(|e| e.to_string())?;
  let url = format!("http://{addr}");
  crate::outln!(
    "Serving {} chains of `development` at {url}/chainweb/0.0/development",
    local.chains.order()
  );
  let project = files
    .manifest
    .project
    .as_ref()
    .map_or("", |p| p.name.as_str())
    .to_owned();
  let accounts = dev_accounts(&project, &net);
  for a in &accounts {
    crate::outln!("  {:<10} {}  secret {}", a.name, a.account, a.secret);
  }
  let options = DeployOptions {
    url: Some(url.clone()),
    ..DeployOptions::default()
  };
  let mut namespace = redeploy(&files, &name, &options, style);
  write_dev_json(&root, &url, &config, namespace.as_deref(), &accounts)?;
  crate::outln!("Watching for changes; Ctrl-C stops the network.");
  let mut seen = stamps(&root);
  loop {
    std::thread::sleep(WATCH);
    let now = stamps(&root);
    if now == seen {
      continue;
    }
    seen = now;
    match ProjectFiles::load(&root) {
      Ok(files) => {
        let deployed = redeploy(&files, &name, &options, style);
        if deployed.is_some() && deployed != namespace {
          namespace = deployed;
          write_dev_json(&root, &url, &config, namespace.as_deref(), &accounts)?;
        }
      },
      Err(e) => eprintln!("pact: {e}"),
    }
  }
}

/// Deploys and prints what happened; the namespace deployed into.
fn redeploy(files: &ProjectFiles, network: &str, options: &DeployOptions, style: Style) -> Option<String> {
  let input = match kda_pact_packages::plan_input(&files.root, &files.manifest, network) {
    Ok(i) => i,
    Err(e) => {
      eprintln!("pact: {e}");
      return None;
    },
  };
  match kda_pact_project::deploy(files, network, options, &crate::deploy::secrets(), input) {
    Ok(report) => {
      print_changes(&report, style);
      report.namespace
    },
    Err(e) => {
      eprintln!("pact: {e}");
      None
    },
  }
}

/// The report without the steps that were already in place.
fn print_changes(report: &Report, style: Style) {
  let changed = Report {
    namespace: report.namespace.clone(),
    outcomes: report
      .outcomes
      .iter()
      .filter(|o| o.status != kda_pact_project::Status::Skipped)
      .cloned()
      .collect(),
  };
  print(&changed, style);
}

/// What the JS tooling and the dev wallet read: the endpoint, the chains,
/// the namespace and every development account with its keys. These keys
/// exist only on this local network.
fn write_dev_json(
  root: &std::path::Path,
  url: &str,
  config: &NodeConfig,
  namespace: Option<&str>,
  accounts: &[kda_pact_project::DevAccount],
) -> Result<(), String> {
  let dir = root.join(".pact");
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  let value = json!({
    "endpoint": url,
    "network-id": config.network_id,
    "chains": config.graph.chains().map(|c| c.0).collect::<Vec<_>>(),
    "namespace": namespace,
    "accounts": accounts.iter().map(|a| json!({
      "name": a.name,
      "account": a.account,
      "public": a.public,
      "secret": a.secret,
    })).collect::<Vec<_>>(),
  });
  let path = dir.join("dev.json");
  std::fs::write(&path, format!("{value:#}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

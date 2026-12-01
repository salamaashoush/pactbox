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
use kda_pact_server::{AccessLog, DevEvents, MiningMode, NodeConfig, NodeIndex, spawn_dev_node};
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
  // Taken before the files are read, so that an edit made while the
  // network starts and the first deploy runs is deployed after it.
  let seen = stamps(&root);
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
    indexer: local.indexer.then(|| NodeIndex {
      database: root.join(".pact").join("index.sqlite"),
      rest: true,
    }),
    header_stream: true,
    persist_dir: None,
  };
  let logs = root.join(".pact");
  std::fs::create_dir_all(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
  let log = AccessLog::file(&logs).map_err(|e| format!("{}: {e}", logs.display()))?;
  if let Some(index) = &config.indexer {
    fresh(&index.database)?;
  }
  let (addr, events) = spawn_dev_node(&config, log).map_err(|e| e.to_string())?;
  let url = format!("http://{addr}");
  crate::outln!(
    "Serving {} chains of `development` at {url}/chainweb/0.0/development",
    local.chains.order()
  );
  let graphql = config.indexer.as_ref().map(|_| format!("{url}/graphql"));
  if let Some(g) = &graphql {
    crate::outln!("Indexing it; GraphQL at {g}");
  }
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
  let mut revision: u64 = 0;
  let namespace = redeploy(&files, &name, &options, style, &events, &mut revision);
  let dev = Dev {
    url: &url,
    graphql: graphql.as_deref(),
    config: &config,
    accounts: &accounts,
  };
  write_dev_json(&root, &dev, namespace.as_deref())?;
  crate::outln!("Watching for changes; Ctrl-C stops the network.");
  let mut watcher = Watcher {
    root: &root,
    network: &name,
    options: &options,
    style,
    dev: &dev,
    events: &events,
    seen,
    namespace,
    revision,
  };
  watcher.run()
}

struct Watcher<'a> {
  root: &'a std::path::Path,
  network: &'a str,
  options: &'a DeployOptions,
  style: Style,
  dev: &'a Dev<'a>,
  events: &'a DevEvents,
  seen: std::collections::BTreeMap<String, std::time::SystemTime>,
  namespace: Option<String>,
  revision: u64,
}

impl Watcher<'_> {
  fn run(&mut self) -> Result<(), String> {
    loop {
      std::thread::sleep(WATCH);
      let now = stamps(self.root);
      if now == self.seen {
        continue;
      }
      self.seen = now;
      match ProjectFiles::load(self.root) {
        Ok(files) => {
          let deployed = redeploy(
            &files,
            self.network,
            self.options,
            self.style,
            self.events,
            &mut self.revision,
          );
          if deployed.is_some() && deployed != self.namespace {
            self.namespace = deployed;
            write_dev_json(self.root, self.dev, self.namespace.as_deref())?;
          }
        },
        Err(e) => {
          eprintln!("pact: {e}");
          self.events.failed(None, None, None, e.to_string());
        },
      }
    }
  }
}

/// Deploys and prints what happened; the namespace deployed into.
fn redeploy(
  files: &ProjectFiles,
  network: &str,
  options: &DeployOptions,
  style: Style,
  events: &DevEvents,
  revision: &mut u64,
) -> Option<String> {
  let input = match kda_pact_packages::plan_input(&files.root, &files.manifest, network) {
    Ok(i) => i,
    Err(e) => {
      eprintln!("pact: {e}");
      events.failed(None, None, None, e);
      return None;
    },
  };
  match kda_pact_project::deploy(files, network, options, &crate::deploy::secrets(), input) {
    Ok(report) => {
      print_changes(&report, style);
      *revision += 1;
      let modules: Vec<String> = report
        .outcomes
        .iter()
        .filter(|o| o.status != kda_pact_project::Status::Skipped)
        .map(|o| o.step.clone())
        .collect();
      events.deployed(*revision, modules);
      report.namespace
    },
    Err(e) => {
      eprintln!("pact: {e}");
      events.failed(None, None, None, e.to_string());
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
/// What `.pact/dev.json` says of the running network.
struct Dev<'a> {
  url: &'a str,
  graphql: Option<&'a str>,
  config: &'a NodeConfig,
  accounts: &'a [kda_pact_project::DevAccount],
}

fn write_dev_json(root: &std::path::Path, dev: &Dev<'_>, namespace: Option<&str>) -> Result<(), String> {
  let dir = root.join(".pact");
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  let mut value = json!({
    "endpoint": dev.url,
    "network-id": dev.config.network_id,
    "chains": dev.config.graph.chains().map(|c| c.0).collect::<Vec<_>>(),
    "namespace": namespace,
    "accounts": dev.accounts.iter().map(|a| json!({
      "name": a.name,
      "account": a.account,
      "public": a.public,
      "secret": a.secret,
    })).collect::<Vec<_>>(),
  });
  if let Some(g) = dev.graphql {
    value["graphql"] = json!(g);
  }
  let path = dir.join("dev.json");
  std::fs::write(&path, format!("{value:#}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

/// Removes an index of an earlier run, which indexed another network:
/// the local network starts from genesis at every start.
fn fresh(database: &std::path::Path) -> Result<(), String> {
  for suffix in ["", "-wal", "-shm"] {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    match std::fs::remove_file(&name) {
      Ok(()) => {},
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
      Err(e) => return Err(format!("{}: {e}", std::path::Path::new(&name).display())),
    }
  }
  Ok(())
}

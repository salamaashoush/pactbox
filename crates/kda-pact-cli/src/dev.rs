//! `pact dev`: the project's local network started in process as `pact
//! server --chains` starts it, the project deployed to it with the same
//! engine `pact deploy` uses, its endpoint and development accounts
//! printed and written to `.pact/dev.json`, generated TypeScript synced
//! after each deploy, and a redeploy whenever a project file changes.

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use clap::Args;
use kda_pact_network::{Miner, MiningPolicy};
use kda_pact_project::{
  DeployOptions, Genesis, Mining, NetworkKind, ProjectFiles, Report, dev_accounts, find_root, stamps,
};
use kda_pact_server::{AccessLog, DevEvents, MiningMode, NodeConfig, NodeIndex, spawn_dev_node};
use serde_json::json;

use crate::codegen::{SyncOptions, sync_project};
use crate::deploy::{network, print};
use crate::style::Style;

/// How often project files are checked for changes.
const WATCH: Duration = Duration::from_millis(300);

/// How many watch ticks between `--parent-pid` liveness checks (~900 ms).
const PARENT_CHECK_TICKS: u32 = 3;

#[derive(Args)]
pub(crate) struct DevArgs {
  /// The local network in pact.toml; needed when it has more than one.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Override the manifest's local TCP port (0 picks an ephemeral port).
  #[arg(long, value_name = "PORT")]
  port: Option<u16>,

  /// Enable the built-in GraphQL (`/graphql`) and REST (`/stats`, `/txs`)
  /// indexer even if `pact.toml` does not set `indexer = true`.
  #[arg(long, conflicts_with = "no_indexer")]
  indexer: bool,

  /// Disable the indexer even if `pact.toml` sets `indexer = true`.
  #[arg(long, conflicts_with = "indexer")]
  no_indexer: bool,

  /// Stream live request logs to stdout while watching (also written to
  /// `.pact/devnet.log`).
  #[arg(long)]
  logs: bool,

  /// Exit when this process id is no longer alive (used by bundler plugins).
  #[arg(long, value_name = "PID")]
  parent_pid: Option<u32>,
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
  let pact_dir = root.join(".pact");
  std::fs::create_dir_all(&pact_dir).map_err(|e| format!("{}: {e}", pact_dir.display()))?;
  check_existing_lock(&pact_dir.join("dev.lock"), &root)?;

  // Taken before the files are read, so that an edit made while the
  // network starts and the first deploy runs is deployed after it.
  let seen = stamps(&root);
  let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
  let name = network(&files.manifest, args.network.as_deref(), true)?;
  let net = files.manifest.networks[&name].clone();
  let NetworkKind::Local(local) = &net.kind else {
    return Err(format!("network `{name}` is not a local network"));
  };
  let config = build_node_config(&root, local, args)?;
  let log_path = pact_dir.join("devnet.log");
  let _ = std::fs::remove_file(&log_path);
  let log = if args.logs {
    AccessLog::pretty_tee(&log_path, style.colors_stdout()).map_err(|e| format!("{}: {e}", log_path.display()))?
  } else {
    AccessLog::pretty_file(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?
  };
  if let Some(index) = &config.indexer {
    remove_sqlite(&index.database)?;
  }
  let (addr, events) = spawn_dev_node(&config, log).map_err(|e| e.to_string())?;
  let url = format!("http://{addr}");
  let _lock = DevLock::create(pact_dir.join("dev.lock"), addr, &url, &root)?;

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
  let dev = Dev {
    url: &url,
    graphql: graphql.as_deref(),
    config: &config,
    accounts: &accounts,
  };
  let mut revision: u64 = 0;
  let namespace = deploy_and_sync(&files, &name, &options, &dev, style, &events, &mut revision)?;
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
    parent_pid: args.parent_pid,
  };
  watcher.run()
}

fn build_node_config(
  root: &Path,
  local: &kda_pact_project::LocalNetwork,
  args: &DevArgs,
) -> Result<NodeConfig, String> {
  let genesis = local.genesis == Genesis::Development;
  let prelude = if genesis && local.prelude {
    kda_pact_network::prelude()
  } else {
    Vec::new()
  };
  let mut packages = prelude.clone();
  if !local.packages.is_empty() {
    let resolution =
      kda_pact_packages::locked(root)?.ok_or("[networks.local] packages need pact.lock; run `pact update`")?;
    packages.extend(kda_pact_packages::local_packages(
      &resolution,
      &local.packages,
      &prelude,
    )?);
  }
  let use_indexer = if args.indexer {
    true
  } else if args.no_indexer {
    false
  } else {
    local.indexer
  };
  Ok(NodeConfig {
    port: args.port.unwrap_or(local.port),
    graph: local.chains.clone(),
    network_id: "development".to_owned(),
    genesis,
    mining: match local.mining {
      Mining::OnDemand => MiningMode::OnDemand(MiningPolicy::devnet()),
      Mining::Manual => MiningMode::Manual,
    },
    miner: Miner::none(),
    packages,
    indexer: use_indexer.then(|| NodeIndex {
      database: root.join(".pact").join("index.sqlite"),
      rest: true,
    }),
    header_stream: true,
    persist_dir: None,
  })
}

struct Watcher<'a> {
  root: &'a Path,
  network: &'a str,
  options: &'a DeployOptions,
  style: Style,
  dev: &'a Dev<'a>,
  events: &'a DevEvents,
  seen: std::collections::BTreeMap<String, std::time::SystemTime>,
  namespace: Option<String>,
  revision: u64,
  parent_pid: Option<u32>,
}

impl Watcher<'_> {
  fn run(&mut self) -> Result<(), String> {
    let mut ticks: u32 = 0;
    loop {
      std::thread::sleep(WATCH);
      if let Some(pid) = self.parent_pid {
        ticks = ticks.wrapping_add(1);
        if ticks.is_multiple_of(PARENT_CHECK_TICKS) && !process_alive(pid) {
          return Ok(());
        }
      }
      let now = stamps(self.root);
      if now == self.seen {
        continue;
      }
      self.seen = now;
      match ProjectFiles::load(self.root) {
        Ok(files) => {
          let deployed = deploy_and_sync(
            &files,
            self.network,
            self.options,
            self.dev,
            self.style,
            self.events,
            &mut self.revision,
          )?;
          if deployed.is_some() {
            self.namespace = deployed;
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

/// Deploys, updates `.pact/dev.json`, syncs generated code when applicable,
/// and announces `deployed` on the event stream (or `failed` on error).
fn deploy_and_sync(
  files: &ProjectFiles,
  network: &str,
  options: &DeployOptions,
  dev: &Dev<'_>,
  style: Style,
  events: &DevEvents,
  revision: &mut u64,
) -> Result<Option<String>, String> {
  let input = match kda_pact_packages::plan_input(&files.root, &files.manifest, network) {
    Ok(i) => i,
    Err(e) => {
      eprintln!("pact: {e}");
      events.failed(None, None, None, e);
      return Ok(None);
    },
  };
  match kda_pact_project::deploy(files, network, options, &crate::deploy::secrets(), input) {
    Ok(report) => {
      print_changes(&report, style);
      write_dev_json(&files.root, dev, report.namespace.as_deref())?;
      if should_codegen(files)
        && let Err(e) = sync_project(
          files,
          &SyncOptions {
            out_override: None,
            declared_only: false,
            runtime: None,
            check: false,
            verbose: false,
          },
        )
      {
        eprintln!("pact: codegen: {e}");
        events.failed(None, None, None, format!("codegen: {e}"));
        return Ok(report.namespace);
      }
      *revision += 1;
      let modules: Vec<String> = report
        .outcomes
        .iter()
        .filter(|o| o.status != kda_pact_project::Status::Skipped)
        .map(|o| o.step.clone())
        .collect();
      events.deployed(*revision, modules);
      Ok(report.namespace)
    },
    Err(e) => {
      eprintln!("pact: {e}");
      events.failed(None, None, None, e.to_string());
      Ok(None)
    },
  }
}

/// Runs codegen in `pact dev` when the project is a JS project, explicitly
/// configures `[codegen]` in `pact.toml`, or already has the generated output
/// directory on disk.
fn should_codegen(files: &ProjectFiles) -> bool {
  if files.root.join("package.json").is_file() || files.root.join(&files.manifest.codegen.out).exists() {
    return true;
  }
  std::fs::read_to_string(files.root.join(kda_pact_project::MANIFEST)).is_ok_and(|text| text.contains("[codegen]"))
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

/// What `.pact/dev.json` says of the running network.
struct Dev<'a> {
  url: &'a str,
  graphql: Option<&'a str>,
  config: &'a NodeConfig,
  accounts: &'a [kda_pact_project::DevAccount],
}

fn write_dev_json(root: &Path, dev: &Dev<'_>, namespace: Option<&str>) -> Result<(), String> {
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

/// Lock file at `.pact/dev.lock` removed automatically when `pact dev` exits.
struct DevLock {
  path: PathBuf,
}

impl DevLock {
  fn create(path: PathBuf, addr: SocketAddr, endpoint: &str, root: &Path) -> Result<Self, String> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let payload = json!({
      "pid": std::process::id(),
      "port": addr.port(),
      "endpoint": endpoint,
      "root": canonical_root.to_string_lossy(),
    });
    std::fs::write(&path, format!("{payload:#}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Self { path })
  }
}

impl Drop for DevLock {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.path);
  }
}

fn check_existing_lock(lock_path: &Path, root: &Path) -> Result<(), String> {
  let Ok(raw) = std::fs::read_to_string(lock_path) else {
    return Ok(());
  };
  let parsed: Option<serde_json::Value> = serde_json::from_str(&raw).ok();
  let pid = parsed
    .as_ref()
    .and_then(|v| v.get("pid"))
    .and_then(serde_json::Value::as_u64)
    .and_then(|n| u32::try_from(n).ok());
  let port = parsed
    .as_ref()
    .and_then(|v| v.get("port"))
    .and_then(serde_json::Value::as_u64)
    .and_then(|n| u16::try_from(n).ok());
  let lock_root = parsed
    .as_ref()
    .and_then(|v| v.get("root"))
    .and_then(serde_json::Value::as_str);
  let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
  let same_root = lock_root.is_none_or(|r| Path::new(r) == canonical_root);

  if same_root
    && let (Some(pid), Some(port)) = (pid, port)
    && process_alive(pid)
    && health_check_ok(port)
  {
    return Err(format!(
      "pact dev is already running for this project (pid {pid}, http://127.0.0.1:{port}); stop it or attach to it"
    ));
  }
  let _ = std::fs::remove_file(lock_path);
  Ok(())
}

pub(crate) fn health_check_ok(port: u16) -> bool {
  let addr = SocketAddr::from(([127, 0, 0, 1], port));
  let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
    return false;
  };
  let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
  let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
  let req = format!("GET /health-check HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
  if stream.write_all(req.as_bytes()).is_err() {
    return false;
  }
  let mut buf = [0u8; 32];
  let Ok(n) = stream.read(&mut buf) else {
    return false;
  };
  std::str::from_utf8(&buf[..n]).is_ok_and(|s| s.starts_with("HTTP/1.1 200") || s.starts_with("HTTP/1.0 200"))
}

pub(crate) fn process_alive(pid: u32) -> bool {
  #[cfg(target_os = "linux")]
  {
    if Path::new(&format!("/proc/{pid}")).exists() {
      return true;
    }
  }
  #[cfg(unix)]
  {
    Command::new("kill")
      .args(["-0", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .is_ok_and(|s| s.success())
  }
  #[cfg(windows)]
  {
    Command::new("tasklist")
      .args(["/FI", &format!("PID eq {pid}")])
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .output()
      .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
  }
}

/// Removes an index of an earlier run, which indexed another network:
/// the local network starts from genesis at every start.
pub(crate) fn remove_sqlite(database: &Path) -> Result<(), String> {
  for suffix in ["", "-wal", "-shm"] {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    match std::fs::remove_file(&name) {
      Ok(()) => {},
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
      Err(e) => return Err(format!("{}: {e}", Path::new(&name).display())),
    }
  }
  Ok(())
}

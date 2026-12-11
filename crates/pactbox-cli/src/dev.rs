//! `pact dev`: the project's local network started in process as `pact
//! server --chains` starts it, the project deployed to it with the same
//! engine `pact deploy` uses, its endpoint and development accounts
//! printed and written to `.pact/dev.json`, generated TypeScript synced
//! after each deploy, and a redeploy whenever a project file changes.

use std::fs::OpenOptions;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
#[cfg(not(target_os = "linux"))]
use std::process::{Command, Stdio};
use std::time::Duration;

use clap::Args;
use pactbox_network::{Miner, MiningPolicy};
use pactbox_project::{
  DeployOptions, Genesis, LoadError, LocalNetwork, Mining, NetworkKind, Outcome, ProjectFiles, Report, Status,
  dev_accounts, find_root, stamps,
};
use pactbox_server::{AccessLog, DevEvents, MiningMode, NodeConfig, NodeHandle, NodeIndex, spawn_dev_node};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::codegen::{SyncOptions, sync_project};
use crate::deploy::{network, print};
use crate::style::Style;
use crate::ui;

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
  /// indexer (enabled by default; overrides `indexer = false` in `pact.toml`).
  #[arg(long, conflicts_with = "no_indexer")]
  indexer: bool,

  /// Disable the built-in GraphQL (`/graphql`) and REST (`/stats`, `/txs`)
  /// indexer (enabled by default).
  #[arg(long, conflicts_with = "indexer")]
  no_indexer: bool,

  #[command(flatten)]
  display: DevDisplayFlags,

  /// Exit when this process id is no longer alive (used by bundler plugins).
  #[arg(long, value_name = "PID")]
  parent_pid: Option<u32>,
}

#[derive(Args)]
struct DevDisplayFlags {
  /// Stream live request logs to stdout while watching (also written to
  /// `.pact/devnet.log`).
  #[arg(long)]
  logs: bool,

  /// Print full development account keys and secrets in the startup table.
  #[arg(long)]
  show_secrets: bool,
}

/// Shared overrides when translating a manifest `[networks.<name>]` local block
/// into a [`NodeConfig`] for `pact dev` or `pact devnet start --network`.
pub(crate) struct LocalNodeOverrides {
  pub(crate) port: Option<u16>,
  pub(crate) indexer: Option<bool>,
  pub(crate) no_prelude: bool,
  pub(crate) index_db: PathBuf,
  pub(crate) persist_dir: Option<PathBuf>,
}

/// Builds a [`NodeConfig`] from a `pact.toml` `[networks.<name>]` local entry
/// with optional CLI overrides (shared by `pact dev` and `pact devnet`).
pub(crate) fn build_local_node_config(
  root: &Path,
  local: &LocalNetwork,
  overrides: &LocalNodeOverrides,
) -> Result<(NodeConfig, bool), String> {
  let genesis = local.genesis == Genesis::Development;
  let prelude_on = genesis && local.prelude && !overrides.no_prelude;
  let prelude = if prelude_on {
    pactbox_network::prelude()
  } else {
    Vec::new()
  };
  let mut packages = prelude.clone();
  if !local.packages.is_empty() {
    let resolution =
      pactbox_packages::locked(root)?.ok_or("[networks.local] packages need pact.lock; run `pact update`")?;
    packages.extend(pactbox_packages::local_packages(
      &resolution,
      &local.packages,
      &prelude,
    )?);
  }
  let use_indexer = overrides.indexer.unwrap_or(local.indexer);
  let config = NodeConfig {
    port: overrides.port.unwrap_or(local.port),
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
      database: overrides.index_db.clone(),
      rest: true,
    }),
    header_stream: true,
    persist_dir: overrides.persist_dir.clone(),
    post_quantum: local.post_quantum,
  };
  Ok((config, prelude_on))
}

pub(crate) fn run(args: &DevArgs, style: Style) -> ExitCode {
  match start(args, style) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      ui::print_error(&e);
      ExitCode::FAILURE
    },
  }
}

fn start(args: &DevArgs, style: Style) -> Result<(), String> {
  let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
  let root = find_root(&cwd).ok_or_else(|| format!("no pact.toml in {} or above it", cwd.display()))?;
  let pact_dir = root.join(".pact");
  std::fs::create_dir_all(&pact_dir).map_err(|e| format!("{}: {e}", pact_dir.display()))?;
  let lock_path = pact_dir.join("dev.lock");
  let mut lock = DevLock::acquire(lock_path, &root)?;

  let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
  let mut seen = stamps(&root);
  let name = network(&files.manifest, args.network.as_deref(), true)?;
  let net = files.manifest.networks[&name].clone();
  let NetworkKind::Local(local) = &net.kind else {
    return Err(format!("network `{name}` is not a local network"));
  };
  let indexer_override = if args.indexer {
    Some(true)
  } else if args.no_indexer {
    Some(false)
  } else {
    None
  };
  let (config, _) = build_local_node_config(
    &root,
    local,
    &LocalNodeOverrides {
      port: args.port,
      indexer: indexer_override,
      no_prelude: false,
      index_db: pact_dir.join("index.sqlite"),
      persist_dir: None,
    },
  )?;
  let log_path = pact_dir.join("devnet.log");
  let _ = std::fs::remove_file(&log_path);
  let log = if args.display.logs {
    AccessLog::pretty_tee(&log_path, style.colors_stdout()).map_err(|e| format!("{}: {e}", log_path.display()))?
  } else {
    AccessLog::pretty_file(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?
  };
  if let Some(index) = &config.indexer {
    remove_sqlite(&index.database)?;
  }
  let (node, events) = spawn_dev_node(&config, log).map_err(|e| e.to_string())?;
  let addr = node.addr();
  let url = format!("http://{addr}");
  lock.update(addr, &url, &root, node.instance_id())?;

  let graphql = config.indexer.as_ref().map(|_| format!("{url}/graphql"));
  let project = files
    .manifest
    .project
    .as_ref()
    .map_or("", |p| p.name.as_str())
    .to_owned();
  let accounts = dev_accounts(&project, &net);
  print_startup(
    local.chains.order() as usize,
    &url,
    graphql.as_deref(),
    &accounts,
    args.display.show_secrets,
    style,
  );
  let options = DeployOptions {
    url: Some(url.clone()),
    accept_all_breaking: true,
    ..DeployOptions::default()
  };
  let dev = Dev {
    network: &name,
    url: &url,
    graphql: graphql.as_deref(),
    config: &config,
    accounts: &accounts,
  };
  let mut revision: u64 = 0;
  let namespace = deploy_and_sync(&files, &options, &dev, "Deploy", style, &events, &mut revision)?;
  // Refresh only `.pact/deployments/` stamps written by the deploy itself so
  // user edits saved while `pact dev` started are still picked up immediately.
  sync_deployment_stamps(&mut seen, &root);
  events.mark_ready();
  if style.is_rich_tty() {
    crate::outln!("\n{}", ui::info("Watching for changes — Ctrl-C stops the network"));
  } else {
    crate::outln!("Watching for changes; Ctrl-C stops the network.");
  }
  let mut watcher = Watcher {
    root: &root,
    options: &options,
    style,
    dev: &dev,
    events: &events,
    node: &node,
    seen,
    namespace,
    revision,
    parent_pid: args.parent_pid,
  };
  let run_res = watcher.run();
  drop(lock);
  node.shutdown();
  run_res
}

struct Watcher<'a> {
  root: &'a Path,
  options: &'a DeployOptions,
  style: Style,
  dev: &'a Dev<'a>,
  events: &'a DevEvents,
  node: &'a NodeHandle,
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
      if self.node.is_stopped() {
        return Ok(());
      }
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
            self.options,
            self.dev,
            "Reload",
            self.style,
            self.events,
            &mut self.revision,
          )?;
          if deployed.is_some() {
            self.namespace = deployed;
          }
          // Refresh only `.pact/deployments/` stamps written by the deploy itself.
          sync_deployment_stamps(&mut self.seen, self.root);
        },
        Err(e) => {
          ui::print_error(&e.to_string());
          let (file, line, col) = load_error_location(&e);
          self.events.failed(file, line, col, e.to_string());
        },
      }
    }
  }
}

fn sync_deployment_stamps(seen: &mut std::collections::BTreeMap<String, std::time::SystemTime>, root: &Path) {
  seen.retain(|k, _| !k.starts_with(".pact/deployments/"));
  for (k, v) in stamps(root) {
    if k.starts_with(".pact/deployments/") {
      seen.insert(k, v);
    }
  }
}

/// Deploys, updates `.pact/dev.json`, syncs generated code when applicable,
/// and announces `deployed` on the event stream (or `failed` on error/refusal).
fn deploy_and_sync(
  files: &ProjectFiles,
  options: &DeployOptions,
  dev: &Dev<'_>,
  section: &str,
  style: Style,
  events: &DevEvents,
  revision: &mut u64,
) -> Result<Option<String>, String> {
  let input = match pactbox_packages::plan_input(&files.root, &files.manifest, dev.network) {
    Ok(i) => i,
    Err(e) => {
      ui::print_error(&e);
      let (file, line, col) = parse_error_location(&e);
      events.failed(file, line, col, e);
      return Ok(None);
    },
  };
  match pactbox_project::deploy(files, dev.network, options, &crate::deploy::secrets(), input) {
    Ok(report) => {
      print_changes(&report, section, style);
      write_dev_json(&files.root, dev, report.namespace.as_deref())?;
      if !report.ok() {
        let first_err = report
          .outcomes
          .iter()
          .find(|o| matches!(o.status, Status::Refused | Status::Failed));
        let (file, line, col) = first_err.map_or((None, None, None), outcome_location);
        let msg = first_err.map_or_else(|| "deploy failed".to_owned(), |o| format!("{}: {}", o.step, o.detail));
        events.failed(file, line, col, msg);
        return Ok(report.namespace);
      }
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
        ui::print_error(&format!("codegen: {e}"));
        let (file, line, col) = parse_error_location(&e);
        events.failed(file, line, col, format!("codegen: {e}"));
        return Ok(report.namespace);
      }
      *revision += 1;
      let modules: Vec<String> = report
        .outcomes
        .iter()
        .filter(|o| o.status != Status::Skipped)
        .map(|o| o.step.clone())
        .collect();
      events.deployed(*revision, modules);
      Ok(report.namespace)
    },
    Err(e) => {
      let msg = e.to_string();
      ui::print_error(&msg);
      let (file, line, col) = parse_error_location(&msg);
      events.failed(file, line, col, msg);
      Ok(None)
    },
  }
}

fn is_genesis_sender(name: &str) -> bool {
  name
    .strip_prefix("sender")
    .is_some_and(|rest| rest.len() == 2 && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn print_startup(
  chains: usize,
  url: &str,
  graphql: Option<&str>,
  accounts: &[pactbox_project::DevAccount],
  show_secrets: bool,
  style: Style,
) {
  if !style.is_rich_tty() {
    crate::outln!("Serving {chains} chains of `development` at {url}/chainweb/0.0/development");
    if let Some(g) = graphql {
      crate::outln!("Indexing it; GraphQL at {g}");
    }
    crate::outln!("Explorer at {url}/explorer");
    for a in accounts {
      crate::outln!("  {:<10} {}  secret {}", a.name, a.account, a.secret);
    }
    return;
  }

  let chain_word = if chains == 1 { "chain" } else { "chains" };
  ui::print_header(&format!(
    "PactBox Dev  {}",
    ui::dim(&format!("development · {chains} {chain_word}"))
  ));
  ui::print_kv("Endpoint", &ui::url(&format!("{url}/chainweb/0.0/development")), 9);
  ui::print_kv("Explorer", &ui::url(&format!("{url}/explorer")), 9);
  if let Some(g) = graphql {
    ui::print_kv("GraphQL", &ui::url(g), 9);
  }
  ui::print_kv("Metadata", &ui::path(".pact/dev.json"), 9);

  if accounts.is_empty() {
    return;
  }
  ui::print_section("Accounts");
  if show_secrets {
    let mut table = ui::Table::new(&["Name", "Account", "Secret"]);
    for a in accounts {
      table.row([ui::bold(&a.name), ui::cyan(&a.account), a.secret.clone()]);
    }
    for line in table.render_for_width(usize::MAX) {
      crate::outln!("{line}");
    }
  } else {
    let mut table = ui::Table::new(&["Name", "Account", "Key"]).flex(1);
    let mut genesis: Vec<&str> = Vec::new();
    for a in accounts {
      if is_genesis_sender(&a.name) {
        genesis.push(&a.name);
      } else {
        table.row([
          ui::bold(&a.name),
          ui::cyan(&ui::short_hex(&a.account, 12, 8)),
          ui::dim("hidden (--show-secrets)"),
        ]);
      }
    }
    if let (Some(&first), Some(&last)) = (genesis.first(), genesis.last()) {
      let label = if genesis.len() == 1 {
        first.to_owned()
      } else {
        format!("{first}–{}", last.strip_prefix("sender").unwrap_or(last))
      };
      let count_word = if genesis.len() == 1 { "account" } else { "accounts" };
      table.row([
        ui::bold(&label),
        format!("{} genesis {count_word}", genesis.len()),
        ui::dim(".pact/dev.json (--show-secrets)"),
      ]);
    }
    table.print();
  }
}

/// Runs codegen in `pact dev` when the project is a JS project, explicitly
/// configures `[codegen]` in `pact.toml`, or already has the generated output
/// directory on disk.
fn should_codegen(files: &ProjectFiles) -> bool {
  if files.root.join("package.json").is_file() || files.root.join(&files.manifest.codegen.out).exists() {
    return true;
  }
  std::fs::read_to_string(files.root.join(pactbox_project::MANIFEST)).is_ok_and(|text| text.contains("[codegen]"))
}

/// The report without the steps that were already in place.
fn print_changes(report: &Report, section: &str, style: Style) {
  if style.is_rich_tty() {
    ui::print_section(section);
  }
  let changed = Report {
    namespace: report.namespace.clone(),
    outcomes: report
      .outcomes
      .iter()
      .filter(|o| o.status != Status::Skipped)
      .cloned()
      .collect(),
  };
  print(&changed, style);
}

/// What `.pact/dev.json` says of the running network.
struct Dev<'a> {
  network: &'a str,
  url: &'a str,
  graphql: Option<&'a str>,
  config: &'a NodeConfig,
  accounts: &'a [pactbox_project::DevAccount],
}

/// Atomically writes `text` to `path` via a PID-scoped temporary file + rename.
pub(crate) fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
  let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("tmp");
  let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
  std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
  std::fs::rename(&tmp, path).map_err(|e| {
    let _ = std::fs::remove_file(&tmp);
    format!("{}: {e}", path.display())
  })
}

fn write_dev_json(root: &Path, dev: &Dev<'_>, namespace: Option<&str>) -> Result<(), String> {
  let dir = root.join(".pact");
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  let mut value = json!({
    "endpoint": dev.url,
    "explorer": format!("{}/explorer", dev.url),
    "network-id": dev.config.network_id,
    "chains": dev.config.graph.chains().map(|c| c.0).collect::<Vec<_>>(),
    "namespace": namespace,
    "accounts": dev.accounts.iter().map(|a| json!({
      "name": a.name,
      "account": a.account,
      "public": a.public,
      "secret": a.secret,
      "scheme": a.scheme.name(),
    })).collect::<Vec<_>>(),
  });
  if let Some(g) = dev.graphql {
    value["graphql"] = json!(g);
  }
  write_atomic(&dir.join("dev.json"), &format!("{value:#}\n"))
}

/// Typed contents of `.pact/dev.lock`, shared by `pact dev` and `pact devnet`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct DevLockInfo {
  pub(crate) pid: u32,
  pub(crate) port: u16,
  pub(crate) endpoint: String,
  pub(crate) root: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub(crate) instance_id: Option<String>,
}

impl DevLockInfo {
  pub(crate) fn load(path: &Path) -> Option<Self> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
  }

  pub(crate) fn is_live(&self) -> bool {
    if !process_alive(self.pid) {
      return false;
    }
    if self.port == 0 {
      // Lock acquired before server bound its port — assume starting if PID is alive.
      return true;
    }
    if let Some(id) = &self.instance_id {
      dev_info_instance_id(self.port).as_deref() == Some(id.as_str())
    } else {
      health_check_ok(self.port)
    }
  }
}

/// Lock file at `.pact/dev.lock` acquired atomically and removed on drop.
struct DevLock {
  path: PathBuf,
}

impl DevLock {
  fn acquire(path: PathBuf, root: &Path) -> Result<Self, String> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    for attempt in 0..2 {
      match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut f) => {
          let initial = DevLockInfo {
            pid: std::process::id(),
            port: 0,
            endpoint: String::new(),
            root: canonical_root.to_string_lossy().into_owned(),
            instance_id: None,
          };
          let text = serde_json::to_string_pretty(&initial).map_err(|e| e.to_string())?;
          f.write_all(format!("{text}\n").as_bytes())
            .map_err(|e| format!("{}: {e}", path.display()))?;
          return Ok(Self { path });
        },
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt == 0 => {
          if let Some(existing) = DevLockInfo::load(&path) {
            let same_root = Path::new(&existing.root) == canonical_root;
            if same_root && existing.is_live() {
              return Err(format!(
                "pact dev is already running for this project (pid {}, {}); stop it first",
                existing.pid,
                if existing.endpoint.is_empty() {
                  "starting...".to_owned()
                } else {
                  existing.endpoint
                }
              ));
            }
          }
          let _ = std::fs::remove_file(&path);
        },
        Err(e) => return Err(format!("{}: {e}", path.display())),
      }
    }
    Err(format!("{}: could not acquire dev lock", path.display()))
  }

  fn update(&mut self, addr: SocketAddr, endpoint: &str, root: &Path, instance_id: Option<&str>) -> Result<(), String> {
    let canonical_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let info = DevLockInfo {
      pid: std::process::id(),
      port: addr.port(),
      endpoint: endpoint.to_owned(),
      root: canonical_root.to_string_lossy().into_owned(),
      instance_id: instance_id.map(ToOwned::to_owned),
    };
    let text = serde_json::to_string_pretty(&info).map_err(|e| e.to_string())?;
    write_atomic(&self.path, &format!("{text}\n"))
  }
}

impl Drop for DevLock {
  fn drop(&mut self) {
    let _ = std::fs::remove_file(&self.path);
  }
}

/// Shared HTTP client with bounded timeouts for local CLI probes and devnet control.
pub(crate) fn http_agent(timeout: Duration) -> ureq::Agent {
  ureq::Agent::config_builder()
    .timeout_global(Some(timeout))
    .http_status_as_error(false)
    .build()
    .into()
}

pub(crate) fn health_check_ok(port: u16) -> bool {
  let agent = http_agent(Duration::from_millis(500));
  agent
    .get(&format!("http://127.0.0.1:{port}/health-check"))
    .call()
    .is_ok_and(|r| r.status().as_u16() == 200)
}

/// Queries `GET /dev/info` on `127.0.0.1:<port>` and returns its `instanceId`
/// token, preventing PID-reuse kill hazards when stopping stale instances.
pub(crate) fn dev_info_instance_id(port: u16) -> Option<String> {
  let agent = http_agent(Duration::from_millis(500));
  let mut resp = agent.get(&format!("http://127.0.0.1:{port}/dev/info")).call().ok()?;
  if resp.status().as_u16() != 200 {
    return None;
  }
  let text = resp.body_mut().read_to_string().ok()?;
  let v: serde_json::Value = serde_json::from_str(&text).ok()?;
  v.get("instanceId")
    .and_then(serde_json::Value::as_str)
    .map(ToOwned::to_owned)
}

pub(crate) fn process_alive(pid: u32) -> bool {
  #[cfg(target_os = "linux")]
  {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
      // Field 3 (after the final ')') is the single-character process state;
      // treat zombie ('Z') and dead ('X') processes as not alive.
      if let Some(after) = stat.rsplit_once(')').map(|(_, r)| r.trim_start())
        && let Some(state) = after.chars().next()
      {
        return !matches!(state, 'Z' | 'X');
      }
      return true;
    }
    false
  }
  #[cfg(all(unix, not(target_os = "linux")))]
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
    let needle = format!(",\"{pid}\",");
    Command::new("tasklist")
      .args(["/FO", "CSV", "/NH", "/FI", &format!("PID eq {pid}")])
      .stdin(Stdio::null())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .output()
      .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&needle))
  }
}

/// Removes an index of an earlier run, which indexed another network:
/// the local network starts from genesis at every start.
pub(crate) fn remove_sqlite(database: &Path) -> Result<(), String> {
  for suffix in ["", "-wal", "-shm"] {
    let mut name = database.as_os_str().to_owned();
    name.push(suffix);
    let path = PathBuf::from(name);
    if path.exists() {
      std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
  }
  Ok(())
}

fn load_error_location(err: &LoadError) -> (Option<String>, Option<u64>, Option<u64>) {
  match err {
    LoadError::Manifest(errors) => errors.0.first().map_or((None, None, None), |e| {
      (
        Some(e.file.clone()),
        u64::try_from(e.line).ok(),
        u64::try_from(e.column).ok(),
      )
    }),
    LoadError::Io { path, .. } | LoadError::Data { path, .. } | LoadError::NoProject(path) => {
      (Some(path.display().to_string()), None, None)
    },
    LoadError::NotFound(_) => (None, None, None),
  }
}

fn outcome_location(outcome: &Outcome) -> (Option<String>, Option<u64>, Option<u64>) {
  let (file, line, col) = parse_error_location(&outcome.detail);
  let file = file
    .filter(|f| !f.is_empty() && f != "<interactive>")
    .or_else(|| looks_like_file(&outcome.step).then(|| outcome.step.clone()));
  (file, line, col)
}

fn looks_like_file(s: &str) -> bool {
  Path::new(s).extension().is_some_and(|ext| {
    ext.eq_ignore_ascii_case("pact")
      || ext.eq_ignore_ascii_case("repl")
      || ext.eq_ignore_ascii_case("toml")
      || ext.eq_ignore_ascii_case("yaml")
      || ext.eq_ignore_ascii_case("yml")
  })
}

/// Extracts `(file, line, column)` (1-based) from formatted Pact diagnostics:
/// - `<path>:<line>:<col>: ...` (1-based: manifest, parse, codegen errors)
/// - `<path>:<sl>:<sc>-<el>:<ec>: ...` (0-based `Span` from lowering/binding)
/// - `<path> ...` when the leading token is a project file name
fn parse_error_location(text: &str) -> (Option<String>, Option<u64>, Option<u64>) {
  let Some(first_line) = text.lines().find(|l| !l.trim().is_empty()) else {
    return (None, None, None);
  };
  let mut line = first_line.trim();
  loop {
    let stripped = line
      .strip_prefix("pact: ")
      .or_else(|| line.strip_prefix("codegen: "))
      .or_else(|| line.strip_prefix("does not bind: "))
      .or_else(|| line.strip_prefix("preflight: "))
      .or_else(|| line.strip_prefix("error: "));
    match stripped {
      Some(rest) => line = rest.trim_start(),
      None => break,
    }
  }
  for (colon, _) in line.match_indices(':') {
    let path = &line[..colon];
    if path.is_empty() || path.contains("://") {
      continue;
    }
    let after = &line[colon + 1..];
    let Some((l, rest)) = take_u64(after) else {
      continue;
    };
    let Some(rest) = rest.strip_prefix(':') else {
      continue;
    };
    let Some((c, tail)) = take_u64(rest) else {
      continue;
    };
    // `Span` format (`file:sl:sc-el:ec:`) is 0-based; convert to 1-based.
    if let Some(span_rest) = tail.strip_prefix('-')
      && let Some((_, after_end_line)) = take_u64(span_rest)
      && let Some(after_colon) = after_end_line.strip_prefix(':')
      && let Some((_, end_tail)) = take_u64(after_colon)
      && (end_tail.is_empty() || end_tail.starts_with(':'))
    {
      return (
        Some(path.to_owned()),
        Some(l.saturating_add(1)),
        Some(c.saturating_add(1)),
      );
    }
    if tail.is_empty() || tail.starts_with(':') {
      return (Some(path.to_owned()), Some(l), Some(c));
    }
  }
  if let Some(first_tok) = line.split_whitespace().next() {
    let candidate = first_tok.trim_end_matches(':');
    if looks_like_file(candidate) {
      return (Some(candidate.to_owned()), None, None);
    }
  }
  (None, None, None)
}

fn take_u64(s: &str) -> Option<(u64, &str)> {
  let digits = s.bytes().take_while(u8::is_ascii_digit).count();
  if digits == 0 {
    return None;
  }
  let n = s[..digits].parse::<u64>().ok()?;
  Some((n, &s[digits..]))
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;

  use pactbox_chainweb_version::ChainId;
  use pactbox_project::{LoadError, ManifestError, ManifestErrors, Outcome, Status};

  use super::{load_error_location, outcome_location, parse_error_location};

  #[test]
  fn parse_location_handles_one_based_and_zero_based_spans() {
    assert_eq!(
      parse_error_location("pact/todos.pact:12:5: unexpected token"),
      (Some("pact/todos.pact".to_owned()), Some(12), Some(5))
    );
    assert_eq!(
      parse_error_location("does not bind: pact/todos.pact:10:2-10:9: Cannot resolve x"),
      (Some("pact/todos.pact".to_owned()), Some(11), Some(3))
    );
    assert_eq!(
      parse_error_location("/abs/path/pact.toml:4:1: networks.local: invalid port"),
      (Some("/abs/path/pact.toml".to_owned()), Some(4), Some(1))
    );
    assert_eq!(
      parse_error_location("pact/empty.pact defines no module or interface"),
      (Some("pact/empty.pact".to_owned()), None, None)
    );
    assert_eq!(
      parse_error_location("http://127.0.0.1:8080: connection refused"),
      (None, None, None)
    );
  }

  #[test]
  fn outcome_location_falls_back_from_interactive_to_step_file() {
    let outcome = Outcome {
      step: "pact/todos.pact".to_owned(),
      chain: ChainId(0),
      status: Status::Refused,
      action: "install",
      detail: "preflight: <interactive>:4:2: type mismatch".to_owned(),
      gas: None,
      request_key: None,
    };
    assert_eq!(
      outcome_location(&outcome),
      (Some("pact/todos.pact".to_owned()), Some(4), Some(2))
    );

    let breaking = Outcome {
      step: "pact/todos.pact".to_owned(),
      chain: ChainId(0),
      status: Status::Refused,
      action: "skip",
      detail: "upgrading todos.todos would break its callers".to_owned(),
      gas: None,
      request_key: None,
    };
    assert_eq!(
      outcome_location(&breaking),
      (Some("pact/todos.pact".to_owned()), None, None)
    );
  }

  #[test]
  fn load_error_location_extracts_manifest_and_path_errors() {
    let err = LoadError::Manifest(ManifestErrors(vec![ManifestError {
      file: "pact.toml".to_owned(),
      line: 7,
      column: 3,
      key: "project.name".to_owned(),
      message: "expected string".to_owned(),
    }]));
    assert_eq!(
      load_error_location(&err),
      (Some("pact.toml".to_owned()), Some(7), Some(3))
    );

    let data_err = LoadError::Data {
      path: PathBuf::from("deploy/seed.yaml"),
      message: "invalid yaml".to_owned(),
    };
    assert_eq!(
      load_error_location(&data_err),
      (Some("deploy/seed.yaml".to_owned()), None, None)
    );
  }
}

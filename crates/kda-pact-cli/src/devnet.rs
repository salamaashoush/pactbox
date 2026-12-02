//! `pact devnet`: standalone and project-aware Chainweb development network
//! lifecycle and control commands (`start`, `stop`, `restart`, `status`,
//! `logs`, `reset`, `mine`, `snapshot`, `revert`, `time`).

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use kda_pact_network::{ChainGraph, Miner, MiningPolicy};
use kda_pact_project::{Genesis, Mining, NetworkKind, ProjectFiles, find_root};
use kda_pact_server::{AccessLog, MiningMode, NodeConfig, NodeIndex, serve_dev_node_blocking};
use serde_json::{Value, json};

use crate::deploy::network as select_manifest_network;
use crate::dev::{health_check_ok, process_alive, remove_sqlite};
use crate::style::Style;
use crate::{parse_graph, parse_mining};

/// Default instance name when `--name` is omitted.
const DEFAULT_INSTANCE: &str = "default";

/// Default service port for `pact devnet start`.
const DEFAULT_PORT: u16 = 1848;

/// Maximum time `--detach` waits for the background devnet to pass `/health-check`.
const START_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum time `stop` waits for a devnet process to exit after SIGTERM.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Subcommand)]
pub(crate) enum DevnetCommand {
  /// Start a local Chainweb devnet (20 chains, genesis, prelude, and GraphQL
  /// indexer enabled by default).
  Start(StartArgs),
  /// Stop a running devnet.
  Stop(StopArgs),
  /// Restart a running detached devnet with its saved settings.
  Restart(InstanceArg),
  /// Show running devnet instances, endpoints, live heights, and indexer info.
  Status(StatusArgs),
  /// Print or follow a devnet's logs.
  Logs(LogsArgs),
  /// Stop (if running) and wipe persisted chain state, index, and logs.
  Reset(ResetArgs),
  /// Mine block rounds on demand via `POST /make-blocks`.
  Mine(MineArgs),
  /// Take an in-memory state snapshot via `POST /dev/snapshot`.
  Snapshot(TargetArgs),
  /// Revert the devnet to a previous snapshot via `POST /dev/revert`.
  Revert(RevertArgs),
  /// Advance or set the devnet's block clock via `POST /dev/time`.
  Time(TimeArgs),
}

#[derive(Args, Clone)]
pub(crate) struct InstanceArg {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,
}

#[derive(Args)]
#[expect(clippy::struct_excessive_bools, reason = "CLI flags for `pact devnet start`")]
pub(crate) struct StartArgs {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Load base local network settings from `[networks.<NAME>]` in `pact.toml`.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Chain count (1, 2, 3, 10 or 20) or graph name (singleton, pair, triangle,
  /// petersen, twenty). Defaults to 20 chains (or the manifest's `chains`).
  #[arg(long, value_name = "N|GRAPH", value_parser = parse_graph)]
  chains: Option<ChainGraph>,

  /// Network id carried in URLs and commands (defaults to `development`).
  #[arg(long, value_name = "ID")]
  network_id: Option<String>,

  /// TCP port on 127.0.0.1 (defaults to 1848, or 0 for an ephemeral port).
  #[arg(long, value_name = "PORT")]
  port: Option<u16>,

  /// Mining mode: `on-demand` (default) or `manual`.
  #[arg(long, value_name = "MODE", value_parser = parse_mining)]
  mining: Option<MiningMode>,

  /// Disable the built-in GraphQL (`/graphql`) and REST (`/stats`, `/txs`) indexer.
  #[arg(long)]
  no_indexer: bool,

  /// Skip installing mainnet prelude modules (`util`, `kip`) after genesis.
  #[arg(long)]
  no_prelude: bool,

  /// Persist each chain's Pact SQLite database and indexer across restarts.
  #[arg(long)]
  persist: bool,

  /// Wipe any previously persisted state before starting.
  #[arg(long)]
  fresh: bool,

  /// Run in the background and return once healthy.
  #[arg(short, long)]
  detach: bool,

  /// Suppress per-request log lines on stdout (still written to `devnet.log`).
  #[arg(short, long)]
  quiet: bool,

  /// Internal flag used when spawning a detached background daemon.
  #[arg(long, hide = true)]
  daemon: bool,
}

#[derive(Args)]
pub(crate) struct StopArgs {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Stop every running devnet instance.
  #[arg(long)]
  all: bool,
}

#[derive(Args)]
pub(crate) struct StatusArgs {
  /// Show only this devnet instance.
  #[arg(long, value_name = "INSTANCE")]
  name: Option<String>,

  /// Output machine-readable JSON.
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct LogsArgs {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Number of trailing lines to print.
  #[arg(short = 'n', long, default_value_t = 50)]
  lines: usize,

  /// Follow appended log output until interrupted.
  #[arg(short, long)]
  follow: bool,
}

#[derive(Args)]
pub(crate) struct ResetArgs {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Start a fresh detached devnet after wiping state.
  #[arg(long)]
  start: bool,
}

#[derive(Args)]
pub(crate) struct TargetArgs {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,

  /// Explicit devnet base URL (e.g. `http://127.0.0.1:1848`).
  #[arg(long, value_name = "URL")]
  url: Option<String>,
}

#[derive(Args)]
pub(crate) struct MineArgs {
  /// Number of block rounds to mine (defaults to 1).
  #[arg(default_value_t = 1)]
  count: u64,

  /// Mine only on this chain id (defaults to all chains).
  #[arg(long, value_name = "CHAIN")]
  chain: Option<u32>,

  #[command(flatten)]
  target: TargetArgs,
}

#[derive(Args)]
pub(crate) struct RevertArgs {
  /// Snapshot id returned by `pact devnet snapshot`.
  id: u64,

  #[command(flatten)]
  target: TargetArgs,
}

#[derive(Args)]
pub(crate) struct TimeArgs {
  /// Advance the block clock by this many seconds.
  #[arg(
    long,
    value_name = "SECONDS",
    conflicts_with = "set",
    required_unless_present = "set"
  )]
  advance: Option<u64>,

  /// Set the block clock to this Unix timestamp in microseconds.
  #[arg(
    long,
    value_name = "MICROS",
    conflicts_with = "advance",
    required_unless_present = "advance"
  )]
  set: Option<i64>,

  #[command(flatten)]
  target: TargetArgs,
}

pub(crate) fn run(command: &DevnetCommand, style: Style) -> ExitCode {
  let outcome = match command {
    DevnetCommand::Start(args) => start(args, style),
    DevnetCommand::Stop(args) => stop(args, style),
    DevnetCommand::Restart(args) => restart(args, style),
    DevnetCommand::Status(args) => status(args, style),
    DevnetCommand::Logs(args) => logs(args),
    DevnetCommand::Reset(args) => reset(args, style),
    DevnetCommand::Mine(args) => mine(args, style),
    DevnetCommand::Snapshot(args) => snapshot(args, style),
    DevnetCommand::Revert(args) => revert(args, style),
    DevnetCommand::Time(args) => time_control(args, style),
  };
  match outcome {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("pact devnet: {e}");
      ExitCode::FAILURE
    },
  }
}

/// Root directory for devnet instances (`$PACT_HOME/devnet` or `~/.pact/devnet`).
fn devnet_root() -> Result<PathBuf, String> {
  if let Some(home) = std::env::var_os("PACT_HOME").filter(|v| !v.is_empty()) {
    return Ok(PathBuf::from(home).join("devnet"));
  }
  if let Some(home) = dirs::home_dir() {
    return Ok(home.join(".pact").join("devnet"));
  }
  dirs::config_dir()
    .map(|d| d.join("pact").join("devnet"))
    .ok_or_else(|| "cannot determine home directory; set PACT_HOME".to_owned())
}

fn validate_instance_name(name: &str) -> Result<(), String> {
  if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
    return Err(format!(
      "invalid devnet name `{name}`: use ASCII letters, digits, `-` or `_`"
    ));
  }
  Ok(())
}

fn instance_dir(name: &str) -> Result<PathBuf, String> {
  validate_instance_name(name)?;
  Ok(devnet_root()?.join(name))
}

#[derive(Clone, Debug)]
struct DevnetState {
  name: String,
  pid: u32,
  port: u16,
  endpoint: String,
  graphql: Option<String>,
  network_id: String,
  chains: u32,
  mining: String,
  persist: bool,
  prelude: bool,
  indexer: bool,
  started_at: u64,
  log_path: PathBuf,
  project_root: Option<PathBuf>,
  manifest_network: Option<String>,
}

impl DevnetState {
  fn to_json(&self) -> Value {
    let mut obj = json!({
      "name": self.name,
      "pid": self.pid,
      "port": self.port,
      "endpoint": self.endpoint,
      "network_id": self.network_id,
      "chains": self.chains,
      "mining": self.mining,
      "persist": self.persist,
      "prelude": self.prelude,
      "indexer": self.indexer,
      "started_at": self.started_at,
      "log_path": self.log_path.to_string_lossy(),
    });
    if let Some(g) = &self.graphql {
      obj["graphql"] = json!(g);
    }
    if let Some(r) = &self.project_root {
      obj["project_root"] = json!(r.to_string_lossy());
    }
    if let Some(n) = &self.manifest_network {
      obj["manifest_network"] = json!(n);
    }
    obj
  }

  fn load(dir: &Path) -> Option<Self> {
    let raw = std::fs::read_to_string(dir.join("state.json")).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let pid = u32::try_from(v.get("pid")?.as_u64()?).ok()?;
    let port = u16::try_from(v.get("port")?.as_u64()?).ok()?;
    let chains = u32::try_from(v.get("chains").and_then(Value::as_u64).unwrap_or(20)).ok()?;
    Some(Self {
      name: v
        .get("name")
        .and_then(Value::as_str)
        .map_or_else(|| DEFAULT_INSTANCE.to_owned(), ToOwned::to_owned),
      pid,
      port,
      endpoint: v
        .get("endpoint")
        .and_then(Value::as_str)
        .map_or_else(|| format!("http://127.0.0.1:{port}"), ToOwned::to_owned),
      graphql: v.get("graphql").and_then(Value::as_str).map(ToOwned::to_owned),
      network_id: v
        .get("network_id")
        .and_then(Value::as_str)
        .map_or_else(|| "development".to_owned(), ToOwned::to_owned),
      chains,
      mining: v
        .get("mining")
        .and_then(Value::as_str)
        .map_or_else(|| "on-demand".to_owned(), ToOwned::to_owned),
      persist: v.get("persist").and_then(Value::as_bool).unwrap_or(false),
      prelude: v.get("prelude").and_then(Value::as_bool).unwrap_or(true),
      indexer: v.get("indexer").and_then(Value::as_bool).unwrap_or(true),
      started_at: v.get("started_at").and_then(Value::as_u64).unwrap_or(0),
      log_path: v
        .get("log_path")
        .and_then(Value::as_str)
        .map_or_else(|| dir.join("devnet.log"), PathBuf::from),
      project_root: v.get("project_root").and_then(Value::as_str).map(PathBuf::from),
      manifest_network: v.get("manifest_network").and_then(Value::as_str).map(ToOwned::to_owned),
    })
  }

  fn is_running(&self) -> bool {
    process_alive(self.pid) && health_check_ok(self.port)
  }
}

fn write_state(dir: &Path, state: &DevnetState) -> Result<(), String> {
  let path = dir.join("state.json");
  let tmp = dir.join("state.json.tmp");
  let text = format!("{:#}\n", state.to_json());
  std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
  std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
}

struct ResolvedStart {
  config: NodeConfig,
  persist: bool,
  prelude: bool,
  project_root: Option<PathBuf>,
  manifest_network: Option<String>,
}

fn resolve_start(args: &StartArgs, dir: &Path) -> Result<ResolvedStart, String> {
  let mut graph = ChainGraph::twenty();
  let mut port = DEFAULT_PORT;
  let mut network_id = "development".to_owned();
  let mut genesis = true;
  let mut mining = MiningMode::OnDemand(MiningPolicy::devnet());
  let mut prelude = true;
  let mut indexer_on = true;
  let mut packages = Vec::new();
  let mut project_root = None;
  let mut manifest_network = None;

  if let Some(net_arg) = &args.network {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let root = find_root(&cwd)
      .ok_or_else(|| format!("--network `{net_arg}` requires pact.toml in {} or above", cwd.display()))?;
    let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
    let name = select_manifest_network(&files.manifest, Some(net_arg.as_str()), true)?;
    let net = &files.manifest.networks[&name];
    let NetworkKind::Local(local) = &net.kind else {
      return Err(format!("network `{name}` in pact.toml is not a local devnet"));
    };
    graph = local.chains.clone();
    port = local.port;
    genesis = local.genesis == Genesis::Development;
    mining = match local.mining {
      Mining::OnDemand => MiningMode::OnDemand(MiningPolicy::devnet()),
      Mining::Manual => MiningMode::Manual,
    };
    prelude = local.prelude;
    // Devnet enables the indexer by default unless `--no-indexer` is passed.
    indexer_on = true;
    let base_prelude = if genesis && prelude && !args.no_prelude {
      kda_pact_network::prelude()
    } else {
      Vec::new()
    };
    packages.clone_from(&base_prelude);
    if !local.packages.is_empty() {
      let resolution =
        kda_pact_packages::locked(&root)?.ok_or("manifest packages need pact.lock; run `pact update`")?;
      packages.extend(kda_pact_packages::local_packages(
        &resolution,
        &local.packages,
        &base_prelude,
      )?);
    }
    project_root = Some(root);
    manifest_network = Some(name);
  }

  if let Some(g) = &args.chains {
    graph = g.clone();
  }
  if let Some(id) = &args.network_id {
    network_id.clone_from(id);
  }
  if let Some(p) = args.port {
    port = p;
  }
  if let Some(m) = args.mining {
    mining = m;
  }
  if args.no_prelude {
    prelude = false;
  }
  if args.no_indexer {
    indexer_on = false;
  }

  if args.network.is_none() && genesis && prelude {
    packages = kda_pact_network::prelude();
  }

  let index_db = dir.join("index.sqlite");
  let chains_dir = dir.join("chains");
  if args.fresh || !args.persist {
    remove_sqlite(&index_db)?;
    if chains_dir.exists() {
      std::fs::remove_dir_all(&chains_dir).map_err(|e| format!("{}: {e}", chains_dir.display()))?;
    }
  }

  let config = NodeConfig {
    port,
    graph,
    network_id,
    genesis,
    mining,
    miner: Miner::none(),
    packages,
    indexer: indexer_on.then_some(NodeIndex {
      database: index_db,
      rest: true,
    }),
    header_stream: true,
    persist_dir: args.persist.then_some(chains_dir),
  };

  Ok(ResolvedStart {
    config,
    persist: args.persist,
    prelude,
    project_root,
    manifest_network,
  })
}

fn start(args: &StartArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

  if !args.daemon
    && let Some(existing) = DevnetState::load(&dir)
  {
    if existing.is_running() {
      return Err(format!(
        "devnet `{}` is already running (pid {}, {}); run `pact devnet stop --name {}` first",
        existing.name, existing.pid, existing.endpoint, existing.name
      ));
    }
    let _ = std::fs::remove_file(dir.join("state.json"));
  }

  if args.detach && !args.daemon {
    return spawn_detached(args, &dir, style);
  }

  let resolved = resolve_start(args, &dir)?;
  let log_path = dir.join("devnet.log");
  if args.fresh || !args.persist {
    let _ = std::fs::remove_file(&log_path);
  }
  let log = if args.daemon || args.quiet {
    AccessLog::pretty_file(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?
  } else {
    AccessLog::pretty_tee(&log_path, style.colors_stdout()).map_err(|e| format!("{}: {e}", log_path.display()))?
  };

  let mining_str = match resolved.config.mining {
    MiningMode::OnDemand(_) => "on-demand",
    MiningMode::Manual => "manual",
  };
  let chains_count = u32::try_from(resolved.config.graph.order()).unwrap_or(20);
  let network_id = resolved.config.network_id.clone();
  let has_indexer = resolved.config.indexer.is_some();
  let name = args.name.clone();
  let dir_clone = dir.clone();
  let log_path_clone = log_path.clone();
  let is_daemon = args.daemon;

  let mut state_path_guard = StateGuard::new(dir.join("state.json"));
  let result = serve_dev_node_blocking(&resolved.config, log, |addr| {
    let endpoint = format!("http://{addr}");
    let graphql = has_indexer.then(|| format!("{endpoint}/graphql"));
    let state = DevnetState {
      name: name.clone(),
      pid: std::process::id(),
      port: addr.port(),
      endpoint: endpoint.clone(),
      graphql: graphql.clone(),
      network_id: network_id.clone(),
      chains: chains_count,
      mining: mining_str.to_owned(),
      persist: resolved.persist,
      prelude: resolved.prelude,
      indexer: has_indexer,
      started_at: unix_now(),
      log_path: log_path_clone.clone(),
      project_root: resolved.project_root.clone(),
      manifest_network: resolved.manifest_network.clone(),
    };
    if let Err(e) = write_state(&dir_clone, &state) {
      eprintln!("pact devnet: warning: {e}");
    }
    let banner = format_banner(&state, false, style);
    append_log_banner(&log_path_clone, &format_banner(&state, false, Style::plain_for_log()));
    if !is_daemon {
      crate::out!("{banner}");
      crate::outln!("{}", style.dim("Press Ctrl-C to stop. Request logs below:"));
    }
  });
  state_path_guard.cleanup();
  result.map_err(|e| e.to_string())
}

fn spawn_detached(args: &StartArgs, dir: &Path, style: Style) -> Result<(), String> {
  // Validate manifest/arguments upfront so bad inputs fail immediately.
  let _ = resolve_start(args, dir)?;

  let exe = std::env::current_exe().map_err(|e| format!("cannot locate pact binary: {e}"))?;
  let log_path = dir.join("devnet.log");
  if args.fresh || !args.persist {
    let _ = std::fs::remove_file(&log_path);
  }
  let stderr_file = OpenOptions::new()
    .create(true)
    .append(true)
    .open(&log_path)
    .map_err(|e| format!("{}: {e}", log_path.display()))?;

  let mut cmd = Command::new(exe);
  cmd.args(["devnet", "start", "--daemon", "--name", &args.name]);
  if let Some(net) = &args.network {
    cmd.args(["--network", net]);
  }
  if let Some(g) = &args.chains {
    cmd.args(["--chains", &g.order().to_string()]);
  }
  if let Some(id) = &args.network_id {
    cmd.args(["--network-id", id]);
  }
  if let Some(p) = args.port {
    cmd.args(["--port", &p.to_string()]);
  }
  if let Some(m) = args.mining {
    let s = match m {
      MiningMode::OnDemand(_) => "on-demand",
      MiningMode::Manual => "manual",
    };
    cmd.args(["--mining", s]);
  }
  if args.no_indexer {
    cmd.arg("--no-indexer");
  }
  if args.no_prelude {
    cmd.arg("--no-prelude");
  }
  if args.persist {
    cmd.arg("--persist");
  }
  if args.fresh {
    cmd.arg("--fresh");
  }
  cmd
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::from(stderr_file));

  let mut child = cmd.spawn().map_err(|e| format!("failed to spawn devnet daemon: {e}"))?;
  let child_pid = child.id();
  let deadline = Instant::now() + START_TIMEOUT;

  while Instant::now() < deadline {
    if let Ok(Some(exit)) = child.try_wait() {
      let tail = read_tail(&log_path, 20).unwrap_or_default();
      return Err(format!(
        "devnet daemon exited early ({exit}){}",
        if tail.is_empty() {
          String::new()
        } else {
          format!(":\n{tail}")
        }
      ));
    }
    if let Some(state) = DevnetState::load(dir)
      && state.pid == child_pid
      && health_check_ok(state.port)
    {
      crate::out!("{}", format_banner(&state, true, style));
      return Ok(());
    }
    std::thread::sleep(Duration::from_millis(50));
  }

  let _ = terminate_pid(child_pid);
  Err(format!(
    "timed out waiting for devnet `{}` to become healthy (check {})",
    args.name,
    log_path.display()
  ))
}

fn format_banner(state: &DevnetState, detached: bool, style: Style) -> String {
  use std::fmt::Write as _;
  let mut out = String::new();
  let mode = if state.persist { "persisted" } else { "ephemeral" };
  let _ = writeln!(
    out,
    "{} {} ({} chains, `{}`, mining {}, {mode})",
    style.pass("Devnet running:"),
    state.name,
    state.chains,
    state.network_id,
    state.mining,
  );
  let _ = writeln!(out, "  Endpoint  {}", state.endpoint);
  let _ = writeln!(
    out,
    "  Pact API  {}/chainweb/0.0/{}/chain/0/pact/api/v1",
    state.endpoint, state.network_id
  );
  if let Some(gql) = &state.graphql {
    let _ = writeln!(out, "  Indexer   {gql}  (REST: {}/stats)", state.endpoint);
  }
  let _ = writeln!(out, "  Accounts  sender00..sender09 funded at genesis");
  let _ = writeln!(out, "  Logs      {}", state.log_path.display());
  if detached {
    let _ = writeln!(out, "  PID       {}", state.pid);
    let _ = writeln!(
      out,
      "{}",
      style.dim(&format!(
        "Manage with: pact devnet status | logs -f | stop{}",
        if state.name == DEFAULT_INSTANCE {
          String::new()
        } else {
          format!(" --name {}", state.name)
        }
      ))
    );
  }
  out
}

fn append_log_banner(path: &Path, text: &str) {
  if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
    let _ = f.write_all(text.as_bytes());
  }
}

struct StateGuard {
  path: PathBuf,
}

impl StateGuard {
  const fn new(path: PathBuf) -> Self {
    Self { path }
  }

  fn cleanup(&mut self) {
    let _ = std::fs::remove_file(&self.path);
  }
}

impl Drop for StateGuard {
  fn drop(&mut self) {
    self.cleanup();
  }
}

fn stop(args: &StopArgs, style: Style) -> Result<(), String> {
  if args.all {
    let names = list_instance_names()?;
    if names.is_empty() {
      crate::outln!("No devnet instances found.");
      return Ok(());
    }
    let mut stopped = 0usize;
    for name in names {
      if stop_one(&name, style, false)? {
        stopped += 1;
      }
    }
    if stopped == 0 {
      crate::outln!("No running devnets to stop.");
    }
    return Ok(());
  }
  let _ = stop_one(&args.name, style, true)?;
  Ok(())
}

fn stop_one(name: &str, style: Style, error_if_not_running: bool) -> Result<bool, String> {
  let dir = instance_dir(name)?;
  let Some(state) = DevnetState::load(&dir) else {
    if error_if_not_running {
      return Err(format!("devnet `{name}` is not running"));
    }
    return Ok(false);
  };
  let state_file = dir.join("state.json");
  if !process_alive(state.pid) {
    let _ = std::fs::remove_file(&state_file);
    if error_if_not_running {
      crate::outln!("Devnet `{name}` was already stopped (cleaned stale state).");
    }
    return Ok(false);
  }

  terminate_pid(state.pid)?;
  let deadline = Instant::now() + STOP_TIMEOUT;
  while Instant::now() < deadline {
    if !process_alive(state.pid) {
      break;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  if process_alive(state.pid) {
    force_kill_pid(state.pid);
  }
  let _ = std::fs::remove_file(&state_file);
  crate::outln!(
    "{} `{}` (pid {}, {})",
    style.pass("Stopped devnet"),
    name,
    state.pid,
    state.endpoint
  );
  Ok(true)
}

fn restart(args: &InstanceArg, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let saved = DevnetState::load(&dir);
  let _ = stop_one(&args.name, style, false)?;

  let start_args = match saved {
    Some(s) => StartArgs {
      name: args.name.clone(),
      network: s.manifest_network,
      chains: ChainGraph::parse(&s.chains.to_string()),
      network_id: Some(s.network_id),
      port: Some(s.port),
      mining: parse_mining(&s.mining).ok(),
      no_indexer: !s.indexer,
      no_prelude: !s.prelude,
      persist: s.persist,
      fresh: false,
      detach: true,
      quiet: false,
      daemon: false,
    },
    None => StartArgs {
      name: args.name.clone(),
      network: None,
      chains: None,
      network_id: None,
      port: None,
      mining: None,
      no_indexer: false,
      no_prelude: false,
      persist: false,
      fresh: false,
      detach: true,
      quiet: false,
      daemon: false,
    },
  };
  start(&start_args, style)
}

fn status(args: &StatusArgs, style: Style) -> Result<(), String> {
  let names = match &args.name {
    Some(n) => {
      validate_instance_name(n)?;
      vec![n.clone()]
    },
    None => list_instance_names()?,
  };

  let mut entries = Vec::new();
  for name in names {
    let dir = instance_dir(&name)?;
    if let Some(state) = DevnetState::load(&dir) {
      let running = state.is_running();
      let live = if running {
        Some(probe_live(&state.endpoint, &state.network_id, state.indexer))
      } else {
        None
      };
      entries.push((state, running, live));
    }
  }

  let project_dev = detect_project_dev_lock();

  if args.json {
    let devnets: Vec<Value> = entries
      .iter()
      .map(|(s, running, live)| {
        let mut obj = s.to_json();
        obj["running"] = json!(running);
        if let Some(info) = live {
          if let Some(h) = info.height {
            obj["height"] = json!(h);
          }
          if let Some(txs) = info.tx_count {
            obj["transactions"] = json!(txs);
          }
        }
        obj
      })
      .collect();
    let payload = json!({
      "devnets": devnets,
      "project_dev": project_dev.as_ref().map(|p| json!({
        "pid": p.pid,
        "port": p.port,
        "endpoint": p.endpoint,
        "root": p.root,
      })),
    });
    crate::outln!("{payload:#}");
    return Ok(());
  }

  if entries.is_empty() && project_dev.is_none() {
    crate::outln!("No devnet is running. Start one with `pact devnet start` (or `-d` for background).");
    return Ok(());
  }

  for (s, running, live) in &entries {
    let badge = if *running {
      style.pass("running")
    } else {
      style.dim("stopped")
    };
    let uptime = if *running && s.started_at > 0 {
      format!("  up {}", format_uptime(unix_now().saturating_sub(s.started_at)))
    } else {
      String::new()
    };
    crate::outln!("{}  [{badge}]  pid {}{uptime}", s.name, s.pid);
    crate::outln!("  Endpoint  {} ({} chains, `{}`)", s.endpoint, s.chains, s.network_id);
    if let Some(info) = live {
      use std::fmt::Write as _;
      let mut chain_line = format!("  Mining    {}", s.mining);
      if let Some(h) = info.height {
        let _ = write!(chain_line, "  ·  cut height {h}");
      }
      if let Some(txs) = info.tx_count {
        let _ = write!(chain_line, "  ·  {txs} indexed txs");
      }
      crate::outln!("{chain_line}");
    }
    if let Some(gql) = &s.graphql {
      crate::outln!("  Indexer   {gql}");
    }
    crate::outln!(
      "  Storage   {}  ·  logs {}",
      if s.persist { "persisted" } else { "ephemeral" },
      s.log_path.display()
    );
  }

  if let Some(pdev) = project_dev {
    crate::outln!(
      "project (`pact dev`)  [{}]  pid {}  {}",
      style.pass("running"),
      pdev.pid,
      pdev.endpoint
    );
    crate::outln!("  Project   {}", pdev.root);
  }
  Ok(())
}

fn logs(args: &LogsArgs) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let devnet_log = dir.join("devnet.log");
  let log_path = if devnet_log.is_file() {
    devnet_log
  } else if let Some(project_log) = detect_project_log() {
    project_log
  } else {
    return Err(format!(
      "no log file for devnet `{}` ({}); start a devnet first",
      args.name,
      devnet_log.display()
    ));
  };

  let tail = read_tail(&log_path, args.lines)?;
  if !tail.is_empty() {
    crate::out!("{tail}");
  }
  if !args.follow {
    return Ok(());
  }

  let mut file = File::open(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
  let mut pos = file.seek(SeekFrom::End(0)).unwrap_or(0);
  let mut buf = Vec::new();
  loop {
    std::thread::sleep(Duration::from_millis(200));
    let len = std::fs::metadata(&log_path).map_or(pos, |m| m.len());
    if len < pos {
      // File was truncated/rotated.
      file = File::open(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
      pos = 0;
    }
    if len > pos {
      let _ = file.seek(SeekFrom::Start(pos));
      buf.clear();
      if file.read_to_end(&mut buf).is_ok() && !buf.is_empty() {
        pos += buf.len() as u64;
        let _ = std::io::stdout().lock().write_all(&buf);
        let _ = std::io::stdout().lock().flush();
      }
    }
  }
}

fn reset(args: &ResetArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let saved = DevnetState::load(&dir);
  let _ = stop_one(&args.name, style, false)?;
  if dir.exists() {
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  }
  crate::outln!("{} `{}`", style.pass("Reset devnet"), args.name);
  if args.start {
    let start_args = StartArgs {
      name: args.name.clone(),
      network: saved.as_ref().and_then(|s| s.manifest_network.clone()),
      chains: saved.as_ref().and_then(|s| ChainGraph::parse(&s.chains.to_string())),
      network_id: saved.as_ref().map(|s| s.network_id.clone()),
      port: saved.as_ref().map(|s| s.port),
      mining: saved.as_ref().and_then(|s| parse_mining(&s.mining).ok()),
      no_indexer: saved.as_ref().is_some_and(|s| !s.indexer),
      no_prelude: saved.as_ref().is_some_and(|s| !s.prelude),
      persist: saved.as_ref().is_some_and(|s| s.persist),
      fresh: true,
      detach: true,
      quiet: false,
      daemon: false,
    };
    start(&start_args, style)?;
  }
  Ok(())
}

fn resolve_target_endpoint(target: &TargetArgs) -> Result<String, String> {
  if let Some(url) = &target.url {
    return Ok(url.trim_end_matches('/').to_owned());
  }
  let dir = instance_dir(&target.name)?;
  if let Some(state) = DevnetState::load(&dir)
    && state.is_running()
  {
    return Ok(state.endpoint);
  }
  if let Some(pdev) = detect_project_dev_lock() {
    return Ok(pdev.endpoint);
  }
  if health_check_ok(DEFAULT_PORT) {
    return Ok(format!("http://127.0.0.1:{DEFAULT_PORT}"));
  }
  Err(format!(
    "no running devnet `{}` found (start one with `pact devnet start` or pass `--url`)",
    target.name
  ))
}

fn mine(args: &MineArgs, style: Style) -> Result<(), String> {
  if args.count == 0 {
    return Err("count must be at least 1".to_owned());
  }
  let endpoint = resolve_target_endpoint(&args.target)?;
  let chains: Vec<String> = if let Some(ch) = args.chain {
    vec![ch.to_string()]
  } else {
    let info = http_json("GET", &endpoint, "/info", None)?;
    info
      .get("nodeChains")
      .and_then(Value::as_array)
      .map(|arr| arr.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect())
      .filter(|v: &Vec<String>| !v.is_empty())
      .unwrap_or_else(|| vec!["0".to_owned()])
  };

  let mut map = serde_json::Map::new();
  for ch in &chains {
    map.insert(ch.clone(), json!(args.count));
  }
  let body = Value::Object(map).to_string();
  let (status, resp) = http_raw("POST", &endpoint, "/make-blocks", Some(&body))?;
  if !(200..300).contains(&status) {
    return Err(format!("POST /make-blocks failed (HTTP {status}): {resp}"));
  }
  crate::outln!(
    "{} {} {} across {} {}",
    style.pass("Mined"),
    args.count,
    if args.count == 1 { "block" } else { "blocks" },
    chains.len(),
    if chains.len() == 1 { "chain" } else { "chains" },
  );
  Ok(())
}

fn snapshot(args: &TargetArgs, style: Style) -> Result<(), String> {
  let endpoint = resolve_target_endpoint(args)?;
  let resp = http_json("POST", &endpoint, "/dev/snapshot", Some("{}"))?;
  let id = resp
    .get("id")
    .and_then(Value::as_u64)
    .ok_or_else(|| format!("unexpected response from /dev/snapshot: {resp}"))?;
  crate::outln!("{} {id}", style.pass("Snapshot"));
  Ok(())
}

fn revert(args: &RevertArgs, style: Style) -> Result<(), String> {
  let endpoint = resolve_target_endpoint(&args.target)?;
  let body = json!({ "id": args.id }).to_string();
  let _ = http_json("POST", &endpoint, "/dev/revert", Some(&body))?;
  crate::outln!("{} {}", style.pass("Reverted to snapshot"), args.id);
  Ok(())
}

fn time_control(args: &TimeArgs, style: Style) -> Result<(), String> {
  let endpoint = resolve_target_endpoint(&args.target)?;
  let body = if let Some(secs) = args.advance {
    json!({ "advance": secs }).to_string()
  } else if let Some(micros) = args.set {
    json!({ "set": micros }).to_string()
  } else {
    return Err("pass `--advance <SECONDS>` or `--set <MICROS>`".to_owned());
  };
  let resp = http_json("POST", &endpoint, "/dev/time", Some(&body))?;
  let time = resp
    .get("time")
    .and_then(Value::as_i64)
    .ok_or_else(|| format!("unexpected response from /dev/time: {resp}"))?;
  crate::outln!("{} {time} µs", style.pass("Devnet clock:"));
  Ok(())
}

fn list_instance_names() -> Result<Vec<String>, String> {
  let root = devnet_root()?;
  let Ok(entries) = std::fs::read_dir(&root) else {
    return Ok(Vec::new());
  };
  let mut names = Vec::new();
  for entry in entries.flatten() {
    if entry.path().is_dir()
      && let Some(name) = entry.file_name().to_str()
    {
      names.push(name.to_owned());
    }
  }
  names.sort();
  Ok(names)
}

struct ProjectDevLockInfo {
  pid: u32,
  port: u16,
  endpoint: String,
  root: String,
}

fn detect_project_dev_lock() -> Option<ProjectDevLockInfo> {
  let cwd = std::env::current_dir().ok()?;
  let root = find_root(&cwd)?;
  let raw = std::fs::read_to_string(root.join(".pact").join("dev.lock")).ok()?;
  let v: Value = serde_json::from_str(&raw).ok()?;
  let pid = u32::try_from(v.get("pid")?.as_u64()?).ok()?;
  let port = u16::try_from(v.get("port")?.as_u64()?).ok()?;
  if !process_alive(pid) || !health_check_ok(port) {
    return None;
  }
  let endpoint = v
    .get("endpoint")
    .and_then(Value::as_str)
    .map_or_else(|| format!("http://127.0.0.1:{port}"), ToOwned::to_owned);
  let root_str = v
    .get("root")
    .and_then(Value::as_str)
    .map_or_else(|| root.to_string_lossy().into_owned(), ToOwned::to_owned);
  Some(ProjectDevLockInfo {
    pid,
    port,
    endpoint,
    root: root_str,
  })
}

fn detect_project_log() -> Option<PathBuf> {
  let cwd = std::env::current_dir().ok()?;
  let root = find_root(&cwd)?;
  let pact_dir = root.join(".pact");
  for candidate in ["devnet.log", "pact-server.log"] {
    let p = pact_dir.join(candidate);
    if p.is_file() {
      return Some(p);
    }
  }
  None
}

struct LiveProbe {
  height: Option<u64>,
  tx_count: Option<u64>,
}

fn probe_live(endpoint: &str, network_id: &str, has_indexer: bool) -> LiveProbe {
  let height = http_json("GET", endpoint, &format!("/chainweb/0.0/{network_id}/cut"), None)
    .ok()
    .and_then(|v| v.get("height").and_then(Value::as_u64));
  let tx_count = if has_indexer {
    http_json("GET", endpoint, "/stats", None)
      .ok()
      .and_then(|v| v.get("transactionCount").and_then(Value::as_u64))
  } else {
    None
  };
  LiveProbe { height, tx_count }
}

fn parse_host_port(endpoint: &str) -> Result<(String, u16), String> {
  let stripped = endpoint
    .strip_prefix("http://")
    .ok_or_else(|| format!("only http:// local devnet URLs are supported: {endpoint}"))?;
  let authority = stripped.split('/').next().unwrap_or(stripped);
  let (host, port_str) = authority
    .rsplit_once(':')
    .ok_or_else(|| format!("missing port in devnet URL: {endpoint}"))?;
  let port = port_str
    .parse::<u16>()
    .map_err(|_| format!("invalid port in devnet URL: {endpoint}"))?;
  Ok((host.to_owned(), port))
}

fn http_raw(method: &str, endpoint: &str, path: &str, body: Option<&str>) -> Result<(u16, String), String> {
  let (host, port) = parse_host_port(endpoint)?;
  let addr: SocketAddr = if host == "localhost" {
    SocketAddr::from(([127, 0, 0, 1], port))
  } else {
    format!("{host}:{port}")
      .parse()
      .map_err(|e| format!("invalid address {host}:{port}: {e}"))?
  };
  let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
    .map_err(|e| format!("cannot connect to {endpoint}: {e}"))?;
  let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
  let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

  let payload = body.unwrap_or("");
  let req = if body.is_some() {
    format!(
      "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
      payload.len()
    )
  } else {
    format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n")
  };
  stream
    .write_all(req.as_bytes())
    .map_err(|e| format!("write to {endpoint}: {e}"))?;

  let mut raw = Vec::new();
  stream
    .read_to_end(&mut raw)
    .map_err(|e| format!("read from {endpoint}: {e}"))?;
  let text = String::from_utf8_lossy(&raw);
  let (head, resp_body) = text
    .split_once("\r\n\r\n")
    .ok_or_else(|| format!("malformed HTTP response from {endpoint}"))?;
  let status_line = head.lines().next().unwrap_or("");
  let status = status_line
    .split_whitespace()
    .nth(1)
    .and_then(|s| s.parse::<u16>().ok())
    .ok_or_else(|| format!("invalid HTTP status line from {endpoint}: {status_line}"))?;
  let is_chunked = head
    .lines()
    .any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
  let decoded = if is_chunked {
    decode_chunked(resp_body)
  } else {
    resp_body.to_owned()
  };
  Ok((status, decoded))
}

fn decode_chunked(mut input: &str) -> String {
  let mut out = String::new();
  while let Some((size_line, rest)) = input.split_once("\r\n") {
    let hex = size_line.split(';').next().unwrap_or("").trim();
    let Ok(size) = usize::from_str_radix(hex, 16) else {
      break;
    };
    if size == 0 || rest.len() < size {
      break;
    }
    out.push_str(&rest[..size]);
    input = rest[size..].strip_prefix("\r\n").unwrap_or("");
  }
  out
}

fn http_json(method: &str, endpoint: &str, path: &str, body: Option<&str>) -> Result<Value, String> {
  let (status, text) = http_raw(method, endpoint, path, body)?;
  let parsed: Value =
    serde_json::from_str(&text).map_err(|_| format!("{method} {path} returned HTTP {status}: {text}"))?;
  if !(200..300).contains(&status) {
    let msg = parsed.get("error").and_then(Value::as_str).unwrap_or(&text);
    return Err(format!("{method} {path} failed (HTTP {status}): {msg}"));
  }
  Ok(parsed)
}

fn read_tail(path: &Path, lines: usize) -> Result<String, String> {
  let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
  if lines == 0 {
    return Ok(String::new());
  }
  let all: Vec<&str> = raw.lines().collect();
  let start = all.len().saturating_sub(lines);
  if start >= all.len() {
    return Ok(String::new());
  }
  let mut out = all[start..].join("\n");
  out.push('\n');
  Ok(out)
}

fn unix_now() -> u64 {
  SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn format_uptime(secs: u64) -> String {
  if secs < 60 {
    format!("{secs}s")
  } else if secs < 3600 {
    format!("{}m {}s", secs / 60, secs % 60)
  } else {
    format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
  }
}

fn terminate_pid(pid: u32) -> Result<(), String> {
  #[cfg(unix)]
  {
    let ok = Command::new("kill")
      .args(["-TERM", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .is_ok_and(|s| s.success());
    if !ok && process_alive(pid) {
      return Err(format!("could not signal pid {pid}"));
    }
    Ok(())
  }
  #[cfg(windows)]
  {
    let _ = Command::new("taskkill")
      .args(["/PID", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
    Ok(())
  }
}

fn force_kill_pid(pid: u32) {
  #[cfg(unix)]
  {
    let _ = Command::new("kill")
      .args(["-KILL", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
  }
  #[cfg(windows)]
  {
    let _ = Command::new("taskkill")
      .args(["/F", "/PID", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status();
  }
}

impl Style {
  const fn plain_for_log() -> Self {
    // Plain uncolored style for writing clean banners to log files.
    Self::plain_uncolored()
  }
}

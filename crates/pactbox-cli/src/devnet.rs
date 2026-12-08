//! `pact devnet`: standalone and project-aware Chainweb development network
//! lifecycle and control commands (`start`, `stop`, `restart`, `status`,
//! `list`, `logs`, `reset`, `accounts`, `mine`, `snapshot`, `revert`, `time`).

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use pactbox_network::{ChainGraph, LocalPackage, Miner, MiningPolicy, SeededAccount};
use pactbox_project::{NetworkKind, ProjectFiles, dev_accounts, find_root};
use pactbox_server::{AccessLog, MiningMode, NodeConfig, NodeIndex, serve_dev_node_blocking};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deploy::network as select_manifest_network;
use crate::dev::{
  DevLockInfo, LocalNodeOverrides, build_local_node_config, dev_info_instance_id, health_check_ok, http_agent,
  process_alive, remove_sqlite, write_atomic,
};
use crate::style::Style;
use crate::{parse_graph, parse_mining, ui};

/// Default instance name when `--name` is omitted.
const DEFAULT_INSTANCE: &str = "default";

/// Default service port for `pact devnet start`.
const DEFAULT_PORT: u16 = 1848;

/// Maximum time `--detach` waits for the background devnet to pass `/health-check`.
const START_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum time `stop` waits for a devnet process to exit after SIGTERM.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum HTTP response body read from a devnet control endpoint (16 MiB).
const MAX_HTTP_BODY: u64 = 16 * 1024 * 1024;

#[derive(Subcommand)]
pub(crate) enum DevnetCommand {
  /// Start a local Chainweb devnet (20 chains, genesis, prelude, and GraphQL
  /// indexer enabled by default).
  Start(StartArgs),
  /// Stop a running devnet (preserves saved configuration and persisted state).
  Stop(StopArgs),
  /// Restart a devnet (running or stopped) with its saved configuration.
  Restart(InstanceArg),
  /// Show devnet instances, endpoints, live heights, and indexer info.
  Status(StatusArgs),
  /// List configured devnet instances and whether each is running.
  List(ListArgs),
  /// Print or follow a devnet's logs.
  Logs(LogsArgs),
  /// Stop (if running) and wipe persisted chain state, index, and logs.
  Reset(ResetArgs),
  /// Print funded genesis and project development accounts.
  Accounts(AccountsArgs),
  /// Mine block rounds on demand via `POST /make-blocks`.
  Mine(MineArgs),
  /// Take an in-memory state snapshot via `POST /dev/snapshot`.
  Snapshot(TargetArgs),
  /// Revert the devnet to a previous snapshot via `POST /dev/revert`.
  Revert(RevertArgs),
  /// Advance or set the devnet's block clock via `POST /dev/time`.
  Time(TimeArgs),
  /// Manage a local Midnight devnet Docker Compose stack (`midnight-node`,
  /// `indexer-standalone`, `proof-server`).
  #[command(subcommand)]
  Midnight(crate::devnet_midnight::MidnightCommand),
}

#[derive(Args, Clone)]
pub(crate) struct InstanceArg {
  /// Devnet instance name (defaults to `default`).
  #[arg(long, value_name = "INSTANCE", default_value = DEFAULT_INSTANCE)]
  name: String,
}

#[derive(Args)]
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

  /// Run Chainweb's next fork, post-quantum signatures (`Chainweb33`), from
  /// genesis. No network has it yet.
  #[arg(long)]
  post_quantum: bool,

  /// Start a Chainweb Revolution (`evm-development`) devnet: 20 Pact chains,
  /// 5 pure-Rust EVM chains (20..24) with Ethereum JSON-RPC at `/evm/<chain>`,
  /// and 73 Minimal chains.
  #[arg(long)]
  evm: bool,

  #[command(flatten)]
  services: ServiceFlags,

  #[command(flatten)]
  storage: StorageFlags,

  #[command(flatten)]
  process: ProcessFlags,

  /// Internal flag carrying the saved project root across detached restarts.
  #[arg(long, hide = true)]
  project_root: Option<PathBuf>,
}

#[derive(Args, Clone, Copy, Default)]
pub(crate) struct ServiceFlags {
  /// Enable the built-in GraphQL (`/graphql`) and REST (`/stats`, `/txs`) indexer
  /// (enabled by default; overrides `indexer = false` in `pact.toml`).
  #[arg(long, conflicts_with = "no_indexer")]
  indexer: bool,

  /// Disable the built-in GraphQL (`/graphql`) and REST (`/stats`, `/txs`) indexer
  /// (enabled by default).
  #[arg(long, conflicts_with = "indexer")]
  no_indexer: bool,

  /// Skip installing mainnet prelude modules (`util`, `kip`) after genesis.
  #[arg(long)]
  no_prelude: bool,
}

impl ServiceFlags {
  /// The indexer as the flags ask for it, or `None` to keep the default.
  fn indexer(self) -> Option<bool> {
    if self.indexer {
      Some(true)
    } else if self.no_indexer {
      Some(false)
    } else {
      None
    }
  }
}

#[derive(Args, Clone, Copy, Default)]
pub(crate) struct StorageFlags {
  /// Persist each chain's Pact SQLite database, block journal, and indexer across restarts.
  #[arg(long)]
  persist: bool,

  /// Wipe any previously persisted state before starting.
  #[arg(long)]
  fresh: bool,
}

#[derive(Args, Clone, Copy, Default)]
pub(crate) struct ProcessFlags {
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
pub(crate) struct ListArgs {
  /// Output machine-readable JSON.
  #[arg(long)]
  json: bool,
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
  /// Devnet instance name (omit to auto-detect default devnet or project `pact dev` log).
  #[arg(long, value_name = "INSTANCE")]
  name: Option<String>,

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
pub(crate) struct AccountsArgs {
  /// Optional `pact.toml` local network name to include project dev accounts.
  #[arg(long, value_name = "NAME")]
  network: Option<String>,

  /// Show full secret keys (hidden by default on interactive terminals).
  #[arg(long)]
  secrets: bool,

  /// Output machine-readable JSON (always includes full keys and secrets).
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct TargetArgs {
  /// Devnet instance name (omit to target `default`, active `pact dev`, or port 1848).
  #[arg(long, value_name = "INSTANCE")]
  name: Option<String>,

  /// Explicit devnet base URL (e.g. `http://127.0.0.1:1848`).
  #[arg(long, value_name = "URL")]
  url: Option<String>,
}

#[derive(Args)]
pub(crate) struct MineArgs {
  /// Number of block rounds to mine across the chain graph (defaults to 1).
  #[arg(default_value_t = 1)]
  count: u64,

  /// Optional chain id hint (note: Chainweb mines all chains in lockstep).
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
    DevnetCommand::List(args) => list(args, style),
    DevnetCommand::Logs(args) => logs(args),
    DevnetCommand::Reset(args) => reset(args, style),
    DevnetCommand::Accounts(args) => {
      show_accounts(args, style);
      Ok(())
    },
    DevnetCommand::Mine(args) => mine(args, style),
    DevnetCommand::Snapshot(args) => snapshot(args, style),
    DevnetCommand::Revert(args) => revert(args, style),
    DevnetCommand::Time(args) => time_control(args, style),
    DevnetCommand::Midnight(sub) => crate::devnet_midnight::run(sub, style),
  };
  match outcome {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      if console::colors_enabled_stderr() {
        ui::print_error(&e);
      } else {
        eprintln!("pact devnet: {e}");
      }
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

/// The fork rules an instance runs: chainweb-node 3.2.1's, or those with
/// post-quantum signatures (`Chainweb33`) from genesis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Forks {
  #[default]
  Released,
  PostQuantum,
}

/// Persistent instance settings saved in `config.json` (kept across `stop`).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct DevnetConfig {
  name: String,
  network_id: String,
  chains: u32,
  port: u16,
  mining: String,
  persist: bool,
  prelude: bool,
  indexer: bool,
  #[serde(default)]
  forks: Forks,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  project_root: Option<PathBuf>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  manifest_network: Option<String>,
}

impl DevnetConfig {
  fn load(dir: &Path) -> Option<Self> {
    let raw = std::fs::read_to_string(dir.join("config.json")).ok()?;
    serde_json::from_str(&raw).ok()
  }

  fn save(&self, dir: &Path) -> Result<(), String> {
    let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("config.json"), &format!("{text}\n"))
  }

  fn to_start_args(&self, fresh: bool) -> StartArgs {
    let evm = self.network_id == "evm-development";
    StartArgs {
      name: self.name.clone(),
      network: self.manifest_network.clone(),
      chains: (!evm).then(|| ChainGraph::parse(&self.chains.to_string())).flatten(),
      network_id: Some(self.network_id.clone()),
      port: Some(self.port),
      mining: parse_mining(&self.mining).ok(),
      post_quantum: self.forks == Forks::PostQuantum,
      evm,
      services: ServiceFlags {
        indexer: self.indexer,
        no_indexer: !self.indexer,
        no_prelude: !self.prelude,
      },
      storage: StorageFlags {
        persist: self.persist,
        fresh,
      },
      process: ProcessFlags {
        detach: true,
        ..ProcessFlags::default()
      },
      project_root: self.project_root.clone(),
    }
  }
}

/// Ephemeral runtime state saved in `runtime.json` while a devnet process is live.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct DevnetRuntime {
  pid: u32,
  port: u16,
  endpoint: String,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  graphql: Option<String>,
  #[serde(default)]
  instance_id: String,
  started_at: u64,
  log_path: PathBuf,
}

impl DevnetRuntime {
  fn load(dir: &Path) -> Option<Self> {
    let raw = std::fs::read_to_string(dir.join("runtime.json")).ok()?;
    serde_json::from_str(&raw).ok()
  }

  fn save(&self, dir: &Path) -> Result<(), String> {
    let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("runtime.json"), &format!("{text}\n"))
  }

  /// Verifies BOTH that the PID is alive AND that the listener on `port` is
  /// actually this exact devnet instance (preventing PID-reuse kill hazards).
  fn is_running(&self) -> bool {
    if !process_alive(self.pid) {
      return false;
    }
    if self.instance_id.is_empty() {
      health_check_ok(self.port)
    } else {
      dev_info_instance_id(self.port).as_deref() == Some(self.instance_id.as_str())
    }
  }
}

struct PlannedStart {
  config: NodeConfig,
  saved_config: DevnetConfig,
  index_db: PathBuf,
  chains_dir: PathBuf,
  seeded_accounts: Vec<String>,
}

fn seed_manifest_accounts(
  files: &ProjectFiles,
  net: &pactbox_project::Network,
  local: &pactbox_project::LocalNetwork,
) -> (Option<LocalPackage>, Vec<String>) {
  if local.accounts.is_empty() {
    return (None, Vec::new());
  }
  let project = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  let derived = dev_accounts(project, net);
  let default_balance = pactbox_num::Decimal::from_integer(pactbox_num::Integer::from(1000i64));
  let mut seed_list = Vec::new();
  let mut seeded_accounts = Vec::new();
  for local_account in &local.accounts {
    if let Some(da) = derived.iter().find(|d| d.name == local_account.name) {
      let ks = pactbox_value::KeySet {
        keys: std::collections::BTreeSet::from([da.keyset_key().into()]),
        predicate: pactbox_value::KeySetPredicate::KeysAll,
      };
      seed_list.push(SeededAccount {
        name: da.account.clone(),
        guard: pactbox_value::Guard::KeySet(ks),
        balance: default_balance.clone(),
      });
      seeded_accounts.push(format!("{} ({})", da.name, da.account));
    }
  }
  let pkg = (!seed_list.is_empty()).then(|| LocalPackage {
    namespace: pactbox_value::NamespaceName("user".into()),
    admin: None,
    root_keysets: Vec::new(),
    keysets: Vec::new(),
    files: Vec::new(),
    accounts: seed_list,
  });
  (pkg, seeded_accounts)
}

/// A devnet's settings from `[networks.<NAME>]` in `pact.toml`, before the
/// remaining CLI flags override them.
struct ManifestStart {
  config: NodeConfig,
  prelude: bool,
  seeded_accounts: Vec<String>,
  root: PathBuf,
  network: String,
}

fn manifest_start(
  args: &StartArgs,
  net_arg: &str,
  index_db: &Path,
  chains_dir: &Path,
) -> Result<ManifestStart, String> {
  let root = if let Some(saved_root) = &args.project_root {
    saved_root.clone()
  } else {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    find_root(&cwd).ok_or_else(|| format!("--network `{net_arg}` requires pact.toml in {} or above", cwd.display()))?
  };
  let files = ProjectFiles::load(&root).map_err(|e| e.to_string())?;
  let name = select_manifest_network(&files.manifest, Some(net_arg), true)?;
  let net = &files.manifest.networks[&name];
  let NetworkKind::Local(local) = &net.kind else {
    return Err(format!("network `{name}` in pact.toml is not a local devnet"));
  };
  let (mut config, prelude) = build_local_node_config(
    &root,
    local,
    &LocalNodeOverrides {
      port: args.port,
      indexer: args.services.indexer(),
      no_prelude: args.services.no_prelude,
      index_db: index_db.to_path_buf(),
      persist_dir: args.storage.persist.then(|| chains_dir.to_path_buf()),
    },
  )?;
  let mut seeded_accounts = Vec::new();
  // Seed any project-declared `[networks.<name>].accounts` at genesis so
  // `pact devnet start --network local` honors manifest accounts directly.
  if config.genesis {
    let (pkg, labels) = seed_manifest_accounts(&files, net, local);
    if let Some(pkg) = pkg {
      config.packages.push(pkg);
    }
    seeded_accounts = labels;
  }
  Ok(ManifestStart {
    config,
    prelude,
    seeded_accounts,
    root,
    network: name,
  })
}

/// Purely validates CLI flags & optional `pact.toml` manifest with ZERO disk
/// side effects, so `spawn_detached` can validate upfront without mutating state.
fn plan_start(args: &StartArgs, dir: &Path) -> Result<PlannedStart, String> {
  let index_db = dir.join("index.sqlite");
  let chains_dir = dir.join("chains");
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
  let mut seeded_accounts = Vec::new();
  let mut post_quantum = args.post_quantum;

  if let Some(net_arg) = &args.network {
    let manifest = manifest_start(args, net_arg, &index_db, &chains_dir)?;
    graph = manifest.config.graph;
    port = manifest.config.port;
    genesis = manifest.config.genesis;
    mining = manifest.config.mining;
    prelude = manifest.prelude;
    indexer_on = manifest.config.indexer.is_some();
    packages = manifest.config.packages;
    seeded_accounts = manifest.seeded_accounts;
    project_root = Some(manifest.root);
    manifest_network = Some(manifest.network);
    post_quantum |= manifest.config.post_quantum;
  }

  if let Some(g) = &args.chains {
    graph = g.clone();
  }
  if let Some(id) = &args.network_id {
    network_id.clone_from(id);
  }
  if args.evm || network_id == "evm-development" {
    "evm-development".clone_into(&mut network_id);
    graph = pactbox_chainweb_version::ChainwebVersion::evm_development().graph;
    if args.services.indexer() == Some(true) {
      return Err("`--indexer` is not supported with `--evm` (`evm-development`) yet".to_owned());
    }
    indexer_on = false;
  }
  port = args.port.unwrap_or(port);
  mining = args.mining.unwrap_or(mining);
  prelude &= !args.services.no_prelude;
  indexer_on = args.services.indexer().unwrap_or(indexer_on);

  if args.network.is_none() && genesis && prelude {
    packages = pactbox_network::prelude();
  }

  let mining_str = match mining {
    MiningMode::OnDemand(_) => "on-demand",
    MiningMode::Manual => "manual",
  };
  let chains_count = u32::try_from(graph.order()).unwrap_or(20);
  let config = NodeConfig {
    port,
    graph,
    network_id: network_id.clone(),
    genesis,
    mining,
    miner: Miner::none(),
    packages,
    indexer: indexer_on.then(|| NodeIndex {
      database: index_db.clone(),
      rest: true,
    }),
    header_stream: true,
    persist_dir: args.storage.persist.then_some(chains_dir.clone()),
    post_quantum,
  };
  let saved_config = DevnetConfig {
    name: args.name.clone(),
    network_id,
    chains: chains_count,
    port,
    mining: mining_str.to_owned(),
    persist: args.storage.persist,
    prelude,
    indexer: indexer_on,
    forks: if post_quantum {
      Forks::PostQuantum
    } else {
      Forks::Released
    },
    project_root,
    manifest_network,
  };

  Ok(PlannedStart {
    config,
    saved_config,
    index_db,
    chains_dir,
    seeded_accounts,
  })
}

fn prepare_storage(plan: &PlannedStart, fresh: bool) -> Result<(), String> {
  if fresh || !plan.saved_config.persist {
    remove_sqlite(&plan.index_db)?;
    if plan.chains_dir.exists() {
      std::fs::remove_dir_all(&plan.chains_dir).map_err(|e| format!("{}: {e}", plan.chains_dir.display()))?;
    }
  }
  Ok(())
}

fn start(args: &StartArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;

  if !args.process.daemon
    && let Some(existing) = DevnetRuntime::load(&dir)
  {
    if existing.is_running() {
      return Err(format!(
        "devnet `{}` is already running (pid {}, {}); run `pact devnet stop --name {}` first",
        args.name, existing.pid, existing.endpoint, args.name
      ));
    }
    let _ = std::fs::remove_file(dir.join("runtime.json"));
  }

  if args.process.detach && !args.process.daemon {
    return spawn_detached(args, &dir, style);
  }

  let plan = plan_start(args, &dir)?;
  prepare_storage(&plan, args.storage.fresh)?;

  let log_path = dir.join("devnet.log");
  // In `--daemon` mode the parent already truncated/opened `devnet.log` and
  // attached it to our `stderr`, so NEVER unlink it here or stderr vanishes.
  if !args.process.daemon && (args.storage.fresh || !args.storage.persist) {
    let _ = std::fs::remove_file(&log_path);
  }
  let log = if args.process.daemon || args.process.quiet {
    AccessLog::pretty_file(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?
  } else {
    AccessLog::pretty_tee(&log_path, style.colors_stdout()).map_err(|e| format!("{}: {e}", log_path.display()))?
  };

  let mut runtime_guard = RuntimeGuard::new(dir.join("runtime.json"));
  let dir_clone = dir.clone();
  let log_path_clone = log_path.clone();
  let saved_config = plan.saved_config.clone();
  let seeded_accounts = plan.seeded_accounts.clone();
  let is_daemon = args.process.daemon;

  let result = serve_dev_node_blocking(&plan.config, log, move |addr, instance_id| {
    let endpoint = format!("http://{addr}");
    let graphql = saved_config.indexer.then(|| format!("{endpoint}/graphql"));
    let mut cfg = saved_config.clone();
    cfg.port = addr.port();
    if let Err(e) = cfg.save(&dir_clone) {
      eprintln!("pact devnet: warning: {e}");
    }
    let runtime = DevnetRuntime {
      pid: std::process::id(),
      port: addr.port(),
      endpoint,
      graphql,
      instance_id: instance_id.to_owned(),
      started_at: unix_now(),
      log_path: log_path_clone.clone(),
    };
    if let Err(e) = runtime.save(&dir_clone) {
      eprintln!("pact devnet: warning: {e}");
    }
    append_log_banner(
      &log_path_clone,
      &format_banner(&cfg, &runtime, &seeded_accounts, false, Style::plain_uncolored()),
    );
    if !is_daemon {
      if style.is_rich_tty() {
        print_rich_banner(&cfg, &runtime, &seeded_accounts, false);
      } else {
        crate::out!("{}", format_banner(&cfg, &runtime, &seeded_accounts, false, style));
        crate::outln!("{}", style.dim("Press Ctrl-C to stop. Request logs below:"));
      }
    }
  });
  runtime_guard.cleanup();
  result.map_err(|e| e.to_string())
}

fn append_daemon_args(cmd: &mut Command, args: &StartArgs, project_root: Option<&Path>) {
  cmd.args(["devnet", "start", "--daemon", "--name", &args.name]);
  if let Some(net) = &args.network {
    cmd.args(["--network", net]);
  }
  if let Some(root) = project_root {
    cmd.args(["--project-root", &root.to_string_lossy()]);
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
  for (on, flag) in [
    (args.post_quantum, "--post-quantum"),
    (args.evm, "--evm"),
    (args.services.indexer, "--indexer"),
    (args.services.no_indexer, "--no-indexer"),
    (args.services.no_prelude, "--no-prelude"),
    (args.storage.persist, "--persist"),
    (args.storage.fresh, "--fresh"),
  ] {
    if on {
      cmd.arg(flag);
    }
  }
}

fn spawn_detached(args: &StartArgs, dir: &Path, style: Style) -> Result<(), String> {
  // Pure validation (no disk side effects) so bad flags/manifests fail immediately.
  let plan = plan_start(args, dir)?;

  let exe = std::env::current_exe().map_err(|e| format!("cannot locate pact binary: {e}"))?;
  let log_path = dir.join("devnet.log");
  if args.storage.fresh || !args.storage.persist {
    let _ = std::fs::remove_file(&log_path);
  }
  let stderr_file = OpenOptions::new()
    .create(true)
    .append(true)
    .open(&log_path)
    .map_err(|e| format!("{}: {e}", log_path.display()))?;

  let mut cmd = Command::new(exe);
  append_daemon_args(&mut cmd, args, plan.saved_config.project_root.as_deref());
  cmd
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::from(stderr_file));

  // Detach from the launching terminal's process group so Ctrl-C/SIGHUP on
  // the shell does not kill the background daemon.
  #[cfg(unix)]
  {
    use std::os::unix::process::CommandExt as _;
    cmd.process_group(0);
  }
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
  }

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
    if let Some(runtime) = DevnetRuntime::load(dir)
      && runtime.pid == child_pid
      && runtime.is_running()
    {
      let cfg = DevnetConfig::load(dir).unwrap_or(plan.saved_config);
      if style.is_rich_tty() {
        print_rich_banner(&cfg, &runtime, &plan.seeded_accounts, true);
      } else {
        crate::out!("{}", format_banner(&cfg, &runtime, &plan.seeded_accounts, true, style));
      }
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

fn print_rich_banner(cfg: &DevnetConfig, runtime: &DevnetRuntime, seeded_accounts: &[String], detached: bool) {
  let mode = if cfg.persist { "persisted" } else { "ephemeral" };
  let chain_word = if cfg.chains == 1 { "chain" } else { "chains" };
  ui::print_header(&format!(
    "Devnet {}  {}  {}",
    ui::cyan(&cfg.name),
    ui::badge_ok("running"),
    ui::dim(&format!(
      "{} {chain_word} · {} · {} · {mode}",
      cfg.chains, cfg.network_id, cfg.mining
    )),
  ));
  let kw = 10;
  ui::print_kv("Endpoint", &ui::url(&runtime.endpoint), kw);
  ui::print_kv("Explorer", &ui::url(&format!("{}/explorer", runtime.endpoint)), kw);
  ui::print_kv(
    "Pact API",
    &ui::url(&format!(
      "{}/chainweb/0.0/{}/chain/0/pact/api/v1",
      runtime.endpoint, cfg.network_id
    )),
    kw,
  );
  if cfg.network_id == "evm-development" {
    ui::print_kv(
      "EVM RPC",
      &format!(
        "{}  {}",
        ui::url(&format!("{}/evm/20", runtime.endpoint)),
        ui::dim(".. /evm/24 (chainId 1789..1793)")
      ),
      kw,
    );
    ui::print_kv(
      "EVM Acct",
      &format!(
        "{}  {}",
        ui::cyan("0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6"),
        ui::dim("(1,000,000 KDA)")
      ),
      kw,
    );
  }
  if let Some(gql) = &runtime.graphql {
    ui::print_kv(
      "Indexer",
      &format!(
        "{}  {}",
        ui::url(gql),
        ui::dim(&format!("(REST: {}/stats)", runtime.endpoint))
      ),
      kw,
    );
  }
  let accounts_val = if seeded_accounts.is_empty() {
    format!("{} {}", ui::bold("sender00–09"), ui::dim("funded at genesis"))
  } else {
    format!("{} + {}", ui::bold("sender00–09"), seeded_accounts.join(", "))
  };
  ui::print_kv("Accounts", &accounts_val, kw);
  ui::print_kv("Logs", &ui::path(&ui::rel_path(&runtime.log_path)), kw);
  if detached {
    ui::print_kv("PID", &ui::number(&runtime.pid.to_string()), kw);
    let suffix = if cfg.name == DEFAULT_INSTANCE {
      String::new()
    } else {
      format!(" --name {}", cfg.name)
    };
    let status_cmd = format!("pact devnet status{suffix}");
    let logs_cmd = format!("pact devnet logs -f{suffix}");
    let stop_cmd = format!("pact devnet stop{suffix}");
    ui::print_next_steps(&[("status", &status_cmd), ("logs", &logs_cmd), ("stop", &stop_cmd)]);
  } else {
    crate::outln!("\n{}", ui::info("Press Ctrl-C to stop — request logs below"));
  }
}

fn format_banner(
  cfg: &DevnetConfig,
  runtime: &DevnetRuntime,
  seeded_accounts: &[String],
  detached: bool,
  style: Style,
) -> String {
  use std::fmt::Write as _;
  let mut out = String::new();
  let mode = if cfg.persist { "persisted" } else { "ephemeral" };
  let _ = writeln!(
    out,
    "{} {} ({} chains, `{}`, mining {}, {mode})",
    style.pass("Devnet running:"),
    cfg.name,
    cfg.chains,
    cfg.network_id,
    cfg.mining,
  );
  let _ = writeln!(out, "  Endpoint  {}", runtime.endpoint);
  let _ = writeln!(out, "  Explorer  {}/explorer", runtime.endpoint);
  let _ = writeln!(
    out,
    "  Pact API  {}/chainweb/0.0/{}/chain/0/pact/api/v1",
    runtime.endpoint, cfg.network_id
  );
  if cfg.network_id == "evm-development" {
    let _ = writeln!(
      out,
      "  EVM RPC   {}/evm/20 .. /evm/24  (chainId 1789..1793)",
      runtime.endpoint
    );
    let _ = writeln!(
      out,
      "  EVM Acct  0x8849BAbdDcfC1327Ad199877861B577cEBd8A7b6 (1,000,000 KDA)"
    );
  }
  if let Some(gql) = &runtime.graphql {
    let _ = writeln!(out, "  Indexer   {gql}  (REST: {}/stats)", runtime.endpoint);
  }
  if seeded_accounts.is_empty() {
    let _ = writeln!(out, "  Accounts  sender00..sender09 funded at genesis");
  } else {
    let _ = writeln!(out, "  Accounts  sender00..sender09 + {}", seeded_accounts.join(", "));
  }
  let _ = writeln!(out, "  Logs      {}", runtime.log_path.display());
  if detached {
    let _ = writeln!(out, "  PID       {}", runtime.pid);
    let _ = writeln!(
      out,
      "{}",
      style.dim(&format!(
        "Manage with: pact devnet status | logs -f | stop{}",
        if cfg.name == DEFAULT_INSTANCE {
          String::new()
        } else {
          format!(" --name {}", cfg.name)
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

struct RuntimeGuard {
  path: PathBuf,
}

impl RuntimeGuard {
  const fn new(path: PathBuf) -> Self {
    Self { path }
  }

  fn cleanup(&mut self) {
    let _ = std::fs::remove_file(&self.path);
  }
}

impl Drop for RuntimeGuard {
  fn drop(&mut self) {
    self.cleanup();
  }
}

fn stop(args: &StopArgs, style: Style) -> Result<(), String> {
  if args.all {
    let names = list_instance_names()?;
    if names.is_empty() {
      if style.is_rich_tty() {
        crate::outln!("{}", ui::info("no devnet instances found"));
      } else {
        crate::outln!("No devnet instances found.");
      }
      return Ok(());
    }
    let mut stopped = 0usize;
    for name in names {
      if stop_one(&name, style, false)? {
        stopped += 1;
      }
    }
    if stopped == 0 {
      if style.is_rich_tty() {
        crate::outln!("{}", ui::info("no running devnets to stop"));
      } else {
        crate::outln!("No running devnets to stop.");
      }
    }
    return Ok(());
  }
  let _ = stop_one(&args.name, style, true)?;
  Ok(())
}

fn stop_one(name: &str, style: Style, error_if_not_running: bool) -> Result<bool, String> {
  let dir = instance_dir(name)?;
  let runtime_file = dir.join("runtime.json");
  let Some(runtime) = DevnetRuntime::load(&dir) else {
    if error_if_not_running {
      return Err(format!("devnet `{name}` is not running"));
    }
    return Ok(false);
  };
  // Verify BOTH PID liveness AND matching `/dev/info` instanceId before ever
  // signaling the PID — prevents killing an unrelated recycled process.
  if !runtime.is_running() {
    let _ = std::fs::remove_file(&runtime_file);
    if error_if_not_running {
      if style.is_rich_tty() {
        crate::outln!(
          "{}",
          ui::info(&format!(
            "Devnet {} was already stopped (cleaned stale runtime lock)",
            ui::cyan(name)
          ))
        );
      } else {
        crate::outln!("Devnet `{name}` was already stopped (cleaned stale runtime lock).");
      }
    }
    return Ok(false);
  }

  terminate_pid(runtime.pid)?;
  let deadline = Instant::now() + STOP_TIMEOUT;
  while Instant::now() < deadline {
    if !process_alive(runtime.pid) {
      break;
    }
    std::thread::sleep(Duration::from_millis(50));
  }
  if runtime.is_running() {
    force_kill_pid(runtime.pid);
  }
  // Remove ONLY `runtime.json` — keep `config.json` so `status` and `restart`
  // preserve `--persist`, `--chains`, `--port`, and `project_root`.
  let _ = std::fs::remove_file(&runtime_file);
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!(
        "Stopped devnet {}  {}",
        ui::cyan(name),
        ui::dim(&format!("(pid {}, {})", runtime.pid, runtime.endpoint))
      ))
    );
  } else {
    crate::outln!(
      "{} `{}` (pid {}, {})",
      style.pass("Stopped devnet"),
      name,
      runtime.pid,
      runtime.endpoint
    );
  }
  Ok(true)
}

fn restart(args: &InstanceArg, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let saved = DevnetConfig::load(&dir);
  let _ = stop_one(&args.name, style, false)?;

  let start_args = match saved {
    Some(cfg) => cfg.to_start_args(false),
    None => StartArgs {
      name: args.name.clone(),
      network: None,
      chains: None,
      network_id: None,
      port: None,
      mining: None,
      post_quantum: false,
      evm: false,
      services: ServiceFlags::default(),
      storage: StorageFlags::default(),
      process: ProcessFlags {
        detach: true,
        ..ProcessFlags::default()
      },
      project_root: None,
    },
  };
  start(&start_args, style)
}

struct ListEntry {
  name: String,
  cfg: Option<DevnetConfig>,
  rt: Option<DevnetRuntime>,
  running: bool,
}

fn list(args: &ListArgs, style: Style) -> Result<(), String> {
  let names = list_instance_names()?;
  let mut entries = Vec::with_capacity(names.len());
  for name in names {
    let dir = instance_dir(&name)?;
    let cfg = DevnetConfig::load(&dir);
    let rt = DevnetRuntime::load(&dir);
    let running = rt.as_ref().is_some_and(DevnetRuntime::is_running);
    entries.push(ListEntry { name, cfg, rt, running });
  }

  if args.json {
    print_list_json(&entries);
    return Ok(());
  }

  if entries.is_empty() {
    if style.is_rich_tty() {
      crate::outln!("{}", ui::info("no devnets"));
      ui::print_next_steps(&[("start one", "pact devnet start")]);
    } else {
      crate::outln!("No devnet instances configured. Start one with `pact devnet start`.");
    }
    return Ok(());
  }

  if style.is_rich_tty() {
    print_list_rich(&entries);
    return Ok(());
  }

  for entry in entries {
    let badge = if entry.running {
      style.pass("running")
    } else {
      style.dim("stopped")
    };
    let detail = match (entry.cfg, entry.rt) {
      (Some(c), Some(r)) if entry.running => {
        format!(
          "{} ({} chains, `{}`, pid {})",
          r.endpoint, c.chains, c.network_id, r.pid
        )
      },
      (Some(c), _) => format!(
        "port {} ({} chains, `{}`, {})",
        c.port,
        c.chains,
        c.network_id,
        if c.persist { "persisted" } else { "ephemeral" }
      ),
      (None, Some(r)) if entry.running => format!("{} (pid {})", r.endpoint, r.pid),
      _ => "uninitialized".to_owned(),
    };
    crate::outln!("{:<14}  [{badge}]  {detail}", entry.name);
  }
  Ok(())
}

fn print_list_json(entries: &[ListEntry]) {
  let devnets: Vec<Value> = entries
    .iter()
    .map(|entry| {
      let mut obj = entry.cfg.as_ref().map_or_else(
        || json!({ "name": entry.name }),
        |c| serde_json::to_value(c).unwrap_or_else(|_| json!({ "name": entry.name })),
      );
      obj["running"] = json!(entry.running);
      if let Some(r) = &entry.rt {
        obj["pid"] = json!(r.pid);
        obj["port"] = json!(r.port);
        obj["endpoint"] = json!(r.endpoint);
      }
      obj
    })
    .collect();
  let payload = json!({ "devnets": devnets });
  crate::outln!("{payload:#}");
}

fn print_list_rich(entries: &[ListEntry]) {
  ui::print_header("Devnets");
  let mut table = ui::Table::new(&["Name", "Status", "Endpoint", "Network", "Detail"]).flex(4);
  for entry in entries {
    let status = if entry.running {
      ui::badge_ok("running")
    } else {
      ui::badge_fail("stopped")
    };
    let (endpoint, network, detail) = match (&entry.cfg, &entry.rt) {
      (Some(c), Some(r)) if entry.running => (
        ui::url(&r.endpoint),
        format!("{} · {} chains", c.network_id, c.chains),
        ui::dim(&format!("pid {}", r.pid)),
      ),
      (Some(c), _) => (
        ui::dim(&format!("port {}", c.port)),
        format!("{} · {} chains", c.network_id, c.chains),
        ui::dim(if c.persist { "persisted" } else { "ephemeral" }),
      ),
      (None, Some(r)) if entry.running => (ui::url(&r.endpoint), ui::dim("—"), ui::dim(&format!("pid {}", r.pid))),
      _ => (ui::dim("—"), ui::dim("—"), ui::dim("uninitialized")),
    };
    table.row([ui::bold(&entry.name), status, endpoint, network, detail]);
  }
  table.print();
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
    let cfg = DevnetConfig::load(&dir);
    let rt = DevnetRuntime::load(&dir);
    if cfg.is_none() && rt.is_none() {
      continue;
    }
    let running = rt.as_ref().is_some_and(DevnetRuntime::is_running);
    let live = if running && let (Some(c), Some(r)) = (&cfg, &rt) {
      Some(probe_live(&r.endpoint, &c.network_id, c.indexer))
    } else {
      None
    };
    entries.push(StatusEntry {
      name,
      dir,
      cfg,
      rt,
      running,
      live,
    });
  }

  let project_dev = detect_project_dev_lock();

  if args.json {
    print_status_json(&entries, project_dev.as_ref());
    return Ok(());
  }

  if entries.is_empty() && project_dev.is_none() {
    if style.is_rich_tty() {
      crate::outln!("{}", ui::info("no running devnets"));
      ui::print_next_steps(&[
        ("start foreground", "pact devnet start"),
        ("start background", "pact devnet start -d"),
      ]);
    } else {
      crate::outln!("No devnet is running. Start one with `pact devnet start` (or `-d` for background).");
    }
    return Ok(());
  }

  if style.is_rich_tty() {
    for (idx, entry) in entries.iter().enumerate() {
      print_status_rich(entry, idx == 0);
    }
    if let Some(pdev) = project_dev {
      let title = format!(
        "Project ({})  {}  {}",
        ui::dim("pact dev"),
        ui::badge_ok("running"),
        ui::dim(&format!("pid {}", pdev.pid))
      );
      if entries.is_empty() {
        ui::print_header(&title);
      } else {
        ui::print_section(&title);
      }
      ui::print_kv("Endpoint", &ui::url(&pdev.endpoint), 10);
      ui::print_kv("Project", &ui::path(&pdev.root), 10);
    }
    return Ok(());
  }

  for entry in &entries {
    print_status(entry, style);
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

struct StatusEntry {
  name: String,
  dir: PathBuf,
  cfg: Option<DevnetConfig>,
  rt: Option<DevnetRuntime>,
  running: bool,
  live: Option<LiveProbe>,
}

fn print_status_json(entries: &[StatusEntry], project_dev: Option<&DevLockInfo>) {
  let devnets: Vec<Value> = entries
    .iter()
    .map(|entry| {
      let StatusEntry {
        name,
        dir,
        cfg,
        rt,
        running,
        live,
      } = entry;
      let mut obj = cfg.as_ref().map_or_else(
        || json!({ "name": name }),
        |c| serde_json::to_value(c).unwrap_or_else(|_| json!({ "name": name })),
      );
      obj["running"] = json!(running);
      obj["log_path"] = json!(
        rt.as_ref()
          .map_or_else(|| dir.join("devnet.log"), |r| r.log_path.clone())
          .to_string_lossy()
      );
      if let Some(r) = rt {
        obj["pid"] = json!(r.pid);
        obj["port"] = json!(r.port);
        obj["endpoint"] = json!(r.endpoint);
        obj["explorer"] = json!(format!("{}/explorer", r.endpoint));
        obj["started_at"] = json!(r.started_at);
        if let Some(g) = &r.graphql {
          obj["graphql"] = json!(g);
        }
      }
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
    "project_dev": project_dev.map(|p| json!({
      "pid": p.pid,
      "port": p.port,
      "endpoint": p.endpoint,
      "root": p.root,
    })),
  });
  crate::outln!("{payload:#}");
}

fn print_status_rich(entry: &StatusEntry, first: bool) {
  let StatusEntry {
    name,
    dir,
    cfg,
    rt,
    running,
    live,
  } = entry;
  let running = *running;
  let badge = if running {
    ui::badge_ok("running")
  } else {
    ui::badge_fail("stopped")
  };
  let pid_part = rt.as_ref().filter(|_| running).map_or_else(String::new, |r| {
    let uptime = if r.started_at > 0 {
      format!(" · up {}", format_uptime(unix_now().saturating_sub(r.started_at)))
    } else {
      String::new()
    };
    format!("  {}", ui::dim(&format!("pid {}{uptime}", r.pid)))
  });
  let title = format!("Devnet {}  {badge}{pid_part}", ui::cyan(name));
  if first {
    ui::print_header(&title);
  } else {
    ui::print_section(&title);
  }
  if let Some(c) = cfg {
    let kw = 10;
    let endpoint = rt
      .as_ref()
      .map_or_else(|| format!("http://127.0.0.1:{}", c.port), |r| r.endpoint.clone());
    let chain_word = if c.chains == 1 { "chain" } else { "chains" };
    ui::print_kv(
      "Endpoint",
      &format!(
        "{}  {}",
        ui::url(&endpoint),
        ui::dim(&format!("({} {chain_word} · {})", c.chains, c.network_id))
      ),
      kw,
    );
    if running {
      ui::print_kv("Explorer", &ui::url(&format!("{endpoint}/explorer")), kw);
    }
    if let Some(info) = live {
      let mut parts = vec![c.mining.clone()];
      if let Some(h) = info.height {
        parts.push(format!("cut height {}", ui::number(&ui::format_int(h))));
      }
      if let Some(txs) = info.tx_count {
        parts.push(format!("{} indexed txs", ui::number(&ui::format_int(txs))));
      }
      ui::print_kv("Mining", &parts.join(&ui::dim(" · ")), kw);
    }
    if let Some(gql) = rt.as_ref().and_then(|r| r.graphql.as_ref()) {
      ui::print_kv("Indexer", &ui::url(gql), kw);
    }
    let log_path = rt
      .as_ref()
      .map_or_else(|| dir.join("devnet.log"), |r| r.log_path.clone());
    ui::print_kv(
      "Storage",
      &format!(
        "{}  {}  {}",
        if c.persist { "persisted" } else { "ephemeral" },
        ui::dim("·"),
        ui::path(&ui::rel_path(&log_path))
      ),
      kw,
    );
  }
}

fn print_status(entry: &StatusEntry, style: Style) {
  let StatusEntry {
    name,
    dir,
    cfg,
    rt,
    running,
    live,
  } = entry;
  let running = *running;
  let badge = if running {
    style.pass("running")
  } else {
    style.dim("stopped")
  };
  let pid_part = rt.as_ref().filter(|_| running).map_or_else(String::new, |r| {
    let uptime = if r.started_at > 0 {
      format!("  up {}", format_uptime(unix_now().saturating_sub(r.started_at)))
    } else {
      String::new()
    };
    format!("  pid {}{uptime}", r.pid)
  });
  crate::outln!("{name}  [{badge}]{pid_part}");
  if let Some(c) = cfg {
    let endpoint = rt
      .as_ref()
      .map_or_else(|| format!("http://127.0.0.1:{}", c.port), |r| r.endpoint.clone());
    crate::outln!("  Endpoint  {endpoint} ({} chains, `{}`)", c.chains, c.network_id);
    if running {
      crate::outln!("  Explorer  {endpoint}/explorer");
    }
    if let Some(info) = live {
      use std::fmt::Write as _;
      let mut chain_line = format!("  Mining    {}", c.mining);
      if let Some(h) = info.height {
        let _ = write!(chain_line, "  ·  cut height {h}");
      }
      if let Some(txs) = info.tx_count {
        let _ = write!(chain_line, "  ·  {txs} indexed txs");
      }
      crate::outln!("{chain_line}");
    }
    if let Some(gql) = rt.as_ref().and_then(|r| r.graphql.as_ref()) {
      crate::outln!("  Indexer   {gql}");
    }
    let log_path = rt
      .as_ref()
      .map_or_else(|| dir.join("devnet.log"), |r| r.log_path.clone());
    crate::outln!(
      "  Storage   {}  ·  logs {}",
      if c.persist { "persisted" } else { "ephemeral" },
      log_path.display()
    );
  }
}

fn show_accounts(args: &AccountsArgs, style: Style) {
  if args.json {
    show_accounts_json(args);
    return;
  }
  if style.is_rich_tty() {
    show_accounts_rich(args);
    return;
  }
  crate::outln!("{}", style.pass("Genesis accounts (funded on all chains):"));
  for i in 0..10 {
    let label = format!("sender{i:02}");
    if let Some(kp) = pactbox_project::DevAccount::genesis(&label) {
      crate::outln!("  {label}    public {}  secret {}", kp.public, kp.secret);
    }
  }
  if let Some((name, derived)) = load_project_accounts(args.network.as_deref())
    && !derived.is_empty()
  {
    crate::outln!("\n{}", style.pass(&format!("Project accounts ({name}):")));
    for a in &derived {
      crate::outln!("  {:<10}  {}  secret {}", a.name, a.account, a.secret);
    }
  }
}

fn load_project_accounts(network: Option<&str>) -> Option<(String, Vec<pactbox_project::DevAccount>)> {
  let cwd = std::env::current_dir().ok()?;
  let root = find_root(&cwd)?;
  let files = ProjectFiles::load(&root).ok()?;
  let name = select_manifest_network(&files.manifest, network, true).ok()?;
  let net = files.manifest.networks.get(&name)?;
  let project = files.manifest.project.as_ref().map_or("", |p| p.name.as_str());
  Some((name, dev_accounts(project, net)))
}

fn is_genesis_sender(name: &str) -> bool {
  name
    .strip_prefix("sender")
    .is_some_and(|rest| rest.len() == 2 && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn show_accounts_json(args: &AccountsArgs) {
  let genesis: Vec<Value> = (0..10)
    .filter_map(|i| {
      let label = format!("sender{i:02}");
      pactbox_project::DevAccount::genesis(&label).map(|kp| {
        json!({
          "name": kp.name,
          "account": kp.account,
          "public": kp.public,
          "secret": kp.secret,
          "scheme": kp.scheme.name(),
        })
      })
    })
    .collect();
  let mut payload = json!({ "genesis": genesis });
  if let Some((name, derived)) = load_project_accounts(args.network.as_deref()) {
    let project: Vec<Value> = derived
      .iter()
      .filter(|a| !is_genesis_sender(&a.name))
      .map(|a| {
        json!({
          "name": a.name,
          "account": a.account,
          "public": a.public,
          "secret": a.secret,
          "scheme": a.scheme.name(),
        })
      })
      .collect();
    payload["network"] = json!(name);
    payload["project"] = json!(project);
  }
  crate::outln!("{payload:#}");
}

fn show_accounts_rich(args: &AccountsArgs) {
  ui::print_header("Genesis Accounts");
  if args.secrets {
    let mut table = ui::Table::new(&["Name", "Public", "Secret"]);
    for i in 0..10 {
      let label = format!("sender{i:02}");
      if let Some(kp) = pactbox_project::DevAccount::genesis(&label) {
        table.row([ui::bold(&label), ui::cyan(&kp.public), kp.secret]);
      }
    }
    for line in table.render_for_width(usize::MAX) {
      crate::outln!("{line}");
    }
  } else {
    let mut table = ui::Table::new(&["Name", "Account", "Key"]).flex(1);
    table.row([
      ui::bold("sender00–09"),
      "10 genesis accounts (funded on all chains)".to_owned(),
      ui::dim("hidden (--secrets)"),
    ]);
    table.print();
  }

  if let Some((name, derived)) = load_project_accounts(args.network.as_deref()) {
    let project_only: Vec<_> = derived.into_iter().filter(|a| !is_genesis_sender(&a.name)).collect();
    if !project_only.is_empty() {
      ui::print_section(&format!("Project Accounts ({name})"));
      if args.secrets {
        let mut table = ui::Table::new(&["Name", "Account", "Secret"]);
        for a in &project_only {
          table.row([ui::bold(&a.name), ui::cyan(&a.account), a.secret.clone()]);
        }
        for line in table.render_for_width(usize::MAX) {
          crate::outln!("{line}");
        }
      } else {
        let mut table = ui::Table::new(&["Name", "Account", "Key"]).flex(1);
        for a in &project_only {
          table.row([
            ui::bold(&a.name),
            ui::cyan(&ui::short_hex(&a.account, 12, 8)),
            ui::dim("hidden (--secrets)"),
          ]);
        }
        table.print();
      }
    }
  }
}

fn logs(args: &LogsArgs) -> Result<(), String> {
  let log_path = if let Some(explicit_name) = &args.name {
    let dir = instance_dir(explicit_name)?;
    let devnet_log = dir.join("devnet.log");
    if devnet_log.is_file() {
      devnet_log
    } else {
      return Err(format!(
        "no log file for devnet `{explicit_name}` ({}); start it first",
        devnet_log.display()
      ));
    }
  } else {
    let default_log = instance_dir(DEFAULT_INSTANCE)?.join("devnet.log");
    if default_log.is_file() {
      default_log
    } else if let Some(project_log) = detect_project_log() {
      project_log
    } else {
      return Err(format!(
        "no log file for devnet `{DEFAULT_INSTANCE}` ({}); start a devnet first",
        default_log.display()
      ));
    }
  };

  let mut file = File::open(&log_path).map_err(|e| format!("{}: {e}", log_path.display()))?;
  let mut pos = file.metadata().map_or(0, |m| m.len());
  let mut file_id = file_identity(&file);
  let tail = read_tail_from_file(&mut file, pos, args.lines)?;
  if !tail.is_empty() {
    crate::out!("{tail}");
  }
  if !args.follow {
    return Ok(());
  }

  let mut buf = Vec::new();
  loop {
    std::thread::sleep(Duration::from_millis(200));
    let meta = std::fs::metadata(&log_path).ok();
    let rotated = meta
      .as_ref()
      .is_some_and(|m| m.len() < pos || file_id.is_some_and(|id| metadata_rotated(m, id)));
    if rotated && let Ok(reopened) = File::open(&log_path) {
      file = reopened;
      file_id = file_identity(&file);
      pos = 0;
    }
    let len = file.metadata().map_or(pos, |m| m.len());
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

#[cfg(unix)]
fn file_identity(file: &File) -> Option<(u64, u64)> {
  use std::os::unix::fs::MetadataExt as _;
  file.metadata().ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn file_identity(_file: &File) -> Option<(u64, u64)> {
  None
}

#[cfg(unix)]
fn metadata_rotated(meta: &std::fs::Metadata, prev: (u64, u64)) -> bool {
  use std::os::unix::fs::MetadataExt as _;
  (meta.dev(), meta.ino()) != prev
}

#[cfg(not(unix))]
fn metadata_rotated(_meta: &std::fs::Metadata, _prev: (u64, u64)) -> bool {
  false
}

fn reset(args: &ResetArgs, style: Style) -> Result<(), String> {
  let dir = instance_dir(&args.name)?;
  let saved = DevnetConfig::load(&dir);
  let _ = stop_one(&args.name, style, false)?;
  if dir.exists() {
    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
  }
  if style.is_rich_tty() {
    crate::outln!("{}", ui::success(&format!("Reset devnet {}", ui::cyan(&args.name))));
  } else {
    crate::outln!("{} `{}`", style.pass("Reset devnet"), args.name);
  }
  if args.start {
    let start_args = match saved {
      Some(cfg) => cfg.to_start_args(true),
      None => StartArgs {
        name: args.name.clone(),
        network: None,
        chains: None,
        network_id: None,
        port: None,
        mining: None,
        post_quantum: false,
        evm: false,
        services: ServiceFlags::default(),
        storage: StorageFlags {
          persist: false,
          fresh: true,
        },
        process: ProcessFlags {
          detach: true,
          ..ProcessFlags::default()
        },
        project_root: None,
      },
    };
    start(&start_args, style)?;
  }
  Ok(())
}

/// Running local devnet metadata discovered from `~/.pact/devnet/<name>` or `.pact/dev.lock`.
#[derive(Clone, Debug)]
pub(crate) struct ActiveDevnet {
  pub(crate) endpoint: String,
  pub(crate) network_id: String,
  pub(crate) chains: Vec<pactbox_chainweb_version::ChainId>,
}

fn probe_active_devnet(
  endpoint: String,
  fallback_network_id: Option<String>,
  fallback_chains: Option<u32>,
) -> ActiveDevnet {
  let info = http_json("GET", &endpoint, "/info", None).ok();
  let network_id = info
    .as_ref()
    .and_then(|v| {
      v.get("nodeApiVersion")
        .and_then(|_| v.get("nodeVersion"))
        .and_then(Value::as_str)
    })
    .map(ToOwned::to_owned)
    .or(fallback_network_id)
    .unwrap_or_else(|| "development".to_owned());
  let chains = info
    .as_ref()
    .and_then(|v| v.get("nodeChains").and_then(Value::as_array))
    .map(|arr| {
      arr
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|s| s.parse::<u32>().ok())
        .map(pactbox_chainweb_version::ChainId)
        .collect::<Vec<_>>()
    })
    .filter(|c| !c.is_empty())
    .unwrap_or_else(|| {
      fallback_chains
        .and_then(|n| ChainGraph::parse(&n.to_string()))
        .map_or_default(|g| g.chains().collect())
    });
  ActiveDevnet {
    endpoint,
    network_id,
    chains,
  }
}

/// Discovers a running local devnet instance (by explicit `--devnet NAME`,
/// active project `.pact/dev.lock`, or running `default` devnet).
pub(crate) fn active_devnet(explicit_name: Option<&str>) -> Result<Option<ActiveDevnet>, String> {
  if let Some(name) = explicit_name {
    let dir = instance_dir(name)?;
    if let Some(rt) = DevnetRuntime::load(&dir)
      && rt.is_running()
    {
      let cfg = DevnetConfig::load(&dir);
      return Ok(Some(probe_active_devnet(
        rt.endpoint,
        cfg.as_ref().map(|c| c.network_id.clone()),
        cfg.as_ref().map(|c| c.chains),
      )));
    }
    return Err(format!(
      "devnet `{name}` is not running (start it with `pact devnet start --name {name}`)"
    ));
  }
  if let Some(pdev) = detect_project_dev_lock()
    && !pdev.endpoint.is_empty()
  {
    return Ok(Some(probe_active_devnet(pdev.endpoint, None, None)));
  }
  let dir = instance_dir(DEFAULT_INSTANCE)?;
  if let Some(rt) = DevnetRuntime::load(&dir)
    && rt.is_running()
  {
    let cfg = DevnetConfig::load(&dir);
    return Ok(Some(probe_active_devnet(
      rt.endpoint,
      cfg.as_ref().map(|c| c.network_id.clone()),
      cfg.as_ref().map(|c| c.chains),
    )));
  }
  if health_check_ok(DEFAULT_PORT) {
    return Ok(Some(probe_active_devnet(
      format!("http://127.0.0.1:{DEFAULT_PORT}"),
      None,
      None,
    )));
  }
  Ok(None)
}

fn resolve_target_endpoint(target: &TargetArgs) -> Result<String, String> {
  if let Some(url) = &target.url {
    return Ok(url.trim_end_matches('/').to_owned());
  }
  if let Some(explicit_name) = &target.name {
    let dir = instance_dir(explicit_name)?;
    if let Some(rt) = DevnetRuntime::load(&dir)
      && rt.is_running()
    {
      return Ok(rt.endpoint);
    }
    return Err(format!(
      "devnet `{explicit_name}` is not running (start it with `pact devnet start --name {explicit_name}`)"
    ));
  }
  let dir = instance_dir(DEFAULT_INSTANCE)?;
  if let Some(rt) = DevnetRuntime::load(&dir)
    && rt.is_running()
  {
    return Ok(rt.endpoint);
  }
  if let Some(pdev) = detect_project_dev_lock() {
    return Ok(pdev.endpoint);
  }
  if health_check_ok(DEFAULT_PORT) {
    return Ok(format!("http://127.0.0.1:{DEFAULT_PORT}"));
  }
  Err(format!(
    "no running devnet `{DEFAULT_INSTANCE}` found (start one with `pact devnet start` or pass `--url`)"
  ))
}

fn mine(args: &MineArgs, style: Style) -> Result<(), String> {
  if args.count == 0 {
    return Err("count must be at least 1".to_owned());
  }
  let endpoint = resolve_target_endpoint(&args.target)?;
  let info = http_json("GET", &endpoint, "/info", None)?;
  let all_chains: Vec<String> = info
    .get("nodeChains")
    .and_then(Value::as_array)
    .map(|arr| arr.iter().filter_map(Value::as_str).map(ToOwned::to_owned).collect())
    .filter(|v: &Vec<String>| !v.is_empty())
    .unwrap_or_else(|| vec!["0".to_owned()]);

  if let Some(ch) = args.chain
    && all_chains.len() > 1
  {
    eprintln!(
      "pact devnet: note: Chainweb advances all {} chains in lockstep (--chain {ch} triggers full-graph rounds)",
      all_chains.len()
    );
  }

  let mut map = serde_json::Map::new();
  for ch in &all_chains {
    map.insert(ch.clone(), json!(args.count));
  }
  let body = Value::Object(map).to_string();
  let (status, resp) = http_request("POST", &endpoint, "/make-blocks", Some(&body))?;
  if !(200..300).contains(&status) {
    return Err(format!("POST /make-blocks failed (HTTP {status}): {resp}"));
  }
  let block_word = if args.count == 1 { "block" } else { "blocks" };
  let chain_word = if all_chains.len() == 1 { "chain" } else { "chains" };
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!(
        "Mined {} {block_word} across {} {chain_word}",
        ui::number(&args.count.to_string()),
        ui::number(&all_chains.len().to_string()),
      ))
    );
  } else {
    crate::outln!(
      "{} {} {block_word} across {} {chain_word}",
      style.pass("Mined"),
      args.count,
      all_chains.len(),
    );
  }
  Ok(())
}

fn snapshot(args: &TargetArgs, style: Style) -> Result<(), String> {
  let endpoint = resolve_target_endpoint(args)?;
  let resp = http_json("POST", &endpoint, "/dev/snapshot", Some("{}"))?;
  let id = resp
    .get("id")
    .and_then(Value::as_u64)
    .ok_or_else(|| format!("unexpected response from /dev/snapshot: {resp}"))?;
  if style.is_rich_tty() {
    crate::outln!("{}", ui::success(&format!("Snapshot {}", ui::number(&id.to_string()))));
  } else {
    crate::outln!("{} {id}", style.pass("Snapshot"));
  }
  Ok(())
}

fn revert(args: &RevertArgs, style: Style) -> Result<(), String> {
  let endpoint = resolve_target_endpoint(&args.target)?;
  let body = json!({ "id": args.id }).to_string();
  let _ = http_json("POST", &endpoint, "/dev/revert", Some(&body))?;
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!("Reverted to snapshot {}", ui::number(&args.id.to_string())))
    );
  } else {
    crate::outln!("{} {}", style.pass("Reverted to snapshot"), args.id);
  }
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
  if style.is_rich_tty() {
    crate::outln!(
      "{}",
      ui::success(&format!("Devnet clock: {} µs", ui::number(&time.to_string())))
    );
  } else {
    crate::outln!("{} {time} µs", style.pass("Devnet clock:"));
  }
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

fn detect_project_dev_lock() -> Option<DevLockInfo> {
  let cwd = std::env::current_dir().ok()?;
  let root = find_root(&cwd)?;
  let info = DevLockInfo::load(&root.join(".pact").join("dev.lock"))?;
  info.is_live().then_some(info)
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

pub(crate) fn http_request(
  method: &str,
  endpoint: &str,
  path: &str,
  body: Option<&str>,
) -> Result<(u16, String), String> {
  let url = format!("{}{path}", endpoint.trim_end_matches('/'));
  let agent = http_agent(Duration::from_secs(10));
  let mut resp = match method {
    "GET" => agent
      .get(&url)
      .header("Accept", "application/json")
      .call()
      .map_err(|e| format!("cannot connect to {endpoint}: {e}"))?,
    "POST" => agent
      .post(&url)
      .header("Content-Type", "application/json")
      .header("Accept", "application/json")
      .send(body.unwrap_or(""))
      .map_err(|e| format!("cannot connect to {endpoint}: {e}"))?,
    _ => return Err(format!("unsupported HTTP method {method}")),
  };
  let status = resp.status().as_u16();
  let text = resp
    .body_mut()
    .with_config()
    .limit(MAX_HTTP_BODY)
    .read_to_string()
    .map_err(|e| format!("read from {endpoint}: {e}"))?;
  Ok((status, text))
}

pub(crate) fn http_json(method: &str, endpoint: &str, path: &str, body: Option<&str>) -> Result<Value, String> {
  let (status, text) = http_request(method, endpoint, path, body)?;
  let parsed: Value =
    serde_json::from_str(&text).map_err(|_| format!("{method} {path} returned HTTP {status}: {text}"))?;
  if !(200..300).contains(&status) {
    let msg = parsed.get("error").and_then(Value::as_str).unwrap_or(&text);
    return Err(format!("{method} {path} failed (HTTP {status}): {msg}"));
  }
  Ok(parsed)
}

/// Reads the last `lines` lines of `path` by seeking backwards from EOF in chunks
/// rather than loading the entire file into memory.
fn read_tail(path: &Path, lines: usize) -> Result<String, String> {
  let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
  let len = file.metadata().map_or(0, |m| m.len());
  read_tail_from_file(&mut file, len, lines)
}

fn read_tail_from_file(file: &mut File, len: u64, lines: usize) -> Result<String, String> {
  const CHUNK: u64 = 8192;
  if lines == 0 || len == 0 {
    return Ok(String::new());
  }
  let mut pos = len;
  let mut collected: Vec<u8> = Vec::new();
  let mut newlines = 0usize;
  let mut buf = vec![0u8; usize::try_from(CHUNK).unwrap_or(8192)];

  while pos > 0 && newlines <= lines {
    let read_len = pos.min(CHUNK);
    pos -= read_len;
    file.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    let n = usize::try_from(read_len).unwrap_or(0);
    file.read_exact(&mut buf[..n]).map_err(|e| e.to_string())?;
    for &b in &buf[..n] {
      if b == b'\n' {
        newlines += 1;
      }
    }
    let mut next = Vec::with_capacity(n + collected.len());
    next.extend_from_slice(&buf[..n]);
    next.extend_from_slice(&collected);
    collected = next;
  }

  let text = String::from_utf8_lossy(&collected);
  let all: Vec<&str> = text.lines().collect();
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

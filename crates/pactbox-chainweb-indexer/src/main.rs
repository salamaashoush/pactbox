//! `pactbox-chainweb-indexer`: the index of a remote node's chain, kept by
//! following the node's REST API, served as the Kadena GraphQL API on
//! `/graphql` and, when asked, as chainweb-data's endpoints.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use pactbox_chainweb_indexer::graphql::{self, Api};
use pactbox_chainweb_indexer::ui::{self, ColorMode};
use pactbox_chainweb_indexer::{Config, Indexer, Metrics, Reader, RemoteSource, RemoteState, Snapshot, query, rest};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_version::ChainwebVersion;

const STATUS_POLL_SECS: u64 = 5;
const HEARTBEAT_TICKS: u32 = 6;
const KNOWN_NETWORKS: &str = "mainnet01, testnet04, testnet06, development, recap-development";

#[derive(Debug, Parser)]
#[command(
  name = "pactbox-chainweb-indexer",
  version,
  about = "Index a Chainweb node's canonical chain and serve GraphQL & REST APIs",
  styles = ui::clap_styles(),
  max_term_width = 100
)]
struct Args {
  /// Network to index: mainnet01, testnet04, testnet06, development, or recap-development.
  #[arg(long, value_name = "NETWORK", help_heading = "Network & Source")]
  chainweb_version: String,

  /// Node service API base URL (e.g. `http://localhost:1848`).
  #[arg(long, value_name = "URL", help_heading = "Network & Source")]
  node: String,

  /// Path to the SQLite index database file.
  #[arg(long, value_name = "PATH", help_heading = "Storage & Indexing")]
  indexer_database: PathBuf,

  /// Lowest block height indexed on every chain (defaults to the `pact5` fork height).
  #[arg(long, value_name = "HEIGHT", help_heading = "Storage & Indexing")]
  indexer_floor: Option<u64>,

  /// Index full history starting from each chain's genesis height.
  #[arg(long, help_heading = "Storage & Indexing")]
  from_genesis: bool,

  #[command(flatten)]
  server: ServerArgs,

  /// When to use terminal colours: auto, always, or never.
  #[arg(
    long,
    value_enum,
    global = true,
    value_name = "WHEN",
    default_value_t = ColorMode::Auto,
    help_heading = "Output"
  )]
  color: ColorMode,

  /// Suppress startup banner, sync status summaries, and HTTP access logs.
  #[arg(short, long, global = true, help_heading = "Output")]
  quiet: bool,
}

#[derive(Debug, clap::Args)]
struct ServerArgs {
  /// Network interface address to bind.
  #[arg(
    long,
    value_name = "ADDR",
    default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST),
    help_heading = "Server"
  )]
  service_interface: IpAddr,

  /// TCP port for GraphQL, Explorer, Prometheus metrics, and optional REST endpoints.
  #[arg(long, value_name = "PORT", default_value_t = 3000, help_heading = "Server")]
  service_port: u16,

  /// Also serve chainweb-data REST endpoints (`/txs/...`, `/stats`, `/coins`).
  #[arg(long, help_heading = "Server")]
  enable_indexer_rest: bool,

  /// Disable the built-in Chainweb Explorer UI at `/explorer`.
  #[arg(long, help_heading = "Server")]
  no_explorer: bool,
}

#[derive(Debug)]
struct CliError {
  message: String,
  hints: Vec<(&'static str, String)>,
}

impl CliError {
  fn new(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
      hints: Vec::new(),
    }
  }

  fn with_hint(mut self, label: &'static str, hint: impl Into<String>) -> Self {
    self.hints.push((label, hint.into()));
    self
  }

  fn print(&self) {
    if self.hints.is_empty() {
      ui::print_error(&self.message);
    } else {
      let pairs: Vec<(&str, &str)> = self.hints.iter().map(|(k, v)| (*k, v.as_str())).collect();
      ui::print_error_with_try(&self.message, &pairs);
    }
  }
}

#[derive(Debug)]
struct StartupInfo {
  network: String,
  chains: usize,
  history_label: String,
  address: SocketAddr,
  explorer_enabled: bool,
  rest_enabled: bool,
  node: String,
  database: PathBuf,
  db_size_bytes: Option<u64>,
  existing_blocks: u64,
  existing_txs: u64,
  existing_chains: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StatusUpdate {
  Syncing {
    synced: usize,
    total_chains: usize,
    blocks: u64,
    txs: u64,
    events: u64,
    lag: u64,
    height: u64,
  },
  CaughtUp {
    synced: usize,
    total_chains: usize,
    height: u64,
    blocks: u64,
    txs: u64,
    events: u64,
  },
  Following {
    synced: usize,
    total_chains: usize,
    height: u64,
    new_blocks: u64,
    new_txs: u64,
  },
  Reorg {
    handled: u64,
    total: u64,
    height: u64,
  },
}

#[derive(Debug, Default)]
struct StatusTracker {
  expected_chains: usize,
  caught_up: bool,
  last_blocks: u64,
  last_txs: u64,
  last_reorgs: u64,
  ticks_since_heartbeat: u32,
}

impl StatusTracker {
  fn new(expected_chains: usize) -> Self {
    Self {
      expected_chains: expected_chains.max(1),
      ..Self::default()
    }
  }

  fn poll(&mut self, snap: &Snapshot) -> Vec<StatusUpdate> {
    let mut updates = Vec::new();
    if snap.reorgs > self.last_reorgs {
      let handled = snap.reorgs.saturating_sub(self.last_reorgs);
      self.last_reorgs = snap.reorgs;
      updates.push(StatusUpdate::Reorg {
        handled,
        total: snap.reorgs,
        height: snap.max_indexed_height().unwrap_or(0),
      });
    }
    if snap.chains.is_empty() {
      return updates;
    }

    let total_chains = snap.chains.len().max(self.expected_chains);
    let synced = snap.synced_chains();
    let height = snap.max_indexed_height().unwrap_or(0);
    let now_caught_up = snap.is_caught_up(self.expected_chains);
    let block_delta = snap.blocks_indexed.saturating_sub(self.last_blocks);
    let tx_delta = snap.transactions_indexed.saturating_sub(self.last_txs);

    if now_caught_up && !self.caught_up {
      self.caught_up = true;
      self.last_blocks = snap.blocks_indexed;
      self.last_txs = snap.transactions_indexed;
      self.ticks_since_heartbeat = 0;
      updates.push(StatusUpdate::CaughtUp {
        synced,
        total_chains,
        height,
        blocks: snap.blocks_indexed,
        txs: snap.transactions_indexed,
        events: snap.events_indexed,
      });
    } else if !now_caught_up && (block_delta > 0 || self.caught_up) {
      self.caught_up = false;
      self.last_blocks = snap.blocks_indexed;
      self.last_txs = snap.transactions_indexed;
      self.ticks_since_heartbeat = 0;
      updates.push(StatusUpdate::Syncing {
        synced,
        total_chains,
        blocks: snap.blocks_indexed,
        txs: snap.transactions_indexed,
        events: snap.events_indexed,
        lag: snap.total_lag(),
        height,
      });
    } else if now_caught_up && block_delta > 0 {
      self.ticks_since_heartbeat = self.ticks_since_heartbeat.saturating_add(1);
      if self.ticks_since_heartbeat >= HEARTBEAT_TICKS {
        self.last_blocks = snap.blocks_indexed;
        self.last_txs = snap.transactions_indexed;
        self.ticks_since_heartbeat = 0;
        updates.push(StatusUpdate::Following {
          synced,
          total_chains,
          height,
          new_blocks: block_delta,
          new_txs: tx_delta,
        });
      }
    }
    updates
  }
}

fn main() -> ExitCode {
  let args = Args::parse();
  ui::init(args.color, args.quiet);
  match run(&args) {
    Ok(()) => ExitCode::SUCCESS,
    Err(err) => {
      err.print();
      ExitCode::FAILURE
    },
  }
}

fn history_label(args: &Args) -> String {
  if let Some(floor) = args.indexer_floor {
    format!("from height {}", ui::format_int(floor))
  } else if args.from_genesis {
    "from genesis".to_owned()
  } else {
    "from pact5".to_owned()
  }
}

fn access_log_mode() -> AccessLog {
  if ui::is_quiet() {
    AccessLog::Off
  } else if ui::is_rich_tty() {
    AccessLog::pretty_stdout(console::colors_enabled())
  } else {
    AccessLog::Stdout
  }
}

fn inspect_database(args: &Args, version: &ChainwebVersion, reader: &Reader, address: SocketAddr) -> StartupInfo {
  let summaries = reader.read(query::chains).unwrap_or_default();
  let existing_blocks: u64 = summaries.iter().map(|c| c.blocks).sum();
  let existing_txs: u64 = summaries.iter().map(|c| c.transactions).sum();
  let existing_chains = summaries.iter().filter(|c| c.head.is_some()).count();
  let db_size_bytes = std::fs::metadata(&args.indexer_database).ok().map(|m| m.len());
  StartupInfo {
    network: version.name.clone(),
    chains: version.graph.order(),
    history_label: history_label(args),
    address,
    explorer_enabled: !args.server.no_explorer,
    rest_enabled: args.server.enable_indexer_rest,
    node: args.node.clone(),
    database: args.indexer_database.clone(),
    db_size_bytes,
    existing_blocks,
    existing_txs,
    existing_chains,
  }
}

fn format_startup_banner(info: &StartupInfo, rich: bool) -> Vec<String> {
  let chain_word = if info.chains == 1 { "chain" } else { "chains" };
  let graphql_url = format!("http://{}/graphql", info.address);
  let explorer_url = format!("http://{}/explorer", info.address);
  let rest_url = format!("http://{}/stats", info.address);
  let metrics_url = format!("http://{}/metrics", info.address);
  let db_display = ui::rel_path(&info.database);

  if !rich {
    let mut lines = vec![
      format!(
        "Chainweb Indexer ({}, {} {chain_word}, {})",
        info.network, info.chains, info.history_label
      ),
      format!("  GraphQL:   {graphql_url}"),
    ];
    if info.explorer_enabled {
      lines.push(format!("  Explorer:  {explorer_url}"));
    }
    lines.extend([
      format!(
        "  REST API:  {}",
        if info.rest_enabled {
          rest_url.as_str()
        } else {
          "disabled"
        }
      ),
      format!("  Metrics:   {metrics_url}"),
      format!("  Node:      {}", info.node),
      format!("  Database:  {db_display}"),
    ]);
    if info.existing_blocks > 0 {
      lines.push(format!(
        "  Indexed:   {} blocks, {} txs across {} chains",
        info.existing_blocks, info.existing_txs, info.existing_chains
      ));
    }
    return lines;
  }

  let kw = 10;
  let subtitle = format!("{} {chain_word} · {}", info.chains, info.history_label);
  let header = format!(
    "{} {}  {}  {}  {}",
    ui::glyph_arrow(),
    ui::bold("Chainweb Indexer"),
    ui::cyan(&info.network),
    ui::badge_ok("serving"),
    ui::dim(&subtitle),
  );
  let rest_val = if info.rest_enabled {
    format!("{}  {}", ui::url(&rest_url), ui::dim("(/txs/..., /coins)"))
  } else {
    ui::dim("disabled (--enable-indexer-rest)")
  };
  let db_meta = format_db_meta(info);
  let db_val = if db_meta.is_empty() {
    ui::path(&db_display)
  } else {
    format!("{}  {}", ui::path(&db_display), ui::dim(&db_meta))
  };

  let mut lines = vec![header, ui::format_kv("GraphQL", &ui::url(&graphql_url), kw)];
  if info.explorer_enabled {
    lines.push(ui::format_kv("Explorer", &ui::url(&explorer_url), kw));
  }
  lines.extend([
    ui::format_kv("REST API", &rest_val, kw),
    ui::format_kv("Metrics", &ui::url(&metrics_url), kw),
    ui::format_kv("Node", &ui::url(&info.node), kw),
    ui::format_kv("Database", &db_val, kw),
    String::new(),
    ui::info("Press Ctrl-C to stop — sync status and request logs below"),
  ]);
  lines
}

fn format_db_meta(info: &StartupInfo) -> String {
  let mut parts = Vec::new();
  if let Some(bytes) = info.db_size_bytes.filter(|&b| b > 0) {
    parts.push(ui::format_bytes(bytes));
  }
  if info.existing_blocks > 0 {
    parts.push(format!("{} blocks", ui::format_int(info.existing_blocks)));
    parts.push(format!("{} txs", ui::format_int(info.existing_txs)));
  } else {
    parts.push("fresh index".to_owned());
  }
  format!("({})", parts.join(" · "))
}

fn format_status_update(update: StatusUpdate, rich: bool) -> String {
  if !rich {
    return match update {
      StatusUpdate::Syncing {
        synced,
        total_chains,
        blocks,
        txs,
        events,
        lag,
        height,
      } => format!(
        "syncing: chains={synced}/{total_chains} blocks={blocks} txs={txs} events={events} lag={lag} height={height}"
      ),
      StatusUpdate::CaughtUp {
        synced,
        total_chains,
        height,
        blocks,
        txs,
        events,
      } => {
        format!("caught-up: chains={synced}/{total_chains} height={height} blocks={blocks} txs={txs} events={events}")
      },
      StatusUpdate::Following {
        synced,
        total_chains,
        height,
        new_blocks,
        new_txs,
      } => {
        format!("following: chains={synced}/{total_chains} height={height} new_blocks={new_blocks} new_txs={new_txs}")
      },
      StatusUpdate::Reorg { handled, total, height } => {
        format!("reorg: handled={handled} total={total} height={height}")
      },
    };
  }

  let sep = ui::dim(" · ");
  match update {
    StatusUpdate::Syncing {
      synced,
      total_chains,
      blocks,
      txs,
      lag,
      height,
      ..
    } => format!(
      "{} {} {}/{} chains{sep}{} blocks{sep}{} txs{sep}{}{sep}height {}",
      ui::glyph_info(),
      ui::cyan(&format!("{:<9}", "Syncing")),
      ui::number(&synced.to_string()),
      total_chains,
      ui::number(&ui::format_int(blocks)),
      ui::number(&ui::format_int(txs)),
      ui::yellow(&format!("{} behind", ui::format_int(lag))),
      ui::number(&ui::format_int(height)),
    ),
    StatusUpdate::CaughtUp {
      synced,
      total_chains,
      height,
      blocks,
      txs,
      ..
    } => format!(
      "{} {} {}/{} chains{sep}height {}{sep}{} blocks{sep}{} txs",
      ui::glyph_ok(),
      ui::green(&format!("{:<9}", "Caught up")),
      ui::number(&synced.to_string()),
      total_chains,
      ui::number(&ui::format_int(height)),
      ui::number(&ui::format_int(blocks)),
      ui::number(&ui::format_int(txs)),
    ),
    StatusUpdate::Following {
      synced,
      total_chains,
      height,
      new_blocks,
      new_txs,
    } => format!(
      "{} {} {}/{} chains{sep}height {}{sep}+{} blocks{sep}+{} txs",
      ui::glyph_info(),
      ui::dim(&format!("{:<9}", "Following")),
      ui::number(&synced.to_string()),
      total_chains,
      ui::number(&ui::format_int(height)),
      ui::number(&ui::format_int(new_blocks)),
      ui::number(&ui::format_int(new_txs)),
    ),
    StatusUpdate::Reorg { handled, total, height } => format!(
      "{} {} {} handled (total {}){sep}height {}",
      ui::glyph_warn(),
      ui::yellow(&format!("{:<9}", "Reorg")),
      ui::number(&ui::format_int(handled)),
      ui::format_int(total),
      ui::number(&ui::format_int(height)),
    ),
  }
}

async fn report_sync_status(metrics: Arc<Metrics>, expected_chains: usize) {
  let mut tracker = StatusTracker::new(expected_chains);
  let mut ticker = tokio::time::interval(Duration::from_secs(STATUS_POLL_SECS));
  ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
  // Skip the immediate zero-delay tick so the writer has a moment to fetch heads.
  ticker.tick().await;
  loop {
    ticker.tick().await;
    let snap = metrics.snapshot();
    for update in tracker.poll(&snap) {
      ui::write_line(&format_status_update(update, ui::is_rich_tty()));
    }
  }
}

fn run(args: &Args) -> Result<(), CliError> {
  let version = ChainwebVersion::by_name(&args.chainweb_version).ok_or_else(|| {
    CliError::new(format!("unknown network `{}`", args.chainweb_version)).with_hint("networks", KNOWN_NETWORKS)
  })?;
  let chain_count = version.graph.order();
  let chains = u32::try_from(chain_count).unwrap_or(1).max(1);
  // A block is due on some chain every block delay over the chain count.
  let poll = Duration::from_micros(version.block_delay) / chains;
  let mut config = Config::new(args.indexer_database.clone(), version.clone());
  config.floor = args.indexer_floor;
  config.from_genesis = args.from_genesis;
  let source = RemoteSource::new(&args.node, &version.name, poll);
  let indexer = Indexer::start(config, source).map_err(|e| CliError::new(e.to_string()))?;
  let metrics = indexer.metrics();
  let reader = Arc::new(Reader::open(&args.indexer_database).map_err(|e| CliError::new(e.to_string()))?);
  let state = Arc::new(RemoteState::new(&args.node, &version.name));
  let log = Arc::new(access_log_mode());
  let api = Api::new(
    Arc::clone(&reader),
    Some(state),
    version.clone(),
    indexer.events(),
    args.node.clone(),
  );
  let mut router = graphql::router(api.schema(), Arc::clone(&log))
    .merge(pactbox_chainweb_indexer::metrics::router(Arc::clone(&metrics)));
  if !args.server.no_explorer {
    router = router.merge(pactbox_chainweb_indexer::explorer::router());
  }
  if args.server.enable_indexer_rest {
    router = router.merge(rest::router(Arc::clone(&reader), version.clone(), log));
  }
  let address = SocketAddr::new(args.server.service_interface, args.server.service_port);
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(|e| CliError::new(e.to_string()))?
    .block_on(async move {
      let listener = tokio::net::TcpListener::bind(address).await.map_err(|e| {
        CliError::new(format!("could not bind {address}: {e}"))
          .with_hint("port", "pass --service-port <PORT> to bind a different port")
      })?;
      let bound = listener.local_addr().unwrap_or(address);
      if !ui::is_quiet() {
        let info = inspect_database(args, &version, &reader, bound);
        for line in format_startup_banner(&info, ui::is_rich_tty()) {
          ui::write_line(&line);
        }
      }
      let status_task = (!ui::is_quiet()).then(|| tokio::spawn(report_sync_status(metrics, chain_count)));
      let served = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .map_err(|e| CliError::new(e.to_string()));
      if let Some(task) = status_task {
        task.abort();
      }
      served
    })?;
  drop(indexer);
  Ok(())
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_indexer::ChainProgress;
  use pactbox_chainweb_version::ChainId;

  use super::*;

  fn sample_startup(rest_enabled: bool, explorer_enabled: bool, existing_blocks: u64) -> StartupInfo {
    StartupInfo {
      network: "testnet06".to_owned(),
      chains: 20,
      history_label: "from pact5".to_owned(),
      address: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 3000),
      explorer_enabled,
      rest_enabled,
      node: "http://127.0.0.1:1848".to_owned(),
      database: PathBuf::from("/tmp/testnet06.sqlite"),
      db_size_bytes: Some(12 * 1024 * 1024),
      existing_blocks,
      existing_txs: existing_blocks / 4,
      existing_chains: if existing_blocks > 0 { 20 } else { 0 },
    }
  }

  #[test]
  fn cli_parses_existing_and_new_global_flags() {
    let args = Args::try_parse_from([
      "pactbox-chainweb-indexer",
      "--chainweb-version",
      "testnet06",
      "--node",
      "http://127.0.0.1:1848",
      "--indexer-database",
      "/tmp/index.sqlite",
      "--service-port",
      "4000",
      "--service-interface",
      "0.0.0.0",
      "--indexer-floor",
      "5000000",
      "--from-genesis",
      "--enable-indexer-rest",
      "--no-explorer",
      "--color",
      "never",
      "-q",
    ]);
    assert!(args.is_ok());
    let Ok(parsed) = args else { return };
    assert_eq!(parsed.chainweb_version, "testnet06");
    assert_eq!(parsed.node, "http://127.0.0.1:1848");
    assert_eq!(parsed.server.service_port, 4000);
    assert_eq!(parsed.indexer_floor, Some(5_000_000));
    assert!(parsed.from_genesis);
    assert!(parsed.server.enable_indexer_rest);
    assert!(parsed.server.no_explorer);
    assert_eq!(parsed.color, ColorMode::Never);
    assert!(parsed.quiet);
  }

  #[test]
  fn plain_startup_banner_has_zero_ansi_and_all_endpoints() {
    let lines = format_startup_banner(&sample_startup(true, true, 4000), false);
    let joined = lines.join("\n");
    assert!(!joined.contains('\x1b'));
    assert!(joined.contains("Chainweb Indexer (testnet06, 20 chains, from pact5)"));
    assert!(joined.contains("GraphQL:   http://127.0.0.1:3000/graphql"));
    assert!(joined.contains("Explorer:  http://127.0.0.1:3000/explorer"));
    assert!(joined.contains("REST API:  http://127.0.0.1:3000/stats"));
    assert!(joined.contains("Metrics:   http://127.0.0.1:3000/metrics"));
    assert!(joined.contains("Node:      http://127.0.0.1:1848"));
    assert!(joined.contains("Database:  /tmp/testnet06.sqlite"));
    assert!(joined.contains("Indexed:   4000 blocks, 1000 txs across 20 chains"));

    let no_exp = format_startup_banner(&sample_startup(true, false, 0), false).join("\n");
    assert!(!no_exp.contains("Explorer:"));
  }

  #[test]
  fn rich_startup_banner_includes_header_badge_and_aligned_rows() {
    let lines = format_startup_banner(&sample_startup(false, true, 0), true);
    let plain: Vec<String> = lines
      .iter()
      .map(|l| console::strip_ansi_codes(l).into_owned())
      .collect();
    assert!(plain[0].starts_with("▸ Chainweb Indexer  testnet06"));
    assert!(plain[0].contains("serving"));
    assert!(plain[1].contains("GraphQL:"));
    assert!(plain[2].contains("Explorer:"));
    assert!(plain[2].contains("http://127.0.0.1:3000/explorer"));
    assert!(plain[3].contains("REST API:"));
    assert!(plain[3].contains("disabled (--enable-indexer-rest)"));
    assert!(plain[5].contains("Node:"));
    assert!(plain[6].contains("Database:"));
    assert!(plain[6].contains("fresh index"));
  }

  #[test]
  fn status_tracker_transitions_syncing_caught_up_following_and_reorg() {
    let mut tracker = StatusTracker::new(2);

    // Initial backfill progress
    let mut chains = BTreeMap::new();
    chains.insert(
      ChainId(0),
      ChainProgress {
        indexed_height: 100,
        source_height: 100,
      },
    );
    chains.insert(
      ChainId(1),
      ChainProgress {
        indexed_height: 60,
        source_height: 100,
      },
    );
    let snap1 = Snapshot {
      blocks_indexed: 160,
      transactions_indexed: 20,
      events_indexed: 50,
      chains: chains.clone(),
      ..Snapshot::default()
    };
    let u1 = tracker.poll(&snap1);
    assert_eq!(
      u1,
      vec![StatusUpdate::Syncing {
        synced: 1,
        total_chains: 2,
        blocks: 160,
        txs: 20,
        events: 50,
        lag: 40,
        height: 100,
      }]
    );
    let plain1 = format_status_update(u1[0], false);
    assert!(!plain1.contains('\x1b'));
    assert!(plain1.contains("syncing: chains=1/2 blocks=160 txs=20 events=50 lag=40 height=100"));

    // Catch up
    chains.insert(
      ChainId(1),
      ChainProgress {
        indexed_height: 100,
        source_height: 100,
      },
    );
    let snap2 = Snapshot {
      blocks_indexed: 200,
      transactions_indexed: 25,
      events_indexed: 60,
      chains: chains.clone(),
      ..Snapshot::default()
    };
    let u2 = tracker.poll(&snap2);
    assert_eq!(
      u2,
      vec![StatusUpdate::CaughtUp {
        synced: 2,
        total_chains: 2,
        height: 100,
        blocks: 200,
        txs: 25,
        events: 60,
      }]
    );
    let plain2 = format_status_update(u2[0], false);
    assert!(!plain2.contains('\x1b'));
    assert!(plain2.contains("caught-up: chains=2/2 height=100 blocks=200 txs=25 events=60"));

    // Reorg while following
    let snap3 = Snapshot {
      blocks_indexed: 202,
      transactions_indexed: 26,
      events_indexed: 62,
      reorgs: 1,
      chains,
      ..Snapshot::default()
    };
    let u3 = tracker.poll(&snap3);
    assert_eq!(
      u3,
      vec![StatusUpdate::Reorg {
        handled: 1,
        total: 1,
        height: 100,
      }]
    );
    let plain3 = format_status_update(u3[0], false);
    assert!(!plain3.contains('\x1b'));
    assert_eq!(plain3, "reorg: handled=1 total=1 height=100");
  }
}

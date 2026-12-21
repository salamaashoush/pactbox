//! `pactbox-chainweb-node run [--config-file FILE] [flags]`: a validating
//! node, configured as chainweb-node is (`pactbox_chainweb_node::config`). It
//! starts each chain from a chainweb-node's Pact databases at a block
//! (`--snapshot DIR --at HEIGHT`), from what its database directory
//! already holds, or on a network whose genesis Pact 5 runs, from genesis;
//! follows the network's cut from its peers, runs every new block of every
//! chain on the Pact service and checks its outputs, and serves Chainweb's
//! service and P2P APIs. `--print-config` prints the configuration and
//! exits.
//!
//! `pactbox-chainweb-node follow [flags] [--from H] [--max-height H]`: follows
//! the network's cut from its peers, storing headers and payloads, without
//! Pact.
//!
//! `pactbox-chainweb-node compact [flags]`: compacts a stopped node's store as
//! chainweb-node's `compact` tool compacts its databases.

mod present;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand};
use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut};
use pactbox_chainweb_mempool::Limits;
use pactbox_chainweb_node::config::{Color, Config, Format, Handle, Loaded, Overrides};
use pactbox_chainweb_node::ui::{self, ColorMode};
use pactbox_chainweb_node::{
  ChainProvider, Divergence, FollowError, Follower, InNode, IndexerService, Metrics, MiningConfig, Node, NodeConfig,
  P2p, P2pConfig, PayloadProviders, Progress, Running, Services, Shadow, Start, local_api, read_queries,
};
use pactbox_chainweb_pact::executes;
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_store::{ForkPruning, Retention, Store, consensus_final, headers_beside};
use pactbox_chainweb_sync::{CutHashes, Dial, Http, Https, NetworkId, NodeApi, PeerDb, PeerInfo, Peers, RestSource};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

/// True once structured JSON logging has been installed on stderr, so human
/// plain-text errors are not mixed into a JSON stderr stream.
static JSON_STDERR: AtomicBool = AtomicBool::new(false);

/// How long to wait before asking again once no peer is ahead, as
/// Chainweb's cut sync pulls every two seconds.
const POLL: Duration = Duration::from_secs(2);
/// Rounds in a row with no peer answering before giving up.
const NO_PEER_ROUNDS: u32 = 10;

#[derive(Parser)]
#[command(
  name = "pactbox-chainweb-node",
  version,
  about = "Chainweb node: follow peers, validate blocks, mine, and serve Chainweb APIs",
  styles = ui::clap_styles(),
  max_term_width = 100
)]
struct Cli {
  /// When to use terminal colors: auto, always, or never.
  #[arg(long, value_enum, global = true, value_name = "WHEN", help_heading = "Global")]
  color: Option<ColorMode>,

  /// Suppress startup banners and incidental status summaries.
  #[arg(short, long, global = true, help_heading = "Global")]
  quiet: bool,

  #[command(subcommand)]
  command: Command,
}

#[derive(Subcommand)]
enum Command {
  /// Follow the network's cut from its peers, storing headers and payloads.
  Follow {
    #[command(flatten)]
    config: Overrides,
    /// Start from the cut at this height on every chain, when the store
    /// has no cut of its own; by default from the peers' current cut.
    #[arg(long)]
    from: Option<u64>,
    /// Stop once every chain is at this height.
    #[arg(long)]
    max_height: Option<u64>,
    /// Reach peers' service APIs over plain HTTP rather than their P2P APIs
    /// over TLS, as for a node one runs oneself.
    #[arg(long)]
    http_peers: bool,
  },
  /// Follow the network, run every block on Pact 5 and serve the service
  /// API.
  Run {
    #[command(flatten)]
    config: Overrides,
    #[command(flatten)]
    launch: Launch,
  },
  /// Run as `run` does beside a reference chainweb-node, comparing every
  /// block both have, sampled `/poll` and `/local` answers, and every
  /// block Pact refuses; exit non-zero on the first round that diverges.
  Shadow {
    #[command(flatten)]
    config: Overrides,
    #[command(flatten)]
    launch: Launch,
    #[command(flatten)]
    shadow: ShadowArgs,
  },
  /// Compact a stopped node's store: Pact state before a target height a
  /// safe depth below the heads, as chainweb-node's `compact` does.
  Compact {
    #[command(flatten)]
    config: Overrides,
    /// Keep the Pact state as it is.
    #[arg(long)]
    no_compact_pact: bool,
    /// Also drop old payloads, and headers outside the SPV window.
    #[arg(long = "compact-rocksdb")]
    compact_blocks: bool,
    /// Also drop the transaction index below the payloads kept and the
    /// longest TTL, which duplicate detection reads.
    #[arg(long)]
    compact_transaction_index: bool,
    /// Blocks below the lowest head to keep state for, instead of the
    /// version's safe depth or the reorg limit.
    #[arg(long)]
    depth: Option<u64>,
  },
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Inspects raw argv for an explicit `--color` choice so `clap` help/errors
/// obey `--color` and stay ANSI-free inside coding-agent PTYs.
fn clap_color_choice() -> Option<clap::ColorChoice> {
  let mut args = std::env::args_os().skip(1);
  let mut found = None;
  while let Some(arg) = args.next() {
    let Some(text) = arg.to_str() else { continue };
    if text == "--" {
      break;
    }
    let val = if let Some(v) = text.strip_prefix("--color=") {
      Some(v.to_owned())
    } else if text == "--color" {
      args.next().and_then(|v| v.into_string().ok())
    } else {
      None
    };
    if let Some(v) = val {
      found = match v.to_ascii_lowercase().as_str() {
        "always" | "true" | "on" => Some(clap::ColorChoice::Always),
        "never" | "false" | "off" => Some(clap::ColorChoice::Never),
        "auto" => None,
        _ => found,
      };
    }
  }
  found.or_else(|| ui::in_agent_session().then_some(clap::ColorChoice::Never))
}

fn parse_cli() -> Cli {
  let mut cmd = Cli::command();
  if let Some(choice) = clap_color_choice() {
    cmd = cmd.color(choice);
  }
  let matches = cmd.get_matches();
  match Cli::from_arg_matches(&matches) {
    Ok(cli) => cli,
    Err(err) => err.exit(),
  }
}

fn report_error(msg: &str) {
  if !JSON_STDERR.load(Ordering::Relaxed) {
    ui::print_error(msg);
  }
}

fn main() -> ExitCode {
  let cli = parse_cli();
  let color_override = cli.color.map(Color::from);
  ui::init(cli.color.unwrap_or(ColorMode::Auto), cli.quiet);
  let result = match cli.command {
    Command::Follow {
      mut config,
      from,
      max_height,
      http_peers,
    } => {
      config.color = color_override;
      configured(&config, cli.quiet, |l| follow(&l.config, from, max_height, http_peers))
    },
    Command::Run { mut config, launch } => {
      config.color = color_override;
      configured(&config, cli.quiet, |l| run(l, &launch, None))
    },
    Command::Shadow {
      mut config,
      launch,
      shadow,
    } => {
      config.color = color_override;
      configured(&config, cli.quiet, |l| run(l, &launch, Some(&shadow)))
    },
    Command::Compact {
      mut config,
      no_compact_pact,
      compact_blocks,
      compact_transaction_index,
      depth,
    } => {
      config.color = color_override;
      configured(&config, cli.quiet, |l| {
        compact(
          &l.config,
          no_compact_pact,
          compact_blocks,
          compact_transaction_index,
          depth,
        )
      })
    },
  };
  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      tracing::error!(target: "node", "{e}");
      report_error(&e.to_string());
      ExitCode::FAILURE
    },
  }
}

/// Loads the configuration and, unless it is to be printed, installs the
/// logger and runs `f` with it.
fn configured(overrides: &Overrides, quiet: bool, f: impl FnOnce(&Loaded) -> Outcome) -> Outcome {
  let loaded = Loaded::load(overrides)?;
  if overrides.print_config {
    print!("{}", loaded.print());
    return Ok(());
  }
  ui::init(ColorMode::from(loaded.config.logging.color), quiet);
  loaded.config.logging.install()?;
  JSON_STDERR.store(
    loaded.config.logging.format == Format::Json && loaded.config.logging.handle == Handle::Stderr,
    Ordering::Relaxed,
  );
  for key in &loaded.unknown {
    tracing::warn!(target: "node", "configuration key {key} is not one of chainweb-node's: ignored");
  }
  f(&loaded)
}

/// The version the configuration names.
fn version_of(config: &Config) -> Result<ChainwebVersion, String> {
  ChainwebVersion::by_name(&config.version).ok_or_else(|| format!("unknown network {}", config.version))
}

/// The database directory, by default chainweb-node's under the XDG data
/// directory.
fn data_of(config: &Config) -> Result<PathBuf, String> {
  if let Some(d) = &config.database_directory {
    return Ok(d.clone());
  }
  let base = std::env::var_os("XDG_DATA_HOME")
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
    .ok_or("no database directory: give --database-directory")?;
  Ok(base.join("chainweb-node").join(&config.version))
}

/// The configured peers and, unless they are ignored, the version's
/// bootstrap peers.
fn peers_of(config: &Config, version: &ChainwebVersion) -> PeerDb {
  let mut infos = config.p2p.peers.clone();
  if !config.p2p.ignore_bootstrap_nodes {
    infos.extend(PeerDb::bootstrap(version).entries().iter().map(|e| e.info.clone()));
  }
  PeerDb::of(version, infos).with_max(config.p2p.max_peer_count)
}

/// Peers over TLS or plain HTTP, chosen at the command line.
enum Dialler {
  Https(Https),
  Http(Http),
}

impl Dialler {
  fn new(version: &ChainwebVersion, http_peers: bool) -> Self {
    if http_peers {
      Self::Http(Http::new(&version.name))
    } else {
      Self::Https(Https::new(&version.name))
    }
  }
}

impl Dial for Dialler {
  type Peer = NodeApi;

  fn dial(&self, peer: &PeerInfo) -> Result<NodeApi, pactbox_chainweb_sync::RestError> {
    match self {
      Self::Https(d) => d.dial(peer),
      Self::Http(d) => d.dial(peer),
    }
  }

  fn probe(&self, peer: &PeerInfo, network: NetworkId) -> Result<(), String> {
    match self {
      Self::Https(d) => d.probe(peer, network),
      Self::Http(d) => d.probe(peer, network),
    }
  }

  fn remote_host(&self, peer: &PeerInfo) -> Result<String, String> {
    match self {
      Self::Https(d) => d.remote_host(peer),
      Self::Http(d) => d.remote_host(peer),
    }
  }
}

fn follow(config: &Config, from: Option<u64>, max_height: Option<u64>, http_peers: bool) -> Outcome {
  let version = version_of(config)?;
  let data = data_of(config)?;
  let peers = peers_of(config, &version);
  let peer_count = peers.entries().len();
  let store = Store::open(&data, version.clone())?;
  let start = if store.stored_cut()?.is_some() || !store.cut()?.is_empty() {
    Start::Stored
  } else if let Some(h) = from {
    Start::At(h)
  } else {
    Start::Tip
  };
  // With no node to run them, the chains it would run have their payloads
  // verified and kept.
  let kinds = config
    .providers(&version)
    .resolve(&version, &config.pact_defaults())
    .kinds()
    .into_iter()
    .map(|(c, k)| {
      (
        c,
        if k == ChainProvider::Disabled {
          k
        } else {
          ChainProvider::Verified
        },
      )
    })
    .collect();
  let mut follower = Follower::start(&store, Dialler::new(&version, http_peers), peers, start, kinds)?
    .with_evm_backfill(config.payload_providers.evm_backfill(&version));
  let start_desc = format!("{} ({start:?})", describe(follower.cut()));
  present::print_follow_banner(&version, config, &data, &start_desc, max_height, peer_count, http_peers);
  tracing::info!(target: "cut", "starting at {start_desc}");
  follow_cuts(config, &mut follower, max_height, None, None, |_| {
    Ok(Setbacks::default())
  })
}

/// How `run` starts beyond the configuration.
#[derive(clap::Args)]
struct Launch {
  /// A directory of a chainweb-node's Pact databases,
  /// `pact-v1-chain-<id>.sqlite`, to start the chains from. The node's
  /// `rocksDb` directory beside it gives the headers SPV proofs lead to.
  #[arg(long)]
  snapshot: Option<PathBuf>,
  /// The height of the cut to start from: the block every chain is
  /// imported at, which the databases must have reached. A Revolution
  /// node's databases default to the lowest block their consensus calls
  /// final; a 3.2.1 node's need it.
  #[arg(long)]
  at: Option<u64>,
  /// Blocks below the imported block to fetch from the network, for
  /// `/poll` and duplicate checks. Without a `rocksDb` directory beside the
  /// snapshot they are also the only headers SPV proofs can lead to.
  #[arg(long, default_value_t = 1000)]
  history: u64,
  /// Stop following once every chain is at this height, and keep
  /// serving; a shadow exits once it has compared up to it.
  #[arg(long)]
  max_height: Option<u64>,
  /// Reach peers' service APIs over plain HTTP rather than their P2P APIs
  /// over TLS, as for a node one runs oneself.
  #[arg(long)]
  http_peers: bool,
}

/// What a shadow compares against.
#[derive(clap::Args)]
struct ShadowArgs {
  /// The reference node's service API, `http://host:port`.
  #[arg(long)]
  reference: String,
  /// Request keys polled on each chain per round, sampled from its blocks
  /// compared in that round.
  #[arg(long, default_value_t = 4)]
  polls: usize,
  /// A `/local` query run on both nodes at the same block every round: a
  /// command's JSON (`.json`) or a request YAML file; may be repeated.
  #[arg(long = "local")]
  locals: Vec<PathBuf>,
  /// Seconds between rounds.
  #[arg(long, default_value_t = 10)]
  every: u64,
}

fn p2p_config(config: &Config, data: &Path, http_peers: bool) -> P2pConfig {
  let p = &config.p2p;
  let mut c = P2pConfig::new(
    std::net::SocketAddr::new(p.interface, p.port),
    p.hostname.clone(),
    data.join("p2p"),
  );
  c.cut_sessions = p.max_session_count;
  c.cut_session_timeout = p.session_timeout;
  let m = &config.mempool_p2p;
  c.mempool_sessions = if m.enabled { m.max_session_count } else { 0 };
  c.mempool_session_timeout = m.session_timeout;
  c.mempool_poll = m.poll_interval / 2;
  c.throttle_all = config.throttling.global;
  c.throttle_mempool = config.throttling.mempool;
  c.throttle_put_peer = config.throttling.put_peer;
  c.detect_host = !http_peers;
  c
}

fn mining_config(config: &Config, version: &ChainwebVersion) -> Result<Option<MiningConfig>, String> {
  let m = &config.mining;
  let revolution = version.is_revolution();
  if m.node.enabled {
    if !m.enabled {
      return Err("In-node mining is enabled but mining coordination is disabled".to_owned());
    }
    if !revolution && m.node.miner.account.is_empty() {
      return Err("In-node Mining is enabled but no miner id is configured".to_owned());
    }
  }
  if !m.enabled {
    return Ok(None);
  }
  let mut miners = m.miners.clone();
  if m.node.enabled && (!revolution || !m.node.miner.account.is_empty()) {
    miners.push(m.node.miner.clone());
  }
  let mut c = if let Some(first) = miners.first() {
    let mut c = MiningConfig::new(first.clone());
    c.miners = miners;
    c
  } else if revolution {
    MiningConfig::revolution()
  } else {
    return Err(
      "mining coordination is enabled but no miner is configured: give --mining-public-key or --node-mining-public-key"
        .to_owned(),
    );
  };
  c.request_limit = m.limit;
  c.update_stream_limit = m.update_stream_limit;
  c.update_stream_timeout = m.update_stream_timeout;
  c.payload_refresh = m.payload_refresh_delay;
  c.target_fork_override = m.target_fork_override;
  c.in_node = m.node.enabled.then(|| InNode {
    miner: m.node.miner.clone(),
    policy: m.node.policy,
  });
  Ok(Some(c))
}

fn node_config(
  config: &Config,
  version: &ChainwebVersion,
  mut payload_providers: PayloadProviders,
  data: &Path,
  metrics: &Arc<Metrics>,
) -> Result<NodeConfig, String> {
  payload_providers.start_embedded(version, data)?;
  Ok(NodeConfig {
    limits: Limits {
      block_gas_limit: config.block_gas_limit,
      min_gas_price: config.min_gas_price.clone(),
    },
    reintroduce: config.reintroduce,
    reorg_limit: config.reorg_limit,
    tx_time_limit: None,
    local_timeout: config.local_timeout.limit(),
    payload_providers,
    metrics: Arc::clone(metrics),
  })
}

/// The node's P2P side: its identity, peer database and listener.
fn open_p2p(config: P2pConfig, version: &ChainwebVersion, peers: PeerDb) -> Result<P2p, Box<dyn std::error::Error>> {
  let p2p = P2p::open(config, version, peers, now())?;
  tracing::info!(target: "p2p", "P2P API at https://{}, peer id {}", p2p.address()?, p2p.peer_id());
  if let Some(me) = p2p.me() {
    tracing::info!(target: "p2p", "announcing {me}");
  } else {
    tracing::info!(target: "p2p", "no host to announce to peers");
  }
  Ok(p2p)
}

/// Prunes stale forks before anything else opens the store, as
/// chainweb-node does at start.
fn prune_at_start(config: &Config, data: &Path, version: &ChainwebVersion, mode: ForkPruning) -> Outcome {
  if mode == ForkPruning::None {
    return Ok(());
  }
  tracing::info!(target: "node", "start pruning databases ({mode})");
  let dropped = Store::open(data, version.clone())?.prune_forks(mode, now())?;
  tracing::info!(target: "node", "finished pruning databases: {dropped} block headers deleted");
  present::print_prune_summary(config, mode, dropped);
  Ok(())
}

fn services(loaded: &Loaded, version: &ChainwebVersion, data: &Path) -> Result<Services, String> {
  let config = &loaded.config;
  Ok(Services {
    mining: mining_config(config, version)?,
    p2p: None,
    backup: config
      .backup
      .api
      .then(|| config.backup.directory.clone().unwrap_or_else(|| data.join("backups"))),
    header_stream: config.header_stream,
    config: Some(loaded.published()),
    indexer: indexer_of(config, data)?,
  })
}

/// The index the configuration asks for: by default `index.sqlite` in
/// the database directory, from the `pact5` fork.
fn indexer_of(config: &Config, data: &Path) -> Result<Option<IndexerService>, String> {
  let ix = &config.indexer;
  if !ix.enabled {
    return Ok(None);
  }
  let database = ix.database.clone().unwrap_or_else(|| data.join("index.sqlite"));
  let mut index = pactbox_chainweb_indexer::Config::new(database, version_of(config)?);
  index.floor = ix.floor;
  Ok(Some(IndexerService {
    config: index,
    rest: ix.rest,
  }))
}

fn start_point(
  store: &Store,
  version: &ChainwebVersion,
  start: &Launch,
  kinds: &BTreeMap<ChainId, ChainProvider>,
) -> Result<(Start, bool), Box<dyn std::error::Error>> {
  let resumed = store.stored_cut()?.is_some() || !store.cut()?.is_empty();
  let at = match (start.at, &start.snapshot) {
    (None, Some(dir)) if !resumed => Some(lowest_final(dir, version)?),
    (at, _) => at,
  };
  let from = match at {
    _ if resumed => Start::Stored,
    Some(h) => Start::At(h),
    None
      if version
        .graph
        .chains()
        .all(|c| kinds.get(&c) != Some(&ChainProvider::Pact) || executes(version, c, 0)) =>
    {
      Start::At(0)
    },
    None => return Err("no Pact state to start from: give --snapshot and --at".into()),
  };
  Ok((from, resumed))
}

/// The follower feeding a node whose chains run `kinds`.
fn follower_of<'s>(
  config: &Config,
  store: &'s Store,
  version: &ChainwebVersion,
  http_peers: bool,
  peers: Peers,
  from: Start,
  kinds: BTreeMap<ChainId, ChainProvider>,
) -> Result<Follower<'s, Dialler>, FollowError> {
  Ok(
    Follower::start(store, Dialler::new(version, http_peers), peers, from, kinds)?
      .with_evm_backfill(config.payload_providers.evm_backfill(version)),
  )
}

fn p2p_banner_info(p2p: &P2p) -> Result<(std::net::SocketAddr, String, Option<String>), Box<dyn std::error::Error>> {
  Ok((
    p2p.address()?,
    p2p.peer_id().to_string(),
    p2p.me().map(ToString::to_string),
  ))
}

fn run(loaded: &Loaded, start: &Launch, shadow: Option<&ShadowArgs>) -> Outcome {
  let config = &loaded.config;
  let version = version_of(config)?;
  config.payload_providers.validate(&version)?;
  let data = data_of(config)?;
  prune_at_start(config, &data, &version, config.prune)?;
  let peers = peers_of(config, &version);
  let metrics = Metrics::new();
  let mut services = services(loaded, &version, &data)?;
  let address = std::net::SocketAddr::new(config.service.interface, config.service.port);
  if services.mining.is_some() && peers.entries().is_empty() {
    return mine_alone(config, &data, &version, peers, services, &metrics);
  }
  let mut p2p = open_p2p(p2p_config(config, &data, start.http_peers), &version, peers)?;
  let (p2p_addr, peer_id, announced) = p2p_banner_info(&p2p)?;
  metrics.watch_peers(p2p.peers());
  let offered = p2p.offered();
  let version_name = version.name.clone();
  let store = Store::open(&data, version.clone())?;
  let providers = config.providers(&version);
  let kinds = providers.resolve(&version, &config.pact_defaults()).kinds();
  let (from, resumed) = start_point(&store, &version, start, &kinds)?;
  let mut follower = follower_of(config, &store, &version, start.http_peers, p2p.peers(), from, kinds)?;
  tracing::info!(target: "cut", "following from {} ({from:?})", describe(follower.cut()));
  let source = match (&start.snapshot, resumed) {
    (Some(_), false) => Some(
      follower
        .dial_peer()
        .ok_or("no peer to fetch the snapshot's headers from")?,
    ),
    _ => None,
  };
  let init = importing_init(
    store.clone(),
    start,
    node_config(config, &version, providers, &data, &metrics)?,
    follower.cut().headers().values().cloned().collect(),
    source,
  );
  let listener = std::net::TcpListener::bind(address)?;
  if let Some(m) = &mut services.mining {
    let (mined, joined) = mpsc::channel();
    m.mined = Some(mined);
    follower.join_mined(joined);
  }
  let (server, network) = p2p.split()?;
  services.p2p = Some(server);
  let running = Running::start_services(init, listener, AccessLog::Stdout, services)?;
  network.start(&Https::new(&version_name))?;
  present::print_node_banner(&present::NodeBanner {
    version: &version,
    config,
    data: &data,
    service_addr: running.address(),
    p2p_addr,
    peer_id: &peer_id,
    announced: announced.as_deref(),
    standalone: false,
    shadow: shadow.map(|s| present::ShadowSummary {
      reference: &s.reference,
      every: s.every,
      polls: s.polls,
      locals: s.locals.len(),
    }),
  });
  tracing::info!(target: "node", "serving the service API at http://{}", running.address());
  running.advance(follower.cut().clone())?;
  let mut watch = match shadow {
    Some(args) => Some(Watch::new(args, &version_name, &running, follower.cut())?),
    None => None,
  };
  follow_cuts(
    config,
    &mut follower,
    start.max_height,
    offered.as_ref(),
    Some(&metrics),
    |joined| {
      if let Some(cut) = joined {
        running.advance(cut.clone())?;
      }
      let progressed: Vec<Progress> = running.progressed().collect();
      let setbacks = progressed.iter().map(report).fold(Setbacks::default(), Setbacks::and);
      if let Some(w) = &mut watch {
        w.round(&progressed)?;
      }
      Ok(setbacks)
    },
  )?;
  if let (Some(w), Some(max)) = (&mut watch, start.max_height) {
    return finish_shadow(config, &running, w, max);
  }
  tracing::info!(target: "node", "following stopped; serving until stopped");
  loop {
    report(&running.progress()?);
  }
}

fn finish_shadow(config: &Config, running: &Running, watch: &mut Watch, max: u64) -> Outcome {
  while !watch.shadow.reached(max) {
    let progressed: Vec<Progress> = running.progressed().collect();
    for p in &progressed {
      report(p);
    }
    watch.round(&progressed)?;
    std::thread::sleep(POLL);
  }
  let totals = watch.totals();
  tracing::info!(target: "shadow", "compared up to height {max}: {totals}");
  present::print_shadow_done(config, max, &totals);
  Ok(())
}

/// The shadow's rounds while the node runs.
struct Watch {
  shadow: Shadow,
  every: Duration,
  last: Option<Instant>,
}

impl Watch {
  fn new(args: &ShadowArgs, version: &str, running: &Running, cut: &Cut) -> Result<Self, Box<dyn std::error::Error>> {
    let from = cut.headers().iter().map(|(c, h)| (*c, h.height())).collect();
    let version = ChainwebVersion::by_name(version).ok_or_else(|| format!("unknown network {version}"))?;
    let shadow = Shadow::new(
      local_api(running.address(), &version.name),
      NodeApi::new(&args.reference, &version.name),
      version,
      from,
      args.polls,
      read_queries(&args.locals)?,
    );
    tracing::info!(target: "shadow", "shadowing {}", args.reference);
    Ok(Self {
      shadow,
      every: Duration::from_secs(args.every),
      last: None,
    })
  }

  fn totals(&self) -> String {
    let c = self.shadow.compared();
    format!(
      "{} blocks, {} polled request keys, {} local queries",
      c.blocks, c.polls, c.locals
    )
  }

  /// Reports the blocks Pact refused and, when due, compares the nodes;
  /// an error once anything diverged.
  fn round(&mut self, progressed: &[Progress]) -> Outcome {
    let mut found: Vec<Divergence> = progressed.iter().flat_map(|p| self.shadow.refused(p)).collect();
    if found.is_empty() && self.last.is_some_and(|t| t.elapsed() < self.every) {
      return Ok(());
    }
    self.last = Some(Instant::now());
    match self.shadow.compare() {
      Ok(d) => found.extend(d),
      Err(e) => tracing::warn!(target: "shadow", "round skipped: {e}"),
    }
    if found.is_empty() {
      tracing::info!(target: "shadow", "no divergence: {}", self.totals());
      return Ok(());
    }
    for d in &found {
      tracing::error!(target: "shadow", "divergence: {d}");
      report_error(&format!("divergence: {d}"));
    }
    Err(format!("{} divergences from the reference after {}", found.len(), self.totals()).into())
  }
}

/// The lowest block the snapshot's databases call final, which every
/// chain's Pact state has reached.
fn lowest_final(dir: &Path, version: &ChainwebVersion) -> Result<u64, Box<dyn std::error::Error>> {
  let mut lowest = None;
  for chain in version.graph.chains() {
    let database = dir.join(format!("pact-v1-chain-{chain}.sqlite"));
    if !database.exists() {
      continue;
    }
    let Some((height, _)) = consensus_final(&database)? else {
      return Err(format!("{} keeps no final block: give --at", database.display()).into());
    };
    lowest = Some(lowest.map_or(height, |l: u64| l.min(height)));
  }
  lowest.ok_or_else(|| format!("no Pact database in {}", dir.display()).into())
}

/// Builds the node on its thread: each chain from the snapshot's Pact
/// databases at `at` (their history from `source`), from its genesis
/// block, or from the store.
fn importing_init(
  store: Store,
  start: &Launch,
  node_config: NodeConfig,
  at: Vec<BlockHeader>,
  source: Option<NodeApi>,
) -> impl FnOnce() -> Result<Node, String> + Send + 'static {
  let snapshot = start.snapshot.clone();
  let history = start.history;
  move || -> Result<Node, String> {
    let node = Node::open_with(store, Box::new(now), node_config).map_err(|e| e.to_string())?;
    if let (Some(dir), Some(api)) = (snapshot, source) {
      if headers_beside(&dir).is_none() {
        tracing::warn!(
          target: "pact",
          "no rocksDb directory beside {}: a block with a proof leading more than {history} blocks below the snapshot will stop its chain",
          dir.display()
        );
      }
      let mut source = RestSource::over(api);
      for imported in node
        .import_snapshot(&dir, &at, history, &mut source)
        .map_err(|e| e.to_string())?
      {
        tracing::info!(
          target: "pact",
          "chain {} imported at {} ({}), ending transaction id {}, {} headers below it",
          imported.header.chain(),
          imported.header.height(),
          imported.header.hash(),
          imported.end_tx_id.0,
          imported.history
        );
        for module in &imported.unreadable {
          tracing::warn!(target: "pact", "chain {}: {module} is a Pact 4 module Pact 5 cannot read", imported.header.chain());
        }
      }
    }
    for chain in node.start_from_genesis().map_err(|e| e.to_string())? {
      tracing::info!(target: "pact", "chain {chain} started from its genesis block");
    }
    if node.cut().is_empty() {
      return Err("no chain has Pact state: give --snapshot and --at".to_owned());
    }
    Ok(node)
  }
}

/// A node with no peers that mines: every chain from its genesis block
/// or the store, the cut moved only by the blocks it mines.
fn mine_alone(
  config: &Config,
  data: &Path,
  version: &ChainwebVersion,
  peers: PeerDb,
  mut services: Services,
  metrics: &Arc<Metrics>,
) -> Outcome {
  let p2p = open_p2p(p2p_config(config, data, true), version, peers)?;
  let (p2p_addr, peer_id, announced) = p2p_banner_info(&p2p)?;
  metrics.watch_peers(p2p.peers());
  let https = Https::new(&version.name);
  let init = {
    let data = data.to_owned();
    let version = version.clone();
    let node_config = node_config(config, &version, config.providers(&version), &data, metrics)?;
    move || -> Result<Node, String> {
      let store = Store::open(&data, version).map_err(|e| e.to_string())?;
      let node = Node::open_with(store, Box::new(now), node_config).map_err(|e| e.to_string())?;
      for chain in node.start_from_genesis().map_err(|e| e.to_string())? {
        tracing::info!(target: "pact", "chain {chain} started from its genesis block");
      }
      Ok(node)
    }
  };
  let address = std::net::SocketAddr::new(config.service.interface, config.service.port);
  let listener = std::net::TcpListener::bind(address)?;
  let (server, network) = p2p.split()?;
  services.p2p = Some(server);
  let running = Running::start_services(init, listener, AccessLog::Stdout, services)?;
  network.start(&https)?;
  present::print_node_banner(&present::NodeBanner {
    version,
    config,
    data,
    service_addr: running.address(),
    p2p_addr,
    peer_id: &peer_id,
    announced: announced.as_deref(),
    standalone: true,
    shadow: None,
  });
  tracing::info!(target: "node", "mining alone; serving the service API at http://{}", running.address());
  loop {
    report(&running.progress()?);
  }
}

fn compact(
  config: &Config,
  no_compact_pact: bool,
  compact_blocks: bool,
  compact_transaction_index: bool,
  depth: Option<u64>,
) -> Outcome {
  let version = version_of(config)?;
  let data = data_of(config)?;
  let mut retention = Retention::chainweb(&version, config.reorg_limit);
  retention.pact = !no_compact_pact;
  retention.blocks = compact_blocks;
  retention.transaction_index = compact_transaction_index;
  if let Some(d) = depth {
    retention.depth = d;
  }
  present::print_compact_banner(&version, config, &data, retention);
  let store = Store::open(&data, version)?;
  let node = Node::open(store, Box::new(now))?;
  let result = node.compact(retention)?;
  match &result {
    None => {
      tracing::info!(target: "node", "not enough history to compact {} blocks deep", retention.depth);
    },
    Some(c) => tracing::info!(
      target: "node",
      "compacted to height {}: {} Pact rows, {} payloads, {} headers, {} indexed transactions dropped",
      c.target,
      c.rows,
      c.payloads,
      c.headers,
      c.transactions
    ),
  }
  present::print_compact_result(config, retention, result.as_ref());
  Ok(())
}

/// What the node's chains failed on in a round, for the follower.
#[derive(Default)]
struct Setbacks {
  /// Blocks a provider refused.
  refused: Vec<BlockHash>,
  /// Blocks whose payloads to fetch again.
  unavailable: Vec<BlockHash>,
  /// A chain failed for a reason that proves nothing about its blocks.
  retry: bool,
}

impl Setbacks {
  fn and(mut self, other: Self) -> Self {
    self.refused.extend(other.refused);
    self.unavailable.extend(other.unavailable);
    self.retry |= other.retry;
    self
  }
}

/// Logs what the node did with a cut; what its chains failed on.
fn report(progress: &Progress) -> Setbacks {
  let executed: u64 = progress
    .values()
    .filter_map(|r| r.as_ref().ok())
    .map(|a| a.executed)
    .sum();
  let rewound: u64 = progress
    .values()
    .filter_map(|r| r.as_ref().ok())
    .map(|a| a.rewound)
    .sum();
  if executed > 0 || rewound > 0 {
    tracing::info!(target: "pact", "executed {executed} blocks, every outputs hash the block's; rewound {rewound}");
  }
  let mut setbacks = Setbacks::default();
  for (chain, r) in progress {
    if let Err(e) = r {
      tracing::warn!(target: "pact", "chain {chain}: {e}");
      setbacks.refused.extend(e.refused);
      setbacks.unavailable.extend(e.unavailable);
      setbacks.retry |= e.retry;
    }
  }
  setbacks
}

/// Takes the cut back for each block refused and fetches again the
/// payloads found unusable; whether the node should be brought to the
/// cut again: it moved, or a chain fell short for a passing reason.
fn take_back<D: Dial>(follower: &mut Follower<'_, D>, setbacks: Setbacks) -> Result<bool, FollowError> {
  let before = follower.cut().clone();
  for hash in setbacks.refused {
    tracing::warn!(target: "cut", "block {hash} refused: taking the cut back and its branch out");
    follower.refuse(hash)?;
  }
  if !setbacks.unavailable.is_empty() {
    let fetched = follower.refetch(&setbacks.unavailable)?;
    tracing::info!(target: "cut", "{fetched} payloads fetched again");
  }
  Ok(*follower.cut() != before || setbacks.retry)
}

/// Follows peers' cuts until every chain reaches `max_height`, handing
/// `round` each cut joined, and `None` after a round that joined none;
/// `round` answers what the node's chains failed on: blocks refused take
/// the cut back, and the node is brought to the cut again after that or a
/// passing failure.
/// Cuts peers put (`offered`) are taken between rounds, and wake the
/// follower while it waits for peers to move.
fn follow_cuts<D: Dial + Sync>(
  config: &Config,
  follower: &mut Follower<'_, D>,
  max_height: Option<u64>,
  offered: Option<&Receiver<CutHashes>>,
  metrics: Option<&Metrics>,
  mut round: impl FnMut(Option<&Cut>) -> Result<Setbacks, Box<dyn std::error::Error>>,
) -> Outcome {
  let began = Instant::now();
  match follower.discover() {
    Ok(n) => tracing::info!(
      target: "p2p",
      "{n} peers discovered, {} known",
      follower.peers().lock().entries().len()
    ),
    Err(e) => tracing::info!(target: "p2p", "no peers discovered: {e}"),
  }
  let wait = |offered: Option<&Receiver<CutHashes>>| {
    if let Some(o) = offered {
      o.recv_timeout(POLL).ok()
    } else {
      std::thread::sleep(POLL);
      None
    }
  };
  let mut pushed: Vec<CutHashes> = Vec::new();
  let (mut headers, mut payloads) = (0, 0);
  let mut silent = 0;
  loop {
    let lowest = follower
      .cut()
      .headers()
      .values()
      .map(BlockHeader::height)
      .min()
      .unwrap_or(0);
    if max_height.is_some_and(|h| lowest >= h) {
      break;
    }
    pushed.extend(offered.into_iter().flat_map(Receiver::try_iter));
    if let Some(m) = metrics {
      m.sent(follower.requests());
    }
    let next = match pushed.pop() {
      Some(cut) => follower.offered(&cut),
      None => follower.round(max_height),
    };
    match next {
      Ok(joined) => {
        silent = 0;
        for refused in &joined.refused {
          tracing::info!(target: "cut", "refused: {refused}");
        }
        let Some(peer) = joined.from else {
          let setbacks = round(None)?;
          if take_back(follower, setbacks)? {
            round(Some(follower.cut()))?;
          }
          if pushed.is_empty() {
            pushed.extend(wait(offered));
          }
          continue;
        };
        headers += joined.headers;
        payloads += joined.payloads;
        let requests = follower.requests();
        let elapsed = began.elapsed();
        tracing::info!(
          target: "cut",
          "{} +{} headers +{} payloads from {peer}; {headers} headers, {} requests ({} refused), {} headers/s, {} requests/s",
          describe(follower.cut()),
          joined.headers,
          joined.payloads,
          requests.sent,
          requests.refused,
          per_second(headers, elapsed),
          per_second(requests.sent, elapsed),
        );
        let setbacks = round(Some(follower.cut()))?;
        if take_back(follower, setbacks)? {
          round(Some(follower.cut()))?;
        }
      },
      Err(FollowError::NoPeer) if silent < NO_PEER_ROUNDS => {
        silent += 1;
        pushed.extend(wait(offered));
      },
      Err(e) => return Err(e.into()),
    }
  }
  let elapsed = began.elapsed();
  log_follow_done(config, elapsed, headers, payloads, follower.requests());
  Ok(())
}

fn log_follow_done(
  config: &Config,
  elapsed: Duration,
  headers: u64,
  payloads: u64,
  requests: pactbox_chainweb_sync::Requests,
) {
  let rate = per_second(headers, elapsed);
  tracing::info!(
    target: "cut",
    "done in {elapsed:.1?}: {headers} headers and {payloads} payloads stored, {} requests sent ({} refused), {rate} headers/s, {} requests/s",
    requests.sent,
    requests.refused,
    per_second(requests.sent, elapsed),
  );
  present::print_follow_done(
    config,
    elapsed,
    headers,
    payloads,
    requests.sent,
    requests.refused,
    &rate,
  );
}

fn describe(cut: &Cut) -> String {
  let heights: Vec<u64> = cut.headers().values().map(BlockHeader::height).collect();
  let min = heights.iter().min().copied().unwrap_or(0);
  let max = heights.iter().max().copied().unwrap_or(0);
  format!("cut at heights {min} to {max}")
}

/// `count` over `elapsed`, to a tenth.
fn per_second(count: u64, elapsed: Duration) -> String {
  let tenths = u128::from(count) * 10_000 / elapsed.as_millis().max(1);
  format!("{}.{}", tenths / 10, tenths % 10)
}

/// The node's clock, in microseconds since the POSIX epoch.
fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

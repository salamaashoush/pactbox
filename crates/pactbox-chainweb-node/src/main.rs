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

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut};
use pactbox_chainweb_mempool::Limits;
use pactbox_chainweb_node::config::{Config, Loaded, Overrides};
use pactbox_chainweb_node::{
  ChainProvider, Divergence, FollowError, Follower, InNode, IndexerService, Metrics, MiningConfig, Node, NodeConfig,
  P2p, P2pConfig, Progress, Running, Services, Shadow, Start, local_api, read_queries,
};
use pactbox_chainweb_pact::executes;
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_store::{ForkPruning, Retention, Store, consensus_final};
use pactbox_chainweb_sync::{CutHashes, Dial, Http, Https, NetworkId, NodeApi, PeerDb, PeerInfo, RestSource};
use pactbox_chainweb_version::ChainwebVersion;

/// How long to wait before asking again once no peer is ahead, as
/// Chainweb's cut sync pulls every two seconds.
const POLL: Duration = Duration::from_secs(2);
/// Rounds in a row with no peer answering before giving up.
const NO_PEER_ROUNDS: u32 = 10;

#[derive(Parser)]
#[command(name = "pactbox-chainweb-node", about = "A Chainweb node")]
struct Cli {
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

fn main() -> ExitCode {
  let result = match Cli::parse().command {
    Command::Follow {
      config,
      from,
      max_height,
      http_peers,
    } => configured(&config, |l| follow(&l.config, from, max_height, http_peers)),
    Command::Run { config, launch } => configured(&config, |l| run(l, &launch, None)),
    Command::Shadow { config, launch, shadow } => configured(&config, |l| run(l, &launch, Some(&shadow))),
    Command::Compact {
      config,
      no_compact_pact,
      compact_blocks,
      compact_transaction_index,
      depth,
    } => configured(&config, |l| {
      compact(
        &l.config,
        no_compact_pact,
        compact_blocks,
        compact_transaction_index,
        depth,
      )
    }),
  };
  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      tracing::error!(target: "node", "{e}");
      eprintln!("error: {e}");
      ExitCode::FAILURE
    },
  }
}

/// Loads the configuration and, unless it is to be printed, installs the
/// logger and runs `f` with it.
fn configured(overrides: &Overrides, f: impl FnOnce(&Loaded) -> Outcome) -> Outcome {
  let loaded = Loaded::load(overrides)?;
  if overrides.print_config {
    print!("{}", loaded.print());
    return Ok(());
  }
  loaded.config.logging.install()?;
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
  let store = Store::open(&data, version.clone())?;
  let start = if store.stored_cut()?.is_some() || !store.cut()?.is_empty() {
    Start::Stored
  } else if let Some(h) = from {
    Start::At(h)
  } else {
    Start::Tip
  };
  let mut follower = Follower::start(&store, Dialler::new(&version, http_peers), peers, start)?;
  tracing::info!(target: "cut", "starting at {} ({start:?})", describe(follower.cut()));
  follow_cuts(&mut follower, max_height, None, None, |_| Ok(Vec::new()))
}

/// How `run` starts beyond the configuration.
#[derive(clap::Args)]
struct Launch {
  /// A directory of a chainweb-node's Pact databases,
  /// `pact-v1-chain-<id>.sqlite`, to start the chains from.
  #[arg(long)]
  snapshot: Option<PathBuf>,
  /// The height of the cut to start from: the block every chain is
  /// imported at, which the databases must have reached. A Revolution
  /// node's databases default to the lowest block their consensus calls
  /// final; a 3.2.1 node's need it.
  #[arg(long)]
  at: Option<u64>,
  /// Headers below the imported block that join each chain's branch, for
  /// SPV proofs that lead to them.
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
  data: &Path,
  metrics: &Arc<Metrics>,
) -> Result<NodeConfig, String> {
  let mut payload_providers = config.payload_providers.to_runtime();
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
fn prune_at_start(data: &Path, version: &ChainwebVersion, mode: ForkPruning) -> Outcome {
  if mode == ForkPruning::None {
    return Ok(());
  }
  tracing::info!(target: "node", "start pruning databases ({mode})");
  let dropped = Store::open(data, version.clone())?.prune_forks(mode, now())?;
  tracing::info!(target: "node", "finished pruning databases: {dropped} block headers deleted");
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
        .all(|c| ChainProvider::of(version, c) != ChainProvider::Pact || executes(version, c, 0)) =>
    {
      Start::At(0)
    },
    None => return Err("no Pact state to start from: give --snapshot and --at".into()),
  };
  Ok((from, resumed))
}

fn run(loaded: &Loaded, start: &Launch, shadow: Option<&ShadowArgs>) -> Outcome {
  let config = &loaded.config;
  let version = version_of(config)?;
  config.payload_providers.validate(&version)?;
  let data = data_of(config)?;
  prune_at_start(&data, &version, config.prune)?;
  let peers = peers_of(config, &version);
  let metrics = Metrics::new();
  let mut services = services(loaded, &version, &data)?;
  let address = std::net::SocketAddr::new(config.service.interface, config.service.port);
  if services.mining.is_some() && peers.entries().is_empty() {
    return mine_alone(config, &data, version, peers, services, &metrics);
  }
  let mut p2p = open_p2p(p2p_config(config, &data, start.http_peers), &version, peers)?;
  metrics.watch_peers(p2p.peers());
  let offered = p2p.offered();
  let version_name = version.name.clone();
  let store = Store::open(&data, version.clone())?;
  let (from, resumed) = start_point(&store, &version, start)?;
  let evm_chains = config.payload_providers.evm.keys().copied().collect();
  let mut follower =
    Follower::start(&store, Dialler::new(&version, start.http_peers), p2p.peers(), from)?.with_evm_chains(evm_chains);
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
    node_config(config, &version, &data, &metrics)?,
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
  tracing::info!(target: "node", "serving the service API at http://{}", running.address());
  running.advance(follower.cut().clone())?;
  let mut watch = match shadow {
    Some(args) => Some(Watch::new(args, &version_name, &running, follower.cut())?),
    None => None,
  };
  follow_cuts(
    &mut follower,
    start.max_height,
    offered.as_ref(),
    Some(&metrics),
    |joined| {
      if let Some(cut) = joined {
        running.advance(cut.clone())?;
      }
      let progressed: Vec<Progress> = running.progressed().collect();
      let refused = progressed.iter().flat_map(report).collect();
      if let Some(w) = &mut watch {
        w.round(&progressed)?;
      }
      Ok(refused)
    },
  )?;
  if let (Some(w), Some(max)) = (&mut watch, start.max_height) {
    while !w.shadow.reached(max) {
      let progressed: Vec<Progress> = running.progressed().collect();
      for p in &progressed {
        report(p);
      }
      w.round(&progressed)?;
      std::thread::sleep(POLL);
    }
    tracing::info!(target: "shadow", "compared up to height {max}: {}", w.totals());
    return Ok(());
  }
  tracing::info!(target: "node", "following stopped; serving until stopped");
  loop {
    report(&running.progress()?);
  }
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
      eprintln!("divergence: {d}");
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
  version: ChainwebVersion,
  peers: PeerDb,
  mut services: Services,
  metrics: &Arc<Metrics>,
) -> Outcome {
  let p2p = open_p2p(p2p_config(config, data, true), &version, peers)?;
  metrics.watch_peers(p2p.peers());
  let https = Https::new(&version.name);
  let init = {
    let data = data.to_owned();
    let node_config = node_config(config, &version, &data, metrics)?;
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
  let store = Store::open(&data, version)?;
  let node = Node::open(store, Box::new(now))?;
  match node.compact(retention)? {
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
  Ok(())
}

/// Logs what the node did with a cut; the blocks Pact refused.
fn report(progress: &Progress) -> Vec<BlockHash> {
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
  let mut refused = Vec::new();
  for (chain, r) in progress {
    if let Err(e) = r {
      tracing::warn!(target: "pact", "chain {chain}: {e}");
      refused.extend(e.refused);
    }
  }
  refused
}

/// Takes the cut back for each block Pact refused; whether it moved.
fn take_back<D: Dial>(follower: &mut Follower<'_, D>, refused: Vec<BlockHash>) -> Result<bool, FollowError> {
  let before = follower.cut().clone();
  for hash in refused {
    tracing::warn!(target: "cut", "block {hash} refused by Pact: taking the cut back and its branch out");
    follower.refuse(hash)?;
  }
  Ok(*follower.cut() != before)
}

/// Follows peers' cuts until every chain reaches `max_height`, handing
/// `round` each cut joined, and `None` after a round that joined none;
/// `round` answers the blocks Pact refused, which take the cut back.
/// Cuts peers put (`offered`) are taken between rounds, and wake the
/// follower while it waits for peers to move.
fn follow_cuts<D: Dial + Sync>(
  follower: &mut Follower<'_, D>,
  max_height: Option<u64>,
  offered: Option<&Receiver<CutHashes>>,
  metrics: Option<&Metrics>,
  mut round: impl FnMut(Option<&Cut>) -> Result<Vec<BlockHash>, Box<dyn std::error::Error>>,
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
          let refused = round(None)?;
          if take_back(follower, refused)? {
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
        let refused = round(Some(follower.cut()))?;
        if take_back(follower, refused)? {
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
  let requests = follower.requests();
  tracing::info!(
    target: "cut",
    "done in {:.1?}: {headers} headers and {payloads} payloads stored, {} requests sent ({} refused), {} headers/s, {} requests/s",
    began.elapsed(),
    requests.sent,
    requests.refused,
    per_second(headers, began.elapsed()),
    per_second(requests.sent, began.elapsed()),
  );
  Ok(())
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

//! `kda-chainweb-node run --network mainnet01 --data DIR [--snapshot DIR
//! --at HEIGHT]`: a validating node. It starts each chain from a
//! chainweb-node's Pact databases at a block (or from what DIR already
//! holds, or on a network whose genesis Pact 5 runs, from genesis),
//! follows the network's cut from its peers, runs every new block of every
//! chain on the Pact service and checks its outputs, and serves Chainweb's
//! service API.
//!
//! `kda-chainweb-node follow --network mainnet01 --data DIR [--from H]
//! [--max-height H]`: follows the network's cut from its peers, storing
//! headers and payloads in DIR, without Pact.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand};
use kda_chainweb_header::{BlockHeader, Cut};
use kda_chainweb_node::{FollowError, Follower, MiningConfig, Node, P2p, P2pConfig, Progress, Running, Start};
use kda_chainweb_pact::{Miner, executes};
use kda_chainweb_rest::AccessLog;
use kda_chainweb_store::Store;
use kda_chainweb_sync::{CutHashes, Dial, Http, Https, MAX_PEERS, NetworkId, NodeApi, PeerDb, PeerInfo, RestSource};
use kda_chainweb_version::ChainwebVersion;

/// How long to wait before asking again once no peer is ahead, as
/// Chainweb's cut sync pulls every two seconds.
const POLL: Duration = Duration::from_secs(2);
/// Rounds in a row with no peer answering before giving up.
const NO_PEER_ROUNDS: u32 = 10;

#[derive(Parser)]
#[command(name = "kda-chainweb-node", about = "A Chainweb node")]
struct Cli {
  #[command(subcommand)]
  command: Command,
}

#[derive(Subcommand)]
enum Command {
  /// Follow the network's cut from its peers, storing headers and payloads.
  Follow {
    #[command(flatten)]
    connect: Connect,
    /// Start from the cut at this height on every chain, when the store
    /// has no cut of its own; by default from the peers' current cut.
    #[arg(long)]
    from: Option<u64>,
    /// Stop once every chain is at this height.
    #[arg(long)]
    max_height: Option<u64>,
  },
  /// Follow the network, run every block on Pact 5 and serve the service
  /// API.
  Run {
    #[command(flatten)]
    connect: Connect,
    /// A directory of a chainweb-node's Pact databases,
    /// `pact-v1-chain-<id>.sqlite`, to start the chains from.
    #[arg(long, requires = "at")]
    snapshot: Option<PathBuf>,
    /// The height of the cut to start from: the block every chain is
    /// imported at, which the databases must have reached.
    #[arg(long)]
    at: Option<u64>,
    /// Headers below the imported block that join each chain's branch, for
    /// SPV proofs that lead to them.
    #[arg(long, default_value_t = 1000)]
    history: u64,
    /// The service API's port.
    #[arg(long, default_value_t = 1848)]
    port: u16,
    /// The interface the service API listens on.
    #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::LOCALHOST))]
    interface: IpAddr,
    /// Stop following once every chain is at this height, and keep
    /// serving.
    #[arg(long)]
    max_height: Option<u64>,
    #[command(flatten)]
    mining: Coordination,
    #[command(flatten)]
    p2p: P2pArgs,
  },
}

/// The node on the P2P network.
#[derive(Args)]
struct P2pArgs {
  /// The P2P API's port.
  #[arg(long, default_value_t = 1789)]
  p2p_port: u16,
  /// The interface the P2P API listens on.
  #[arg(long, default_value_t = IpAddr::V4(Ipv4Addr::UNSPECIFIED))]
  p2p_interface: IpAddr,
  /// The host name or address peers reach the node at, which it announces
  /// to them; without one it announces nothing.
  #[arg(long)]
  hostname: Option<String>,
}

impl P2pArgs {
  fn config(&self, data: &Path) -> P2pConfig {
    P2pConfig::new(
      SocketAddr::new(self.p2p_interface, self.p2p_port),
      self.hostname.clone(),
      data.join("p2p"),
    )
  }
}

/// Mining coordination: the mining API for a miner's work.
#[derive(Args)]
struct Coordination {
  /// Serve the mining API, priming blocks for the miner. Without peers
  /// the node mines alone, its cut moved only by the blocks it mines.
  #[arg(long)]
  mining: bool,
  /// The account mining rewards go to; by default `k:` and the miner's
  /// one key.
  #[arg(long, requires = "mining")]
  miner_account: Option<String>,
  /// A public key of the miner's keyset, hex; may be repeated, all of
  /// them signing.
  #[arg(long = "miner-key", requires = "mining")]
  miner_keys: Vec<String>,
}

impl Coordination {
  fn config(&self) -> Result<Option<MiningConfig>, String> {
    if !self.mining {
      return Ok(None);
    }
    let account = match (&self.miner_account, self.miner_keys.as_slice()) {
      (_, []) => return Err("--mining needs a --miner-key".to_owned()),
      (Some(a), _) => a.clone(),
      (None, [key]) => format!("k:{key}"),
      (None, _) => return Err("--miner-account is needed with more than one --miner-key".to_owned()),
    };
    Ok(Some(MiningConfig::new(Miner::new(account, self.miner_keys.clone()))))
  }
}

#[derive(Args)]
struct Connect {
  #[arg(long, default_value = "mainnet01")]
  network: String,
  /// The store's directory.
  #[arg(long)]
  data: PathBuf,
  /// A peer, `[<peer id>@]<host>:<port>`, instead of the network's
  /// bootstrap peers; may be repeated. A peer with an id must present the
  /// certificate whose fingerprint it is.
  #[arg(long = "known-peer", alias = "peer")]
  peers: Vec<String>,
  /// The most peers the peer database grows to.
  #[arg(long, default_value_t = MAX_PEERS)]
  max_peers: usize,
  /// Reach peers' service APIs over plain HTTP rather than their P2P APIs
  /// over TLS, as for a node one runs oneself.
  #[arg(long)]
  http_peers: bool,
}

fn main() -> ExitCode {
  let result = match Cli::parse().command {
    Command::Follow {
      connect,
      from,
      max_height,
    } => with_dial(&connect, |dial, version, peers| {
      follow(dial, version, peers, &connect.data, from, max_height)
    }),
    Command::Run {
      connect,
      snapshot,
      at,
      history,
      port,
      interface,
      max_height,
      mining,
      p2p,
    } => with_dial(&connect, |dial, version, peers| {
      let config = RunConfig {
        data: &connect.data,
        snapshot: snapshot.as_deref(),
        at,
        history,
        address: SocketAddr::new(interface, port),
        max_height,
        mining: mining.config()?,
        p2p: p2p.config(&connect.data),
      };
      run(dial, version, peers, config)
    }),
  };
  match result {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("error: {e}");
      ExitCode::FAILURE
    },
  }
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// Runs `f` with the dialler, version and peers `connect` asks for.
fn with_dial(connect: &Connect, f: impl FnOnce(Dialler, ChainwebVersion, PeerDb) -> Outcome) -> Outcome {
  let version =
    ChainwebVersion::by_name(&connect.network).ok_or_else(|| format!("unknown network {}", connect.network))?;
  let peers = if connect.peers.is_empty() {
    PeerDb::bootstrap(&version)
  } else {
    let infos = connect
      .peers
      .iter()
      .map(|p| PeerInfo::parse(p).ok_or_else(|| format!("not [<peer id>@]<host>:<port>: {p}")))
      .collect::<Result<Vec<_>, _>>()?;
    PeerDb::of(&version, infos)
  }
  .with_max(connect.max_peers);
  let dial = if connect.http_peers {
    Dialler::Http(Http::new(&version.name))
  } else {
    Dialler::Https(Https::new(&version.name))
  };
  f(dial, version, peers)
}

/// Peers over TLS or plain HTTP, chosen at the command line.
enum Dialler {
  Https(Https),
  Http(Http),
}

impl Dial for Dialler {
  type Peer = NodeApi;

  fn dial(&self, peer: &PeerInfo) -> Result<NodeApi, kda_chainweb_sync::RestError> {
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
}

fn follow(
  dial: Dialler,
  version: ChainwebVersion,
  peers: PeerDb,
  data: &Path,
  from: Option<u64>,
  max_height: Option<u64>,
) -> Outcome {
  let store = Store::open(data, version)?;
  let start = if store.stored_cut()?.is_some() || !store.cut()?.is_empty() {
    Start::Stored
  } else if let Some(h) = from {
    Start::At(h)
  } else {
    Start::Tip
  };
  let mut follower = Follower::start(&store, dial, peers, start)?;
  println!(
    "starting at {} ({start:?})",
    describe(follower.cut().headers().values())
  );
  follow_cuts(&mut follower, max_height, None, |_| Ok(()))
}

struct RunConfig<'a> {
  data: &'a Path,
  snapshot: Option<&'a Path>,
  at: Option<u64>,
  history: u64,
  address: SocketAddr,
  max_height: Option<u64>,
  mining: Option<MiningConfig>,
  p2p: P2pConfig,
}

/// The node's P2P side: its identity, peer database and listener.
fn open_p2p(
  config: &RunConfig<'_>,
  version: &ChainwebVersion,
  peers: PeerDb,
) -> Result<P2p, Box<dyn std::error::Error>> {
  let p2p = P2p::open(config.p2p.clone(), version, peers, now())?;
  println!("P2P API at https://{}, peer id {}", p2p.address()?, p2p.peer_id());
  match p2p.me() {
    Some(me) => println!("announcing {me}"),
    None => println!("no --hostname: announcing nothing to peers"),
  }
  Ok(p2p)
}

fn run(dial: Dialler, version: ChainwebVersion, peers: PeerDb, config: RunConfig<'_>) -> Outcome {
  if config.mining.is_some() && peers.entries().is_empty() {
    return mine_alone(version, peers, config);
  }
  let mut p2p = open_p2p(&config, &version, peers)?;
  let offered = p2p.offered();
  let version_name = version.name.clone();
  let store = Store::open(config.data, version.clone())?;
  let resumed = store.stored_cut()?.is_some() || !store.cut()?.is_empty();
  let start = match config.at {
    _ if resumed => Start::Stored,
    Some(h) => Start::At(h),
    None if version.graph.chains().all(|c| executes(&version, c, 0)) => Start::At(0),
    None => return Err("no Pact state to start from: give --snapshot and --at".into()),
  };
  let mut follower = Follower::start(&store, dial, p2p.peers(), start)?;
  println!(
    "following from {} ({start:?})",
    describe(follower.cut().headers().values())
  );
  let source = match (config.snapshot, resumed) {
    (Some(_), false) => Some(
      follower
        .dial_peer()
        .ok_or("no peer to fetch the snapshot's headers from")?,
    ),
    _ => None,
  };
  let init = {
    let data = config.data.to_owned();
    let snapshot = config.snapshot.map(Path::to_owned);
    let at: Vec<BlockHeader> = follower.cut().headers().values().cloned().collect();
    let history = config.history;
    move || -> Result<Node, String> {
      let store = Store::open(&data, version).map_err(|e| e.to_string())?;
      let mut node = Node::open(store, Box::new(now)).map_err(|e| e.to_string())?;
      if let (Some(dir), Some(api)) = (snapshot, source) {
        let mut source = RestSource::over(api);
        for imported in node
          .import_snapshot(&dir, &at, history, &mut source)
          .map_err(|e| e.to_string())?
        {
          println!(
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
        println!("chain {chain} started from its genesis block");
      }
      if node.running().next().is_none() {
        return Err("no chain has Pact state: give --snapshot and --at".to_owned());
      }
      Ok(node)
    }
  };
  let listener = std::net::TcpListener::bind(config.address)?;
  let mut mining = config.mining;
  if let Some(m) = &mut mining {
    let (mined, joined) = mpsc::channel();
    m.mined = Some(mined);
    follower.join_mined(joined);
  }
  let (server, network) = p2p.split()?;
  let running = Running::start_with(init, listener, AccessLog::Stdout, mining, Some(server))?;
  network.start(Https::new(&version_name))?;
  println!("serving the service API at http://{}", running.address());
  running.advance(follower.cut().clone())?;
  follow_cuts(&mut follower, config.max_height, offered.as_ref(), |joined| {
    if let Some(cut) = joined {
      running.advance(cut.clone())?;
    }
    for progress in running.progressed() {
      report(&progress);
    }
    Ok(())
  })?;
  println!("following stopped; serving until stopped");
  loop {
    report(&running.progress()?);
  }
}

/// A node with no peers that mines: every chain from its genesis block
/// or the store, the cut moved only by the blocks it mines.
fn mine_alone(version: ChainwebVersion, peers: PeerDb, config: RunConfig<'_>) -> Outcome {
  let p2p = open_p2p(&config, &version, peers)?;
  let https = Https::new(&version.name);
  let data = config.data.to_owned();
  let init = move || -> Result<Node, String> {
    let store = Store::open(&data, version).map_err(|e| e.to_string())?;
    let mut node = Node::open(store, Box::new(now)).map_err(|e| e.to_string())?;
    for chain in node.start_from_genesis().map_err(|e| e.to_string())? {
      println!("chain {chain} started from its genesis block");
    }
    Ok(node)
  };
  let listener = std::net::TcpListener::bind(config.address)?;
  let (server, network) = p2p.split()?;
  let running = Running::start_with(init, listener, AccessLog::Stdout, config.mining, Some(server))?;
  network.start(https)?;
  println!("mining alone; serving the service API at http://{}", running.address());
  loop {
    report(&running.progress()?);
  }
}

fn report(progress: &Progress) {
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
    println!("  executed {executed} blocks, every outputs hash the block's; rewound {rewound}");
  }
  for (chain, r) in progress {
    if let Err(e) = r {
      println!("  chain {chain}: {e}");
    }
  }
}

/// Follows peers' cuts until every chain reaches `max_height`, handing
/// `round` each cut joined, and `None` after a round that joined none.
/// Cuts peers put (`offered`) are taken between rounds, and wake the
/// follower while it waits for peers to move.
fn follow_cuts<D: Dial + Sync>(
  follower: &mut Follower<'_, D>,
  max_height: Option<u64>,
  offered: Option<&Receiver<CutHashes>>,
  mut round: impl FnMut(Option<&Cut>) -> Outcome,
) -> Outcome {
  let began = Instant::now();
  match follower.discover() {
    Ok(n) => println!(
      "{n} peers discovered, {} known",
      follower.peers().lock().entries().len()
    ),
    Err(e) => println!("no peers discovered: {e}"),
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
    let next = match pushed.pop() {
      Some(cut) => follower.offered(&cut),
      None => follower.round(max_height),
    };
    match next {
      Ok(joined) => {
        silent = 0;
        for refused in &joined.refused {
          println!("  refused: {refused}");
        }
        let Some(peer) = joined.from else {
          round(None)?;
          if pushed.is_empty() {
            pushed.extend(wait(offered));
          }
          continue;
        };
        headers += joined.headers;
        payloads += joined.payloads;
        let requests = follower.requests();
        let elapsed = began.elapsed();
        println!(
          "{} +{} headers +{} payloads from {peer}; {headers} headers, {} requests ({} refused), {} headers/s, {} requests/s",
          describe(follower.cut().headers().values()),
          joined.headers,
          joined.payloads,
          requests.sent,
          requests.refused,
          per_second(headers, elapsed),
          per_second(requests.sent, elapsed),
        );
        round(Some(follower.cut()))?;
      },
      Err(FollowError::NoPeer) if silent < NO_PEER_ROUNDS => {
        silent += 1;
        pushed.extend(wait(offered));
      },
      Err(e) => return Err(e.into()),
    }
  }
  let requests = follower.requests();
  println!(
    "done in {:.1?}: {headers} headers and {payloads} payloads stored, {} requests sent ({} refused), {} headers/s, {} requests/s",
    began.elapsed(),
    requests.sent,
    requests.refused,
    per_second(headers, began.elapsed()),
    per_second(requests.sent, began.elapsed()),
  );
  Ok(())
}

fn describe<'a>(headers: impl Iterator<Item = &'a BlockHeader>) -> String {
  let heights: Vec<u64> = headers.map(BlockHeader::height).collect();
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

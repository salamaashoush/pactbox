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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand};
use kda_chainweb_header::{BlockHeader, Cut};
use kda_chainweb_node::{FollowError, Follower, Node, Progress, Running, Start};
use kda_chainweb_pact::executes;
use kda_chainweb_rest::AccessLog;
use kda_chainweb_store::Store;
use kda_chainweb_sync::{Dial, HostAddress, Http, Https, NodeApi, PeerDb, PeerInfo, RestSource};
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
  },
}

#[derive(Args)]
struct Connect {
  #[arg(long, default_value = "mainnet01")]
  network: String,
  /// The store's directory.
  #[arg(long)]
  data: PathBuf,
  /// A peer, `host:port`, instead of the network's bootstrap peers; may
  /// be repeated.
  #[arg(long = "peer")]
  peers: Vec<String>,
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
    } => with_dial(&connect, |dial, version, peers| {
      let config = RunConfig {
        data: &connect.data,
        snapshot: snapshot.as_deref(),
        at,
        history,
        address: SocketAddr::new(interface, port),
        max_height,
      };
      run(dial, version, peers, &config)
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
      .map(|p| {
        HostAddress::parse(p)
          .map(|address| PeerInfo { id: None, address })
          .ok_or_else(|| format!("not host:port: {p}"))
      })
      .collect::<Result<Vec<_>, _>>()?;
    PeerDb::of(infos)
  };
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
  follow_cuts(&mut follower, max_height, |_| Ok(()))
}

struct RunConfig<'a> {
  data: &'a Path,
  snapshot: Option<&'a Path>,
  at: Option<u64>,
  history: u64,
  address: SocketAddr,
  max_height: Option<u64>,
}

fn run(dial: Dialler, version: ChainwebVersion, peers: PeerDb, config: &RunConfig<'_>) -> Outcome {
  let store = Store::open(config.data, version.clone())?;
  let resumed = store.stored_cut()?.is_some() || !store.cut()?.is_empty();
  let start = match config.at {
    _ if resumed => Start::Stored,
    Some(h) => Start::At(h),
    None if version.graph.chains().all(|c| executes(&version, c, 0)) => Start::At(0),
    None => return Err("no Pact state to start from: give --snapshot and --at".into()),
  };
  let mut follower = Follower::start(&store, dial, peers, start)?;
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
  let running = Running::start(init, listener, AccessLog::Stdout)?;
  println!("serving the service API at http://{}", running.address());
  running.advance(follower.cut().clone())?;
  follow_cuts(&mut follower, config.max_height, |joined| {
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
fn follow_cuts<D: Dial>(
  follower: &mut Follower<'_, D>,
  max_height: Option<u64>,
  mut round: impl FnMut(Option<&Cut>) -> Outcome,
) -> Outcome {
  let began = Instant::now();
  match follower.discover() {
    Ok(n) => println!("{n} peers discovered, {} known", follower.peers().entries().len()),
    Err(e) => println!("no peers discovered: {e}"),
  }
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
    match follower.round(max_height) {
      Ok(joined) => {
        silent = 0;
        for refused in &joined.refused {
          println!("  refused: {refused}");
        }
        let Some(peer) = joined.from else {
          round(None)?;
          std::thread::sleep(POLL);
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
        std::thread::sleep(POLL);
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

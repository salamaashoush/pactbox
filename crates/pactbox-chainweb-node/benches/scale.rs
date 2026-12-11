//! What a node costs as the chain count grows: a node following an
//! in-process peer over development's genesis on 20, 98 and 212 chains
//! (the twenty-chain graph, `d4k4` and `d5k4`), with its service API, its
//! P2P side and mempool sync running as the binary runs them.
//!
//! For each order it reports the OS threads, resident memory and open
//! files of the process once the node has started and again once it has
//! followed, the time to start from genesis, the time to catch up to a
//! peer `--catchup` blocks ahead on every chain, and the time per cut
//! while following one block at a time.
//!
//! Each measurement runs in a process of its own, so one order's memory
//! and threads do not count towards the next; the blocks are generated
//! once by `pactbox-network` and kept under `target/scale-blocks`.
//!
//! `cargo bench -p pactbox-chainweb-node --bench scale
//! -- [--orders 20,98,212] [--catchup 100] [--cuts 20]`

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::fmt::Display;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use pactbox_chainweb_header::{BlockHash, BlockHeader, genesis_header};
use pactbox_chainweb_node::{
  Follower, Node, NodeConfig, P2p, P2pConfig, PactChainConfig, PayloadProviders, Running, Services, Start,
};
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_store::Store;
use pactbox_chainweb_sync::{Dial, Https, PeerDb};
use pactbox_chainweb_version::{ChainGraph, ChainId, ChainwebVersion};
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_network::{Network, NetworkConfig};

use crate::common::{Chainweb, FakeNet};

type Outcome<T> = Result<T, String>;

trait Ctx<T> {
  fn ctx(self, what: &str) -> Outcome<T>;
}

impl<T, E: Display> Ctx<T> for Result<T, E> {
  fn ctx(self, what: &str) -> Outcome<T> {
    self.map_err(|e| format!("{what}: {e}"))
  }
}

impl<T> Ctx<T> for Option<T> {
  fn ctx(self, what: &str) -> Outcome<T> {
    self.ok_or_else(|| what.to_owned())
  }
}

struct Args {
  orders: Vec<u32>,
  catchup: u64,
  cuts: u64,
  role: Option<(String, u32)>,
}

fn args() -> Outcome<Args> {
  let mut args = Args {
    orders: vec![20, 98, 212],
    catchup: 100,
    cuts: 20,
    role: None,
  };
  let mut it = std::env::args().skip(1);
  while let Some(a) = it.next() {
    let mut value = |name: &str| it.next().ctx(&format!("{name} needs a value"));
    match a.as_str() {
      "--orders" => {
        args.orders = value("--orders")?
          .split(',')
          .map(|o| o.parse().ctx("an order"))
          .collect::<Outcome<_>>()?;
      },
      "--catchup" => args.catchup = value("--catchup")?.parse().ctx("--catchup")?,
      "--cuts" => args.cuts = value("--cuts")?.parse().ctx("--cuts")?,
      "--generate" | "--measure" => args.role = Some((a.clone(), value(&a)?.parse().ctx("an order")?)),
      _ => {},
    }
  }
  Ok(args)
}

fn version(order: u32) -> Outcome<ChainwebVersion> {
  match order {
    20 => Ok(ChainwebVersion::development()),
    98 => Ok(ChainwebVersion::development_with(ChainGraph::d4k4())),
    212 => Ok(ChainwebVersion::development_with(ChainGraph::d5k4())),
    other => Err(format!("no graph of order {other}")),
  }
}

fn blocks_file(order: u32, heights: u64) -> Outcome<PathBuf> {
  let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/scale-blocks");
  std::fs::create_dir_all(&dir).ctx("a directory for the blocks")?;
  Ok(dir.join(format!("development-{order}-{heights}.blocks")))
}

/// `heights` blocks on every chain, one line each: the header's base64url
/// and the payload's JSON.
fn generate(order: u32, heights: u64) -> Outcome<()> {
  let mut net = Network::new(NetworkConfig {
    version: version(order)?,
    ..NetworkConfig::development()
  })
  .ctx("genesis")?;
  for _ in 0..heights {
    net.mine().ctx("mining")?;
  }
  let mut out = BufWriter::new(std::fs::File::create(blocks_file(order, heights)?).ctx("the blocks file")?);
  for chain in net.chains() {
    for block in chain.blocks().iter().skip(1) {
      let payload = PayloadWithOutputs::new(block.transactions.clone(), block.outputs.clone());
      let header = encode_base64url(&block.header.encode());
      writeln!(out, "{header}\t{}", payload.to_json()).ctx("writing the blocks")?;
    }
  }
  out.flush().ctx("writing the blocks")
}

type Blocks = Vec<(BlockHeader, PayloadWithOutputs)>;

fn load(order: u32, heights: u64) -> Outcome<Blocks> {
  let file = std::fs::File::open(blocks_file(order, heights)?).ctx("the blocks file")?;
  BufReader::new(file)
    .lines()
    .map(|line| {
      let line = line.ctx("a line")?;
      let (header, payload) = line.split_once('\t').ctx("two fields")?;
      let bytes = decode_base64url(header.as_bytes()).ctx("base64url")?;
      let header = BlockHeader::decode(&bytes).ctx("a header")?.0;
      Ok((header, PayloadWithOutputs::parse(payload).ctx("a payload")?))
    })
    .collect()
}

/// Threads, resident memory and open files of this process.
#[derive(Clone, Copy, Default)]
struct Usage {
  threads: u64,
  rss_kib: u64,
  files: u64,
}

fn usage() -> Usage {
  if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
    let field = |name: &str| {
      status
        .lines()
        .find_map(|l| l.strip_prefix(name))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
    };
    return Usage {
      threads: field("Threads:"),
      rss_kib: field("VmRSS:"),
      files: std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count() as u64),
    };
  }
  let pid = std::process::id().to_string();
  let run = |cmd: &str, args: &[&str]| {
    Command::new(cmd)
      .args(args)
      .output()
      .map_or_else(|_| String::new(), |o| String::from_utf8_lossy(&o.stdout).into_owned())
  };
  Usage {
    threads: run("ps", &["-M", "-p", &pid]).lines().count().saturating_sub(1) as u64,
    rss_kib: run("ps", &["-o", "rss=", "-p", &pid]).trim().parse().unwrap_or(0),
    files: run("lsof", &["-n", "-P", "-p", &pid]).lines().count().saturating_sub(1) as u64,
  }
}

fn now() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

fn peer_web(version: &ChainwebVersion, blocks: &Blocks) -> Outcome<Chainweb> {
  let mut web = Chainweb {
    instance: version.name.clone(),
    ..Chainweb::default()
  };
  for chain in version.graph.chains() {
    let payload = pactbox_chainweb_genesis::genesis_payload(version, chain)
      .ctx("a recorded genesis payload")?
      .ctx("a valid genesis payload")?;
    let header = genesis_header(version, chain, payload.payload.hash).ctx("a genesis header")?;
    web.payloads.insert(payload.payload.hash, payload);
    web.tip.insert(chain, header.hash());
    web.headers.insert(header.hash(), header);
  }
  for (header, payload) in blocks {
    web.payloads.insert(payload.payload.hash, payload.clone());
    web.headers.insert(header.hash(), header.clone());
  }
  Ok(web)
}

/// The peer's tips at `height` on every chain.
fn tips_at(blocks: &Blocks, height: u64) -> BTreeMap<ChainId, BlockHash> {
  blocks
    .iter()
    .filter(|(h, _)| h.height() == height)
    .map(|(h, _)| (h.chain(), h.hash()))
    .collect()
}

/// Rounds until the peer offers nothing new; the blocks the node ran.
fn follow_to<D: Dial>(follower: &mut Follower<'_, D>, running: &Running) -> Outcome<u64> {
  let mut executed = 0;
  loop {
    if follower.round(None).ctx("a round")?.from.is_none() {
      return Ok(executed);
    }
    running.advance(follower.cut().clone())?;
    for (chain, r) in running.progress()? {
      executed += r.map_err(|e| format!("chain {chain}: {e}"))?.executed;
    }
  }
}

fn start_node(version: &ChainwebVersion, store: &Store, dir: &Path) -> Outcome<Running> {
  let p2p = P2p::open(
    P2pConfig::new(SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0), None, dir.join("p2p")),
    version,
    PeerDb::of(version, []),
    now(),
  )
  .ctx("the P2P side")?;
  let (server, network) = p2p.split().ctx("the P2P side")?;
  let store = store.clone();
  let running = Running::start_services(
    move || {
      let node = Node::open_with(store, Box::new(now), NodeConfig::default()).map_err(|e| e.to_string())?;
      node.start_from_genesis().map_err(|e| e.to_string())?;
      Ok(node)
    },
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ctx("a port")?,
    AccessLog::Off,
    Services {
      p2p: Some(server),
      ..Services::default()
    },
  )?;
  network.start(&Https::new(&version.name)).ctx("mempool sync")?;
  Ok(running)
}

fn measure(order: u32, args: &Args) -> Outcome<String> {
  let heights = args.catchup + args.cuts;
  let version = version(order)?;
  let blocks = load(order, heights)?;
  let mut web = peer_web(&version, &blocks)?;
  web.tip.extend(tips_at(&blocks, args.catchup));
  let mut net = FakeNet::default();
  let (peer, web, _) = net.add("peer.example.com", web);

  let dir = std::env::temp_dir().join(format!("pactbox-scale-{order}-{}", std::process::id()));
  let _ = std::fs::remove_dir_all(&dir);
  std::fs::create_dir_all(&dir).ctx("a data directory")?;
  let started = Instant::now();
  let store = Store::open(&dir, version.clone()).ctx("a store")?;
  let running = start_node(&version, &store, &dir)?;
  let start = started.elapsed();
  std::thread::sleep(Duration::from_millis(500));
  let idle = usage();

  let mut follower = Follower::start(
    &store,
    net,
    PeerDb::of(&version, [peer]),
    Start::At(0),
    PayloadProviders::default()
      .resolve(&version, &PactChainConfig::default())
      .kinds(),
  )
  .ctx("the genesis cut")?;
  let caught = Instant::now();
  let executed = follow_to(&mut follower, &running)?;
  let catchup = caught.elapsed();
  if executed != args.catchup * u64::from(order) {
    return Err(format!("{executed} blocks ran in the catch-up"));
  }
  let mut per_cut = Vec::new();
  for height in args.catchup + 1..=heights {
    web
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .tip
      .extend(tips_at(&blocks, height));
    let t = Instant::now();
    let n = follow_to(&mut follower, &running)?;
    per_cut.push(t.elapsed());
    if n != u64::from(order) {
      return Err(format!("{n} blocks ran in a cut at height {height}"));
    }
  }
  let following = usage();
  let mean = per_cut.iter().sum::<Duration>() / u32::try_from(per_cut.len().max(1)).unwrap_or(1);
  let worst = per_cut.iter().max().copied().unwrap_or_default();
  drop(running);
  let _ = std::fs::remove_dir_all(&dir);
  Ok(format!(
    "{order} | {}/{} | {}/{} | {}/{} | {} | {} | {}/{}",
    idle.threads,
    following.threads,
    idle.rss_kib / 1024,
    following.rss_kib / 1024,
    idle.files,
    following.files,
    start.as_millis(),
    catchup.as_millis(),
    mean.as_micros(),
    worst.as_micros(),
  ))
}

fn child(args: &Args, role: &str, order: u32) -> Outcome<String> {
  let me = std::env::current_exe().ctx("this binary")?;
  let out = Command::new(me)
    .args([
      role,
      &order.to_string(),
      "--catchup",
      &args.catchup.to_string(),
      "--cuts",
      &args.cuts.to_string(),
    ])
    .output()
    .ctx("the child")?;
  if !out.status.success() {
    return Err(format!("{role} {order}: {}", String::from_utf8_lossy(&out.stderr)));
  }
  Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run() -> Outcome<()> {
  let args = args()?;
  match &args.role {
    Some((role, order)) if role == "--generate" => return generate(*order, args.catchup + args.cuts),
    Some((_, order)) => {
      let line = measure(*order, &args)?;
      println!("RESULT {line}");
      return Ok(());
    },
    None => {},
  }
  println!(
    "chains | threads idle/following | RSS MiB idle/following | open files idle/following | start ms | catch-up ms ({} blocks/chain) | per cut µs mean/max",
    args.catchup
  );
  for &order in &args.orders {
    if !blocks_file(order, args.catchup + args.cuts)?.exists() {
      child(&args, "--generate", order)?;
    }
    let out = child(&args, "--measure", order)?;
    println!(
      "{}",
      out.lines().find_map(|l| l.strip_prefix("RESULT ")).ctx("a result")?
    );
  }
  Ok(())
}

fn main() -> ExitCode {
  match run() {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("{e}");
      ExitCode::FAILURE
    },
  }
}

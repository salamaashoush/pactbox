//! `kda-chainweb-node follow --network mainnet01 --data DIR [--from H]
//! [--max-height H]`: follows the network's cut from its peers, storing
//! headers and payloads in DIR.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use kda_chainweb_header::BlockHeader;
use kda_chainweb_node::{FollowError, Follower, Start};
use kda_chainweb_store::Store;
use kda_chainweb_sync::{Https, PeerDb};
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
    #[arg(long, default_value = "mainnet01")]
    network: String,
    /// The store's directory.
    #[arg(long)]
    data: PathBuf,
    /// Start from the cut at this height on every chain, when the store
    /// has no cut of its own; by default from the peers' current cut.
    #[arg(long)]
    from: Option<u64>,
    /// Stop once every chain is at this height.
    #[arg(long)]
    max_height: Option<u64>,
  },
}

fn main() -> ExitCode {
  let Command::Follow {
    network,
    data,
    from,
    max_height,
  } = Cli::parse().command;
  match follow(&network, &data, from, max_height) {
    Ok(()) => ExitCode::SUCCESS,
    Err(e) => {
      eprintln!("error: {e}");
      ExitCode::FAILURE
    },
  }
}

fn follow(
  network: &str,
  data: &std::path::Path,
  from: Option<u64>,
  max_height: Option<u64>,
) -> Result<(), Box<dyn std::error::Error>> {
  let version = ChainwebVersion::by_name(network).ok_or_else(|| format!("unknown network {network}"))?;
  let peers = PeerDb::bootstrap(&version);
  let store = Store::open(data, version.clone())?;
  let start = if store.stored_cut()?.is_some() || !store.cut()?.is_empty() {
    Start::Stored
  } else if let Some(h) = from {
    Start::At(h)
  } else {
    Start::Tip
  };
  let began = Instant::now();
  let mut follower = Follower::start(&store, Https::new(network), peers, start)?;
  println!(
    "starting at {} ({start:?})",
    describe(follower.cut().headers().values())
  );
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
      Ok(round) => {
        silent = 0;
        for refused in &round.refused {
          println!("  refused: {refused}");
        }
        let Some(peer) = round.from else {
          std::thread::sleep(POLL);
          continue;
        };
        headers += round.headers;
        payloads += round.payloads;
        let requests = follower.requests();
        let elapsed = began.elapsed();
        println!(
          "{} +{} headers +{} payloads from {peer}; {headers} headers, {} requests ({} refused), {} headers/s, {} requests/s",
          describe(follower.cut().headers().values()),
          round.headers,
          round.payloads,
          requests.sent,
          requests.refused,
          per_second(headers, elapsed),
          per_second(requests.sent, elapsed),
        );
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

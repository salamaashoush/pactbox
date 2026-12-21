//! Starts a chain in a store from a chainweb-node's Pact database, then
//! optionally replays the blocks after it from a node's REST API.
//!
//! `cargo run -p pactbox-chainweb-store --example import_snapshot -- <store
//! dir> <network> <chain> <pact-v1-chain-<chain>.sqlite> <height> <block
//! hash> <node url> [history] [blocks to replay]`
//!
//! The block's header, and `history` headers below it (by default the
//! version's SPV proof window, or 1,000 where it has none), come from the
//! node at `<node url>` with their payloads; its hash must be the one the
//! database recorded at that height.

use std::path::Path;

use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_pact::Executor;
use pactbox_chainweb_store::{Snapshot, Store, headers_beside};
use pactbox_chainweb_sync::RestSource;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

const PAGE: usize = 50;

fn main() -> Result<(), Box<dyn std::error::Error>> {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let [dir, network, chain, database, height, hash, url, rest @ ..] = args.as_slice() else {
    return Err(
      "usage: import_snapshot <store dir> <network> <chain> <pact database> <height> <block hash> <node url> \
       [history] [blocks to replay]"
        .into(),
    );
  };
  let version = ChainwebVersion::by_name(network).ok_or("an unknown network")?;
  let chain = ChainId(chain.parse()?);
  let height: u64 = height.parse()?;
  let history = match rest.first() {
    Some(n) => n.parse()?,
    None => version
      .spv_proof_root_valid_window
      .at(height, version.fork_number)
      .unwrap_or(1_000),
  };
  let replay: Option<u64> = rest.get(1).map(|n| n.parse()).transpose()?;
  let store = Store::open(Path::new(dir), version.clone())?;
  let mut source = RestSource::new(url, network);
  let headers = Path::new(database).parent().and_then(headers_beside);
  let snapshot = Snapshot {
    database: Path::new(database),
    chain,
    height,
    hash: BlockHash::parse(hash).ok_or("a block hash in base64url")?,
    history,
    headers: headers.as_deref(),
  };
  let imported = store.import_snapshot(&snapshot, &mut source, PAGE)?;
  println!(
    "chain {chain} at {} ({}), ending transaction id {}, {} headers below it",
    imported.header.height(),
    imported.header.hash(),
    imported.end_tx_id.0,
    imported.history,
  );
  for (table, rows) in &imported.tables {
    println!("  {table}: {} rows, {} keys", rows.rows, rows.keys);
  }
  println!(
    "  modules: {} rehashed to their hashes, {} stored by Pact 4",
    imported.rehashed, imported.legacy
  );
  for module in &imported.unreadable {
    println!("  {module} is a Pact 4 module Pact 5 cannot read");
  }
  for table in &imported.dropped {
    println!("  dropped {table}, created after the block");
  }
  if let Some(limit) = replay {
    let mut state = store.open_chain(chain)?;
    let replayed = store.replay(&mut state, &mut Executor::new(), &mut source, PAGE, Some(limit))?;
    let (head, end) = store.head(chain)?.ok_or("no head")?;
    println!(
      "replayed {replayed} blocks to {} ({}), every outputs hash the node's; ending transaction id {}",
      head.height(),
      head.hash(),
      end.0
    );
  }
  Ok(())
}

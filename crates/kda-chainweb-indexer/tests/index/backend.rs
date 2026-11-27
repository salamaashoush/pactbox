//! The in-process source: an in-process network installed as the backend
//! on a host thread of its own, the task answering the indexer there, and
//! the host's `blocks` notifier waking the writer as rounds are mined.

use std::sync::Arc;
use std::time::Duration;

use kda_chainweb_indexer::{BackendSource, Config, Indexer, backend_link};
use kda_pact_network::{ChainGraph, ChainwebVersion, Mining, Network, NetworkConfig};
use rusqlite::Connection;
use tokio::sync::{Notify, mpsc};

use crate::support::database;

#[test]
fn a_hosted_network_is_indexed_as_it_mines() {
  let version = ChainwebVersion::development_with(ChainGraph::pair());
  let blocks = Arc::new(Notify::new());
  let (link, task, woken) = backend_link(&version.name, Arc::clone(&blocks));
  let (rounds, mut mine) = mpsc::unbounded_channel::<u64>();
  let host_version = version.clone();
  let host_blocks = Arc::clone(&blocks);
  let host = std::thread::spawn(move || {
    let network = Network::new(NetworkConfig {
      version: host_version,
      mining: Mining::Manual,
      ..NetworkConfig::development()
    })
    .expect("the network");
    kda_chainweb_rest::install(Box::new(network));
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .expect("a runtime");
    runtime.block_on(async move {
      tokio::spawn(task.run());
      while let Some(n) = mine.recv().await {
        kda_chainweb_rest::with_backend(|b| b.make_blocks(n))
          .flatten()
          .expect("a backend that mines")
          .expect("mined");
        host_blocks.notify_waiters();
      }
    });
  });
  let path = database("hosted");
  let indexer =
    Indexer::start(Config::new(path.clone(), version), BackendSource::new(link, woken)).expect("the indexer");
  let mut commits = indexer.subscribe();
  rounds.send(3).expect("the host");
  let mut tops = [0u64; 2];
  while tops.iter().any(|&t| t < 3) {
    let commit = commits.blocking_recv().expect("a commit");
    tops[commit.chain.index()] = tops[commit.chain.index()].max(commit.to);
  }
  let conn = Connection::open(&path).expect("the index");
  let n: i64 = conn
    .query_row("SELECT count(*) FROM blocks", [], |r| r.get(0))
    .expect("a count");
  assert_eq!(n, 8, "genesis and three rounds on two chains");
  let coinbase: i64 = conn
    .query_row("SELECT count(*) FROM transactions WHERE height = 0", [], |r| r.get(0))
    .expect("a count");
  assert!(coinbase > 0, "the genesis transactions are indexed");
  // A round after the indexer caught up is indexed once the host wakes it.
  rounds.send(1).expect("the host");
  let deadline = std::time::Instant::now() + Duration::from_secs(10);
  while tops.iter().any(|&t| t < 4) {
    assert!(std::time::Instant::now() < deadline, "the fourth round was not indexed");
    let commit = commits.blocking_recv().expect("a commit");
    tops[commit.chain.index()] = tops[commit.chain.index()].max(commit.to);
  }
  drop(indexer);
  drop(rounds);
  host.join().expect("the host thread");
}

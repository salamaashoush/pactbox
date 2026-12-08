//! The in-process source: an in-process network wrapped in `NetworkBackend`,
//! the wake task forwarding `blocks` notifications, and the indexer indexing
//! rounds as they are mined.

use std::sync::Arc;
use std::time::Duration;

use pactbox_chainweb_indexer::{BackendSource, Config, Indexer, backend_link};
use pactbox_chainweb_rest::Backend;
use pactbox_network::{ChainGraph, ChainwebVersion, Mining, Network, NetworkBackend, NetworkConfig};
use rusqlite::Connection;
use tokio::sync::{Notify, mpsc};

use crate::support::database;

#[test]
fn a_hosted_network_is_indexed_as_it_mines() {
  let version = ChainwebVersion::development_with(ChainGraph::pair());
  let blocks = Arc::new(Notify::new());
  let host_version = version.clone();
  let backend: Arc<dyn Backend> = Arc::new(
    NetworkBackend::spawn(move || {
      Network::new(NetworkConfig {
        version: host_version,
        mining: Mining::Manual,
        ..NetworkConfig::development()
      })
      .map_err(|e| e.to_string())
    })
    .expect("the network"),
  );
  let (link, task, woken) = backend_link(Arc::clone(&backend), Arc::clone(&blocks));
  let (rounds, mut mine) = mpsc::unbounded_channel::<u64>();
  let host_blocks = Arc::clone(&blocks);
  let host_backend = Arc::clone(&backend);
  let host = std::thread::spawn(move || {
    let runtime = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .expect("a runtime");
    runtime.block_on(async move {
      tokio::spawn(task.run());
      while let Some(n) = mine.recv().await {
        host_backend
          .make_blocks(n)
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

//! `pact server --chains`: a network of chains served as a Chainweb node,
//! through Chainweb's service API (`kda-chainweb-rest`), the network its
//! backend. Blocks are mined on demand, as the mining schedule decides
//! from the transactions sent and the blocks sealed, or only when asked
//! through the mining client's `/make-blocks`.
//!
//! The network lives on the server's one thread, as the single-chain
//! server's evaluator does.

use std::path::PathBuf;
use std::sync::Arc;

use kda_chainweb_rest::Backend;
use kda_pact_network::{
  Backend as StorageBackend, BlockTime, ChainGraph, ChainwebVersion, ExecSettings, Fees, ForkHeight, LocalPackage,
  Miner, Mining, MiningPolicy, NetworkConfig,
};
use kda_pact_vm::NamespacePolicy;
use tokio::sync::Notify;

/// When blocks are mined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningMode {
  /// As the mining schedule decides, starting with two rounds.
  OnDemand(MiningPolicy),
  /// Only when `/make-blocks` asks.
  Manual,
}

/// What `pact server --chains` serves.
#[derive(Clone, Debug)]
pub struct NodeConfig {
  pub port: u16,
  pub graph: ChainGraph,
  pub network_id: String,
  /// Start every chain with the development genesis; without it there is
  /// no `coin` to pay gas with, so commands run without fees under the
  /// simple namespace policy.
  pub genesis: bool,
  pub mining: MiningMode,
  pub miner: Miner,
  /// Installed after genesis, which they need: `prelude()` by default.
  pub packages: Vec<LocalPackage>,
  /// Index the network and serve the index beside the service API.
  pub indexer: Option<NodeIndex>,
  /// Serve the SSE `/header/updates` and `/block/updates` streams.
  pub header_stream: bool,
  /// Persist each chain's Pact state as SQLite in this directory; `None`
  /// keeps chains in memory (with lock-free parallel `/local`).
  pub persist_dir: Option<PathBuf>,
  /// Run `Chainweb33`, post-quantum signatures, from genesis, which no
  /// network has yet.
  pub post_quantum: bool,
}

/// An index of the network the server runs, served beside its service
/// API: the Kadena GraphQL API on `/graphql` and, with `rest`,
/// chainweb-data's endpoints.
#[derive(Clone, Debug)]
pub struct NodeIndex {
  /// The index's file, which must belong to this network or not exist.
  pub database: std::path::PathBuf,
  pub rest: bool,
}

impl NodeConfig {
  /// The network the node runs: Chainweb's settings and limits, blocks
  /// created at the system clock's time.
  #[must_use]
  pub fn network(&self) -> NetworkConfig {
    let settings = if self.genesis {
      ExecSettings::chainweb()
    } else {
      ExecSettings {
        namespace_policy: NamespacePolicy::Simple,
        fees: Fees::None,
        ..ExecSettings::chainweb()
      }
    };
    let version = ChainwebVersion {
      name: self.network_id.clone(),
      ..ChainwebVersion::development_with(self.graph.clone())
    };
    NetworkConfig {
      version: if self.post_quantum {
        version.with_chainweb33(ForkHeight::Genesis)
      } else {
        version
      },
      backend: self
        .persist_dir
        .clone()
        .map_or(StorageBackend::Memory, StorageBackend::Sqlite),
      settings,
      genesis: self.genesis,
      mining: match self.mining {
        MiningMode::OnDemand(policy) => Mining::OnDemand(policy),
        MiningMode::Manual => Mining::Manual,
      },
      block_time: BlockTime::WallClock,
      miner: self.miner.clone(),
      packages: self.packages.clone(),
      ..NetworkConfig::development()
    }
  }
}

/// Asks the network for the rounds its schedule wants, whenever it said
/// to and whenever blocks or transactions arrive (`blocks` is woken for
/// both), and wakes `/listen` after each time. A round that cannot be
/// mined ends it: the next would fail on the same heads.
pub(crate) async fn produce_loop(backend: Arc<dyn Backend>, blocks: Arc<Notify>) {
  loop {
    let b = Arc::clone(&backend);
    let next = match tokio::task::spawn_blocking(move || b.produce()).await.ok().flatten() {
      Some(Ok(next)) => next,
      Some(Err(e)) => {
        eprintln!("pact server: mining stopped: {e}");
        return;
      },
      None => return,
    };
    blocks.notify_waiters();
    let woken = blocks.notified();
    tokio::pin!(woken);
    woken.as_mut().enable();
    match next {
      Some(wait) => {
        let _ = tokio::time::timeout(wait, woken).await;
      },
      None => woken.await,
    }
  }
}

/// Opens the index `index` names and starts its writer over the link to
/// the server's thread; the routes over it, and the writer.
pub(crate) fn index(
  index: &NodeIndex,
  version: ChainwebVersion,
  link: kda_chainweb_indexer::BackendLink,
  woken: std::sync::mpsc::Receiver<()>,
  host: String,
  log: &Arc<kda_chainweb_rest::AccessLog>,
) -> Result<(axum::Router, kda_chainweb_indexer::Indexer), String> {
  use kda_chainweb_indexer::graphql::{self, Api};
  use kda_chainweb_indexer::{BackendSource, Config, Indexer, Reader, rest};
  let config = Config::new(index.database.clone(), version.clone());
  let writer = Indexer::start(config, BackendSource::new(link.clone(), woken)).map_err(|e| e.to_string())?;
  let reader = Arc::new(Reader::open(&index.database).map_err(|e| e.to_string())?);
  let api = Api::new(
    Arc::clone(&reader),
    Some(Arc::new(link)),
    version.clone(),
    writer.events(),
    host,
  );
  let mut routes = graphql::router(api.schema(), Arc::clone(log));
  if index.rest {
    routes = routes.merge(rest::router(reader, version, Arc::clone(log)));
  }
  Ok((routes, writer))
}

//! The node's multi-threaded server runtime: serves Chainweb's service API,
//! P2P TLS API, mining coordinator, non-blocking WAL backups, metrics, and
//! optional embedded indexer concurrently across CPU cores while each chain
//! executes blocks and mempool checks in parallel on its own worker thread.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use pactbox_chainweb_header::{BlockHash, Cut};
use pactbox_chainweb_pact::{BlockError, Difference};
use pactbox_chainweb_rest::{AccessLog, Backend, Service};
use pactbox_chainweb_version::ChainId;
use tokio::sync::{Notify, mpsc as channel};

use crate::mining::{self, Mining, MiningConfig};
use crate::node::{Advanced, Node, NodeError};
use crate::p2p;
use crate::rest::Served;
use crate::{backup, metrics};

/// What bringing the node to one cut did, chain by chain.
pub type Progress = BTreeMap<ChainId, Result<Advanced, Failure>>;

/// Why a chain did not reach the cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
  /// The block the chain's provider refused, which the cut must give up.
  pub refused: Option<BlockHash>,
  /// Where the refused block's outputs first differ from its payload's.
  pub difference: Option<Difference>,
  /// The block whose payload the chain lacks a valid copy of, to fetch
  /// again.
  pub unavailable: Option<BlockHash>,
  /// Whether the chain failed for a reason that proves nothing about its
  /// blocks, so the same cut is worth bringing it to again.
  pub retry: bool,
  pub message: String,
}

impl Failure {
  fn of(e: &NodeError) -> Self {
    Self {
      refused: match e {
        NodeError::Refused { header, .. } | NodeError::Invalid { header, .. } => Some(header.hash()),
        NodeError::RefusedBefore(hash) => Some(*hash),
        _ => None,
      },
      difference: match e {
        NodeError::Refused {
          error: BlockError::OutputsMismatch { first, .. },
          ..
        } => *first,
        _ => None,
      },
      unavailable: match e {
        NodeError::Unavailable { header, .. } => Some(header.hash()),
        _ => None,
      },
      retry: matches!(
        e,
        NodeError::Unavailable { .. } | NodeError::Provider { .. } | NodeError::Store(_)
      ),
      message: e.to_string(),
    }
  }
}

impl fmt::Display for Failure {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

/// What the node serves beside the service API.
#[derive(Default)]
pub struct Services {
  /// Mining coordination, which adds the mining API.
  pub mining: Option<MiningConfig>,
  /// The P2P API and the sessions with peers.
  pub p2p: Option<p2p::Server>,
  /// The backup API, backing up into this directory.
  pub backup: Option<PathBuf>,
  /// The header and block update streams on the service API.
  pub header_stream: bool,
  /// The P2P API's answer to `GET /config`.
  pub config: Option<String>,
  /// The indexer, which adds `/graphql`, `/explorer` and, when asked,
  /// chainweb-data's endpoints.
  pub indexer: Option<IndexerService>,
}

/// The index the node keeps of its chain, from its own thread.
#[derive(Clone, Debug)]
pub struct IndexerService {
  pub config: pactbox_chainweb_indexer::Config,
  /// Serve chainweb-data's endpoints too.
  pub rest: bool,
}

/// Starts the index of the node's chain: the writer on a thread of its
/// own reading the thread-safe backend directly, and the routes over the
/// index merged into `router`.
fn index(
  ix: IndexerService,
  backend: Arc<dyn Backend>,
  blocks: &Arc<Notify>,
  log: &Arc<AccessLog>,
  address: SocketAddr,
  router: &mut axum::Router,
) -> Result<(pactbox_chainweb_indexer::Indexer, pactbox_chainweb_indexer::BackendTask), String> {
  use pactbox_chainweb_indexer::graphql::{self, Api};
  use pactbox_chainweb_indexer::{BackendSource, Indexer, Reader, backend_link, explorer, rest};
  let version = backend.version().clone();
  let (link, task, woken) = backend_link(backend, Arc::clone(blocks));
  let database = ix.config.database.clone();
  let writer = Indexer::start(ix.config, BackendSource::new(link.clone(), woken)).map_err(|e| e.to_string())?;
  let reader = Arc::new(Reader::open(&database).map_err(|e| e.to_string())?);
  let api = Api::new(
    Arc::clone(&reader),
    Some(Arc::new(link)),
    version.clone(),
    writer.events(),
    format!("http://{address}"),
  );
  *router = std::mem::take(router)
    .merge(graphql::router(api.schema(), Arc::clone(log)))
    .merge(explorer::router());
  if ix.rest {
    *router = std::mem::take(router).merge(rest::router(reader, version, Arc::clone(log)));
  }
  Ok((writer, task))
}

/// The running node server.
pub struct Running {
  cuts: channel::UnboundedSender<Cut>,
  progress: mpsc::Receiver<Progress>,
  address: SocketAddr,
  thread: JoinHandle<io::Result<()>>,
}

impl Running {
  /// Starts the node: `init` builds the node, then the service API is served
  /// on `listener`, logging to `log`.
  ///
  /// # Errors
  ///
  /// `init`'s error, or the thread or its runtime failing to start.
  pub fn start(
    init: impl FnOnce() -> Result<Node, String> + Send + 'static,
    listener: std::net::TcpListener,
    log: AccessLog,
  ) -> Result<Self, String> {
    Self::start_mining(init, listener, log, None)
  }

  /// [`Running::start`], coordinating mining as `mining` says when given:
  /// the service API then serves the mining API too.
  ///
  /// # Errors
  ///
  /// As [`Running::start`].
  pub fn start_mining(
    init: impl FnOnce() -> Result<Node, String> + Send + 'static,
    listener: std::net::TcpListener,
    log: AccessLog,
    mining: Option<MiningConfig>,
  ) -> Result<Self, String> {
    Self::start_with(init, listener, log, mining, None)
  }

  /// [`Running::start_mining`], serving the P2P API too when given, and
  /// publishing to peers every cut the node moves to.
  ///
  /// # Errors
  ///
  /// As [`Running::start`].
  pub fn start_with(
    init: impl FnOnce() -> Result<Node, String> + Send + 'static,
    listener: std::net::TcpListener,
    log: AccessLog,
    mining: Option<MiningConfig>,
    p2p: Option<p2p::Server>,
  ) -> Result<Self, String> {
    Self::start_services(
      init,
      listener,
      log,
      Services {
        mining,
        p2p,
        ..Services::default()
      },
    )
  }

  /// Starts the multi-threaded node server with `services` beside the
  /// service API, which also serves `/metrics`.
  ///
  /// # Errors
  ///
  /// As [`Running::start`].
  pub fn start_services(
    init: impl FnOnce() -> Result<Node, String> + Send + 'static,
    listener: std::net::TcpListener,
    log: AccessLog,
    services: Services,
  ) -> Result<Self, String> {
    let Services {
      mining,
      p2p,
      backup,
      header_stream,
      config,
      indexer,
    } = services;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let (cuts, incoming) = channel::unbounded_channel::<Cut>();
    let (report, progress) = mpsc::channel::<Progress>();
    let (ready, started) = mpsc::channel::<Result<(), String>>();
    let thread = std::thread::Builder::new()
      .name("chainweb-node".to_owned())
      .spawn(move || {
        let node = match init() {
          Ok(node) => Arc::new(node),
          Err(e) => {
            let _ = ready.send(Err(e));
            return Ok(());
          },
        };
        let blocks = Arc::new(Notify::new());
        let log = Arc::new(log);
        let version = node.version().name.clone();
        let metrics = Arc::clone(node.metrics());
        let coordinator = mining.map(|cfg| Mining::start(Arc::clone(&node), cfg, Arc::clone(&blocks)));
        let backend: Arc<dyn Backend> = Arc::new(
          Served::new(Arc::clone(&node))
            .with_header_stream(header_stream)
            .with_config(config)
            .with_mining(coordinator.clone()),
        );
        let service = Service {
          backend: Arc::clone(&backend),
          log: Arc::clone(&log),
          blocks: Arc::clone(&blocks),
        };
        let mut router = pactbox_chainweb_rest::router(service);
        if let Some(m) = &coordinator {
          router = router.merge(mining::router(&version, Arc::clone(&log), m.clone()));
        }
        let backup_task = backup.map(|dir| {
          let (backups, task) = backup::start(Arc::clone(&node), dir);
          router = std::mem::take(&mut router).merge(backup::router(&version, Arc::clone(&log), backups));
          task
        });
        let started_ix = indexer.map(|ix| index(ix, Arc::clone(&backend), &blocks, &log, address, &mut router));
        let Ok(indexing) = started_ix.transpose().map_err(|e| ready.send(Err(e))) else {
          return Ok(());
        };
        let scraped_node = Arc::clone(&node);
        router = router.merge(metrics::router(Arc::new(move || {
          scraped_node.metrics().render(&scraped_node.scrape())
        })));
        let router = metrics::counted(router, "service", Arc::clone(&metrics));
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        let _ = ready.send(Ok(()));
        runtime.block_on(async move {
          if let Some(server) = p2p {
            server.spawn(Arc::clone(&node), backend, coordinator.clone(), Arc::clone(&blocks));
          }
          let _indexer = indexing.map(|(writer, task)| (writer, tokio::spawn(task.run())));
          spawn_cut_loop(
            incoming,
            report,
            Arc::clone(&node),
            coordinator.clone(),
            metrics,
            blocks,
          );
          if let Some(m) = coordinator {
            tokio::spawn(m.clone().run());
            tokio::spawn(m.produce());
          }
          if let Some(task) = backup_task {
            tokio::spawn(task);
          }
          axum::serve(
            tokio::net::TcpListener::from_std(listener)?,
            router.into_make_service_with_connect_info::<SocketAddr>(),
          )
          .await
        })
      })
      .map_err(|e| e.to_string())?;
    started.recv().map_err(|e| e.to_string())??;
    Ok(Self {
      cuts,
      progress,
      address,
      thread,
    })
  }

  #[must_use]
  pub fn address(&self) -> SocketAddr {
    self.address
  }

  /// Hands the node a cut to bring its chains to.
  ///
  /// # Errors
  ///
  /// The node's thread having stopped.
  pub fn advance(&self, cut: Cut) -> Result<(), String> {
    self.cuts.send(cut).map_err(|_| self.stopped())
  }

  /// What the node did with the next cut it was handed, once it has.
  ///
  /// # Errors
  ///
  /// The node's thread having stopped.
  pub fn progress(&self) -> Result<Progress, String> {
    self.progress.recv().map_err(|_| self.stopped())
  }

  /// What the node has done with cuts since the last call, without
  /// waiting.
  pub fn progressed(&self) -> impl Iterator<Item = Progress> + '_ {
    self.progress.try_iter()
  }

  fn stopped(&self) -> String {
    if self.thread.is_finished() {
      "the node's thread has stopped".to_owned()
    } else {
      "the node's thread no longer listens".to_owned()
    }
  }
}

fn spawn_cut_loop(
  mut incoming: channel::UnboundedReceiver<Cut>,
  report: mpsc::Sender<Progress>,
  node: Arc<Node>,
  mining: Option<Mining>,
  metrics: Arc<crate::metrics::Metrics>,
  blocks: Arc<Notify>,
) {
  tokio::spawn(async move {
    while let Some(cut) = incoming.recv().await {
      let node = Arc::clone(&node);
      let mining = mining.clone();
      let metrics = Arc::clone(&metrics);
      let blocks = Arc::clone(&blocks);
      let advanced = tokio::task::spawn_blocking(move || {
        let cut = match &mining {
          Some(m) => m.joined(cut),
          None => cut,
        };
        metrics.followed(cut.headers().iter().map(|(c, h)| (*c, h.height())));
        let advanced = node.advance(&cut);
        blocks.notify_waiters();
        if let Some(m) = &mining {
          m.refresh();
        }
        advanced
      })
      .await;
      let Ok(advanced) = advanced else {
        break;
      };
      let progress = advanced
        .into_iter()
        .map(|(chain, r)| (chain, r.map_err(|e| Failure::of(&e))))
        .collect();
      if report.send(progress).is_err() {
        break;
      }
    }
  });
}

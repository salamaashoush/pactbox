//! The node's own thread: it builds the node, serves Chainweb's service
//! API over it, and between requests brings it to each cut the follower
//! hands over. Everything that reads or writes a chain's Pact state runs
//! there, one thing at a time, as the in-process network does on the
//! server's thread; the follower fetches on its own.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use kda_chainweb_header::{BlockHash, Cut};
use kda_chainweb_pact::{BlockError, Difference};
use kda_chainweb_rest::{AccessLog, Service};
use kda_chainweb_version::ChainId;
use tokio::sync::{Notify, mpsc as channel};

use crate::mining::{self, MiningConfig};
use crate::node::{Advanced, Node, NodeError};
use crate::p2p;
use crate::rest::Served;
use crate::{backup, metrics};

/// What bringing the node to one cut did, chain by chain.
pub type Progress = BTreeMap<ChainId, Result<Advanced, Failure>>;

/// Why a chain did not reach the cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
  /// The block Pact refused, which the cut must give up.
  pub refused: Option<BlockHash>,
  /// Where the refused block's outputs first differ from its payload's.
  pub difference: Option<Difference>,
  pub message: String,
}

impl Failure {
  fn of(e: &NodeError) -> Self {
    Self {
      refused: match e {
        NodeError::Refused { header, .. } => Some(header.hash()),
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
      message: e.to_string(),
    }
  }
}

impl fmt::Display for Failure {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

/// What the node's thread serves beside the service API.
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
  /// The indexer, which adds `/graphql` and, when asked, chainweb-data's
  /// endpoints.
  pub indexer: Option<IndexerService>,
}

/// The index the node keeps of its chain, from its own thread.
#[derive(Clone, Debug)]
pub struct IndexerService {
  pub config: kda_chainweb_indexer::Config,
  /// Serve chainweb-data's endpoints too.
  pub rest: bool,
}

thread_local! {
  /// The node `/metrics` reads, on its thread.
  static SCRAPED: RefCell<Option<Rc<RefCell<Node>>>> = const { RefCell::new(None) };
}

fn scrape() -> Option<String> {
  SCRAPED.with_borrow(|n| {
    n.as_ref().map(|n| {
      let node = n.borrow();
      node.metrics().render(&node.scrape())
    })
  })
}

/// Starts the index of the node's chain: the writer on a thread of its
/// own reading the node through the task this thread will run, and the
/// routes over the index, merged into `router`.
fn index(
  ix: IndexerService,
  node: &Rc<RefCell<Node>>,
  blocks: &Arc<Notify>,
  log: &Arc<AccessLog>,
  address: SocketAddr,
  router: &mut axum::Router,
) -> Result<(kda_chainweb_indexer::Indexer, kda_chainweb_indexer::BackendTask), String> {
  use kda_chainweb_indexer::graphql::{self, Api};
  use kda_chainweb_indexer::{BackendSource, Indexer, Reader, backend_link, rest};
  let version = node.borrow().version().clone();
  let (link, task, woken) = backend_link(&version.name, Arc::clone(blocks));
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
  *router = std::mem::take(router).merge(graphql::router(api.schema(), Arc::clone(log)));
  if ix.rest {
    *router = std::mem::take(router).merge(rest::router(reader, version, Arc::clone(log)));
  }
  Ok((writer, task))
}

/// The node's thread, serving.
pub struct Running {
  cuts: channel::UnboundedSender<Cut>,
  progress: mpsc::Receiver<Progress>,
  address: SocketAddr,
  thread: JoinHandle<io::Result<()>>,
}

impl Running {
  /// Starts the node's thread: `init` builds the node there, then the
  /// service API is served on `listener`, logging to `log`.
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

  /// Starts the node's thread with `services` beside the service API,
  /// which also serves `/metrics`.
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
    let (cuts, mut incoming) = channel::unbounded_channel::<Cut>();
    let (report, progress) = mpsc::channel::<Progress>();
    let (ready, started) = mpsc::channel::<Result<(), String>>();
    let thread = std::thread::Builder::new()
      .name("chainweb-node".to_owned())
      .spawn(move || {
        let node = match init() {
          Ok(node) => Rc::new(RefCell::new(node)),
          Err(e) => {
            let _ = ready.send(Err(e));
            return Ok(());
          },
        };
        kda_chainweb_rest::install(Box::new(
          Served::new(Rc::clone(&node))
            .with_header_stream(header_stream)
            .with_config(config),
        ));
        let blocks = Arc::new(Notify::new());
        let log = Arc::new(log);
        let service = Service {
          log: Arc::clone(&log),
          blocks: Arc::clone(&blocks),
        };
        let mut router = kda_chainweb_rest::router(service);
        let mines = mining.is_some();
        let version = node.borrow().version().name.clone();
        let metrics = Arc::clone(node.borrow().metrics());
        if let Some(config) = mining {
          mining::install(Rc::clone(&node), config, Arc::clone(&blocks));
          router = router.merge(mining::router(&version, Arc::clone(&log)));
        }
        let backups = backup.map(|dir| {
          router = std::mem::take(&mut router).merge(backup::router(&version, Arc::clone(&log)));
          backup::install(Rc::clone(&node), dir)
        });
        let started = indexer.map(|ix| index(ix, &node, &blocks, &log, address, &mut router));
        let Ok(indexing) = started.transpose().map_err(|e| ready.send(Err(e))) else {
          return Ok(());
        };
        SCRAPED.set(Some(Rc::clone(&node)));
        router = router.merge(metrics::router(scrape));
        let router = metrics::counted(router, "service", Arc::clone(&metrics));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let local = tokio::task::LocalSet::new();
        let _ = ready.send(Ok(()));
        local.block_on(&runtime, async move {
          if let Some(server) = p2p {
            server.spawn(Rc::clone(&node), Arc::clone(&blocks));
          }
          let _indexer = indexing.map(|(writer, task)| (writer, tokio::spawn(task.run())));
          tokio::task::spawn_local(async move {
            while let Some(cut) = incoming.recv().await {
              let cut = mining::joined(cut);
              metrics.followed(cut.headers().iter().map(|(c, h)| (*c, h.height())));
              let advanced = node.borrow_mut().advance(&cut);
              blocks.notify_waiters();
              mining::refresh();
              let progress = advanced
                .into_iter()
                .map(|(chain, r)| (chain, r.map_err(|e| Failure::of(&e))))
                .collect();
              if report.send(progress).is_err() {
                break;
              }
            }
          });
          if mines {
            tokio::task::spawn_local(mining::run());
            tokio::task::spawn_local(mining::produce());
          }
          if let Some(backups) = backups {
            tokio::task::spawn_local(backups);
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

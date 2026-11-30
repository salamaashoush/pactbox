//! The reference's HTTP server, `pact -s config.yaml`: `POST /api/v1/send`,
//! `/local`, `/poll` and `/listen`, and `GET /version`, over one Pact
//! database, SQLite in the configured directory or in memory. Over a
//! network of chains instead ([`NodeConfig`]), it serves a Chainweb
//! node's service API (`kda-chainweb-rest`) with the network as its
//! backend.
//!
//! Requests are served on one thread, which owns the evaluator and runs
//! each command inline, one at a time, in the order requests submit them.
//! A `/send` or `/local` is answered once its commands have run and their
//! results are recorded, so `/listen` and `/poll` only read: like the
//! reference, they answer 404 for a key without a result instead of
//! waiting for one.
//!
//! Every command runs as the reference's server runs it: free gas, default
//! public data, the simple namespace policy, no execution flags. Results
//! are recorded by the hash the command claims, `/local` results too, and
//! a command whose key already has a result is run before it is refused.

mod config;
mod exec;
mod history;
mod http;
mod node;

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, mpsc};

use axum::Router;
use kda_chainweb_rest::Service;
use tokio::net::TcpListener;

pub use config::{ConfigError, ServerConfig};
pub use exec::execute;
pub use kda_chainweb_rest::AccessLog;
pub use node::{MiningMode, NodeConfig, NodeIndex};

use crate::exec::Store;
use crate::history::History;

#[derive(Debug)]
pub enum ServerError {
  /// The configured port is not a TCP port.
  Port(i64),
  /// A configured directory or the log file could not be created.
  Io(io::Error),
  /// The database could not be opened.
  Database(String),
  /// The network of chains could not be started.
  Network(String),
  Bind(io::Error),
}

impl fmt::Display for ServerError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Port(p) => write!(f, "invalid port: {p}"),
      Self::Io(e) => write!(f, "{e}"),
      Self::Database(e) => write!(f, "cannot open the database: {e}"),
      Self::Network(e) => write!(f, "cannot start the network: {e}"),
      Self::Bind(e) => write!(f, "cannot listen: {e}"),
    }
  }
}

impl std::error::Error for ServerError {}

/// A server bound to its port, not yet serving.
pub struct Server {
  listener: TcpListener,
  router: Router,
  thread: mpsc::Sender<exec::Serve>,
  /// The writer of the network's index, while the server serves.
  indexer: Option<kda_chainweb_indexer::Indexer>,
}

impl Server {
  /// Creates the configured directories, opens the database and binds
  /// `127.0.0.1` at the configured port (0 picks a free one).
  ///
  /// # Errors
  ///
  /// A directory, the database, the log file or the port that cannot be
  /// had.
  pub async fn bind(config: &ServerConfig) -> Result<Self, ServerError> {
    for dir in [&config.persist_dir, &config.log_dir].into_iter().flatten() {
      std::fs::create_dir_all(dir).map_err(ServerError::Io)?;
    }
    let store = config
      .persist_dir
      .as_ref()
      .map_or(Store::Memory, |d| Store::File(d.join("pactdb.sqlite")));
    let history = Arc::new(History::default());
    let thread = exec::spawn(store, Arc::clone(&history)).map_err(ServerError::Database)?;
    let log = match &config.log_dir {
      Some(dir) => AccessLog::file(dir).map_err(ServerError::Io)?,
      None => AccessLog::Stdout,
    };
    let port = u16::try_from(config.port).map_err(|_| ServerError::Port(config.port))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
      .await
      .map_err(ServerError::Bind)?;
    let app = http::App {
      history,
      log: Arc::new(log),
    };
    Ok(Self {
      listener,
      router: Router::new().fallback(http::handle).with_state(app),
      thread,
      indexer: None,
    })
  }

  /// Starts the network `config` describes and binds `127.0.0.1` at its
  /// port (0 picks a free one), logging requests to stdout.
  ///
  /// # Errors
  ///
  /// The network failing to start (a genesis transaction or the first
  /// coinbase failing), or the port.
  pub async fn bind_node(config: &NodeConfig) -> Result<Self, ServerError> {
    Self::bind_node_logging(config, AccessLog::Stdout).await
  }

  /// [`Server::bind_node`], logging requests to `log`. With
  /// `config.indexer`, the network is indexed: the writer on a thread of
  /// its own, reading the network through a task on the server's thread,
  /// and the index's routes beside the service API's.
  ///
  /// # Errors
  ///
  /// As for [`Server::bind_node`], or the index failing to open.
  pub async fn bind_node_logging(config: &NodeConfig, log: AccessLog) -> Result<Self, ServerError> {
    let network = config.network();
    let version = network.version.clone();
    let blocks = Arc::new(tokio::sync::Notify::new());
    let backend: Arc<dyn kda_chainweb_rest::Backend> = Arc::new(
      kda_pact_network::NetworkBackend::spawn(move || {
        let mut network = kda_pact_network::Network::new(network).map_err(|e| e.to_string())?;
        network.start_producing();
        Ok(network)
      })
      .map_err(ServerError::Network)?,
    );
    let index = config.indexer.as_ref();
    let linked = index.map(|_| kda_chainweb_indexer::backend_link(Arc::clone(&backend), Arc::clone(&blocks)));
    let (link, task) = match linked {
      Some((link, task, woken)) => (Some((link, woken)), Some(task)),
      None => (None, None),
    };
    let on_demand = matches!(config.mining, MiningMode::OnDemand(_));
    let producing = Arc::clone(&blocks);
    let producing_backend = Arc::clone(&backend);
    let startup: exec::Startup = Box::new(move || {
      if on_demand {
        node::produce(producing_backend, producing);
      }
      if let Some(task) = task {
        tokio::spawn(task.run());
      }
    });
    let thread = exec::spawn_server(move || Ok(()), startup).map_err(ServerError::Network)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
      .await
      .map_err(ServerError::Bind)?;
    let log = Arc::new(log);
    let mut router = kda_chainweb_rest::router(Service {
      backend,
      log: Arc::clone(&log),
      blocks,
    });
    let mut indexer = None;
    if let (Some(index), Some((link, woken))) = (index, link) {
      let host = format!("http://{}", listener.local_addr().map_err(ServerError::Io)?);
      let (served, writer) = node::index(index, version, link, woken, host, &log).map_err(ServerError::Database)?;
      router = router.merge(served);
      indexer = Some(writer);
    }
    Ok(Self {
      listener,
      router,
      thread,
      indexer,
    })
  }

  /// # Errors
  ///
  /// The socket's address being unavailable.
  pub fn local_addr(&self) -> io::Result<SocketAddr> {
    self.listener.local_addr()
  }

  /// Serves until the process ends, on the server's own thread.
  ///
  /// # Errors
  ///
  /// Accepting connections failing, or the server thread being gone.
  pub async fn run(self) -> Result<(), ServerError> {
    let gone = || ServerError::Io(io::Error::other("the server thread has stopped"));
    let _indexer = self.indexer;
    let listener = self.listener.into_std().map_err(ServerError::Io)?;
    let (done, finished) = tokio::sync::oneshot::channel();
    self.thread.send((listener, self.router, done)).map_err(|_| gone())?;
    finished.await.map_err(|_| gone())?.map_err(ServerError::Io)
  }
}

/// Binds and serves `config`.
///
/// # Errors
///
/// See [`Server::bind`] and [`Server::run`].
pub async fn serve(config: ServerConfig) -> Result<(), ServerError> {
  Server::bind(&config).await?.run().await
}

/// Binds and serves a network of chains as a Chainweb node.
///
/// # Errors
///
/// See [`Server::bind_node`] and [`Server::run`].
pub fn serve_node_blocking(config: &NodeConfig) -> Result<(), ServerError> {
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?
    .block_on(async { Server::bind_node_logging(config, AccessLog::Stdout).await?.run().await })
}

/// Binds a network of chains as [`Server::bind_node_logging`] does and
/// serves it on a thread of its own, for a caller that goes on to use it,
/// as `pact dev` does; the address it listens on.
///
/// # Errors
///
/// The runtime, the network or the port failing, as for
/// [`Server::bind_node`].
pub fn spawn_node(config: &NodeConfig, log: AccessLog) -> Result<SocketAddr, ServerError> {
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?;
  let server = runtime.block_on(Server::bind_node_logging(config, log))?;
  let addr = server.local_addr().map_err(ServerError::Io)?;
  std::thread::spawn(move || {
    if let Err(e) = runtime.block_on(server.run()) {
      eprintln!("pact server: {e}");
    }
  });
  Ok(addr)
}

/// [`serve`] on a runtime of its own, for a caller without one.
///
/// # Errors
///
/// See [`serve`]; the runtime failing to start is an I/O error.
pub fn serve_blocking(config: ServerConfig) -> Result<(), ServerError> {
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?
    .block_on(serve(config))
}

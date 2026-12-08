//! The reference's HTTP server, `pact -s config.yaml`: `POST /api/v1/send`,
//! `/local`, `/poll` and `/listen`, and `GET /version`, over one Pact
//! database, SQLite in the configured directory or in memory. Over a
//! network of chains instead ([`NodeConfig`]), it serves a Chainweb
//! node's service API (`pactbox-chainweb-rest`) with the network as its
//! backend.
//!
//! For `pact -s`, a dedicated thread owns the evaluator and runs `/send`
//! and `/local` in order while HTTP serving, `/poll`, `/listen` and
//! `/version` run concurrently on the multi-threaded Tokio runtime. For
//! `pact server --chains`, [`NetworkBackend`](pactbox_network::NetworkBackend)
//! serves lock-free concurrent `/local` and read queries across all CPU
//! cores while mutations run on the network thread.

mod config;
mod dev_routes;
mod exec;
mod history;
mod host;
mod http;
mod node;

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use pactbox_chainweb_rest::Service;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub use config::{ConfigError, ServerConfig};
pub use dev_routes::{DevEvent, DevEvents, DevNodeInfo};
pub use exec::execute;
pub use host::{BlockingHost, Capabilities, Forks, Host, HostAccount, HostInfo, Worker, WorkerLease, Workers};
pub use node::{MiningMode, NodeConfig, NodeIndex};
pub use pactbox_chainweb_rest::AccessLog;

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

struct Tasks(Vec<JoinHandle<()>>);

impl Drop for Tasks {
  fn drop(&mut self) {
    for task in &self.0 {
      task.abort();
    }
  }
}

/// A server bound to its port, not yet serving.
pub struct Server {
  listener: TcpListener,
  router: Router,
  /// Background tasks (mining schedule, indexer link) aborted on drop.
  tasks: Tasks,
  /// The writer of the network's index, while the server serves.
  indexer: Option<pactbox_chainweb_indexer::Indexer>,
  instance_id: Option<String>,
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
    let exec = exec::spawn(store, Arc::clone(&history)).map_err(ServerError::Database)?;
    let log = match &config.log_dir {
      Some(dir) => AccessLog::file(dir).map_err(ServerError::Io)?,
      None => AccessLog::Stdout,
    };
    let port = u16::try_from(config.port).map_err(|_| ServerError::Port(config.port))?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
      .await
      .map_err(ServerError::Bind)?;
    let app = http::App {
      exec,
      history,
      log: Arc::new(log),
    };
    Ok(Self {
      listener,
      router: Router::new().fallback(http::handle).with_state(app),
      tasks: Tasks(Vec::new()),
      indexer: None,
      instance_id: None,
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
  /// its own, reading the network through a task on the runtime,
  /// and the index's routes beside the service API's.
  ///
  /// # Errors
  ///
  /// As for [`Server::bind_node`], or the index failing to open.
  pub async fn bind_node_logging(config: &NodeConfig, log: AccessLog) -> Result<Self, ServerError> {
    Self::bind_node_inner(config, log, None).await
  }

  /// Like [`Server::bind_node_logging`], also mounting the `/dev/*` control
  /// routes (`/dev/snapshot`, `/dev/revert`, `/dev/release`, `/dev/time`,
  /// `/dev/events`) for `pact dev`.
  ///
  /// # Errors
  ///
  /// As for [`Server::bind_node_logging`].
  pub async fn bind_dev_node(config: &NodeConfig, log: AccessLog) -> Result<(Self, DevEvents), ServerError> {
    let events = DevEvents::default();
    let server = Self::bind_node_inner(config, log, Some(events.clone())).await?;
    Ok((server, events))
  }

  async fn bind_node_inner(
    config: &NodeConfig,
    log: AccessLog,
    dev_events: Option<DevEvents>,
  ) -> Result<Self, ServerError> {
    if let Some(dir) = &config.persist_dir {
      std::fs::create_dir_all(dir).map_err(ServerError::Io)?;
    }
    let network = config.network();
    let version = network.version.clone();
    let header_stream = config.header_stream;
    let blocks = Arc::new(tokio::sync::Notify::new());
    let net_backend = Arc::new(
      pactbox_network::NetworkBackend::spawn(move || {
        let mut network = pactbox_network::Network::new(network).map_err(|e| e.to_string())?;
        network.start_producing();
        Ok(network)
      })
      .map(|b| b.with_header_stream(header_stream))
      .map_err(ServerError::Network)?,
    );
    let backend: Arc<dyn pactbox_chainweb_rest::Backend> = net_backend.clone();
    let index = config.indexer.as_ref();
    let linked = index.map(|_| pactbox_chainweb_indexer::backend_link(Arc::clone(&backend), Arc::clone(&blocks)));
    let (link, task) = match linked {
      Some((link, task, woken)) => (Some((link, woken)), Some(task)),
      None => (None, None),
    };
    let mut tasks = Vec::new();
    if matches!(config.mining, MiningMode::OnDemand(_)) {
      let b = Arc::clone(&backend);
      let n = Arc::clone(&blocks);
      tasks.push(tokio::spawn(async move {
        node::produce_loop(b, n).await;
      }));
    }
    if let Some(task) = task {
      tasks.push(tokio::spawn(task.run()));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))
      .await
      .map_err(ServerError::Bind)?;
    let log = Arc::new(log);
    let mut router = pactbox_chainweb_rest::router(Service {
      backend,
      log: Arc::clone(&log),
      blocks: Arc::clone(&blocks),
    });
    #[cfg(feature = "evm")]
    if version.is_revolution() {
      router = router.merge(node::evm_router(
        Arc::clone(&net_backend),
        version.clone(),
        Arc::clone(&blocks),
      ));
    }
    let mut instance_id = None;
    if let Some(events) = dev_events {
      let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
      let id = format!("{}-{nanos}", std::process::id());
      let mining = match config.mining {
        MiningMode::OnDemand(_) => "on-demand",
        MiningMode::Manual => "manual",
      };
      let info = DevNodeInfo {
        instance_id: id.clone(),
        network_id: version.name.clone(),
        chains: version.graph.chains().map(|c| c.0).collect(),
        mining: mining.to_owned(),
        indexer: index.is_some(),
      };
      router = router.merge(dev_routes::router(net_backend, blocks, events, Arc::clone(&log), info));
      instance_id = Some(id);
    }
    let mut indexer = None;
    if let (Some(index), Some((link, woken))) = (index, link) {
      let host = format!("http://{}", listener.local_addr().map_err(ServerError::Io)?);
      let (served, writer) = node::index(index, version, link, woken, host, &log).map_err(ServerError::Database)?;
      router = router.merge(served);
      indexer = Some(writer);
    }
    router = router.merge(pactbox_chainweb_indexer::explorer::router());
    Ok(Self {
      listener,
      router,
      tasks: Tasks(tasks),
      indexer,
      instance_id,
    })
  }

  /// # Errors
  ///
  /// The socket's address being unavailable.
  pub fn local_addr(&self) -> io::Result<SocketAddr> {
    self.listener.local_addr()
  }

  /// The unique instance token exposed on `GET /dev/info` when mounted with
  /// `/dev/*` routes.
  #[must_use]
  pub fn instance_id(&self) -> Option<&str> {
    self.instance_id.as_deref()
  }

  /// Serves until `shutdown` resolves, then gracefully stops HTTP serving,
  /// aborts background tasks BEFORE dropping the indexer so SQLite WAL flushes
  /// immediately without hanging.
  ///
  /// # Errors
  ///
  /// Accepting connections failing.
  pub async fn run_until<F>(self, shutdown: F) -> Result<(), ServerError>
  where
    F: std::future::Future<Output = ()> + Send + 'static,
  {
    let Self {
      listener,
      router,
      tasks,
      indexer,
      ..
    } = self;
    let res = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
      .with_graceful_shutdown(shutdown)
      .await
      .map_err(ServerError::Io);
    // Drop background tasks first (disconnecting `BackendTask.wake`) so
    // `Indexer::drop` wakes immediately and cleanly checkpoints SQLite WAL.
    drop(tasks);
    drop(indexer);
    res
  }

  /// Serves until the process ends, on the calling Tokio runtime.
  ///
  /// # Errors
  ///
  /// Accepting connections failing.
  pub async fn run(self) -> Result<(), ServerError> {
    self.run_until(std::future::pending()).await
  }
}

/// Resolves on `SIGINT` (Ctrl-C) or (on Unix) `SIGTERM` for graceful shutdown.
pub async fn shutdown_signal() {
  let ctrl_c = async {
    let _ = tokio::signal::ctrl_c().await;
  };
  #[cfg(unix)]
  {
    let term = async {
      if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        sig.recv().await;
      } else {
        std::future::pending::<()>().await;
      }
    };
    tokio::select! {
      () = ctrl_c => {},
      () = term => {},
    }
  }
  #[cfg(not(unix))]
  {
    ctrl_c.await;
  }
}

/// Handle to a background development node thread with graceful shutdown on drop.
pub struct NodeHandle {
  addr: SocketAddr,
  instance_id: Option<String>,
  stopped: Arc<std::sync::atomic::AtomicBool>,
  shutdown: Option<tokio::sync::oneshot::Sender<()>>,
  thread: Option<std::thread::JoinHandle<()>>,
}

impl NodeHandle {
  #[must_use]
  pub const fn addr(&self) -> SocketAddr {
    self.addr
  }

  #[must_use]
  pub fn instance_id(&self) -> Option<&str> {
    self.instance_id.as_deref()
  }

  /// Returns `true` once the server has stopped (e.g. after `SIGINT`/`SIGTERM`).
  #[must_use]
  pub fn is_stopped(&self) -> bool {
    self.stopped.load(std::sync::atomic::Ordering::Acquire)
  }

  /// Signals graceful shutdown and waits for the server + indexer threads to exit.
  pub fn shutdown(mut self) {
    self.stop();
  }

  fn stop(&mut self) {
    if let Some(tx) = self.shutdown.take() {
      let _ = tx.send(());
    }
    if let Some(handle) = self.thread.take() {
      let _ = handle.join();
    }
  }
}

impl Drop for NodeHandle {
  fn drop(&mut self) {
    self.stop();
  }
}

/// Binds and serves `config`.
///
/// # Errors
///
/// See [`Server::bind`] and [`Server::run`].
pub async fn serve(config: ServerConfig) -> Result<(), ServerError> {
  Server::bind(&config).await?.run_until(shutdown_signal()).await
}

/// Binds and serves a network of chains as a Chainweb node.
///
/// # Errors
///
/// See [`Server::bind_node`] and [`Server::run`].
pub fn serve_node_blocking(config: &NodeConfig) -> Result<(), ServerError> {
  use std::io::Write as _;

  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?
    .block_on(async {
      let server = Server::bind_node_logging(config, AccessLog::Stdout).await?;
      if let Ok(addr) = server.local_addr() {
        let chains = config.graph.order();
        let mining = match config.mining {
          MiningMode::OnDemand(_) => "on-demand",
          MiningMode::Manual => "manual",
        };
        let genesis = if config.genesis {
          "genesis + gas"
        } else {
          "no genesis (gas-free)"
        };
        let mut out = io::stdout().lock();
        let _ = writeln!(
          out,
          "pact server: listening on http://{addr} ({chains} chains, network \"{}\", {genesis}, mining {mining})",
          config.network_id
        );
        let _ = writeln!(
          out,
          "pact server: API at http://{addr}/chainweb/0.0/{}/chain/0/pact/api/v1",
          config.network_id
        );
        if let Some(idx) = &config.indexer {
          let _ = writeln!(
            out,
            "pact server: indexer GraphQL at http://{addr}/graphql{}",
            if idx.rest { " (REST /stats, /txs enabled)" } else { "" }
          );
        }
        let _ = out.flush();
      }
      server.run_until(shutdown_signal()).await
    })
}

/// Binds and serves a development network (with `/dev/*` control routes
/// mounted alongside Chainweb's service API and optional indexer), calling
/// `on_bound` once the TCP listener is ready and serving until `SIGINT`/`SIGTERM`.
///
/// # Errors
///
/// See [`Server::bind_dev_node`] and [`Server::run`].
pub fn serve_dev_node_blocking<F>(config: &NodeConfig, log: AccessLog, on_bound: F) -> Result<(), ServerError>
where
  F: FnOnce(SocketAddr, &str),
{
  tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?
    .block_on(async {
      let (server, events) = Server::bind_dev_node(config, log).await?;
      events.mark_ready();
      let addr = server.local_addr().map_err(ServerError::Io)?;
      let id = server.instance_id().unwrap_or_default().to_owned();
      on_bound(addr, &id);
      server.run_until(shutdown_signal()).await
    })
}

/// Binds a network of chains as [`Server::bind_node_logging`] does and
/// serves it on a thread of its own, for a caller that goes on to use it,
/// returning the address it listens on.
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

/// Like [`spawn_node`], also mounting the `/dev/*` control routes and
/// returning a joinable [`NodeHandle`] and [`DevEvents`] channel so `pact dev`
/// can publish deploy/failure events and shut down cleanly.
///
/// # Errors
///
/// As for [`spawn_node`].
pub fn spawn_dev_node(config: &NodeConfig, log: AccessLog) -> Result<(NodeHandle, DevEvents), ServerError> {
  let runtime = tokio::runtime::Builder::new_multi_thread()
    .enable_all()
    .build()
    .map_err(ServerError::Io)?;
  let (server, events) = runtime.block_on(Server::bind_dev_node(config, log))?;
  let addr = server.local_addr().map_err(ServerError::Io)?;
  let instance_id = server.instance_id().map(ToOwned::to_owned);
  let (tx, rx) = tokio::sync::oneshot::channel::<()>();
  let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
  let stopped_bg = Arc::clone(&stopped);
  let thread = std::thread::spawn(move || {
    let shutdown = async move {
      tokio::select! {
        _ = rx => {},
        () = shutdown_signal() => {},
      }
    };
    if let Err(e) = runtime.block_on(server.run_until(shutdown)) {
      eprintln!("pact server: {e}");
    }
    stopped_bg.store(true, std::sync::atomic::Ordering::Release);
  });
  Ok((
    NodeHandle {
      addr,
      instance_id,
      stopped,
      shutdown: Some(tx),
      thread: Some(thread),
    },
    events,
  ))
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

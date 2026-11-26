//! The reference's HTTP server, `pact -s config.yaml`: `POST /api/v1/send`,
//! `/local`, `/poll` and `/listen`, and `GET /version`, over one Pact
//! database, SQLite in the configured directory or in memory.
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
mod cors;
mod exec;
mod history;
mod http;
mod log;
mod media;

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, mpsc};

use axum::Router;
use tokio::net::TcpListener;

pub use config::{ConfigError, ServerConfig};
pub use exec::execute;

use crate::exec::Store;
use crate::history::History;
use crate::log::AccessLog;

#[derive(Debug)]
pub enum ServerError {
  /// The configured port is not a TCP port.
  Port(i64),
  /// A configured directory or the log file could not be created.
  Io(io::Error),
  /// The database could not be opened.
  Database(String),
  Bind(io::Error),
}

impl fmt::Display for ServerError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Port(p) => write!(f, "invalid port: {p}"),
      Self::Io(e) => write!(f, "{e}"),
      Self::Database(e) => write!(f, "cannot open the database: {e}"),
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

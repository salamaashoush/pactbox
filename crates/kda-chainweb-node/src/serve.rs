//! The node's own thread: it builds the node, serves Chainweb's service
//! API over it, and between requests brings it to each cut the follower
//! hands over. Everything that reads or writes a chain's Pact state runs
//! there, one thing at a time, as the in-process network does on the
//! server's thread; the follower fetches on its own.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;

use kda_chainweb_header::Cut;
use kda_chainweb_rest::{AccessLog, Service};
use kda_chainweb_version::ChainId;
use tokio::sync::{Notify, mpsc as channel};

use crate::mining::{self, MiningConfig};
use crate::node::{Advanced, Node};
use crate::p2p;
use crate::rest::Served;

/// What bringing the node to one cut did, chain by chain.
pub type Progress = BTreeMap<ChainId, Result<Advanced, String>>;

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
        kda_chainweb_rest::install(Box::new(Served::new(Rc::clone(&node))));
        let blocks = Arc::new(Notify::new());
        let log = Arc::new(log);
        let service = Service {
          log: Arc::clone(&log),
          blocks: Arc::clone(&blocks),
        };
        let mut router = kda_chainweb_rest::router(service);
        let mines = mining.is_some();
        if let Some(config) = mining {
          let version = node.borrow().version().name.clone();
          mining::install(Rc::clone(&node), config, Arc::clone(&blocks));
          router = router.merge(mining::router(&version, log));
        }
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        let local = tokio::task::LocalSet::new();
        let _ = ready.send(Ok(()));
        local.block_on(&runtime, async move {
          if let Some(server) = p2p {
            server.spawn(Rc::clone(&node), Arc::clone(&blocks));
          }
          tokio::task::spawn_local(async move {
            while let Some(cut) = incoming.recv().await {
              let cut = mining::joined(cut);
              let advanced = node.borrow_mut().advance(&cut);
              blocks.notify_waiters();
              mining::refresh();
              let progress = advanced
                .into_iter()
                .map(|(chain, r)| (chain, r.map_err(|e| e.to_string())))
                .collect();
              if report.send(progress).is_err() {
                break;
              }
            }
          });
          if mines {
            tokio::task::spawn_local(mining::run());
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

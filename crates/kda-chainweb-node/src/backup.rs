//! The backup API, chainweb-node's `--enable-backup-api`
//! (`Chainweb.RestAPI.Backup`, `Chainweb.Backup`): `POST make-backup`
//! starts a backup into the backup directory, named by the microseconds
//! since the epoch it started at, and answers that name at once (202); a
//! request while one runs answers the running one's. `GET
//! check-backup/<name>` answers its status: `backup-in-progress`,
//! `backup-done` or `backup-failed`, or 404 `no such backup`.
//!
//! The backup is a store's directory ([`kda_chainweb_store::Store::backup_blocks`],
//! [`kda_chainweb_store::Store::backup_chain`]) with a `status` file; with
//! `?backupPact` it holds each chain's Pact database too. It runs on the
//! node's thread, a chain at a time, letting requests and new cuts in
//! between.
//!
//! Chainweb writes a failure's status to `<name>/0/status`, not to the
//! `<name>/status` it reads back, so a failed backup reads as in progress
//! for good; so it does here.

use std::cell::RefCell;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use axum::routing::any;
use kda_chainweb_rest::AccessLog;
use kda_chainweb_rest::http::{logged, typed};
use tokio::sync::mpsc;

use crate::node::{Node, NodeError};

const PLAIN: &str = "text/plain;charset=utf-8";
const IN_PROGRESS: &str = "backup-in-progress";
const DONE: &str = "backup-done";
const FAILED: &str = "backup-failed";

struct Backups {
  node: Rc<RefCell<Node>>,
  dir: PathBuf,
  /// The backup running, by name.
  current: Option<String>,
  /// Backups to make, for the task that makes them.
  queue: mpsc::UnboundedSender<(String, bool)>,
}

thread_local! {
  static BACKUPS: RefCell<Option<Backups>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Backups) -> T) -> Option<T> {
  BACKUPS.with_borrow_mut(|b| b.as_mut().map(f))
}

/// Serves backups into `dir` on this thread, the node's; the task that
/// makes them, to run there.
pub(crate) fn install(node: Rc<RefCell<Node>>, dir: PathBuf) -> impl Future<Output = ()> {
  let (queue, mut requests) = mpsc::unbounded_channel();
  BACKUPS.set(Some(Backups {
    node,
    dir,
    current: None,
    queue,
  }));
  async move {
    while let Some((name, pact)) = requests.recv().await {
      run(name, pact).await;
    }
  }
}

type Handled = Pin<Box<dyn Future<Output = Response> + Send>>;

/// The backup API's routes under the version's path.
pub(crate) fn router(version: &str, log: Arc<AccessLog>) -> Router {
  let base = format!("/chainweb/0.0/{version}");
  let route = |log: Arc<AccessLog>, f: fn(Request) -> Handled| {
    any(move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
      let log = Arc::clone(&log);
      async move { logged(&log, peer, req, f).await }
    })
  };
  Router::new()
    .route(
      &format!("{base}/make-backup"),
      route(Arc::clone(&log), |r| Box::pin(std::future::ready(make_backup(&r)))),
    )
    .route(
      &format!("{base}/check-backup/{{name}}"),
      route(log, |r| Box::pin(std::future::ready(check_backup(&r)))),
    )
}

fn method_not_allowed() -> Response {
  typed(StatusCode::METHOD_NOT_ALLOWED, PLAIN, Body::empty())
}

/// servant's `QueryFlag`: present bare or with a true value.
fn flag(query: &str, name: &str) -> bool {
  query.split('&').any(|p| match p.split_once('=') {
    None => p == name,
    Some((k, v)) => k == name && matches!(v.to_ascii_lowercase().as_str(), "" | "true" | "1"),
  })
}

fn make_backup(req: &Request) -> Response {
  if req.method() != Method::POST {
    return method_not_allowed();
  }
  let pact = flag(req.uri().query().unwrap_or(""), "backupPact");
  let started = with(|b| {
    if let Some(running) = &b.current {
      tracing::info!(target: "backup", "requested backup, but backup {running} is already in progress.");
      return running.clone();
    }
    let name = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| d.as_micros())
      .to_string();
    b.current = Some(name.clone());
    let _ = b.queue.send((name.clone(), pact));
    name
  });
  let Some(name) = started else {
    return typed(StatusCode::NOT_FOUND, PLAIN, Body::empty());
  };
  typed(StatusCode::ACCEPTED, PLAIN, name)
}

async fn run(name: String, pact: bool) {
  let Some((node, dir)) = with(|b| (Rc::clone(&b.node), b.dir.join(&name))) else {
    return;
  };
  tracing::info!(target: "backup", "making backup to {}", dir.display());
  let made = make(&node, &dir, pact).await;
  let status = match &made {
    Ok(()) => fs::write(dir.join("status"), DONE),
    Err(e) => {
      tracing::error!(target: "backup", "backup to {} failed: {e}", dir.display());
      fs::create_dir_all(dir.join("0")).and_then(|()| fs::write(dir.join("0").join("status"), FAILED))
    },
  };
  if let Err(e) = status {
    tracing::error!(target: "backup", "writing the status of {}: {e}", dir.display());
  }
  with(|b| b.current = None);
}

async fn make(node: &Rc<RefCell<Node>>, dir: &Path, pact: bool) -> Result<(), NodeError> {
  let io = |e: std::io::Error| NodeError::Missing(format!("a backup directory {}: {e}", dir.display()));
  fs::create_dir_all(dir).map_err(io)?;
  fs::write(dir.join("status"), IN_PROGRESS).map_err(io)?;
  node.borrow().store().backup_blocks(dir, pact)?;
  tracing::info!(target: "backup", "block store backed up");
  if pact {
    let chains: Vec<_> = node.borrow().running().collect();
    for chain in chains {
      tokio::task::yield_now().await;
      node.borrow_mut().backup_chain(chain, dir)?;
    }
    tracing::info!(target: "backup", "pact databases backed up");
  }
  Ok(())
}

fn check_backup(req: &Request) -> Response {
  if req.method() != Method::GET {
    return method_not_allowed();
  }
  let name = req.uri().path().rsplit('/').next().unwrap_or("").to_owned();
  let Some(dir) = with(|b| b.dir.clone()) else {
    return typed(StatusCode::NOT_FOUND, PLAIN, Body::empty());
  };
  tracing::info!(target: "backup", "checking backup {name}");
  let status = if name.is_empty() || name == "." || name == ".." {
    None
  } else {
    fs::read_to_string(dir.join(&name).join("status")).ok()
  };
  match status.as_deref() {
    Some(s @ (IN_PROGRESS | DONE | FAILED)) => typed(StatusCode::OK, PLAIN, s.to_owned()),
    Some(other) => typed(
      StatusCode::INTERNAL_SERVER_ERROR,
      PLAIN,
      format!("HasTextRepresentation BackupStatus: invalid BackupStatus {other:?}"),
    ),
    None => typed(StatusCode::NOT_FOUND, PLAIN, "no such backup"),
  }
}

//! The backup API, chainweb-node's `--enable-backup-api`
//! (`Chainweb.RestAPI.Backup`, `Chainweb.Backup`): `POST make-backup`
//! starts a backup into the backup directory, named by the microseconds
//! since the epoch it started at, and answers that name at once (202); a
//! request while one runs answers the running one's. `GET
//! check-backup/<name>` answers its status: `backup-in-progress`,
//! `backup-done` or `backup-failed`, or 404 `no such backup`.
//!
//! Backups run on Tokio's blocking pool over read-only WAL connections
//! (`Store::backup_blocks` and `Store::backup_chain`), so no chain database
//! is closed and HTTP/P2P requests, mining, and block execution keep running
//! without interruption.
//!
//! Chainweb writes a failure's status to `<name>/0/status`, not to the
//! `<name>/status` it reads back, so a failed backup reads as in progress
//! for good; so it does here.

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{Method, StatusCode};
use axum::response::Response;
use axum::routing::any;
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_rest::http::{logged, typed};
use tokio::sync::mpsc;

use crate::node::{Node, NodeError};

const PLAIN: &str = "text/plain;charset=utf-8";
const IN_PROGRESS: &str = "backup-in-progress";
const DONE: &str = "backup-done";
const FAILED: &str = "backup-failed";

#[derive(Clone)]
pub(crate) struct Backups(Arc<StateInner>);

struct StateInner {
  node: Arc<Node>,
  dir: PathBuf,
  /// The backup running, by name.
  current: Mutex<Option<String>>,
  /// Backups to make, for the background task that makes them.
  queue: mpsc::UnboundedSender<(String, bool)>,
}

/// Creates backup state for `dir` and returns the handle plus the background
/// task that executes backups without blocking serving or chain workers.
pub(crate) fn start(node: Arc<Node>, dir: PathBuf) -> (Backups, impl std::future::Future<Output = ()> + Send) {
  let (queue, mut requests) = mpsc::unbounded_channel();
  let backups = Backups(Arc::new(StateInner {
    node,
    dir,
    current: Mutex::new(None),
    queue,
  }));
  let worker = backups.clone();
  let task = async move {
    while let Some((name, pact)) = requests.recv().await {
      worker.run(name, pact).await;
    }
  };
  (backups, task)
}

/// The backup API's routes under the version's path.
pub(crate) fn router(version: &str, log: Arc<AccessLog>, backups: Backups) -> Router {
  let base = format!("/chainweb/0.0/{version}");
  let make_log = Arc::clone(&log);
  let check_log = log;
  Router::new()
    .route(
      &format!("{base}/make-backup"),
      any(
        move |State(b): State<Backups>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
          let log = Arc::clone(&make_log);
          async move { logged(&log, peer, req, |r| async move { b.make_backup(&r) }).await }
        },
      ),
    )
    .route(
      &format!("{base}/check-backup/{{name}}"),
      any(
        move |State(b): State<Backups>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
          let log = Arc::clone(&check_log);
          async move { logged(&log, peer, req, |r| async move { b.check_backup(&r) }).await }
        },
      ),
    )
    .with_state(backups)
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

/// Maximum length of a backup directory name accepted on `GET check-backup/<name>`.
const MAX_BACKUP_NAME_LEN: usize = 128;

/// Strict backup directory name validation: only ASCII alphanumerics, `-`, and `_`.
/// Prevents path traversal (`.`, `..`, `/`, `\`, null bytes, percent sequences).
fn is_valid_backup_name(name: &str) -> bool {
  !name.is_empty()
    && name.len() <= MAX_BACKUP_NAME_LEN
    && name
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Backups {
  fn make_backup(&self, req: &Request) -> Response {
    if req.method() != Method::POST {
      return method_not_allowed();
    }
    let pact = flag(req.uri().query().unwrap_or(""), "backupPact");
    let mut current = self.0.current.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(running) = current.as_ref() {
      tracing::info!(target: "backup", "requested backup, but backup {running} is already in progress.");
      return typed(StatusCode::ACCEPTED, PLAIN, running.clone());
    }
    let name = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| d.as_micros())
      .to_string();
    *current = Some(name.clone());
    let _ = self.0.queue.send((name.clone(), pact));
    typed(StatusCode::ACCEPTED, PLAIN, name)
  }

  async fn run(&self, name: String, pact: bool) {
    let dir = self.0.dir.join(&name);
    tracing::info!(target: "backup", "making backup to {}", dir.display());
    let node = Arc::clone(&self.0.node);
    let target = dir.clone();
    let made = tokio::task::spawn_blocking(move || make_blocking(&node, &target, pact))
      .await
      .unwrap_or_else(|e| Err(NodeError::Missing(format!("backup task panicked: {e}"))));
    let status = match &made {
      Ok(()) => write_status(&dir.join("status"), DONE),
      Err(e) => {
        tracing::error!(target: "backup", "backup to {} failed: {e}", dir.display());
        fs::create_dir_all(dir.join("0")).and_then(|()| write_status(&dir.join("0").join("status"), FAILED))
      },
    };
    if let Err(e) = status {
      tracing::error!(target: "backup", "writing the status of {}: {e}", dir.display());
    }
    *self.0.current.lock().unwrap_or_else(PoisonError::into_inner) = None;
  }

  fn check_backup(&self, req: &Request) -> Response {
    if req.method() != Method::GET {
      return method_not_allowed();
    }
    let name = req.uri().path().rsplit('/').next().unwrap_or("").to_owned();
    tracing::info!(target: "backup", "checking backup {name}");
    let status = if is_valid_backup_name(&name) {
      fs::read_to_string(self.0.dir.join(&name).join("status")).ok()
    } else {
      None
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
}

/// Writes a status file whole: `check-backup` reads it while the backup
/// runs, and a file caught half-written is no status at all.
fn write_status(path: &Path, status: &str) -> std::io::Result<()> {
  let partial = path.with_extension("partial");
  fs::write(&partial, status)?;
  fs::rename(&partial, path)
}

fn make_blocking(node: &Node, dir: &Path, pact: bool) -> Result<(), NodeError> {
  let io = |e: std::io::Error| NodeError::Missing(format!("a backup directory {}: {e}", dir.display()));
  fs::create_dir_all(dir).map_err(io)?;
  write_status(&dir.join("status"), IN_PROGRESS).map_err(io)?;
  node.store().backup_blocks(dir, pact)?;
  tracing::info!(target: "backup", "block store backed up");
  if pact {
    for chain in node.running() {
      node.backup_chain(chain, dir)?;
    }
    tracing::info!(target: "backup", "pact databases backed up");
  }
  Ok(())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn backup_name_rejects_traversal_and_special_chars() {
    assert!(is_valid_backup_name("1700000000000000"));
    assert!(is_valid_backup_name("nightly_2026-01"));
    for bad in [
      "",
      ".",
      "..",
      "../etc",
      "a/b",
      "a\\b",
      "%2e%2e",
      "backup\0name",
      &"a".repeat(MAX_BACKUP_NAME_LEN + 1),
    ] {
      assert!(!is_valid_backup_name(bad), "expected rejection for {bad:?}");
    }
  }
}

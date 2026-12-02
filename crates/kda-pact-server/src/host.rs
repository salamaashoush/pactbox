//! Multi-worker test network host (section 3 of
//! `docs/plans/js-testing-and-bundlers.md`).
//!
//! A [`Host`] holds a deployed base [`NetworkSnapshot`] and serves a control
//! endpoint on `127.0.0.1:0`. Each test worker leases its own isolated network
//! via `POST /lease {"worker": "<id>"}`: forked from the base on first lease
//! (each on its own thread and loopback port with Chainweb REST + `/dev/*`
//! routes), and reverted in sub-millisecond time to its base snapshot on every
//! subsequent lease.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use kda_chainweb_rest::{AccessLog, Service};
use kda_pact_network::{NetworkBackend, NetworkSnapshot, SnapshotId};
use kda_pact_value::json::Json;
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::ServerError;
use crate::dev_routes::{self, DevEvents};

/// A development account exposed by [`Host`] to test workers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAccount {
  pub name: String,
  pub account: String,
  pub public: String,
  pub secret: String,
}

fn json_obj(entries: impl IntoIterator<Item = (&'static str, Json)>) -> Json {
  Json::Object(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

impl HostAccount {
  fn to_json(&self) -> Json {
    json_obj([
      ("name", Json::String(self.name.clone())),
      ("account", Json::String(self.account.clone())),
      ("public", Json::String(self.public.clone())),
      ("secret", Json::String(self.secret.clone())),
    ])
  }
}

/// Static metadata describing the project's base network hosted for workers.
#[derive(Clone, Debug)]
pub struct HostInfo {
  pub network_id: String,
  pub chains: Vec<u32>,
  pub home_namespace: Option<String>,
  pub namespace: Option<String>,
  pub bindings: BTreeMap<String, String>,
  pub accounts: Vec<HostAccount>,
}

struct WorkerSlot {
  url: String,
  backend: Arc<NetworkBackend>,
  blocks: Arc<Notify>,
  base_snapshot: SnapshotId,
  generation: u64,
  task: JoinHandle<()>,
}

impl Drop for WorkerSlot {
  fn drop(&mut self) {
    self.task.abort();
  }
}

struct HostInner {
  base: NetworkSnapshot,
  info: HostInfo,
  generation: u64,
  workers: BTreeMap<String, WorkerSlot>,
}

#[derive(Clone)]
struct ControlState {
  inner: Arc<Mutex<HostInner>>,
}

/// A running test-network host listening on a loopback control port and
/// managing one isolated forked network per worker id.
pub struct Host {
  addr: SocketAddr,
  inner: Arc<Mutex<HostInner>>,
  control_task: JoinHandle<()>,
}

impl Host {
  /// Starts the host control server on `127.0.0.1:0` on the calling Tokio
  /// runtime, ready to serve `POST /lease` requests.
  ///
  /// # Errors
  ///
  /// Binding the loopback control port fails.
  pub async fn bind(base: NetworkSnapshot, info: HostInfo) -> Result<Self, ServerError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
      .await
      .map_err(ServerError::Bind)?;
    let addr = listener.local_addr().map_err(ServerError::Io)?;
    let inner = Arc::new(Mutex::new(HostInner {
      base,
      info,
      generation: 1,
      workers: BTreeMap::new(),
    }));
    let state = ControlState {
      inner: Arc::clone(&inner),
    };
    let router = Router::new()
      .route("/health-check", get(health_check))
      .route("/lease", post(lease_worker))
      .with_state(state);
    let control_task = tokio::spawn(async move {
      let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    Ok(Self {
      addr,
      inner,
      control_task,
    })
  }

  /// Control endpoint address (`127.0.0.1:<port>`).
  #[must_use]
  pub fn local_addr(&self) -> SocketAddr {
    self.addr
  }

  /// Control endpoint base URL (`http://127.0.0.1:<port>`).
  #[must_use]
  pub fn control_url(&self) -> String {
    format!("http://{}", self.addr)
  }

  /// The JSON handle handed from global setup to test workers:
  /// `{ control, networkId, chains, homeNamespace, namespace, bindings, accounts }`.
  #[must_use]
  pub fn handle_json(&self) -> String {
    let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
    let info = &guard.info;
    let obj = json_obj([
      ("control", Json::String(self.control_url())),
      ("networkId", Json::String(info.network_id.clone())),
      (
        "chains",
        Json::Array(info.chains.iter().map(|c| Json::Number(c.to_string())).collect()),
      ),
      (
        "homeNamespace",
        info
          .home_namespace
          .as_ref()
          .map_or(Json::Null, |ns| Json::String(ns.clone())),
      ),
      (
        "namespace",
        info
          .namespace
          .as_ref()
          .map_or(Json::Null, |ns| Json::String(ns.clone())),
      ),
      (
        "bindings",
        Json::Object(
          info
            .bindings
            .iter()
            .map(|(k, v)| (k.clone(), Json::String(v.clone())))
            .collect(),
        ),
      ),
      (
        "accounts",
        Json::Array(info.accounts.iter().map(HostAccount::to_json).collect()),
      ),
    ]);
    obj.to_text()
  }

  /// Replaces the deployed base snapshot after a contract change, increments
  /// the generation counter, and drops existing worker forks so the next
  /// `/lease` forks fresh from the updated base.
  pub fn redeploy(&self, new_base: NetworkSnapshot, namespace: Option<String>) {
    let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.base = new_base;
    if let Some(ns) = namespace {
      if let Some(home) = guard.info.home_namespace.clone() {
        guard.info.bindings.insert(home, ns.clone());
      }
      guard.info.namespace = Some(ns);
    }
    guard.generation += 1;
    guard.workers.clear();
  }
}

impl Drop for Host {
  fn drop(&mut self) {
    self.control_task.abort();
    if let Ok(mut guard) = self.inner.lock() {
      guard.workers.clear();
    }
  }
}

/// A [`Host`] owning its own multi-threaded Tokio runtime, for synchronous
/// callers (such as the native Node addon in `@pact-toolbox/toolchain`).
pub struct BlockingHost {
  host: Option<Host>,
  runtime: Option<tokio::runtime::Runtime>,
}

impl BlockingHost {
  /// Starts a [`Host`] on a dedicated multi-threaded Tokio runtime.
  ///
  /// # Errors
  ///
  /// Creating the runtime or binding the control port fails.
  pub fn start(base: NetworkSnapshot, info: HostInfo) -> Result<Self, ServerError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
      .enable_all()
      .build()
      .map_err(ServerError::Io)?;
    let host = runtime.block_on(Host::bind(base, info))?;
    Ok(Self {
      host: Some(host),
      runtime: Some(runtime),
    })
  }

  /// Control endpoint base URL (`http://127.0.0.1:<port>`).
  #[must_use]
  pub fn control_url(&self) -> String {
    self.host.as_ref().map_or_else(String::new, Host::control_url)
  }

  /// The JSON handle passed to test workers.
  #[must_use]
  pub fn handle_json(&self) -> String {
    self.host.as_ref().map_or_else(|| "{}".to_owned(), Host::handle_json)
  }

  /// Replaces the base snapshot and drops old worker forks.
  pub fn redeploy(&self, new_base: NetworkSnapshot, namespace: Option<String>) {
    if let Some(host) = &self.host {
      host.redeploy(new_base, namespace);
    }
  }

  /// Shuts down the control server, every worker network, and the runtime.
  pub fn close(&mut self) {
    self.host.take();
    if let Some(rt) = self.runtime.take() {
      rt.shutdown_background();
    }
  }
}

impl Drop for BlockingHost {
  fn drop(&mut self) {
    self.close();
  }
}

async fn health_check() -> Response {
  Response::builder()
    .status(StatusCode::OK)
    .header(CONTENT_TYPE, HeaderValue::from_static("text/plain"))
    .body(Body::from("The server is healthy."))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

enum LeaseAction {
  Revert {
    url: String,
    backend: Arc<NetworkBackend>,
    blocks: Arc<Notify>,
    base_snapshot: SnapshotId,
    generation: u64,
    info: HostInfo,
  },
  Spawn {
    base: Box<NetworkSnapshot>,
    generation: u64,
    info: HostInfo,
  },
}

async fn lease_worker(State(state): State<ControlState>, body: Bytes) -> Response {
  let Ok(text) = std::str::from_utf8(&body) else {
    return json_err(StatusCode::BAD_REQUEST, "request body must be UTF-8 JSON");
  };
  let Some(json) = Json::parse(text) else {
    return json_err(StatusCode::BAD_REQUEST, "invalid JSON");
  };
  let Some(worker) = json.get("worker").and_then(Json::as_str).map(ToOwned::to_owned) else {
    return json_err(StatusCode::BAD_REQUEST, "missing `worker` string");
  };

  let action = {
    let guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(slot) = guard.workers.get(&worker)
      && slot.generation == guard.generation
    {
      LeaseAction::Revert {
        url: slot.url.clone(),
        backend: Arc::clone(&slot.backend),
        blocks: Arc::clone(&slot.blocks),
        base_snapshot: slot.base_snapshot,
        generation: slot.generation,
        info: guard.info.clone(),
      }
    } else {
      LeaseAction::Spawn {
        base: Box::new(guard.base.clone()),
        generation: guard.generation,
        info: guard.info.clone(),
      }
    }
  };

  match action {
    LeaseAction::Revert {
      url,
      backend,
      blocks,
      base_snapshot,
      generation,
      info,
    } => {
      let res = tokio::task::spawn_blocking(move || backend.revert_snapshot(base_snapshot)).await;
      match res {
        Ok(Ok(())) => {
          blocks.notify_waiters();
          lease_ok(&url, &info, base_snapshot, generation)
        },
        Ok(Err(e)) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
      }
    },
    LeaseAction::Spawn { base, generation, info } => match spawn_worker(*base, generation, &info).await {
      Ok(slot) => {
        let mut guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
        // Guard against a concurrent `/lease` race for the same worker id:
        // keep the already-installed slot instead of aborting its live server.
        if let Some(existing) = guard.workers.get(&worker)
          && existing.generation == generation
        {
          let url = existing.url.clone();
          let base_snapshot = existing.base_snapshot;
          drop(guard);
          drop(slot);
          return lease_ok(&url, &info, base_snapshot, generation);
        }
        let url = slot.url.clone();
        let base_snapshot = slot.base_snapshot;
        guard.workers.insert(worker, slot);
        lease_ok(&url, &info, base_snapshot, generation)
      },
      Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    },
  }
}

async fn spawn_worker(base: NetworkSnapshot, generation: u64, info: &HostInfo) -> Result<WorkerSlot, ServerError> {
  let backend = Arc::new(
    NetworkBackend::spawn(move || Ok(base.to_network()))
      .map(|b| b.with_header_stream(true))
      .map_err(ServerError::Network)?,
  );
  let b = Arc::clone(&backend);
  let base_snapshot = tokio::task::spawn_blocking(move || b.take_snapshot())
    .await
    .map_err(|e| ServerError::Network(e.to_string()))?
    .map_err(|e| ServerError::Network(e.to_string()))?;

  let blocks = Arc::new(Notify::new());
  let events = DevEvents::default();
  events.mark_ready();
  let rest_backend: Arc<dyn kda_chainweb_rest::Backend> = backend.clone();
  let log = Arc::new(AccessLog::Off);
  let rest = kda_chainweb_rest::router(Service {
    backend: rest_backend,
    log: Arc::clone(&log),
    blocks: Arc::clone(&blocks),
  });
  let dev_info = dev_routes::DevNodeInfo {
    instance_id: format!("host-worker-{generation}"),
    network_id: info.network_id.clone(),
    chains: info.chains.clone(),
    mining: "on-demand".to_owned(),
    indexer: false,
  };
  let dev = dev_routes::router(Arc::clone(&backend), Arc::clone(&blocks), events, log, dev_info);
  let router = rest.merge(dev);

  let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
    .await
    .map_err(ServerError::Bind)?;
  let addr = listener.local_addr().map_err(ServerError::Io)?;
  let url = format!("http://{addr}");
  let task = tokio::spawn(async move {
    let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
  });
  Ok(WorkerSlot {
    url,
    backend,
    blocks,
    base_snapshot,
    generation,
    task,
  })
}

fn lease_ok(url: &str, info: &HostInfo, base_snapshot: SnapshotId, generation: u64) -> Response {
  let body = json_obj([
    ("url", Json::String(url.to_owned())),
    ("networkId", Json::String(info.network_id.clone())),
    (
      "chains",
      Json::Array(info.chains.iter().map(|c| Json::Number(c.to_string())).collect()),
    ),
    (
      "homeNamespace",
      info
        .home_namespace
        .as_ref()
        .map_or(Json::Null, |ns| Json::String(ns.clone())),
    ),
    (
      "namespace",
      info
        .namespace
        .as_ref()
        .map_or(Json::Null, |ns| Json::String(ns.clone())),
    ),
    (
      "bindings",
      Json::Object(
        info
          .bindings
          .iter()
          .map(|(k, v)| (k.clone(), Json::String(v.clone())))
          .collect(),
      ),
    ),
    (
      "accounts",
      Json::Array(info.accounts.iter().map(HostAccount::to_json).collect()),
    ),
    ("baseSnapshot", Json::Number(base_snapshot.0.to_string())),
    ("generation", Json::Number(generation.to_string())),
  ]);
  Response::builder()
    .status(StatusCode::OK)
    .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
    .body(Body::from(body.to_text()))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn json_err(status: StatusCode, msg: impl Into<String>) -> Response {
  let body = json_obj([("error", Json::String(msg.into()))]);
  Response::builder()
    .status(status)
    .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
    .body(Body::from(body.to_text()))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

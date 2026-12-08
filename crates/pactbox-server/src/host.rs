//! The test-network host (section 3 of
//! `docs/plans/js-testing-and-bundlers.md`).
//!
//! A [`Host`] serves a control endpoint on `127.0.0.1:0` and leases each
//! test worker a network with `POST /lease {"worker": "<id>"}`, through
//! `pactbox_network::Leases`: made on the worker's first lease and reset on
//! every later one. Where a worker's network comes from is the host's
//! [`Workers`]: [`Forks`] of an in-memory base, each on its own thread and
//! loopback port with Chainweb's REST API and the `/dev/*` routes, or a
//! caller's own, such as one running devnet all workers share or a remote
//! network with a namespace per worker.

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
use pactbox_chainweb_rest::{AccessLog, Service};
use pactbox_network::{Lease, Leased, Leases, NetworkBackend, NetworkSnapshot, SnapshotId};
use pactbox_value::json::Json;
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::ServerError;
use crate::dev_routes::{self, DevEvents};

/// A development account exposed by [`Host`] to test workers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostAccount {
  pub name: String,
  pub account: String,
  /// The public key in hex, as a command's signer names it.
  pub public: String,
  pub secret: String,
  pub scheme: pactbox_api::Scheme,
}

fn json_obj(entries: impl IntoIterator<Item = (&'static str, Json)>) -> Json {
  Json::Object(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn opt_str(value: Option<&String>) -> Json {
  value.map_or(Json::Null, |s| Json::String(s.clone()))
}

fn str_map(map: &BTreeMap<String, String>) -> Json {
  Json::Object(map.iter().map(|(k, v)| (k.clone(), Json::String(v.clone()))).collect())
}

impl HostAccount {
  fn to_json(&self) -> Json {
    json_obj([
      ("name", Json::String(self.name.clone())),
      ("account", Json::String(self.account.clone())),
      ("public", Json::String(self.public.clone())),
      ("secret", Json::String(self.secret.clone())),
      ("scheme", Json::String(self.scheme.name().to_owned())),
      (
        "keysetKey",
        Json::String(pactbox_api::Signer::keyset_key_of(self.scheme, &self.public)),
      ),
    ])
  }
}

/// What a leased network lets a test do besides sending commands: take and
/// revert snapshots, move its clock, and seal blocks on request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
  pub snapshot: bool,
  pub time: bool,
  pub mine: bool,
}

impl Capabilities {
  /// A development network the host or `pact devnet` runs.
  pub const ALL: Self = Self {
    snapshot: true,
    time: true,
    mine: true,
  };
  /// A network the host only sends to.
  pub const NONE: Self = Self {
    snapshot: false,
    time: false,
    mine: false,
  };

  fn to_json(self) -> Json {
    json_obj([
      ("snapshot", Json::Bool(self.snapshot)),
      ("time", Json::Bool(self.time)),
      ("mine", Json::Bool(self.mine)),
    ])
  }
}

/// What the host tells every worker about the network it tests.
#[derive(Clone, Debug)]
pub struct HostInfo {
  pub network_id: String,
  pub chains: Vec<u32>,
  pub home_namespace: Option<String>,
  pub namespace: Option<String>,
  pub bindings: BTreeMap<String, String>,
  pub accounts: Vec<HostAccount>,
  pub capabilities: Capabilities,
}

/// What one lease hands its worker beyond the [`HostInfo`].
#[derive(Clone, Debug)]
pub struct WorkerLease {
  pub url: String,
  /// The snapshot the network starts from, where it takes snapshots.
  pub start: Option<SnapshotId>,
  /// Where the worker's network deployed the project, when it is not the
  /// host's namespace.
  pub namespace: Option<String>,
  pub bindings: BTreeMap<String, String>,
  /// The worker's own accounts, when it has them; the host's otherwise.
  pub accounts: Option<Vec<HostAccount>>,
  /// Accounts a test makes afresh, by name, where the network cannot be
  /// reverted between tests: a test then starts with accounts no earlier
  /// test touched.
  pub fresh_accounts: Vec<String>,
}

/// One worker's network.
pub trait Worker: Send {
  fn lease(&self) -> WorkerLease;

  /// Back to how the network was when it was made.
  ///
  /// # Errors
  ///
  /// The network could not go back.
  fn reset(&mut self) -> Result<(), String>;
}

impl Leased for Box<dyn Worker> {
  type Error = String;

  fn reset(&mut self) -> Result<(), String> {
    (**self).reset()
  }
}

/// Where the host's networks come from: makes one for a worker.
pub trait Workers: Send + Sync {
  /// `worker`'s network, made for the host's `generation`. Called on a
  /// blocking thread of the host's runtime.
  ///
  /// # Errors
  ///
  /// The network could not be made.
  fn make(&self, worker: &str, generation: u64, info: &HostInfo) -> Result<Box<dyn Worker>, String>;
}

/// Copies of an in-memory network, one per worker, each served on its own
/// thread and loopback port.
pub struct Forks(pub NetworkSnapshot);

struct ForkWorker {
  url: String,
  backend: Arc<NetworkBackend>,
  blocks: Arc<Notify>,
  start: SnapshotId,
  task: JoinHandle<()>,
}

impl Drop for ForkWorker {
  fn drop(&mut self) {
    self.task.abort();
  }
}

impl Worker for ForkWorker {
  fn lease(&self) -> WorkerLease {
    WorkerLease {
      url: self.url.clone(),
      start: Some(self.start),
      namespace: None,
      bindings: BTreeMap::new(),
      accounts: None,
      fresh_accounts: Vec::new(),
    }
  }

  fn reset(&mut self) -> Result<(), String> {
    self.backend.revert_snapshot(self.start).map_err(|e| e.to_string())?;
    self.blocks.notify_waiters();
    Ok(())
  }
}

impl Workers for Forks {
  fn make(&self, _: &str, generation: u64, info: &HostInfo) -> Result<Box<dyn Worker>, String> {
    let runtime = Handle::try_current().map_err(|e| e.to_string())?;
    let base = self.0.clone();
    let backend = Arc::new(NetworkBackend::spawn(move || Ok(base.to_network()))?.with_header_stream(true));
    let start = backend.take_snapshot().map_err(|e| e.to_string())?;
    let blocks = Arc::new(Notify::new());
    let events = DevEvents::default();
    events.mark_ready();
    let rest_backend: Arc<dyn pactbox_chainweb_rest::Backend> = backend.clone();
    let log = Arc::new(AccessLog::Off);
    let rest = pactbox_chainweb_rest::router(Service {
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
    let router = rest.merge(dev_routes::router(
      Arc::clone(&backend),
      Arc::clone(&blocks),
      events,
      log,
      dev_info,
    ));
    let bound = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    bound.set_nonblocking(true).map_err(|e| e.to_string())?;
    let addr = bound.local_addr().map_err(|e| e.to_string())?;
    let listener = {
      let _entered = runtime.enter();
      TcpListener::from_std(bound).map_err(|e| e.to_string())?
    };
    let task = runtime.spawn(async move {
      let _ = axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await;
    });
    Ok(Box::new(ForkWorker {
      url: format!("http://{addr}"),
      backend,
      blocks,
      start,
      task,
    }))
  }
}

struct HostInner {
  leases: Leases<Arc<dyn Workers>, Box<dyn Worker>>,
  info: HostInfo,
}

#[derive(Clone)]
struct ControlState {
  inner: Arc<Mutex<HostInner>>,
}

/// A running test-network host listening on a loopback control port.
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
  pub async fn bind(workers: Arc<dyn Workers>, info: HostInfo) -> Result<Self, ServerError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
      .await
      .map_err(ServerError::Bind)?;
    let addr = listener.local_addr().map_err(ServerError::Io)?;
    let inner = Arc::new(Mutex::new(HostInner {
      leases: Leases::new(workers),
      info,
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
  /// `{ control, networkId, chains, homeNamespace, namespace, bindings,
  /// accounts, capabilities }`.
  #[must_use]
  pub fn handle_json(&self) -> String {
    let guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
    let mut handle = describe(&guard.info);
    if let Json::Object(map) = &mut handle {
      map.insert("control".to_owned(), Json::String(self.control_url()));
    }
    handle.to_text()
  }

  /// Replaces where workers' networks come from after a contract change,
  /// bumps the generation and drops every lease, so the next `/lease` makes
  /// a fresh network.
  pub fn redeploy(&self, workers: Arc<dyn Workers>, namespace: Option<String>) {
    let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
    guard.leases.rebase(workers);
    if let Some(ns) = namespace {
      if let Some(home) = guard.info.home_namespace.clone() {
        guard.info.bindings.insert(home, ns.clone());
      }
      guard.info.namespace = Some(ns);
    }
  }
}

impl Drop for Host {
  fn drop(&mut self) {
    self.control_task.abort();
    if let Ok(mut guard) = self.inner.lock() {
      guard.leases.clear();
    }
  }
}

/// A [`Host`] owning its own multi-threaded Tokio runtime, for synchronous
/// callers (such as the native Node addon in `@pactbox/toolchain`).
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
  pub fn start(workers: Arc<dyn Workers>, info: HostInfo) -> Result<Self, ServerError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
      .enable_all()
      .build()
      .map_err(ServerError::Io)?;
    let host = runtime.block_on(Host::bind(workers, info))?;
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

  /// Replaces where workers' networks come from and drops old leases.
  pub fn redeploy(&self, workers: Arc<dyn Workers>, namespace: Option<String>) {
    if let Some(host) = &self.host {
      host.redeploy(workers, namespace);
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
  match tokio::task::spawn_blocking(move || lease(&state, &worker)).await {
    Ok(Ok(body)) => json_ok(&body),
    Ok(Err(e)) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e),
    Err(e) => json_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
  }
}

/// A lease, reset under the host's lock; a network made for it is made
/// outside the lock, since a remote deploy takes seconds and other
/// workers lease meanwhile.
fn lease(state: &ControlState, worker: &str) -> Result<Json, String> {
  let (workers, generation, info) = {
    let mut guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
    let info = guard.info.clone();
    if let Some(reset) = guard.leases.reset(worker) {
      return reset.map(|held| lease_json(&info, &held));
    }
    (Arc::clone(guard.leases.base()), guard.leases.generation(), info)
  };
  let made = workers.make(worker, generation, &info)?;
  let mut guard = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
  let info = guard.info.clone();
  let held = guard
    .leases
    .adopt(worker, generation, made)
    .ok_or_else(|| "the project was redeployed while this worker leased; lease again".to_owned())?;
  Ok(lease_json(&info, &held))
}

fn describe(info: &HostInfo) -> Json {
  json_obj([
    ("networkId", Json::String(info.network_id.clone())),
    (
      "chains",
      Json::Array(info.chains.iter().map(|c| Json::Number(c.to_string())).collect()),
    ),
    ("homeNamespace", opt_str(info.home_namespace.as_ref())),
    ("namespace", opt_str(info.namespace.as_ref())),
    ("bindings", str_map(&info.bindings)),
    (
      "accounts",
      Json::Array(info.accounts.iter().map(HostAccount::to_json).collect()),
    ),
    ("capabilities", info.capabilities.to_json()),
  ])
}

fn lease_json(info: &HostInfo, held: &Lease<'_, Box<dyn Worker>>) -> Json {
  let leased = held.network.lease();
  let mut body = describe(info);
  let Json::Object(map) = &mut body else {
    return body;
  };
  map.insert("url".to_owned(), Json::String(leased.url));
  map.insert(
    "baseSnapshot".to_owned(),
    leased.start.map_or(Json::Null, |id| Json::Number(id.0.to_string())),
  );
  map.insert("generation".to_owned(), Json::Number(held.generation.to_string()));
  if let Some(ns) = leased.namespace {
    let mut bindings = info.bindings.clone();
    if let Some(home) = &info.home_namespace {
      bindings.insert(home.clone(), ns.clone());
    }
    bindings.extend(leased.bindings);
    map.insert("namespace".to_owned(), Json::String(ns));
    map.insert("bindings".to_owned(), str_map(&bindings));
  }
  if !leased.fresh_accounts.is_empty() {
    map.insert(
      "freshAccounts".to_owned(),
      Json::Array(leased.fresh_accounts.into_iter().map(Json::String).collect()),
    );
  }
  if let Some(accounts) = leased.accounts {
    map.insert(
      "accounts".to_owned(),
      Json::Array(accounts.iter().map(HostAccount::to_json).collect()),
    );
  }
  body
}

fn json_ok(body: &Json) -> Response {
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

//! Development control routes (`/dev/ready`, `/dev/info`, `/dev/snapshot`,
//! `/dev/revert`, `/dev/release`, `/dev/time`, `/dev/events`), mounted only on
//! networks started by `pact dev`, `pact devnet`, or [`crate::Host`], never on
//! `pactbox-chainweb-node`, and bound to `127.0.0.1`.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use http_body::Frame;
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_rest::http::logged;
use pactbox_network::{NetworkBackend, NetworkError, SnapshotId};
use pactbox_value::json::Json;
use tokio::sync::Notify;
use tokio::sync::futures::OwnedNotified;

/// Maximum number of recent events buffered for SSE subscribers.
const MAX_BUFFERED_EVENTS: usize = 256;

/// Maximum request body size accepted by `/dev/*` JSON control endpoints.
const MAX_DEV_BODY: usize = 1024 * 1024;

/// Static metadata reported by `GET /dev/info` and `GET /dev/ready`.
#[derive(Clone, Debug)]
pub struct DevNodeInfo {
  pub instance_id: String,
  pub network_id: String,
  pub chains: Vec<u32>,
  pub mining: String,
  pub indexer: bool,
}

/// Events emitted on `GET /dev/events` for bundler plugins and the dev wallet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevEvent {
  /// A deploy or redeploy succeeded.
  Deployed { revision: u64, modules: Vec<String> },
  /// A deploy or redeploy failed.
  Failed {
    file: Option<String>,
    line: Option<u64>,
    column: Option<u64>,
    message: String,
  },
  /// The network reverted to a snapshot.
  Reverted { id: u64 },
}

fn json_obj(entries: impl IntoIterator<Item = (&'static str, Json)>) -> Json {
  Json::Object(entries.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

impl DevEvent {
  fn sse_frame(&self) -> Bytes {
    let (event_name, data) = match self {
      Self::Deployed { revision, modules } => {
        let obj = json_obj([
          ("revision", Json::Number(revision.to_string())),
          (
            "modules",
            Json::Array(modules.iter().cloned().map(Json::String).collect()),
          ),
        ]);
        ("deployed", obj.to_text())
      },
      Self::Failed {
        file,
        line,
        column,
        message,
      } => {
        let mut map = BTreeMap::new();
        if let Some(f) = file {
          map.insert("file".to_owned(), Json::String(f.clone()));
        }
        if let Some(l) = line {
          map.insert("line".to_owned(), Json::Number(l.to_string()));
        }
        if let Some(c) = column {
          map.insert("column".to_owned(), Json::Number(c.to_string()));
        }
        map.insert("message".to_owned(), Json::String(message.clone()));
        ("failed", Json::Object(map).to_text())
      },
      Self::Reverted { id } => ("reverted", json_obj([("id", Json::Number(id.to_string()))]).to_text()),
    };
    Bytes::from(format!("event: {event_name}\ndata: {data}\n\n"))
  }
}

#[derive(Default)]
struct EventBuffer {
  next_seq: u64,
  items: VecDeque<(u64, DevEvent)>,
}

/// Broadcast channel of [`DevEvent`]s served by `GET /dev/events`.
#[derive(Clone, Default)]
pub struct DevEvents {
  buffer: Arc<Mutex<EventBuffer>>,
  notify: Arc<Notify>,
  ready: Arc<AtomicBool>,
}

impl DevEvents {
  /// Marks the dev session ready (e.g. after initial deploy completes) for
  /// `GET /dev/ready` readiness polling.
  pub fn mark_ready(&self) {
    self.ready.store(true, Ordering::Release);
  }

  /// Whether [`DevEvents::mark_ready`] has been called.
  #[must_use]
  pub fn is_ready(&self) -> bool {
    self.ready.load(Ordering::Acquire)
  }

  /// Publishes an event to all active `GET /dev/events` subscribers.
  pub fn emit(&self, event: DevEvent) {
    let mut guard = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
    let seq = guard.next_seq;
    guard.next_seq += 1;
    if guard.items.len() >= MAX_BUFFERED_EVENTS {
      guard.items.pop_front();
    }
    guard.items.push_back((seq, event));
    drop(guard);
    self.notify.notify_waiters();
  }

  /// Publishes a `deployed` event.
  pub fn deployed(&self, revision: u64, modules: Vec<String>) {
    self.ready.store(true, Ordering::Release);
    self.emit(DevEvent::Deployed { revision, modules });
  }

  /// Publishes a `failed` event.
  pub fn failed(&self, file: Option<String>, line: Option<u64>, column: Option<u64>, message: String) {
    self.emit(DevEvent::Failed {
      file,
      line,
      column,
      message,
    });
  }

  /// Publishes a `reverted` event.
  pub fn reverted(&self, id: u64) {
    self.emit(DevEvent::Reverted { id });
  }

  fn next_seq(&self) -> u64 {
    self.buffer.lock().unwrap_or_else(PoisonError::into_inner).next_seq
  }

  fn drain_since(&self, cursor: &mut u64) -> Vec<Bytes> {
    let guard = self.buffer.lock().unwrap_or_else(PoisonError::into_inner);
    let mut out = Vec::new();
    for (seq, ev) in &guard.items {
      if *seq >= *cursor {
        out.push(ev.sse_frame());
        *cursor = seq + 1;
      }
    }
    out
  }
}

#[derive(Clone)]
struct DevState {
  backend: Arc<NetworkBackend>,
  blocks: Arc<Notify>,
  events: DevEvents,
  log: Arc<AccessLog>,
  info: DevNodeInfo,
}

/// Builds the `/dev/*` router mounted alongside Chainweb's service API on
/// development and test networks, routed through the shared CORS and access log.
pub(crate) fn router(
  backend: Arc<NetworkBackend>,
  blocks: Arc<Notify>,
  events: DevEvents,
  log: Arc<AccessLog>,
  info: DevNodeInfo,
) -> Router {
  let state = DevState {
    backend,
    blocks,
    events,
    log,
    info,
  };
  Router::new()
    .route("/dev/ready", get(ready).options(ready))
    .route("/dev/info", get(info_endpoint).options(info_endpoint))
    .route("/dev/snapshot", post(take_snapshot).options(take_snapshot))
    .route("/dev/revert", post(revert_snapshot).options(revert_snapshot))
    .route("/dev/release", post(release_snapshot).options(release_snapshot))
    .route("/dev/time", post(control_time).options(control_time))
    .route("/dev/events", get(event_stream).options(event_stream))
    .with_state(state)
}

fn json_response(status: StatusCode, body: &Json) -> Response {
  Response::builder()
    .status(status)
    .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
    .body(Body::from(body.to_text()))
    .unwrap_or_else(|_| Response::new(Body::empty()))
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
  let body = json_obj([("error", Json::String(message.into()))]);
  json_response(status, &body)
}

async fn read_json_body(req: Request) -> Result<Json, String> {
  let bytes = axum::body::to_bytes(req.into_body(), MAX_DEV_BODY)
    .await
    .map_err(|e| format!("failed to read body: {e}"))?;
  let text = std::str::from_utf8(&bytes).map_err(|_| "request body must be UTF-8 JSON".to_owned())?;
  Json::parse(text).ok_or_else(|| "invalid JSON".to_owned())
}

fn parse_u64(json: &Json, field: &str) -> Result<u64, String> {
  match json.get(field) {
    Some(Json::Number(n)) => n
      .parse::<u64>()
      .map_err(|_| format!("`{field}` must be a non-negative integer")),
    Some(_) => Err(format!("`{field}` must be an integer")),
    None => Err(format!("missing `{field}`")),
  }
}

fn parse_i64(json: &Json, field: &str) -> Result<i64, String> {
  match json.get(field) {
    Some(Json::Number(n)) => n.parse::<i64>().map_err(|_| format!("`{field}` must be an integer")),
    Some(_) => Err(format!("`{field}` must be an integer")),
    None => Err(format!("missing `{field}`")),
  }
}

async fn ready(State(state): State<DevState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |_| async move {
    let body = json_obj([
      ("ready", Json::Bool(state.events.is_ready())),
      ("instanceId", Json::String(state.info.instance_id)),
      ("networkId", Json::String(state.info.network_id)),
    ]);
    json_response(StatusCode::OK, &body)
  })
  .await
}

async fn info_endpoint(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |_| async move {
    let chains = Json::Array(state.info.chains.iter().map(|c| Json::Number(c.to_string())).collect());
    let body = json_obj([
      ("instanceId", Json::String(state.info.instance_id)),
      ("networkId", Json::String(state.info.network_id)),
      ("chains", chains),
      ("mining", Json::String(state.info.mining)),
      ("indexer", Json::Bool(state.info.indexer)),
      ("ready", Json::Bool(state.events.is_ready())),
    ]);
    json_response(StatusCode::OK, &body)
  })
  .await
}

async fn take_snapshot(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |_| async move {
    let backend = Arc::clone(&state.backend);
    let res = tokio::task::spawn_blocking(move || backend.take_snapshot()).await;
    match res {
      Ok(Ok(id)) => json_response(StatusCode::OK, &json_obj([("id", Json::Number(id.0.to_string()))])),
      Ok(Err(e @ NetworkError::SnapshotsRequireMemory)) => error_response(StatusCode::BAD_REQUEST, e.to_string()),
      Ok(Err(e)) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
      Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
  })
  .await
}

async fn revert_snapshot(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |req| async move {
    let json = match read_json_body(req).await {
      Ok(j) => j,
      Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
    };
    let id = match parse_u64(&json, "id") {
      Ok(id) => id,
      Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
    };
    let backend = Arc::clone(&state.backend);
    let res = tokio::task::spawn_blocking(move || backend.revert_snapshot(SnapshotId(id))).await;
    match res {
      Ok(Ok(())) => {
        state.blocks.notify_waiters();
        state.events.reverted(id);
        json_response(StatusCode::OK, &Json::Object(BTreeMap::new()))
      },
      Ok(Err(e @ NetworkError::UnknownSnapshot(_))) => error_response(StatusCode::NOT_FOUND, e.to_string()),
      Ok(Err(e @ NetworkError::SnapshotsRequireMemory)) => error_response(StatusCode::BAD_REQUEST, e.to_string()),
      Ok(Err(e)) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
      Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
  })
  .await
}

async fn release_snapshot(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |req| async move {
    let json = match read_json_body(req).await {
      Ok(j) => j,
      Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
    };
    let id = match parse_u64(&json, "id") {
      Ok(id) => id,
      Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
    };
    let backend = Arc::clone(&state.backend);
    let res = tokio::task::spawn_blocking(move || backend.release_snapshot(SnapshotId(id))).await;
    match res {
      Ok(Ok(released)) => json_response(StatusCode::OK, &json_obj([("released", Json::Bool(released))])),
      Ok(Err(e)) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
      Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
  })
  .await
}

async fn control_time(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |req| async move {
    let json = match read_json_body(req).await {
      Ok(j) => j,
      Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
    };
    let backend = Arc::clone(&state.backend);
    let res = if json.get("advance").is_some() {
      let seconds = match parse_u64(&json, "advance") {
        Ok(s) => s,
        Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
      };
      tokio::task::spawn_blocking(move || backend.advance_time(seconds)).await
    } else if json.get("set").is_some() {
      let time_micros = match parse_i64(&json, "set") {
        Ok(t) => t,
        Err(msg) => return error_response(StatusCode::BAD_REQUEST, msg),
      };
      tokio::task::spawn_blocking(move || backend.set_time(time_micros)).await
    } else {
      return error_response(
        StatusCode::BAD_REQUEST,
        "expected `advance` (seconds) or `set` (microseconds)",
      );
    };

    match res {
      Ok(Ok(time)) => {
        state.blocks.notify_waiters();
        json_response(StatusCode::OK, &json_obj([("time", Json::Number(time.to_string()))]))
      },
      Ok(Err(e @ NetworkError::TimeBeforeHead { .. })) => error_response(StatusCode::BAD_REQUEST, e.to_string()),
      Ok(Err(e)) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
      Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
  })
  .await
}

async fn event_stream(
  State(state): State<DevState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.log);
  logged(&log, peer, req, |_| async move {
    let stream = EventBody {
      cursor: state.events.next_seq(),
      pending: VecDeque::new(),
      wake: Box::pin(Arc::clone(&state.events.notify).notified_owned()),
      events: state.events,
    };
    Response::builder()
      .status(StatusCode::OK)
      .header(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"))
      .header(CACHE_CONTROL, HeaderValue::from_static("no-cache"))
      .body(Body::new(stream))
      .unwrap_or_else(|_| Response::new(Body::empty()))
  })
  .await
}

struct EventBody {
  events: DevEvents,
  cursor: u64,
  pending: VecDeque<Bytes>,
  wake: Pin<Box<OwnedNotified>>,
}

impl http_body::Body for EventBody {
  type Data = Bytes;
  type Error = Infallible;

  fn poll_frame(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
  ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
    let this = self.as_mut().get_mut();
    loop {
      if let Some(chunk) = this.pending.pop_front() {
        return Poll::Ready(Some(Ok(Frame::data(chunk))));
      }
      // Register waiter before draining so events emitted concurrently cannot be missed.
      this.wake.as_mut().enable();
      let fresh = this.events.drain_since(&mut this.cursor);
      if !fresh.is_empty() {
        this.pending.extend(fresh);
        continue;
      }
      match this.wake.as_mut().poll(cx) {
        Poll::Ready(()) => {
          this.wake = Box::pin(Arc::clone(&this.events.notify).notified_owned());
        },
        Poll::Pending => return Poll::Pending,
      }
    }
  }
}

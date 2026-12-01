//! Development control routes (`/dev/snapshot`, `/dev/revert`, `/dev/release`,
//! `/dev/time`, `/dev/events`), mounted only on networks started by `pact dev`
//! or [`crate::Host`], never on `kda-chainweb-node`, and bound to `127.0.0.1`.

use std::collections::{BTreeMap, VecDeque};
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{
  ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, CONTENT_TYPE,
};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use http_body::Frame;
use kda_pact_network::{NetworkBackend, NetworkError, SnapshotId};
use kda_pact_value::json::Json;
use tokio::sync::Notify;
use tokio::sync::futures::OwnedNotified;

/// Maximum number of recent events buffered for SSE subscribers.
const MAX_BUFFERED_EVENTS: usize = 256;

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
}

impl DevEvents {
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
}

/// Builds the `/dev/*` router mounted alongside Chainweb's service API on
/// development and test networks.
pub(crate) fn router(backend: Arc<NetworkBackend>, blocks: Arc<Notify>, events: DevEvents) -> Router {
  let state = DevState {
    backend,
    blocks,
    events,
  };
  Router::new()
    .route("/dev/snapshot", post(take_snapshot).options(cors_preflight))
    .route("/dev/revert", post(revert_snapshot).options(cors_preflight))
    .route("/dev/release", post(release_snapshot).options(cors_preflight))
    .route("/dev/time", post(control_time).options(cors_preflight))
    .route("/dev/events", get(event_stream).options(cors_preflight))
    .with_state(state)
}

async fn cors_preflight(_method: Method) -> Response {
  with_cors(
    Response::builder()
      .status(StatusCode::NO_CONTENT)
      .body(Body::empty())
      .unwrap_or_else(|_| Response::new(Body::empty())),
  )
}

fn with_cors(mut resp: Response) -> Response {
  let headers = resp.headers_mut();
  headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
  headers.insert(
    ACCESS_CONTROL_ALLOW_METHODS,
    HeaderValue::from_static("GET, POST, OPTIONS"),
  );
  headers.insert(ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Content-Type"));
  resp
}

fn json_response(status: StatusCode, body: &Json) -> Response {
  let resp = Response::builder()
    .status(status)
    .header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
    .body(Body::from(body.to_text()))
    .unwrap_or_else(|_| Response::new(Body::empty()));
  with_cors(resp)
}

fn error_response(status: StatusCode, message: impl Into<String>) -> Response {
  let body = json_obj([("error", Json::String(message.into()))]);
  json_response(status, &body)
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

async fn take_snapshot(State(state): State<DevState>) -> Response {
  let backend = Arc::clone(&state.backend);
  let res = tokio::task::spawn_blocking(move || backend.take_snapshot()).await;
  match res {
    Ok(Ok(id)) => json_response(StatusCode::OK, &json_obj([("id", Json::Number(id.0.to_string()))])),
    Ok(Err(e @ NetworkError::SnapshotsRequireMemory)) => error_response(StatusCode::BAD_REQUEST, e.to_string()),
    Ok(Err(e)) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    Err(e) => error_response(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
  }
}

async fn revert_snapshot(State(state): State<DevState>, body: Bytes) -> Response {
  let Ok(text) = std::str::from_utf8(&body) else {
    return error_response(StatusCode::BAD_REQUEST, "request body must be UTF-8 JSON");
  };
  let Some(json) = Json::parse(text) else {
    return error_response(StatusCode::BAD_REQUEST, "invalid JSON");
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
}

async fn release_snapshot(State(state): State<DevState>, body: Bytes) -> Response {
  let Ok(text) = std::str::from_utf8(&body) else {
    return error_response(StatusCode::BAD_REQUEST, "request body must be UTF-8 JSON");
  };
  let Some(json) = Json::parse(text) else {
    return error_response(StatusCode::BAD_REQUEST, "invalid JSON");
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
}

async fn control_time(State(state): State<DevState>, body: Bytes) -> Response {
  let Ok(text) = std::str::from_utf8(&body) else {
    return error_response(StatusCode::BAD_REQUEST, "request body must be UTF-8 JSON");
  };
  let Some(json) = Json::parse(text) else {
    return error_response(StatusCode::BAD_REQUEST, "invalid JSON");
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
}

async fn event_stream(State(state): State<DevState>) -> Response {
  let stream = EventBody {
    cursor: state.events.next_seq(),
    pending: VecDeque::new(),
    wake: Box::pin(Arc::clone(&state.events.notify).notified_owned()),
    events: state.events,
  };
  let resp = Response::builder()
    .status(StatusCode::OK)
    .header(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"))
    .header(CACHE_CONTROL, HeaderValue::from_static("no-cache"))
    .body(Body::new(stream))
    .unwrap_or_else(|_| Response::new(Body::empty()));
  with_cors(resp)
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

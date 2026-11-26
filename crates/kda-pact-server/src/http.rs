//! The routes and their failures, as servant serves the reference's API:
//! a path that names no endpoint is a 404, a method it does not take a
//! 405, an `Accept` it cannot satisfy a 406, a body type it cannot read a
//! 415, and a body that does not decode a 400 with aeson's message. Error
//! responses carry their text with no `Content-Type`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::{Body, HttpBody};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_TYPE, REFERER, USER_AGENT};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use kda_pact_api::{Command, DecodeError, ListenRequest, PollRequest, RequestKeys, SubmitBatch};
use kda_pact_crypto::PactHash;
use kda_pact_value::json::{legacy_key_order, string};

use crate::cors::{self, Cors};
use crate::exec::{self, Refusal};
use crate::history::{History, ResultJson};
use crate::log::{AccessLog, Entry};
use crate::media::{JSON, JSON_UTF8, Offer, TEXT_UTF8, negotiate, readable};

#[derive(Clone)]
pub(crate) struct App {
  pub(crate) history: Arc<History>,
  pub(crate) log: Arc<AccessLog>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Endpoint {
  Version,
  Api(Api),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Api {
  Send,
  Poll,
  Listen,
  Local,
}

const API: [Offer; 2] = [JSON_UTF8, JSON];

/// The text of a body read as UTF-8 that is not.
pub(crate) const INVALID_UTF8: &str =
  "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream";

pub(crate) async fn handle(
  State(app): State<App>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&app.log);
  logged(&log, peer, req, |req| async move { route(&app, req).await }).await
}

/// Serves `req` with `route` under the reference's CORS policy and writes
/// its access log line.
pub(crate) async fn logged<F, Fut>(log: &AccessLog, peer: SocketAddr, req: Request, route: F) -> Response
where
  F: FnOnce(Request) -> Fut,
  Fut: Future<Output = Response>,
{
  let method = req.method().clone();
  let target = req
    .uri()
    .path_and_query()
    .map_or_else(|| req.uri().path().to_owned(), |p| p.as_str().to_owned());
  let version = format!("{:?}", req.version());
  let referer = header_bytes(&req, REFERER);
  let user_agent = header_bytes(&req, USER_AGENT);
  let response = match cors::decide(req.method(), req.headers()) {
    Cors::Pass => route(req).await,
    Cors::Annotate => {
      let mut r = route(req).await;
      r.headers_mut()
        .append(cors::ALLOW_ORIGIN.0, HeaderValue::from_static(cors::ALLOW_ORIGIN.1));
      r
    },
    Cors::Preflight(headers) => {
      let mut r = Response::new(Body::empty());
      for (k, v) in headers {
        r.headers_mut().append(k, HeaderValue::from_static(v));
      }
      r
    },
    Cors::Refused(text) => typed(StatusCode::BAD_REQUEST, cors::REFUSAL_CONTENT_TYPE, text),
  };
  log.write(&Entry {
    peer: Some(peer.ip()),
    method: method.as_str(),
    target: &target,
    version: &version,
    status: response.status().as_u16(),
    size: if method == Method::HEAD {
      Some(0)
    } else {
      response.body().size_hint().exact()
    },
    referer: &referer,
    user_agent: &user_agent,
  });
  response
}

fn header_bytes(req: &Request, name: HeaderName) -> Vec<u8> {
  req.headers().get(name).map_or_else(Vec::new, |v| v.as_bytes().to_vec())
}

/// WAI's path segments, percent-decoded, matched as servant matches them:
/// one trailing empty segment (a final `/`) is ignored.
fn endpoint(path: &str) -> Option<Endpoint> {
  let path = path.strip_prefix('/').unwrap_or(path);
  if path.is_empty() {
    return None;
  }
  let mut segments: Vec<Vec<u8>> = path.split('/').map(percent_decode).collect();
  if segments.last().is_some_and(Vec::is_empty) {
    segments.pop();
  }
  let segments: Vec<&[u8]> = segments.iter().map(Vec::as_slice).collect();
  match segments.as_slice() {
    [b"version"] => Some(Endpoint::Version),
    [b"api", b"v1", e] => match *e {
      b"send" => Some(Endpoint::Api(Api::Send)),
      b"poll" => Some(Endpoint::Api(Api::Poll)),
      b"listen" => Some(Endpoint::Api(Api::Listen)),
      b"local" => Some(Endpoint::Api(Api::Local)),
      _ => None,
    },
    _ => None,
  }
}

/// `%XX` becomes its byte; any other `%` stays.
pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
  let b = s.as_bytes();
  let hex = |c: u8| char::from(c).to_digit(16).and_then(|d| u8::try_from(d).ok());
  let mut out = Vec::with_capacity(b.len());
  let mut i = 0;
  while i < b.len() {
    if b[i] == b'%'
      && let (Some(h), Some(l)) = (b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex))
    {
      out.push(h * 16 + l);
      i += 3;
    } else {
      out.push(b[i]);
      i += 1;
    }
  }
  out
}

async fn route(app: &App, req: Request) -> Response {
  let method = req.method();
  let accept = req.headers().get(ACCEPT).map(HeaderValue::as_bytes);
  let api = match endpoint(req.uri().path()) {
    None => return status(StatusCode::NOT_FOUND),
    Some(Endpoint::Api(api)) => api,
    Some(Endpoint::Version) => {
      if method != Method::GET && method != Method::HEAD {
        return status(StatusCode::METHOD_NOT_ALLOWED);
      }
      return match negotiate(accept, &[TEXT_UTF8]) {
        Some(offer) => typed(
          StatusCode::OK,
          offer.header,
          format!("pact version {}", kda_pact_vm::PACT_VERSION),
        ),
        None => status(StatusCode::NOT_ACCEPTABLE),
      };
    },
  };
  if method != Method::POST {
    return status(StatusCode::METHOD_NOT_ALLOWED);
  }
  let Some(offer) = negotiate(accept, &API) else {
    return status(StatusCode::NOT_ACCEPTABLE);
  };
  if !readable(req.headers().get(CONTENT_TYPE).map(HeaderValue::as_bytes), &API) {
    return status(StatusCode::UNSUPPORTED_MEDIA_TYPE);
  }
  let Ok(body) = axum::body::to_bytes(req.into_body(), usize::MAX).await else {
    return status(StatusCode::BAD_REQUEST);
  };
  let Ok(text) = std::str::from_utf8(&body) else {
    return plain(StatusCode::BAD_REQUEST, INVALID_UTF8);
  };
  let result = match api {
    Api::Send => send(text),
    Api::Local => local(text),
    Api::Listen => listen(app, text),
    Api::Poll => poll(app, text),
  };
  match result {
    Ok(json) => typed(StatusCode::OK, offer.header, json),
    Err(Failure::Status(s)) => status(s),
    Err(Failure::Text(s, text)) => plain(s, text),
  }
}

/// An endpoint's error response.
enum Failure {
  Status(StatusCode),
  Text(StatusCode, String),
}

type Answer = Result<String, Failure>;

fn bad_request(e: &DecodeError) -> Failure {
  Failure::Text(StatusCode::BAD_REQUEST, e.to_string())
}

impl From<Refusal> for Failure {
  fn from(r: Refusal) -> Self {
    match r {
      Refusal::Submitted(key) => Self::Text(
        StatusCode::BAD_REQUEST,
        format!(
          "Request key: {key} has already been submitted. If you are resubmitting a valid transaction, try changing the nonce in the payload"
        ),
      ),
      Refusal::Internal => Self::Status(StatusCode::INTERNAL_SERVER_ERROR),
    }
  }
}

fn send(text: &str) -> Answer {
  let batch = SubmitBatch::from_json(text).map_err(|e| bad_request(&e))?;
  let request_keys = exec::send(&batch.cmds)?;
  Ok(RequestKeys { request_keys }.to_json())
}

fn local(text: &str) -> Answer {
  let cmd = Command::from_json(text).map_err(|e| bad_request(&e))?;
  Ok(exec::local(&cmd)?.to_string())
}

fn listen(app: &App, text: &str) -> Answer {
  let req = ListenRequest::from_json(text).map_err(|e| bad_request(&e))?;
  match app.history.get(&req.listen) {
    Some(json) => Ok(json.to_string()),
    None => Err(Failure::Status(StatusCode::NOT_FOUND)),
  }
}

/// An object of the requested results, each key once, in the reference's
/// legacy hash-map order; any unknown key makes the whole poll a 404.
fn poll(app: &App, text: &str) -> Answer {
  let req = PollRequest::from_json(text).map_err(|e| bad_request(&e))?;
  let mut found: BTreeMap<PactHash, ResultJson> = BTreeMap::new();
  for key in req.request_keys {
    let json = app.history.get(&key).ok_or(Failure::Status(StatusCode::NOT_FOUND))?;
    found.insert(key, json);
  }
  Ok(poll_response(found))
}

/// `/poll`'s object of results by request key, in the reference's legacy
/// hash-map order.
pub(crate) fn poll_response<J: AsRef<str>>(found: BTreeMap<PactHash, J>) -> String {
  let mut out = String::from("{");
  for (i, (key, json)) in legacy_key_order(found.into_iter().map(|(k, v)| (k.to_text(), v)))
    .into_iter()
    .enumerate()
  {
    if i > 0 {
      out.push(',');
    }
    string(&mut out, &key);
    out.push(':');
    out.push_str(json.as_ref());
  }
  out.push('}');
  out
}

pub(crate) fn status(s: StatusCode) -> Response {
  plain(s, Body::empty())
}

pub(crate) fn plain(s: StatusCode, body: impl Into<Body>) -> Response {
  let mut r = Response::new(body.into());
  *r.status_mut() = s;
  r
}

pub(crate) fn typed(s: StatusCode, content_type: &'static str, body: impl Into<Body>) -> Response {
  let mut r = plain(s, body);
  r.headers_mut()
    .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
  r
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Recorded from `pact -s` 5.4.1.
  #[test]
  fn paths_match_as_servant_matches_them() {
    assert_eq!(endpoint("/version"), Some(Endpoint::Version));
    assert_eq!(endpoint("/version/"), Some(Endpoint::Version));
    assert_eq!(endpoint("/vers%69on"), Some(Endpoint::Version));
    assert_eq!(endpoint("/api/v1/poll/"), Some(Endpoint::Api(Api::Poll)));
    assert_eq!(endpoint("//version"), None);
    assert_eq!(endpoint("/version//"), None);
    assert_eq!(endpoint("/api/v1"), None);
    assert_eq!(endpoint("/"), None);
  }
}

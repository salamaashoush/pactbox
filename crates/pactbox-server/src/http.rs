//! The routes and their failures, as servant serves the reference's API:
//! a path that names no endpoint is a 404, a method it does not take a
//! 405, an `Accept` it cannot satisfy a 406, a body type it cannot read a
//! 415, and a body that does not decode a 400 with aeson's message. Error
//! responses carry their text with no `Content-Type`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use pactbox_api::{Command, DecodeError, ListenRequest, PollRequest, RequestKeys, SubmitBatch};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_rest::http::{logged, percent_decode, plain, poll_response, status, typed};
use pactbox_chainweb_rest::media::{JSON, JSON_UTF8, Offer, TEXT_UTF8, negotiate, readable};
use pactbox_crypto::PactHash;

use crate::exec::{ExecutorHandle, Refusal};
use crate::history::{History, ResultJson};

#[derive(Clone)]
pub(crate) struct App {
  pub(crate) exec: ExecutorHandle,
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

pub(crate) async fn handle(
  State(app): State<App>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&app.log);
  logged(&log, peer, req, |req| async move { route(&app, req).await }).await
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
          format!("pact version {}", pactbox_vm::PACT_VERSION),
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
  let result = match api {
    Api::Send => send(app, &body).await,
    Api::Local => local(app, &body).await,
    Api::Listen => listen(app, &body),
    Api::Poll => poll(app, &body),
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

async fn send(app: &App, body: &[u8]) -> Answer {
  let batch = SubmitBatch::from_json(body).map_err(|e| bad_request(&e))?;
  let request_keys = app.exec.send(batch.cmds).await?;
  Ok(RequestKeys { request_keys }.to_json())
}

async fn local(app: &App, body: &[u8]) -> Answer {
  let cmd = Command::from_json(body).map_err(|e| bad_request(&e))?;
  Ok(app.exec.local(cmd).await?.to_string())
}

fn listen(app: &App, body: &[u8]) -> Answer {
  let req = ListenRequest::from_json(body).map_err(|e| bad_request(&e))?;
  match app.history.get(&req.listen) {
    Some(json) => Ok(json.to_string()),
    None => Err(Failure::Status(StatusCode::NOT_FOUND)),
  }
}

/// An object of the requested results, each key once, in the reference's
/// legacy hash-map order; any unknown key makes the whole poll a 404.
fn poll(app: &App, body: &[u8]) -> Answer {
  let req = PollRequest::from_json(body).map_err(|e| bad_request(&e))?;
  let mut found: BTreeMap<PactHash, ResultJson> = BTreeMap::new();
  for key in req.request_keys {
    let json = app.history.get(&key).ok_or(Failure::Status(StatusCode::NOT_FOUND))?;
    found.insert(key, json);
  }
  Ok(poll_response(found))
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

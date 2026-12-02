//! Serving as servant and wai serve the reference's APIs: responses with
//! and without a `Content-Type`, WAI's percent-decoding of paths, `/poll`'s
//! object of results, and the CORS policy and access log every request
//! goes through. Error responses carry their text with no `Content-Type`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Instant;

use axum::body::{Body, HttpBody};
use axum::extract::Request;
use axum::http::header::{CONTENT_TYPE, REFERER, USER_AGENT};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::response::Response;
use kda_pact_crypto::PactHash;
use kda_pact_value::json::{legacy_key_order, string};

use crate::cors::{self, Cors};
use crate::log::{AccessLog, Entry};

/// The text of a body read as UTF-8 that is not.
pub const INVALID_UTF8: &str = "Cannot decode input: Data.Text.Internal.Encoding.decodeUtf8: Invalid UTF-8 stream";

/// Serves `req` with `route` under the reference's CORS policy and writes
/// its access log line.
pub async fn logged<F, Fut>(log: &AccessLog, peer: SocketAddr, req: Request, route: F) -> Response
where
  F: FnOnce(Request) -> Fut,
  Fut: Future<Output = Response>,
{
  let started = Instant::now();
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
  let duration_ms = u64::try_from(started.elapsed().as_millis()).ok();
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
    duration_ms,
    referer: &referer,
    user_agent: &user_agent,
  });
  response
}

fn header_bytes(req: &Request, name: HeaderName) -> Vec<u8> {
  req.headers().get(name).map_or_else(Vec::new, |v| v.as_bytes().to_vec())
}

/// `%XX` becomes its byte; any other `%` stays.
#[must_use]
pub fn percent_decode(s: &str) -> Vec<u8> {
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

/// `/poll`'s object of results by request key, in the reference's legacy
/// hash-map order.
#[must_use]
pub fn poll_response<J: AsRef<str>>(found: BTreeMap<PactHash, J>) -> String {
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

/// The headers Chainweb's middlewares put on every answer of its APIs: the
/// server's clock in seconds and the node's version.
pub fn stamp(response: &mut Response, node_version: &'static str) {
  let seconds = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_secs());
  let headers = response.headers_mut();
  if let Ok(v) = HeaderValue::from_str(&seconds.to_string()) {
    headers.insert("x-server-timestamp", v);
  }
  headers.insert("x-chainweb-node-version", HeaderValue::from_static(node_version));
}

#[must_use]
pub fn status(s: StatusCode) -> Response {
  plain(s, Body::empty())
}

pub fn plain(s: StatusCode, body: impl Into<Body>) -> Response {
  let mut r = Response::new(body.into());
  *r.status_mut() = s;
  r
}

pub fn typed(s: StatusCode, content_type: &'static str, body: impl Into<Body>) -> Response {
  let mut r = plain(s, body);
  r.headers_mut()
    .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
  r
}

/// The query's parameters, percent-decoded, first occurrence first.
#[must_use]
pub fn query(req: &Request) -> Vec<(String, String)> {
  let decode = |s: &str| String::from_utf8_lossy(&percent_decode(&s.replace('+', " "))).into_owned();
  req
    .uri()
    .query()
    .unwrap_or("")
    .split('&')
    .filter(|p| !p.is_empty())
    .map(|p| match p.split_once('=') {
      Some((k, v)) => (decode(k), decode(v)),
      None => (decode(p), String::new()),
    })
    .collect()
}

/// http-api-data's unsigned integers, with its error text.
///
/// # Errors
///
/// Text that is not one.
pub fn natural(v: &str) -> Result<u64, String> {
  if !v.starts_with(|c: char| c.is_ascii_digit()) {
    return Err(format!("could not parse: `{v}' (input does not start with a digit)"));
  }
  v.parse::<u64>().map_err(|_| format!("could not parse: `{v}'"))
}

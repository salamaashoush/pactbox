//! Chainweb's service API: each chain's Pact API (`/send`, `/local`,
//! `/poll`, `/listen`) and SPV proofs, the cut, headers, payloads, `/info`
//! and `/health-check`, with Chainweb's paths, bodies, status codes and
//! error texts, over whatever [`Backend`](crate::Backend) the serving
//! thread has installed; and the on-demand mining client's `/make-blocks`
//! for a backend that mines. The cut, header and payload handlers serve the
//! P2P API too, within its limits.
//!
//! `/listen` waits for blocks without holding the backend.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use kda_chainweb_header::BlockHash;
use kda_chainweb_pact::{LocalOptions, LocalResult};
use kda_chainweb_payload::PayloadHash;
use kda_chainweb_spv::ProofError;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, ListenRequest, PollRequest, RequestKeys, SpvRequest, SubmitBatch};
use kda_pact_crypto::{PactHash, decode_base64url};
use kda_pact_value::json::{Json, string};
use tokio::sync::Notify;

use crate::backend::{Backend, Internal, Refused, SpvFailure, with_backend};
use crate::headers::{
  HeaderEncoding, HeaderLimits, Heights, Next, Page, PageError, PageQuery, SERVICE_HEADERS, cut_json,
};
use crate::http::{INVALID_UTF8, logged, percent_decode, plain, poll_response, stamp, status, typed};
use crate::log::AccessLog;
use crate::media::{JSON, JSON_HEADER_OBJECT, JSON_UTF8, OCTET_STREAM, Offer, TEXT_UTF8, negotiate, readable};

/// What the routes need besides the backend.
#[derive(Clone)]
pub struct Service {
  pub log: Arc<AccessLog>,
  /// Woken whenever blocks are added.
  pub blocks: Arc<Notify>,
}

/// The service API over the backend installed on the serving thread.
pub fn router(service: Service) -> Router {
  Router::new().fallback(handle).with_state(service)
}

/// How long `/listen` waits, as Chainweb's handler does.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(180);

pub(crate) const API: [Offer; 2] = [JSON_UTF8, JSON];
pub(crate) const TEXT: &str = "text/plain;charset=utf-8";

async fn handle(State(node): State<Service>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request) -> Response {
  let log = Arc::clone(&node.log);
  logged(&log, peer, req, |req| async move {
    let mut r = route(&node, req).await;
    stamp(&mut r, env!("CARGO_PKG_VERSION"));
    r
  })
  .await
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Endpoint {
  Info,
  Health,
  MakeBlocks,
  Cut,
  Headers(ChainId),
  Header(ChainId, BlockHash),
  /// A header capture that is not a hash.
  BadHeader(ChainId),
  Branch(ChainId),
  Pact(ChainId, PactApi),
  Spv(ChainId),
  Payload(ChainId, PayloadHash),
  Outputs(ChainId, PayloadHash),
  /// A payload capture that is not a payload hash.
  BadPayload(ChainId),
  PayloadBatch(ChainId),
  OutputsBatch(ChainId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PactApi {
  Send,
  Poll,
  Listen,
  Local,
}

/// A path's segments as WAI decodes them, without a trailing empty one.
pub(crate) fn segments(path: &str) -> Vec<String> {
  let path = path.strip_prefix('/').unwrap_or(path);
  let mut segments: Vec<String> = path
    .split('/')
    .map(|s| String::from_utf8_lossy(&percent_decode(s)).into_owned())
    .collect();
  if segments.last().is_some_and(String::is_empty) {
    segments.pop();
  }
  segments
}

fn endpoint(path: &str, backend: &mut dyn Backend) -> Option<Endpoint> {
  let segments = segments(path);
  let s: Vec<&str> = segments.iter().map(String::as_str).collect();
  let version = backend.version();
  match s.as_slice() {
    ["info"] => Some(Endpoint::Info),
    ["health-check"] => Some(Endpoint::Health),
    ["make-blocks"] => backend.make_blocks(0).map(|_| Endpoint::MakeBlocks),
    ["chainweb", "0.0", v, rest @ ..] if *v == version.name => match rest {
      ["cut"] => Some(Endpoint::Cut),
      ["chain", cid, rest @ ..] => {
        let cid = cid.parse::<u32>().ok().map(ChainId)?;
        if !version.graph.contains(cid) {
          return None;
        }
        match rest {
          ["header"] => Some(Endpoint::Headers(cid)),
          ["header", "branch"] => Some(Endpoint::Branch(cid)),
          ["header", hash] => {
            Some(BlockHash::parse(hash).map_or(Endpoint::BadHeader(cid), |h| Endpoint::Header(cid, h)))
          },
          ["pact", "api", "v1", api] => Some(Endpoint::Pact(
            cid,
            match *api {
              "send" => PactApi::Send,
              "poll" => PactApi::Poll,
              "listen" => PactApi::Listen,
              "local" => PactApi::Local,
              _ => return None,
            },
          )),
          ["pact", "spv"] => Some(Endpoint::Spv(cid)),
          ["payload", "batch"] => Some(Endpoint::PayloadBatch(cid)),
          ["payload", "outputs", "batch"] => Some(Endpoint::OutputsBatch(cid)),
          ["payload", hash] => {
            Some(PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| Endpoint::Payload(cid, h)))
          },
          ["payload", hash, "outputs"] => {
            Some(PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| Endpoint::Outputs(cid, h)))
          },
          _ => None,
        }
      },
      _ => None,
    },
    _ => None,
  }
}

/// The query's parameters, percent-decoded, first occurrence first.
pub(crate) fn query(req: &Request) -> Vec<(String, String)> {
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

fn param<'q>(q: &'q [(String, String)], name: &str) -> Option<&'q str> {
  q.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

/// A query parameter as servant parses it, with its error text.
pub(crate) fn parsed<T>(
  q: &[(String, String)],
  name: &str,
  parse: impl Fn(&str) -> Result<T, String>,
) -> Result<Option<T>, Failure> {
  match param(q, name) {
    None => Ok(None),
    Some(v) => parse(v).map(Some).map_err(|e| {
      Failure::from(plain(
        StatusCode::BAD_REQUEST,
        format!("Error parsing query parameter {name} failed: {e}"),
      ))
    }),
  }
}

/// http-api-data's `Bool`, either case.
fn boolean(v: &str) -> Result<bool, String> {
  match v.to_ascii_lowercase().as_str() {
    "true" => Ok(true),
    "false" => Ok(false),
    _ => Err(format!("could not parse: `{v}'")),
  }
}

/// http-api-data's unsigned integers.
pub(crate) fn natural(v: &str) -> Result<u64, String> {
  if !v.starts_with(|c: char| c.is_ascii_digit()) {
    return Err(format!("could not parse: `{v}' (input does not start with a digit)"));
  }
  v.parse::<u64>().map_err(|_| format!("could not parse: `{v}'"))
}

/// Runs `f` on the installed backend; without one, or when it fails, a
/// 500.
pub(crate) fn backend<T>(f: impl FnOnce(&mut dyn Backend) -> Result<T, Internal>) -> Result<T, Failure> {
  with_backend(f)
    .and_then(Result::ok)
    .ok_or_else(|| Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR)))
}

async fn route(node: &Service, req: Request) -> Response {
  let Some(ep) = with_backend(|b| endpoint(req.uri().path(), b)).flatten() else {
    return status(StatusCode::NOT_FOUND);
  };
  let method = req.method().clone();
  let get = method == Method::GET || method == Method::HEAD;
  let accept = req.headers().get(ACCEPT).map(|v| v.as_bytes().to_vec());
  let accept = accept.as_deref();
  let q = query(&req);
  let answer = match ep {
    Endpoint::Info if get => backend(|b| Ok(info_json(b.version()))).map(|info| json_get(accept, info)),
    Endpoint::Health if get => Ok(match negotiate(accept, &[TEXT_UTF8]) {
      Some(o) => typed(StatusCode::OK, o.header, "Health check OK.\n"),
      None => status(StatusCode::NOT_ACCEPTABLE),
    }),
    Endpoint::Cut if get => parsed(&q, "maxheight", natural)
      .and_then(|max| backend(|b| cut_json(b, max)))
      .map(|cut| json_get(accept, cut)),
    Endpoint::Headers(cid) if get => headers(accept, &q, cid, SERVICE_HEADERS),
    Endpoint::Header(cid, hash) if get => header(accept, cid, hash, SERVICE_HEADERS),
    Endpoint::BadHeader(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockHash")),
    Endpoint::Payload(cid, hash) if get => payload(accept, cid, hash, false),
    Endpoint::Outputs(cid, hash) if get => payload(accept, cid, hash, true),
    Endpoint::BadPayload(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockPayloadHash")),
    Endpoint::PayloadBatch(cid) if method == Method::POST => {
      payload_batch(req, accept, cid, false, PAYLOAD_BATCH_LIMIT).await
    },
    Endpoint::OutputsBatch(cid) if method == Method::POST => {
      payload_batch(req, accept, cid, true, PAYLOAD_BATCH_LIMIT).await
    },
    Endpoint::Branch(cid) if method == Method::POST => branch_request(req, accept, &q, cid, SERVICE_HEADERS).await,
    Endpoint::MakeBlocks if method == Method::POST => match body(req, &API).await {
      Err(r) => Err(r),
      Ok(text) => Ok(make_blocks(node, &text)),
    },
    Endpoint::Pact(cid, api) if method == Method::POST => {
      let Some(offer) = negotiate(accept, &API) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      let text = match body(req, &API).await {
        Err(r) => return r.response(),
        Ok(t) => t,
      };
      let answer = match api {
        PactApi::Send => send(node, cid, &text),
        PactApi::Local => local(cid, &text, &q),
        PactApi::Poll => poll(cid, &text, &q),
        PactApi::Listen => listen(node, cid, &text).await,
      };
      answer.map(|json| typed(StatusCode::OK, offer.header, json))
    },
    Endpoint::Spv(cid) if method == Method::POST => {
      let Some(offer) = negotiate(accept, &API) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      match body(req, &API).await {
        Err(r) => Err(r),
        Ok(text) => spv(node, cid, &text).map(|json| typed(StatusCode::OK, offer.header, json)),
      }
    },
    _ => Ok(status(StatusCode::METHOD_NOT_ALLOWED)),
  };
  answer.unwrap_or_else(Failure::response)
}

pub(crate) fn json_get(accept: Option<&[u8]>, json: String) -> Response {
  match negotiate(accept, &API) {
    Some(o) => typed(StatusCode::OK, o.header, json),
    None => status(StatusCode::NOT_ACCEPTABLE),
  }
}

/// A request body servant would read: a readable `Content-Type` and UTF-8.
pub(crate) async fn body(req: Request, offers: &[Offer]) -> Result<String, Failure> {
  body_within(req, offers, usize::MAX).await
}

/// [`body`], refused with a 413 past `limit` bytes as wai-extra's
/// `requestSizeLimitMiddleware` refuses it.
pub(crate) async fn body_within(req: Request, offers: &[Offer], limit: usize) -> Result<String, Failure> {
  if !readable(req.headers().get(CONTENT_TYPE).map(HeaderValue::as_bytes), offers) {
    return Err(Failure::from(status(StatusCode::UNSUPPORTED_MEDIA_TYPE)));
  }
  let bytes = axum::body::to_bytes(req.into_body(), limit).await.map_err(|_| {
    Failure::from(typed(
      StatusCode::PAYLOAD_TOO_LARGE,
      "text/plain",
      "Request body too large to be processed.",
    ))
  })?;
  String::from_utf8(bytes.to_vec()).map_err(|_| Failure::from(plain(StatusCode::BAD_REQUEST, INVALID_UTF8)))
}

/// `setErrText`: a 400 with the text as plain UTF-8.
pub(crate) fn refused(text: impl Into<Body>) -> Response {
  typed(StatusCode::BAD_REQUEST, TEXT, text)
}

pub(crate) fn key_not_found(key: &impl ToString) -> Response {
  let mut out = String::from("{\"key\":");
  string(&mut out, &key.to_string());
  out.push_str(",\"reason\":\"key not found\"}");
  typed(StatusCode::NOT_FOUND, "application/json;charset=utf-8", out)
}

/// `/info`, from the version: its chains, its graphs newest first with the
/// heights they took over at, each chain's genesis height, the height of
/// its latest change in behaviour, and its block delay.
fn info_json(version: &ChainwebVersion) -> String {
  let adjacency = |graph: &kda_chainweb_version::ChainGraph| {
    let mut out = String::from("[");
    for (i, c) in graph.chains().enumerate() {
      if i > 0 {
        out.push(',');
      }
      out.push('[');
      out.push_str(&c.to_string());
      out.push_str(",[");
      let adj: Vec<String> = graph.adjacent(c).iter().map(ToString::to_string).collect();
      out.push_str(&adj.join(","));
      out.push_str("]]");
    }
    out.push(']');
    out
  };
  let mut since = 0;
  let mut graphs = Vec::with_capacity(version.earlier_graphs.len() + 1);
  for (graph, until) in &version.earlier_graphs {
    graphs.push((since, graph));
    since = *until;
  }
  graphs.push((since, &version.graph));
  let history = {
    let mut out = String::from("[");
    for (i, (height, graph)) in graphs.iter().rev().enumerate() {
      if i > 0 {
        out.push(',');
      }
      out.push('[');
      out.push_str(&height.to_string());
      out.push(',');
      out.push_str(&adjacency(graph));
      out.push(']');
    }
    out.push(']');
    out
  };
  let ids: Vec<ChainId> = version.graph.chains().collect();
  let mut out = String::from("{\"nodeVersion\":");
  string(&mut out, &version.name);
  out.push_str(",\"nodePackageVersion\":");
  string(&mut out, env!("CARGO_PKG_VERSION"));
  out.push_str(",\"nodeApiVersion\":\"0.0\",\"nodeChains\":[");
  for (i, id) in ids.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    string(&mut out, &id.to_string());
  }
  out.push_str("],\"nodeNumberOfChains\":");
  out.push_str(&ids.len().to_string());
  out.push_str(",\"nodeGraphHistory\":");
  out.push_str(&history);
  out.push_str(",\"nodeLatestBehaviorHeight\":");
  out.push_str(&version.latest_behavior_height().to_string());
  out.push_str(",\"nodeGenesisHeights\":[");
  for (i, id) in ids.iter().enumerate() {
    if i > 0 {
      out.push(',');
    }
    out.push('[');
    string(&mut out, &id.to_string());
    out.push(',');
    out.push_str(&version.genesis_height(*id).unwrap_or(0).to_string());
    out.push(']');
  }
  out.push_str("],\"nodeHistoricalChains\":");
  out.push_str(&history);
  out.push_str(",\"nodeBlockDelay\":");
  out.push_str(&version.block_delay.to_string());
  out.push('}');
  out
}

fn page_response(page: Result<Page, PageError>, offer: Offer, version: &str) -> Result<Response, Failure> {
  match page {
    Ok(page) => Ok(typed(
      StatusCode::OK,
      offer.header,
      page.to_json(encoding_of(offer), version),
    )),
    Err(PageError::Unknown(h)) => Ok(key_not_found(&h)),
    Err(PageError::Internal(_)) => Err(Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR))),
  }
}

/// The JSON offers of a header endpoint, with the object encoding where
/// the API has it.
fn header_offers(limits: HeaderLimits) -> &'static [Offer] {
  if limits.object_encoding {
    &[JSON_UTF8, JSON, JSON_HEADER_OBJECT]
  } else {
    &API
  }
}

pub(crate) fn headers(
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  limits: HeaderLimits,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, header_offers(limits)) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let query = page_query(q, limits)?;
  backend(|b| {
    let page = crate::headers::headers(b, cid, query);
    Ok(page_response(page, offer, &b.version().name))
  })?
}

fn encoding_of(offer: Offer) -> HeaderEncoding {
  if offer.header == JSON_HEADER_OBJECT.header {
    HeaderEncoding::Object
  } else {
    HeaderEncoding::Binary
  }
}

fn page_query(q: &[(String, String)], limits: HeaderLimits) -> Result<PageQuery, Failure> {
  Ok(PageQuery {
    max: limits.entries,
    limit: parsed(q, "limit", natural)?.map(|l| usize::try_from(l).unwrap_or(usize::MAX)),
    next: parsed(q, "next", Next::parse)?,
    heights: Heights {
      min: parsed(q, "minheight", natural)?,
      max: parsed(q, "maxheight", natural)?,
    },
  })
}

pub(crate) fn header(
  accept: Option<&[u8]>,
  cid: ChainId,
  hash: BlockHash,
  limits: HeaderLimits,
) -> Result<Response, Failure> {
  let offers: &[Offer] = if limits.object_encoding {
    &[JSON_UTF8, JSON, JSON_HEADER_OBJECT, OCTET_STREAM]
  } else {
    &[JSON_UTF8, JSON, OCTET_STREAM]
  };
  let Some(offer) = negotiate(accept, offers) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  backend(|b| {
    let Some(h) = b.header(cid, &hash)? else {
      return Ok(key_not_found(&hash));
    };
    Ok(if offer.header == OCTET_STREAM.header {
      typed(StatusCode::OK, offer.header, h.encode())
    } else if offer.header == JSON_HEADER_OBJECT.header {
      typed(StatusCode::OK, offer.header, h.to_object_json(&b.version().name))
    } else {
      typed(StatusCode::OK, offer.header, h.to_json())
    })
  })
}

/// aeson's error for a body that is not the expected object.
pub(crate) fn decode_failure(text: impl Into<Body>) -> Response {
  plain(StatusCode::BAD_REQUEST, text)
}

fn hashes(j: Option<&Json>, key: &str) -> Result<Vec<BlockHash>, Failure> {
  let Some(j) = j else { return Ok(Vec::new()) };
  let Some(items) = j.as_array() else {
    return Err(Failure::from(decode_failure(format!(
      "Error in $.{key}: parsing HashSet failed, expected Array"
    ))));
  };
  items
    .iter()
    .enumerate()
    .map(|(i, h)| {
      h.as_str()
        .and_then(BlockHash::parse)
        .ok_or_else(|| Failure::from(decode_failure(format!("Error in $.{key}[{i}]: invalid BlockHash"))))
    })
    .collect()
}

/// `POST header/branch`, read and answered within the API's limits.
pub(crate) async fn branch_request(
  req: Request,
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  limits: HeaderLimits,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, header_offers(limits)) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let text = body(req, &API).await?;
  branch(&text, q, cid, offer, limits)
}

fn branch(
  text: &str,
  q: &[(String, String)],
  cid: ChainId,
  offer: Offer,
  limits: HeaderLimits,
) -> Result<Response, Failure> {
  let query = page_query(q, limits)?;
  let Some(j @ Json::Object(_)) = Json::parse(text) else {
    return Ok(decode_failure(
      "Error in $: parsing BranchBounds failed, expected Object",
    ));
  };
  let (lower, upper) = match (hashes(j.get("lower"), "lower"), hashes(j.get("upper"), "upper")) {
    (Ok(l), Ok(u)) => (l, u),
    (Err(r), _) | (_, Err(r)) => return Err(r),
  };
  for (bound, side) in [(&upper, "upper"), (&lower, "lower")] {
    if bound.len() > limits.bounds {
      let mut out = String::new();
      string(
        &mut out,
        &format!(
          "{side} branch bound limit exceeded. Only {} values are supported.",
          limits.bounds
        ),
      );
      return Ok(plain(StatusCode::BAD_REQUEST, out));
    }
  }
  backend(|b| {
    let page = crate::headers::branch(b, cid, query, &lower, &upper);
    Ok(page_response(page, offer, &b.version().name))
  })?
}

/// Most payloads a batch answers with, the service API's
/// `payloadBatchLimit`.
const PAYLOAD_BATCH_LIMIT: usize = 1000;

/// `GET payload/<hash>` (Chainweb's `PayloadData`) or, with `outputs`,
/// `GET payload/<hash>/outputs`.
pub(crate) fn payload(
  accept: Option<&[u8]>,
  cid: ChainId,
  hash: PayloadHash,
  outputs: bool,
) -> Result<Response, Failure> {
  backend(|b| b.payload(cid, &hash)).map(|p| match p {
    Some(p) if outputs => json_get(accept, p.to_json()),
    Some(p) => json_get(accept, p.data_json()),
    None => key_not_found(&hash),
  })
}

/// `POST payload/batch` or `POST payload/outputs/batch`, answering with
/// at most `limit` payloads; an API whose limit is 0 serves no batches
/// (`p2pPayloadBatchLimit`).
pub(crate) async fn payload_batch(
  req: Request,
  accept: Option<&[u8]>,
  cid: ChainId,
  outputs: bool,
  limit: usize,
) -> Result<Response, Failure> {
  if limit == 0 {
    return Ok(typed(
      StatusCode::NOT_FOUND,
      "application/json;charset=utf-8",
      "\"payload batch limit is 0\"",
    ));
  }
  let Some(offer) = negotiate(accept, &API) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let text = body(req, &API).await?;
  payloads_batch(&text, cid, outputs, limit).map(|json| typed(StatusCode::OK, offer.header, json))
}

/// A batch body, `[<hash>, ...]` or `{"heights": [...], "hashes": [...]}`,
/// answered with the payloads the backend has, in the order asked, up to
/// `limit`.
fn payloads_batch(text: &str, cid: ChainId, outputs: bool, limit: usize) -> Answer {
  let invalid = || Failure::from(decode_failure("Error in $: Invalid payload batch body"));
  let json = Json::parse(text).ok_or_else(invalid)?;
  let items = match &json {
    Json::Array(items) => items.as_slice(),
    Json::Object(_) => json.get("hashes").and_then(Json::as_array).ok_or_else(invalid)?,
    _ => return Err(invalid()),
  };
  let wanted = items
    .iter()
    .map(|h| h.as_str().and_then(PayloadHash::parse).ok_or_else(invalid))
    .collect::<Result<Vec<_>, _>>()?;
  let found = backend(|b| {
    let mut found = Vec::new();
    for hash in wanted.iter().take(limit) {
      if let Some(p) = b.payload(cid, hash)? {
        found.push(if outputs { p.to_json() } else { p.data_json() });
      }
    }
    Ok(found)
  })?;
  Ok(format!("[{}]", found.join(",")))
}

/// The on-demand mining client's `/make-blocks`: `{"<chain>": n, ...}`
/// asks for `n` more blocks on a chain. Chains advance together here, so
/// the largest count is the number of rounds mined.
fn make_blocks(node: &Service, text: &str) -> Response {
  let parsed = Json::parse(text);
  let Some(Json::Object(counts)) = &parsed else {
    return decode_failure("Error in $: expected Object");
  };
  let mut rounds = 0u64;
  for v in counts.values() {
    match v {
      Json::Number(n) => match natural(n) {
        Ok(n) => rounds = rounds.max(n),
        Err(e) => return decode_failure(e),
      },
      _ => return decode_failure("Error in $: expected Number"),
    }
  }
  let mined = with_backend(|b| b.make_blocks(rounds)).flatten();
  node.blocks.notify_waiters();
  match mined {
    Some(Ok(())) => status(StatusCode::OK),
    Some(Err(_)) | None => status(StatusCode::INTERNAL_SERVER_ERROR),
  }
}

/// An error response, boxed: a `Response` is large to return by value.
pub(crate) struct Failure(Box<Response>);

impl From<Response> for Failure {
  fn from(r: Response) -> Self {
    Self(Box::new(r))
  }
}

impl Failure {
  pub(crate) fn response(self) -> Response {
    *self.0
  }
}

impl From<Refused> for Failure {
  fn from(r: Refused) -> Self {
    match r {
      Refused::Bad(text) => Self::from(refused(text)),
      Refused::Internal(_) => Self::from(status(StatusCode::INTERNAL_SERVER_ERROR)),
    }
  }
}

type Answer = Result<String, Failure>;

fn send(node: &Service, cid: ChainId, text: &str) -> Answer {
  let batch = SubmitBatch::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let result = with_backend(|b| b.send(cid, &batch.cmds)).ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  node.blocks.notify_waiters();
  let request_keys = result?;
  Ok(RequestKeys { request_keys }.to_json())
}

fn local(cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let preflight = parsed(q, "preflight", boolean)?.unwrap_or(false);
  let verify = parsed(q, "signatureVerification", boolean)?.unwrap_or(true);
  let rewind = parsed(q, "rewindDepth", natural)?.unwrap_or(0);
  let cmd = Command::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let options = LocalOptions {
    preflight,
    skip_signatures: !verify,
    rewind_depth: rewind,
  };
  let result =
    with_backend(|b| b.local(cid, &cmd, options)).ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  match result? {
    LocalResult::Legacy(r) => Ok(r.to_json()),
    LocalResult::Preflight(r) => Ok(format!(
      "{{\"preflightResult\":{},\"preflightWarnings\":[]}}",
      r.to_json()
    )),
    LocalResult::MetadataFailure(errors) => {
      let mut out = String::from("Metadata validation failed: [");
      for (i, e) in errors.iter().enumerate() {
        if i > 0 {
          out.push(',');
        }
        string(&mut out, e);
      }
      out.push(']');
      Err(Failure::from(refused(out)))
    },
  }
}

fn poll(cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let depth = parsed(q, "confirmationDepth", natural)?.unwrap_or(0);
  let req = PollRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let found = backend(|b| {
    let mut found = BTreeMap::new();
    for k in &req.request_keys {
      if let Some(r) = b.poll(cid, k, depth)? {
        found.insert(*k, r.to_json());
      }
    }
    Ok(found)
  })?;
  Ok(poll_response(found))
}

/// Waits for the command's result, block by block, as Chainweb's
/// `/listen` does, for up to three minutes.
async fn listen(node: &Service, cid: ChainId, text: &str) -> Answer {
  let req = ListenRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let wait = async {
    loop {
      let mined = node.blocks.notified();
      let mut mined = std::pin::pin!(mined);
      mined.as_mut().enable();
      match backend(|b| b.poll(cid, &req.listen, 0)) {
        Ok(Some(r)) => return Ok(r),
        Ok(None) => {},
        Err(e) => return Err(e),
      }
      mined.await;
    }
  };
  match tokio::time::timeout(LISTEN_TIMEOUT, wait).await {
    Ok(r) => Ok(r?.to_json()),
    Err(_) => Err(Failure::from(status(StatusCode::GATEWAY_TIMEOUT))),
  }
}

/// `/spv`: `{"requestKey": <key>, "targetChainId": "<chain>"}`, answered
/// with the proof's base64url text as a JSON string.
fn spv(node: &Service, cid: ChainId, text: &str) -> Answer {
  let SpvRequest {
    request_key: key,
    target_chain_id: target,
  } = SpvRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let bytes = decode_base64url(key.as_bytes()).map_err(|e| decode_failure(format!("Error in $.requestKey: {e}")))?;
  let Ok(bytes) = <[u8; 32]>::try_from(bytes.as_slice()) else {
    return Err(Failure::from(refused(format!(
      "Request Key {key} has incorrect hash of length {}",
      bytes.len()
    ))));
  };
  let req_key = PactHash::from_bytes(bytes);
  let target = target.parse::<u32>().map(ChainId).map_err(|_| {
    refused(format!(
      "Internal error: SPV verification failed: Unknown chain id: {target}"
    ))
  })?;
  let proof =
    with_backend(|b| b.spv(cid, &req_key, target)).ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  node.blocks.notify_waiters();
  match proof {
    Ok(p) => {
      let mut out = String::new();
      string(&mut out, &p.to_base64());
      Ok(out)
    },
    Err(SpvFailure::Proof(e @ ProofError::UnknownChain(_))) => Err(Failure::from(refused(format!(
      "Internal error: SPV verification failed: {e}"
    )))),
    Err(SpvFailure::Proof(e)) => Err(Failure::from(refused(e.to_string()))),
    Err(SpvFailure::Internal(_)) => Err(Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR))),
  }
}

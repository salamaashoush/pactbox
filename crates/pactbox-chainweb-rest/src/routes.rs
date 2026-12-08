//! Chainweb's service API: each chain's Pact API (`/send`, `/local`,
//! `/poll`, `/listen`) and SPV proofs (`/spv`, `/spv2`, `/spv/eth`), the
//! cut, block hashes, headers and blocks (pages and branches), payloads,
//! the header and block update streams for a backend that serves them,
//! `/info` and `/health-check`, with Chainweb's paths, bodies, status codes
//! and error texts, over whatever [`Backend`](crate::Backend) the serving
//! thread has installed; and the on-demand mining client's `/make-blocks`
//! for a backend that mines. The cut, header and payload handlers serve the
//! P2P API too, within its limits.
//!
//! `/listen` and the update streams wait for blocks without holding the
//! backend.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::ops::Bound;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use pactbox_api::{Command, ListenRequest, LocalOptions, PollRequest, RequestKeys, SpvRequest, SubmitBatch};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_pact::LocalResult;
use pactbox_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_spv::ProofError;
use pactbox_chainweb_version::hash_map::chain_order_on;
use pactbox_chainweb_version::{ChainGraph, ChainId, ProviderKind};
use pactbox_crypto::{PactHash, decode_base64url};
use pactbox_value::json::{Json, array, string};
use pactbox_value::show;
use tokio::sync::Notify;

use crate::backend::{Backend, Internal, Refused, SpvFailure};
use crate::headers::{
  HeaderEncoding, HeaderLimits, Heights, Next, Page, PageError, PageQuery, SERVICE_BLOCKS, SERVICE_HASHES,
  SERVICE_HEADERS, cut_json,
};
use crate::http::{INVALID_UTF8, logged, natural, percent_decode, plain, poll_response, query, stamp, status, typed};
use crate::log::AccessLog;
use crate::media::{JSON, JSON_HEADER_OBJECT, JSON_UTF8, OCTET_STREAM, Offer, TEXT_UTF8, negotiate, readable};
use crate::providers;

/// What the service routes serve over.
#[derive(Clone)]
pub struct Service {
  pub backend: Arc<dyn Backend>,
  pub log: Arc<AccessLog>,
  /// Woken whenever blocks are added.
  pub blocks: Arc<Notify>,
}

#[derive(Clone)]
struct RouterState {
  service: Service,
  update_streams: Arc<AtomicUsize>,
}

/// The service API over `service.backend`.
pub fn router(service: Service) -> Router {
  let state = RouterState {
    service,
    update_streams: Arc::new(AtomicUsize::new(0)),
  };
  Router::new().fallback(handle).with_state(state)
}

/// How long `/listen` waits, as Chainweb's handler does.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(180);
/// Maximum service API request body size (4 MiB).
const SERVICE_BODY_LIMIT: usize = 4 * 1024 * 1024;
/// Maximum request keys accepted in a single `/poll` request.
const MAX_POLL_KEYS: usize = 1000;
/// Maximum rounds accepted in a single `/make-blocks` request.
const MAX_MAKE_BLOCKS: u64 = 1000;

pub(crate) const API: [Offer; 2] = [JSON_UTF8, JSON];
pub(crate) const TEXT: &str = "text/plain;charset=utf-8";

async fn handle(
  State(state): State<RouterState>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&state.service.log);
  logged(&log, peer, req, |req| async move {
    let mut r = route(&state, req).await;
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
  Updates(Items),
  Hashes(ChainId),
  HashBranch(ChainId),
  Blocks(ChainId),
  BlockBranch(ChainId),
  Headers(ChainId),
  Header(ChainId, BlockHash),
  /// A header capture that is not a hash.
  BadHeader(ChainId),
  Branch(ChainId),
  Pact(ChainId, PactApi),
  Spv(ChainId),
  Spv2(ChainId),
  EthSpv(ChainId),
  Payload(ChainId, PayloadHash),
  Outputs(ChainId, PayloadHash),
  /// A payload capture that is not a payload hash.
  BadPayload(ChainId),
  PayloadBatch(ChainId),
  OutputsBatch(ChainId),
  /// A payload of a provider other than Pact, by height and hash.
  ProviderPayload(ChainId, u64, PayloadHash),
  ProviderBatch(ChainId),
  /// The SPV event route: target chain, source chain, height, tx index, event index.
  SpvEvent(ChainId, ChainId, u64, u64, u64),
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

fn endpoint(path: &str, backend: &dyn Backend) -> Option<Endpoint> {
  let segments = segments(path);
  let s: Vec<&str> = segments.iter().map(String::as_str).collect();
  let version = backend.version();
  match s.as_slice() {
    ["info"] => Some(Endpoint::Info),
    ["health-check"] => Some(Endpoint::Health),
    ["make-blocks"] => backend.make_blocks(0).map(|_| Endpoint::MakeBlocks),
    ["chainweb", "0.0", v, rest @ ..] if *v == version.name => match rest {
      ["cut"] => Some(Endpoint::Cut),
      ["header", "updates"] => backend.header_stream().then_some(Endpoint::Updates(Items::Headers)),
      ["block", "updates"] if !version.is_revolution() => {
        backend.header_stream().then_some(Endpoint::Updates(Items::Blocks))
      },
      ["chain", cid, rest @ ..] => {
        let cid = cid.parse::<u32>().ok().map(ChainId)?;
        if !version.graph.contains(cid) {
          return None;
        }
        if version.is_revolution() {
          return revolution_endpoint(backend, cid, rest);
        }
        match rest {
          ["hash"] => Some(Endpoint::Hashes(cid)),
          ["hash", "branch"] => Some(Endpoint::HashBranch(cid)),
          ["block"] => Some(Endpoint::Blocks(cid)),
          ["block", "branch"] => Some(Endpoint::BlockBranch(cid)),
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
          ["pact", "spv2"] => Some(Endpoint::Spv2(cid)),
          ["pact", "spv", "eth"] => Some(Endpoint::EthSpv(cid)),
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

/// A chain's routes on a network only the Chainweb Revolution branch
/// defines: headers on every chain, the Pact API and Pact's payload routes
/// only where Pact runs, the payload routes of a provider other than Pact
/// where one runs, and the SPV event route; not the routes the branch
/// removed (`block`, `block/branch`, `pact/spv`, `pact/spv2`,
/// `pact/spv/eth`).
fn revolution_endpoint(backend: &dyn Backend, cid: ChainId, rest: &[&str]) -> Option<Endpoint> {
  let provider = backend.provider(cid);
  let pact = provider == Some(ProviderKind::Pact);
  let other = provider.is_some() && !pact;
  match rest {
    ["hash"] => Some(Endpoint::Hashes(cid)),
    ["hash", "branch"] => Some(Endpoint::HashBranch(cid)),
    ["header"] => Some(Endpoint::Headers(cid)),
    ["header", "branch"] => Some(Endpoint::Branch(cid)),
    ["header", hash] => Some(BlockHash::parse(hash).map_or(Endpoint::BadHeader(cid), |h| Endpoint::Header(cid, h))),
    [
      "spv",
      "chain",
      source,
      "height",
      height,
      "transaction",
      tx,
      "event",
      event,
    ] => {
      let source = source.parse::<u32>().ok().map(ChainId)?;
      let height = height.parse::<u64>().ok()?;
      let tx = tx.parse::<u64>().ok()?;
      let event = event.parse::<u64>().ok()?;
      backend
        .version()
        .graph
        .contains(source)
        .then_some(Endpoint::SpvEvent(cid, source, height, tx, event))
    },
    ["pact", "api", "v1", api] if pact => Some(Endpoint::Pact(
      cid,
      match *api {
        "send" => PactApi::Send,
        "poll" => PactApi::Poll,
        "listen" => PactApi::Listen,
        "local" => PactApi::Local,
        _ => return None,
      },
    )),
    ["payload", "batch"] if pact => Some(Endpoint::PayloadBatch(cid)),
    ["payload", "outputs", "batch"] if pact => Some(Endpoint::OutputsBatch(cid)),
    ["payload", hash] if pact => {
      Some(PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| Endpoint::Payload(cid, h)))
    },
    ["payload", hash, "outputs"] if pact => {
      Some(PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| Endpoint::Outputs(cid, h)))
    },
    ["payload", "batch"] if other => Some(Endpoint::ProviderBatch(cid)),
    ["height", height, "payload", hash] if other => {
      let height = height.parse::<u64>().ok()?;
      Some(PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| Endpoint::ProviderPayload(cid, height, h)))
    },
    _ => None,
  }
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

/// Turns a backend error into a 500 response.
pub(crate) fn backend<T>(result: Result<T, Internal>) -> Result<T, Failure> {
  result.map_err(|_| Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR)))
}

async fn service_branch(
  b: &dyn Backend,
  req: Request,
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  limits: HeaderLimits,
  items: Items,
) -> Result<Response, Failure> {
  branch_request(
    b,
    accept,
    q,
    cid,
    limits,
    items,
    body_within(req, &API, SERVICE_BODY_LIMIT),
  )
  .await
}

async fn route(state: &RouterState, req: Request) -> Response {
  let node = &state.service;
  let b = &*node.backend;
  let Some(ep) = endpoint(req.uri().path(), b) else {
    return status(StatusCode::NOT_FOUND);
  };
  let method = req.method().clone();
  let get = method == Method::GET || method == Method::HEAD;
  let accept = req.headers().get(ACCEPT).map(|v| v.as_bytes().to_vec());
  let accept = accept.as_deref();
  let q = query(&req);
  let answer = match ep {
    Endpoint::Info if get => backend(info_json(b)).map(|info| json_get(accept, info)),
    Endpoint::Health if get => Ok(match negotiate(accept, &[TEXT_UTF8]) {
      Some(o) => typed(StatusCode::OK, o.header, "Health check OK.\n"),
      None => status(StatusCode::NOT_ACCEPTABLE),
    }),
    Endpoint::Cut if get => parsed(&q, "maxheight", natural)
      .and_then(|max| backend(cut_json(b, max)))
      .map(|cut| json_get(accept, cut)),
    Endpoint::Updates(items) if get => Ok(crate::updates::stream(node, items, &state.update_streams)),
    Endpoint::Hashes(cid) if get => headers(b, accept, &q, cid, SERVICE_HASHES, Items::Hashes),
    Endpoint::Blocks(cid) if get => headers(b, accept, &q, cid, SERVICE_BLOCKS, Items::Blocks),
    Endpoint::HashBranch(cid) if method == Method::POST => {
      service_branch(b, req, accept, &q, cid, SERVICE_HASHES, Items::Hashes).await
    },
    Endpoint::BlockBranch(cid) if method == Method::POST => {
      service_branch(b, req, accept, &q, cid, SERVICE_BLOCKS, Items::Blocks).await
    },
    Endpoint::Headers(cid) if get => headers(b, accept, &q, cid, SERVICE_HEADERS, Items::Headers),
    Endpoint::Header(cid, hash) if get => header(b, accept, cid, hash, SERVICE_HEADERS),
    Endpoint::BadHeader(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockHash")),
    Endpoint::Payload(cid, hash) if get => payload(b, accept, &q, cid, hash, false),
    Endpoint::Outputs(cid, hash) if get => payload(b, accept, &q, cid, hash, true),
    Endpoint::BadPayload(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockPayloadHash")),
    Endpoint::PayloadBatch(cid) if method == Method::POST => {
      payload_batch(b, req, accept, cid, false, PAYLOAD_BATCH_LIMIT).await
    },
    Endpoint::OutputsBatch(cid) if method == Method::POST => {
      payload_batch(b, req, accept, cid, true, PAYLOAD_BATCH_LIMIT).await
    },
    Endpoint::ProviderPayload(cid, height, hash) if get => providers::payload(b, accept, cid, height, hash),
    Endpoint::ProviderBatch(cid) if method == Method::POST => providers::batch(b, req, accept, cid).await,
    Endpoint::SpvEvent(trg, src, height, tx, ev) if get => Ok(providers::event_proof(b, trg, src, height, tx, ev)),
    Endpoint::Branch(cid) if method == Method::POST => {
      service_branch(b, req, accept, &q, cid, SERVICE_HEADERS, Items::Headers).await
    },
    Endpoint::MakeBlocks if method == Method::POST => match body(req, &API).await {
      Err(r) => Err(r),
      Ok(text) => Ok(make_blocks(node, &text).await),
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
        PactApi::Send => send(node, cid, &text).await,
        PactApi::Local => local(node, cid, &text, &q).await,
        PactApi::Poll => poll(b, cid, &text, &q),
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
        Ok(text) => spv(node, cid, &text)
          .await
          .map(|json| typed(StatusCode::OK, offer.header, json)),
      }
    },
    Endpoint::Spv2(cid) if method == Method::POST => {
      let Some(offer) = negotiate(accept, &API) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      match body(req, &API).await {
        Err(r) => Err(r),
        Ok(text) => crate::proofs::spv2(b, cid, &text).map(|json| typed(StatusCode::OK, offer.header, json)),
      }
    },
    Endpoint::EthSpv(_) if method == Method::POST => {
      let Some(offer) = negotiate(accept, &API) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      match body(req, &API).await {
        Err(r) => Err(r),
        Ok(text) => crate::proofs::eth_spv(&text).map(|json| typed(StatusCode::OK, offer.header, json)),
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

/// A request body servant would read: a readable `Content-Type`, UTF-8, and
/// within [`SERVICE_BODY_LIMIT`].
pub(crate) async fn body(req: Request, offers: &[Offer]) -> Result<String, Failure> {
  body_within(req, offers, SERVICE_BODY_LIMIT).await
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

/// `/info`: the version's chains as of the cut's highest block, its graphs
/// newest first with the heights they took over at, each chain's genesis
/// height, the height of its latest change in behaviour, and its block
/// delay. Chainweb writes it through aeson's `Value`, so keys are sorted,
/// and lists chains in `HashMap` order.
fn info_json(backend: &dyn Backend) -> Result<String, Internal> {
  let height = backend.heads()?.iter().map(BlockHeader::height).max().unwrap_or(0);
  let version = backend.version();
  let in_order = |chains: &mut Vec<ChainId>| chains.sort_by_key(|c| chain_order_on(&version.name, *c));
  let adjacency = |out: &mut String, graph: &ChainGraph| {
    let mut chains: Vec<ChainId> = graph.chains().collect();
    in_order(&mut chains);
    array(out, chains, |out, c| {
      let mut adjacent = graph.adjacent(c).to_vec();
      in_order(&mut adjacent);
      out.push('[');
      out.push_str(&c.to_string());
      out.push(',');
      array(out, adjacent, |out, a| out.push_str(&a.to_string()));
      out.push(']');
    });
  };
  let mut since = 0;
  let mut graphs = Vec::with_capacity(version.earlier_graphs.len() + 1);
  for (graph, until) in &version.earlier_graphs {
    graphs.push((since, graph));
    since = *until;
  }
  graphs.push((since, &version.graph));
  graphs.reverse();
  let current = graphs
    .iter()
    .find(|(since, _)| *since <= height)
    .map_or(&version.graph, |(_, g)| *g);
  let mut history = String::new();
  array(&mut history, &graphs, |out, (since, graph)| {
    out.push('[');
    out.push_str(&since.to_string());
    out.push(',');
    adjacency(out, graph);
    out.push(']');
  });
  let mut chains: Vec<ChainId> = current.chains().collect();
  in_order(&mut chains);
  let mut every: Vec<ChainId> = graphs
    .iter()
    .flat_map(|(_, g)| g.chains())
    .collect::<std::collections::BTreeSet<_>>()
    .into_iter()
    .collect();
  in_order(&mut every);
  let mut out = String::from("{\"nodeApiVersion\":\"0.0\",\"nodeBlockDelay\":");
  out.push_str(&version.block_delay.to_string());
  out.push_str(",\"nodeChains\":");
  array(&mut out, &chains, |out, c| string(out, &c.to_string()));
  out.push_str(",\"nodeGenesisHeights\":");
  array(&mut out, &every, |out, c| {
    out.push('[');
    string(out, &c.to_string());
    out.push(',');
    out.push_str(&version.genesis_height(*c).unwrap_or(0).to_string());
    out.push(']');
  });
  out.push_str(",\"nodeGraphHistory\":");
  out.push_str(&history);
  out.push_str(",\"nodeHistoricalChains\":");
  out.push_str(&history);
  out.push_str(",\"nodeLatestBehaviorHeight\":");
  out.push_str(&version.latest_behavior_height().to_string());
  out.push_str(",\"nodeNumberOfChains\":");
  out.push_str(&chains.len().to_string());
  out.push_str(",\"nodePackageVersion\":");
  string(&mut out, env!("CARGO_PKG_VERSION"));
  if version.is_revolution() {
    out.push_str(",\"nodePayloadProviders\":");
    out.push_str(&providers::node_payload_providers(version)?);
  }
  out.push_str(",\"nodeVersion\":");
  string(&mut out, &version.name);
  out.push('}');
  Ok(out)
}

/// What a page of a chain's blocks holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Items {
  /// Headers, as binary or as objects, as the client accepts.
  Headers,
  Hashes,
  /// Headers as objects with their payloads and outputs.
  Blocks,
}

fn page_response(
  backend: &dyn Backend,
  page: Result<Page, PageError>,
  offer: Offer,
  items: Items,
) -> Result<Response, Failure> {
  let version = &backend.version().name;
  match page {
    Ok(page) => {
      let json = match items {
        Items::Headers => page.to_json(encoding_of(offer), version),
        Items::Hashes => page.to_json(HeaderEncoding::Hash, version),
        Items::Blocks => {
          let mut missing = None;
          let json = page.write(|out, h| match backend.payload(h.chain(), &h.payload_hash()) {
            Ok(Some(p)) => {
              out.push_str("{\"header\":");
              out.push_str(&h.to_object_json(version));
              out.push_str(",\"payloadWithOutputs\":");
              out.push_str(&p.to_json());
              out.push('}');
            },
            Ok(None) | Err(_) => missing = Some(h.payload_hash()),
          });
          if missing.is_some() {
            return Err(Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR)));
          }
          json
        },
      };
      Ok(typed(StatusCode::OK, offer.header, json))
    },
    Err(PageError::Unknown(h)) => Ok(key_not_found(&h)),
    Err(PageError::Internal(_)) => Err(Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR))),
  }
}

/// The JSON offers of a page, with the object encoding where the API has
/// it for headers.
fn page_offers(limits: HeaderLimits, items: Items) -> &'static [Offer] {
  if limits.object_encoding && items == Items::Headers {
    &[JSON_UTF8, JSON, JSON_HEADER_OBJECT]
  } else {
    &API
  }
}

pub(crate) fn headers(
  b: &dyn Backend,
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  limits: HeaderLimits,
  items: Items,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, page_offers(limits, items)) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let query = page_query(q, limits)?;
  let page = crate::headers::headers(b, cid, query);
  page_response(b, page, offer, items)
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
  b: &dyn Backend,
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
  let Some(h) = backend(b.header(cid, &hash))? else {
    return Ok(key_not_found(&hash));
  };
  Ok(if offer.header == OCTET_STREAM.header {
    typed(StatusCode::OK, offer.header, h.encode())
  } else if offer.header == JSON_HEADER_OBJECT.header {
    typed(StatusCode::OK, offer.header, h.to_object_json(&b.version().name))
  } else {
    typed(StatusCode::OK, offer.header, h.to_json())
  })
}

/// aeson's error for a body that is not the expected object.
pub(crate) fn decode_failure(text: impl Into<Body>) -> Response {
  plain(StatusCode::BAD_REQUEST, text)
}

/// A side of `BranchBounds`, a set: a hash given twice counts once.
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
    .collect::<Result<std::collections::BTreeSet<_>, _>>()
    .map(|set| set.into_iter().collect())
}

/// `POST header/branch`, answered within the API's limits. `body` is
/// awaited only once the client accepts a response.
pub(crate) async fn branch_request(
  b: &dyn Backend,
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  limits: HeaderLimits,
  items: Items,
  body: impl Future<Output = Result<String, Failure>>,
) -> Result<Response, Failure> {
  let Some(offer) = negotiate(accept, page_offers(limits, items)) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let text = body.await?;
  branch(b, &text, q, cid, offer, limits, items)
}

fn branch(
  backend: &dyn Backend,
  text: &str,
  params: &[(String, String)],
  cid: ChainId,
  offer: Offer,
  limits: HeaderLimits,
  items: Items,
) -> Result<Response, Failure> {
  let query = page_query(params, limits)?;
  let json = match Json::read(text.as_bytes()) {
    Ok(leading) => leading.json,
    Err(e) => return Ok(decode_failure(e.0)),
  };
  if !matches!(json, Json::Object(_)) {
    return Ok(decode_failure(format!(
      "Error in $: parsing BranchBounds failed, expected Object, but encountered {}",
      pactbox_api::aeson::type_name(&json)
    )));
  }
  let (lower, upper) = match (hashes(json.get("lower"), "lower"), hashes(json.get("upper"), "upper")) {
    (Ok(lower), Ok(upper)) => (lower, upper),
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
  let page = crate::headers::branch(backend, cid, query, &lower, &upper);
  page_response(backend, page, offer, items)
}

/// Most payloads a batch answers with, the service API's
/// `payloadBatchLimit`.
const PAYLOAD_BATCH_LIMIT: usize = 1000;

/// `GET payload/<hash>` (Chainweb's `PayloadData`) or, with `outputs`,
/// `GET payload/<hash>/outputs`. With `height`, Chainweb finds a payload
/// only under the height of a block it belongs to.
pub(crate) fn payload(
  b: &dyn Backend,
  accept: Option<&[u8]>,
  q: &[(String, String)],
  cid: ChainId,
  hash: PayloadHash,
  outputs: bool,
) -> Result<Response, Failure> {
  let height = parsed(q, "height", natural)?;
  let Some(offer) = negotiate(accept, &PAYLOAD) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let binary = offer.header == OCTET_STREAM.header;
  backend(payload_at(b, cid, &hash, height)).map(|p| match p {
    Some(p) if binary && outputs => typed(StatusCode::OK, offer.header, p.encode()),
    Some(p) if binary => typed(StatusCode::OK, offer.header, p.encode_data()),
    Some(p) if outputs => typed(StatusCode::OK, offer.header, p.to_json()),
    Some(p) => typed(StatusCode::OK, offer.header, p.data_json()),
    None => key_not_found(&hash),
  })
}

/// What the payload endpoints offer: JSON, or Chainweb's binary encoding.
const PAYLOAD: [Offer; 3] = [JSON_UTF8, JSON, OCTET_STREAM];

/// The payload `hash` of `chain`, if a block at `height`, when given, has it.
fn payload_at(
  backend: &dyn Backend,
  chain: ChainId,
  hash: &PayloadHash,
  height: Option<u64>,
) -> Result<Option<PayloadWithOutputs>, Internal> {
  if let Some(h) = height {
    let at = backend.headers_from(chain, Bound::Included((h, BlockHash([0; 32]))), Some(h), usize::MAX)?;
    if !at.iter().any(|header| header.payload_hash() == *hash) {
      return Ok(None);
    }
  }
  backend.payload(chain, hash)
}

/// `POST payload/batch` or `POST payload/outputs/batch`, answering with
/// at most `limit` payloads; an API whose limit is 0 serves no batches
/// (`p2pPayloadBatchLimit`).
pub(crate) async fn payload_batch(
  b: &dyn Backend,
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
  let Some(offer) = negotiate(accept, &PAYLOAD) else {
    return Ok(status(StatusCode::NOT_ACCEPTABLE));
  };
  let text = body(req, &API).await?;
  let found = payloads_batch(b, &text, cid, limit)?;
  Ok(if offer.header == OCTET_STREAM.header {
    let mut out = (found.len() as u64).to_be_bytes().to_vec();
    for p in &found {
      out.extend(if outputs { p.encode() } else { p.encode_data() });
    }
    typed(StatusCode::OK, offer.header, out)
  } else {
    let json: Vec<String> = found
      .iter()
      .map(|p| if outputs { p.to_json() } else { p.data_json() })
      .collect();
    typed(StatusCode::OK, offer.header, format!("[{}]", json.join(",")))
  })
}

/// A batch body, `[<hash>, ...]` or `{"heights": [...], "hashes": [...]}`
/// (paired up to the shorter), answered with the payloads the backend has,
/// in the order asked, up to `limit`.
fn payloads_batch(b: &dyn Backend, text: &str, cid: ChainId, limit: usize) -> Result<Vec<PayloadWithOutputs>, Failure> {
  let invalid = || Failure::from(decode_failure("Error in $: Invalid payload batch body"));
  let json = Json::parse(text).ok_or_else(invalid)?;
  let hash = |h: &Json| h.as_str().and_then(PayloadHash::parse).ok_or_else(invalid);
  let wanted: Vec<(Option<u64>, PayloadHash)> = match &json {
    Json::Array(items) => items
      .iter()
      .map(|h| Ok((None, hash(h)?)))
      .collect::<Result<_, Failure>>()?,
    Json::Object(_) => {
      let field = |key: &str| {
        json.get(key).and_then(Json::as_array).ok_or_else(|| {
          Failure::from(decode_failure(format!(
            "Error in $: key {} not found",
            show::string(key)
          )))
        })
      };
      let heights = field("heights")?;
      let hashes = field("hashes")?;
      heights
        .iter()
        .zip(hashes)
        .map(|(h, p)| {
          let height = match h {
            Json::Number(n) => natural(n).map_err(|_| invalid())?,
            _ => return Err(invalid()),
          };
          Ok((Some(height), hash(p)?))
        })
        .collect::<Result<_, Failure>>()?
    },
    _ => return Err(invalid()),
  };
  let mut found = Vec::new();
  for (height, hash) in wanted.iter().take(limit) {
    if let Some(p) = backend(payload_at(b, cid, hash, *height))? {
      found.push(p);
    }
  }
  Ok(found)
}

/// The on-demand mining client's `/make-blocks`: `{"<chain>": n, ...}`
/// asks for `n` more blocks on a chain. Chains advance together here, so
/// the largest count is the number of rounds mined.
async fn make_blocks(node: &Service, text: &str) -> Response {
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
  if rounds > MAX_MAKE_BLOCKS {
    return refused(format!(
      "make-blocks rounds {rounds} exceeds maximum of {MAX_MAKE_BLOCKS}"
    ));
  }
  let backend = Arc::clone(&node.backend);
  let mined = tokio::task::spawn_blocking(move || backend.make_blocks(rounds))
    .await
    .ok()
    .flatten();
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

async fn send(node: &Service, cid: ChainId, text: &str) -> Answer {
  let batch = SubmitBatch::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let b = Arc::clone(&node.backend);
  let result = tokio::task::spawn_blocking(move || b.send(cid, &batch.cmds))
    .await
    .map_err(|_| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  node.blocks.notify_waiters();
  let request_keys = result?;
  Ok(RequestKeys { request_keys }.to_json())
}

async fn local(node: &Service, cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let preflight = parsed(q, "preflight", boolean)?.unwrap_or(false);
  let verify = parsed(q, "signatureVerification", boolean)?.unwrap_or(true);
  let rewind = parsed(q, "rewindDepth", natural)?.unwrap_or(0);
  let cmd = Command::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let options = LocalOptions {
    preflight,
    skip_signatures: !verify,
    rewind_depth: rewind,
  };
  let b = Arc::clone(&node.backend);
  let result = tokio::task::spawn_blocking(move || b.local(cid, &cmd, options))
    .await
    .map_err(|_| status(StatusCode::INTERNAL_SERVER_ERROR))?;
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
    LocalResult::Timeout => Ok("\"Transaction timed out\"".to_owned()),
  }
}

fn poll(b: &dyn Backend, cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let depth = parsed(q, "confirmationDepth", natural)?.unwrap_or(0);
  let req = PollRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  if req.request_keys.len() > MAX_POLL_KEYS {
    return Err(Failure::from(refused(format!(
      "Too many request keys in poll request: {} (maximum {MAX_POLL_KEYS})",
      req.request_keys.len()
    ))));
  }
  let mut found = BTreeMap::new();
  for k in &req.request_keys {
    if let Some(r) = backend(b.poll(cid, k, depth))? {
      found.insert(*k, r.to_json());
    }
  }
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
      match backend(node.backend.poll(cid, &req.listen, 0)) {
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
async fn spv(node: &Service, cid: ChainId, text: &str) -> Answer {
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
  let b = Arc::clone(&node.backend);
  let proof = tokio::task::spawn_blocking(move || b.spv(cid, &req_key, target))
    .await
    .map_err(|_| status(StatusCode::INTERNAL_SERVER_ERROR))?;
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

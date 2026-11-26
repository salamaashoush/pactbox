//! A Chainweb node's service API over an in-process network of chains:
//! each chain's Pact API (`/send`, `/local`, `/poll`, `/listen`) and SPV
//! proofs, the cut, headers, `/info` and `/health-check`, with Chainweb's
//! paths, bodies, status codes and error texts, so tooling written for a
//! node runs against it unchanged. Blocks are mined on demand, at an
//! interval, or when asked through the mining client's `/make-blocks`.
//!
//! The network lives on the server's one thread, as the single-chain
//! server's evaluator does; `/listen` waits for blocks without holding it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use kda_pact_api::{Command, ListenRequest, PollRequest, RequestKeys, SubmitBatch};
use kda_pact_crypto::{PactHash, decode_base64url};
use kda_pact_network::header::BlockHash;
use kda_pact_network::rest::{BRANCH_BOUNDS_LIMIT, HeaderEncoding, Heights, Next};
use kda_pact_network::{
  BlockTime, ChainGraph, ChainId, ChainwebVersion, ExecSettings, Fees, Genesis, LocalOptions, LocalResult, Miner,
  Mining, Network, NetworkConfig, ProofError,
};
use kda_pact_value::json::{Json, string};
use kda_pact_vm::NamespacePolicy;
use tokio::sync::Notify;

use crate::http::{INVALID_UTF8, logged, percent_decode, plain, poll_response, status, typed};
use crate::log::AccessLog;
use crate::media::{JSON, JSON_HEADER_OBJECT, JSON_UTF8, OCTET_STREAM, Offer, TEXT_UTF8, negotiate, readable};

/// When blocks are mined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningMode {
  /// A round for each `/send`, and whatever rounds a `/spv` proof needs.
  OnDemand,
  /// A round every so often.
  Interval(Duration),
  /// Only when `/make-blocks` asks.
  Manual,
}

/// What `pact server --chains` serves.
#[derive(Clone, Debug)]
pub struct NodeConfig {
  pub port: u16,
  pub graph: ChainGraph,
  pub network_id: String,
  /// Start every chain with the development genesis; without it there is
  /// no `coin` to pay gas with, so commands run without fees under the
  /// simple namespace policy.
  pub genesis: bool,
  pub mining: MiningMode,
  pub miner: Miner,
}

impl NodeConfig {
  /// The network the node runs: Chainweb's settings and limits, blocks
  /// created at the system clock's time.
  #[must_use]
  pub fn network(&self) -> NetworkConfig {
    let settings = if self.genesis {
      ExecSettings::chainweb()
    } else {
      ExecSettings {
        namespace_policy: NamespacePolicy::Simple,
        fees: Fees::None,
        ..ExecSettings::chainweb()
      }
    };
    NetworkConfig {
      version: ChainwebVersion {
        name: self.network_id.clone(),
        ..ChainwebVersion::development_with(self.graph.clone())
      },
      settings,
      genesis: if self.genesis {
        Genesis::development()
      } else {
        Genesis::default()
      },
      mining: match self.mining {
        MiningMode::OnDemand => Mining::PerCommand,
        MiningMode::Interval(_) | MiningMode::Manual => Mining::Manual,
      },
      block_time: BlockTime::WallClock,
      miner: self.miner.clone(),
      ..NetworkConfig::development()
    }
  }
}

thread_local! {
  static NETWORK: RefCell<Option<Network>> = const { RefCell::new(None) };
}

fn with_network<T>(f: impl FnOnce(&mut Network) -> T) -> Option<T> {
  NETWORK.with_borrow_mut(|n| n.as_mut().map(f))
}

/// Puts the network on the server thread.
pub(crate) fn install(network: Network) {
  NETWORK.set(Some(network));
}

#[derive(Clone)]
pub(crate) struct Node {
  pub(crate) log: Arc<AccessLog>,
  /// Woken whenever blocks are mined.
  pub(crate) blocks: Arc<Notify>,
  pub(crate) version: String,
  pub(crate) mining: MiningMode,
}

/// Mines a round every `period` on the server's runtime.
pub(crate) fn mine_every(period: Duration, blocks: Arc<Notify>) {
  tokio::spawn(async move {
    let mut ticks = tokio::time::interval(period);
    ticks.tick().await;
    loop {
      ticks.tick().await;
      with_network(Network::mine);
      blocks.notify_waiters();
    }
  });
}

/// How long a block may be old before a command arrives on demand: the
/// development network's block delay, so a command created now is never
/// too far in the future of its block's parent.
const STALE_HEAD: i64 = 30_000_000;
/// How long `/listen` waits, as Chainweb's handler does.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(180);

const API: [Offer; 2] = [JSON_UTF8, JSON];
const TEXT: &str = "text/plain;charset=utf-8";

pub(crate) async fn handle(
  State(node): State<Node>,
  ConnectInfo(peer): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let log = Arc::clone(&node.log);
  logged(&log, peer, req, |req| async move {
    let mut r = route(&node, req).await;
    let headers = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&(wall_seconds()).to_string()) {
      headers.insert("x-server-timestamp", v);
    }
    headers.insert(
      "x-chainweb-node-version",
      HeaderValue::from_static(env!("CARGO_PKG_VERSION")),
    );
    r
  })
  .await
}

fn wall_seconds() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| d.as_secs())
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PactApi {
  Send,
  Poll,
  Listen,
  Local,
}

fn endpoint(path: &str, version: &str) -> Option<Endpoint> {
  let path = path.strip_prefix('/').unwrap_or(path);
  let mut segments: Vec<String> = path
    .split('/')
    .map(|s| String::from_utf8_lossy(&percent_decode(s)).into_owned())
    .collect();
  if segments.last().is_some_and(String::is_empty) {
    segments.pop();
  }
  let s: Vec<&str> = segments.iter().map(String::as_str).collect();
  match s.as_slice() {
    ["info"] => Some(Endpoint::Info),
    ["health-check"] => Some(Endpoint::Health),
    ["make-blocks"] => Some(Endpoint::MakeBlocks),
    ["chainweb", "0.0", v, rest @ ..] if *v == version => match rest {
      ["cut"] => Some(Endpoint::Cut),
      ["chain", cid, rest @ ..] => {
        let cid = cid.parse::<u32>().ok().map(ChainId)?;
        with_network(|n| n.version().graph.contains(cid)).filter(|c| *c)?;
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
          _ => None,
        }
      },
      _ => None,
    },
    _ => None,
  }
}

/// The query's parameters, percent-decoded, first occurrence first.
fn query(req: &Request) -> Vec<(String, String)> {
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
fn parsed<T>(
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
fn natural(v: &str) -> Result<u64, String> {
  if !v.starts_with(|c: char| c.is_ascii_digit()) {
    return Err(format!("could not parse: `{v}' (input does not start with a digit)"));
  }
  v.parse::<u64>().map_err(|_| format!("could not parse: `{v}'"))
}

async fn route(node: &Node, req: Request) -> Response {
  let Some(ep) = endpoint(req.uri().path(), &node.version) else {
    return status(StatusCode::NOT_FOUND);
  };
  let method = req.method().clone();
  let get = method == Method::GET || method == Method::HEAD;
  let accept = req.headers().get(ACCEPT).map(|v| v.as_bytes().to_vec());
  let accept = accept.as_deref();
  let q = query(&req);
  match ep {
    Endpoint::Info if get => json_get(accept, info_json(node)),
    Endpoint::Health if get => match negotiate(accept, &[TEXT_UTF8]) {
      Some(o) => typed(StatusCode::OK, o.header, "Health check OK.\n"),
      None => status(StatusCode::NOT_ACCEPTABLE),
    },
    Endpoint::Cut if get => match parsed(&q, "maxheight", natural) {
      Err(r) => r.response(),
      Ok(max) => json_get(accept, with_network(|n| n.cut_json(max)).unwrap_or_default()),
    },
    Endpoint::Headers(cid) if get => headers(accept, &q, cid, &node.version),
    Endpoint::Header(cid, hash) if get => header(accept, cid, hash, &node.version),
    Endpoint::BadHeader(_) if get => plain(StatusCode::BAD_REQUEST, "invalid BlockHash"),
    Endpoint::Branch(cid) if method == Method::POST => {
      let offers = [JSON_UTF8, JSON, JSON_HEADER_OBJECT];
      let Some(offer) = negotiate(accept, &offers) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      match body(req, &API).await {
        Err(r) => r.response(),
        Ok(text) => branch(&text, &q, cid, offer, &node.version),
      }
    },
    Endpoint::MakeBlocks if method == Method::POST => match body(req, &API).await {
      Err(r) => r.response(),
      Ok(text) => make_blocks(node, &text),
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
      match answer {
        Ok(json) => typed(StatusCode::OK, offer.header, json),
        Err(r) => r.response(),
      }
    },
    Endpoint::Spv(cid) if method == Method::POST => {
      let Some(offer) = negotiate(accept, &API) else {
        return status(StatusCode::NOT_ACCEPTABLE);
      };
      match body(req, &API).await {
        Err(r) => r.response(),
        Ok(text) => match spv(node, cid, &text) {
          Ok(json) => typed(StatusCode::OK, offer.header, json),
          Err(r) => r.response(),
        },
      }
    },
    _ => status(StatusCode::METHOD_NOT_ALLOWED),
  }
}

fn json_get(accept: Option<&[u8]>, json: String) -> Response {
  match negotiate(accept, &API) {
    Some(o) => typed(StatusCode::OK, o.header, json),
    None => status(StatusCode::NOT_ACCEPTABLE),
  }
}

/// A request body servant would read: a readable `Content-Type` and UTF-8.
async fn body(req: Request, offers: &[Offer]) -> Result<String, Failure> {
  if !readable(req.headers().get(CONTENT_TYPE).map(HeaderValue::as_bytes), offers) {
    return Err(Failure::from(status(StatusCode::UNSUPPORTED_MEDIA_TYPE)));
  }
  let bytes = axum::body::to_bytes(req.into_body(), usize::MAX)
    .await
    .map_err(|_| Failure::from(status(StatusCode::BAD_REQUEST)))?;
  String::from_utf8(bytes.to_vec()).map_err(|_| Failure::from(plain(StatusCode::BAD_REQUEST, INVALID_UTF8)))
}

/// `setErrText`: a 400 with the text as plain UTF-8.
fn refused(text: impl Into<Body>) -> Response {
  typed(StatusCode::BAD_REQUEST, TEXT, text)
}

fn key_not_found(key: &BlockHash) -> Response {
  let mut out = String::from("{\"key\":");
  string(&mut out, &key.to_string());
  out.push_str(",\"reason\":\"key not found\"}");
  typed(StatusCode::NOT_FOUND, "application/json;charset=utf-8", out)
}

fn info_json(node: &Node) -> String {
  with_network(|n| {
    let graph = &n.version().graph;
    let ids: Vec<String> = graph.chains().map(|c| c.to_string()).collect();
    let adjacency = || {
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
    let mut out = String::from("{\"nodeVersion\":");
    string(&mut out, &node.version);
    out.push_str(",\"nodePackageVersion\":");
    string(&mut out, env!("CARGO_PKG_VERSION"));
    out.push_str(",\"nodeApiVersion\":\"0.0\",\"nodeChains\":[");
    for (i, id) in ids.iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      string(&mut out, id);
    }
    out.push_str("],\"nodeNumberOfChains\":");
    out.push_str(&ids.len().to_string());
    out.push_str(",\"nodeGraphHistory\":[[0,");
    out.push_str(&adjacency());
    out.push_str("]],\"nodeLatestBehaviorHeight\":1,\"nodeGenesisHeights\":[");
    for (i, id) in ids.iter().enumerate() {
      if i > 0 {
        out.push(',');
      }
      out.push('[');
      string(&mut out, id);
      out.push_str(",0]");
    }
    out.push_str("],\"nodeHistoricalChains\":[[0,");
    out.push_str(&adjacency());
    out.push_str("]],\"nodeBlockDelay\":30000000}");
    out
  })
  .unwrap_or_default()
}

fn headers(accept: Option<&[u8]>, q: &[(String, String)], cid: ChainId, version: &str) -> Response {
  let Some(offer) = negotiate(accept, &[JSON_UTF8, JSON, JSON_HEADER_OBJECT]) else {
    return status(StatusCode::NOT_ACCEPTABLE);
  };
  let (limit, next, heights) = match page_params(q) {
    Ok(p) => p,
    Err(r) => return r.response(),
  };
  let encoding = encoding_of(offer);
  with_network(|n| {
    let chain = n.chain(cid)?;
    Some(match chain.headers(limit, next, heights) {
      Some(page) => typed(StatusCode::OK, offer.header, page.to_json(encoding, version)),
      None => match next {
        Some(Next::Inclusive(h) | Next::Exclusive(h)) => key_not_found(&h),
        None => status(StatusCode::NOT_FOUND),
      },
    })
  })
  .flatten()
  .unwrap_or_else(|| status(StatusCode::NOT_FOUND))
}

fn encoding_of(offer: Offer) -> HeaderEncoding {
  if offer.header == JSON_HEADER_OBJECT.header {
    HeaderEncoding::Object
  } else {
    HeaderEncoding::Binary
  }
}

type PageParams = (Option<usize>, Option<Next>, Heights);

fn page_params(q: &[(String, String)]) -> Result<PageParams, Failure> {
  let limit = parsed(q, "limit", natural)?.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
  let next = parsed(q, "next", Next::parse)?;
  let heights = Heights {
    min: parsed(q, "minheight", natural)?,
    max: parsed(q, "maxheight", natural)?,
  };
  Ok((limit, next, heights))
}

fn header(accept: Option<&[u8]>, cid: ChainId, hash: BlockHash, version: &str) -> Response {
  let Some(offer) = negotiate(accept, &[JSON_UTF8, JSON, JSON_HEADER_OBJECT, OCTET_STREAM]) else {
    return status(StatusCode::NOT_ACCEPTABLE);
  };
  with_network(|n| {
    let block = n.chain(cid)?.block_by_hash(&hash)?;
    let h = &block.header;
    Some(if offer.header == OCTET_STREAM.header {
      typed(StatusCode::OK, offer.header, h.encode())
    } else if offer.header == JSON_HEADER_OBJECT.header {
      typed(StatusCode::OK, offer.header, h.to_object_json(version))
    } else {
      typed(StatusCode::OK, offer.header, h.to_json())
    })
  })
  .flatten()
  .unwrap_or_else(|| key_not_found(&hash))
}

/// aeson's error for a body that is not the expected object.
fn decode_failure(text: impl Into<Body>) -> Response {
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

fn branch(text: &str, q: &[(String, String)], cid: ChainId, offer: Offer, version: &str) -> Response {
  let (limit, next, heights) = match page_params(q) {
    Ok(p) => p,
    Err(r) => return r.response(),
  };
  let Some(j @ Json::Object(_)) = Json::parse(text) else {
    return decode_failure("Error in $: parsing BranchBounds failed, expected Object");
  };
  let (lower, upper) = match (hashes(j.get("lower"), "lower"), hashes(j.get("upper"), "upper")) {
    (Ok(l), Ok(u)) => (l, u),
    (Err(r), _) | (_, Err(r)) => return r.response(),
  };
  for (bound, side) in [(&upper, "upper"), (&lower, "lower")] {
    if bound.len() > BRANCH_BOUNDS_LIMIT {
      let mut out = String::new();
      string(
        &mut out,
        &format!("{side} branch bound limit exceeded. Only {BRANCH_BOUNDS_LIMIT} values are supported."),
      );
      return plain(StatusCode::BAD_REQUEST, out);
    }
  }
  with_network(|n| {
    let chain = n.chain(cid)?;
    Some(match chain.branch(limit, next, heights, &lower, &upper) {
      Ok(page) => typed(StatusCode::OK, offer.header, page.to_json(encoding_of(offer), version)),
      Err(h) => key_not_found(&h),
    })
  })
  .flatten()
  .unwrap_or_else(|| status(StatusCode::NOT_FOUND))
}

/// The on-demand mining client's `/make-blocks`: `{"<chain>": n, ...}`
/// asks for `n` more blocks on a chain. Chains advance together here, so
/// the largest count is the number of rounds mined.
fn make_blocks(node: &Node, text: &str) -> Response {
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
  with_network(|n| {
    for _ in 0..rounds {
      n.mine();
    }
  });
  node.blocks.notify_waiters();
  status(StatusCode::OK)
}

/// An error response, boxed: a `Response` is large to return by value.
struct Failure(Box<Response>);

impl From<Response> for Failure {
  fn from(r: Response) -> Self {
    Self(Box::new(r))
  }
}

impl Failure {
  fn response(self) -> Response {
    *self.0
  }
}

type Answer = Result<String, Failure>;

fn send(node: &Node, cid: ChainId, text: &str) -> Answer {
  let batch = SubmitBatch::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let result = with_network(|n| {
    if node.mining == MiningMode::OnDemand {
      n.refresh(STALE_HEAD);
    }
    n.submit_batch(cid, &batch.cmds)
  })
  .ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  node.blocks.notify_waiters();
  match result {
    Ok(request_keys) => Ok(RequestKeys { request_keys }.to_json()),
    Err(e) => Err(Failure::from(refused(e.to_string()))),
  }
}

fn local(cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let preflight = parsed(q, "preflight", boolean)?.unwrap_or(false);
  let verify = parsed(q, "signatureVerification", boolean)?.unwrap_or(true);
  let rewind = parsed(q, "rewindDepth", natural)?.unwrap_or(0);
  let cmd = Command::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  if rewind > 0 {
    return Err(Failure::from(refused(
      "Execution failed: rewindDepth is not supported: the chains keep no state of earlier blocks",
    )));
  }
  let options = LocalOptions {
    preflight,
    skip_signatures: !verify,
  };
  let result =
    with_network(|n| n.local(cid, &cmd, options)).ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  match result {
    Ok(LocalResult::Legacy(r)) => Ok(r.to_json()),
    Ok(LocalResult::Preflight(r)) => Ok(format!(
      "{{\"preflightResult\":{},\"preflightWarnings\":[]}}",
      r.to_json()
    )),
    Ok(LocalResult::MetadataFailure(errors)) => {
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
    Err(e) => Err(Failure::from(refused(e.to_string()))),
  }
}

fn poll(cid: ChainId, text: &str, q: &[(String, String)]) -> Answer {
  let depth = parsed(q, "confirmationDepth", natural)?.unwrap_or(0);
  let req = PollRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let found = with_network(|n| {
    req
      .request_keys
      .iter()
      .filter_map(|k| n.poll_confirmed(cid, k, depth).map(|r| (*k, r.to_json())))
      .collect::<BTreeMap<PactHash, String>>()
  })
  .unwrap_or_default();
  Ok(poll_response(found))
}

/// Waits for the command's result, block by block, as Chainweb's
/// `/listen` does, for up to three minutes.
async fn listen(node: &Node, cid: ChainId, text: &str) -> Answer {
  let req = ListenRequest::from_json(text).map_err(|e| decode_failure(e.to_string()))?;
  let wait = async {
    loop {
      let mined = node.blocks.notified();
      let mut mined = std::pin::pin!(mined);
      mined.as_mut().enable();
      if let Some(r) = with_network(|n| n.poll(cid, &req.listen)).flatten() {
        return r;
      }
      mined.await;
    }
  };
  match tokio::time::timeout(LISTEN_TIMEOUT, wait).await {
    Ok(r) => Ok(r.to_json()),
    Err(_) => Err(Failure::from(status(StatusCode::GATEWAY_TIMEOUT))),
  }
}

/// `/spv`: `{"requestKey": <key>, "targetChainId": "<chain>"}`, answered
/// with the proof's base64url text as a JSON string. On demand, the
/// rounds the target chain needs are mined first.
fn spv(node: &Node, cid: ChainId, text: &str) -> Answer {
  let j = Json::parse(text).ok_or_else(|| decode_failure("Error in $: Failed reading: not a valid json value"))?;
  if !matches!(j, Json::Object(_)) {
    return Err(Failure::from(decode_failure(
      "Error in $: parsing SpvRequest failed, expected Object",
    )));
  }
  let key = j
    .get("requestKey")
    .ok_or_else(|| decode_failure("Error in $: key \"requestKey\" not found"))?
    .as_str()
    .ok_or_else(|| decode_failure("Error in $.requestKey: expected Text"))?
    .to_owned();
  let target = j
    .get("targetChainId")
    .ok_or_else(|| decode_failure("Error in $: key \"targetChainId\" not found"))?
    .as_str()
    .ok_or_else(|| decode_failure("Error in $.targetChainId: expected Text"))?
    .to_owned();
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
  let proof = with_network(|n| {
    if node.mining == MiningMode::OnDemand {
      n.mine_spv_proof(cid, &req_key, target)
    } else {
      n.spv_proof(cid, &req_key, target)
    }
  })
  .ok_or_else(|| status(StatusCode::INTERNAL_SERVER_ERROR))?;
  node.blocks.notify_waiters();
  match proof {
    Ok(p) => {
      let mut out = String::new();
      string(&mut out, &p.to_base64());
      Ok(out)
    },
    Err(e @ ProofError::UnknownChain(_)) => Err(Failure::from(refused(format!(
      "Internal error: SPV verification failed: {e}"
    )))),
    Err(e) => Err(Failure::from(refused(e.to_string()))),
  }
}

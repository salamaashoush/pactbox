//! Chainweb's P2P API (`Chainweb.RestAPI.someChainwebServer`), served over
//! TLS with the node's own certificate: the cut (`GET` and `PUT`), each P2P
//! network's peers (`cut/peer`, `chain/<id>/mempool/peer`), each chain's
//! headers and payloads within the P2P API's limits (pages of 20 headers,
//! 4 branch bounds, no payload batches), and each chain's mempool
//! (`insert`, `member`, `lookup`, `getPending`), and the node's
//! configuration (`GET /config`) for a backend that has one.
//!
//! What a request goes through is what Chainweb's middlewares do, outermost
//! first: the throttles ([`Throttles`]), the 2 MB request size limit, then
//! the routes, whose answers carry the server's clock, the client's address
//! as the server sees it and the node's version. There is no CORS policy
//! and no access log.
//!
//! The headers, payloads and mempools come from the [`Backend`] installed
//! on the serving thread, as for the service API, whose handlers these
//! routes share. The peers are the node's peer database. A cut a peer puts
//! is handed to the node through [`P2p::offered`]; a peer that announces
//! itself is checked through [`P2p::probe`] before it joins the database.

use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::{ACCEPT, CONTENT_LENGTH};
use axum::http::{HeaderValue, Method, StatusCode};
use axum::response::Response;
use axum::serve::{Listener, ListenerExt};
use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_mempool::{
  HighwaterMark, Transaction, lookups_json, members_json, parse_hashes, parse_transactions,
};
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_sync::{CutHashes, NetworkId, PeerCursor, PeerInfo, Peers, peer_page_json};
use pactbox_chainweb_version::{ChainId, ProviderKind};
use pactbox_crypto::PactHash;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

use crate::backend::{Backend, Internal};
use crate::headers::{P2P_HEADERS, cut_json};
use crate::http::{natural, query};
use crate::http::{plain, stamp, status, typed};
use crate::media::JSON_UTF8;
use crate::providers;
use crate::routes::{
  API, Failure, Items, TEXT, backend, body_within, branch_request, decode_failure, header, headers, json_get, parsed,
  payload, payload_batch, refused, segments,
};
use crate::throttle::{Throttles, too_many_requests};

/// The Chainweb release whose P2P protocol this node speaks, which its
/// answers name as the node's version: peers refuse to add a node older
/// than 3.0.
pub const PROTOCOL_VERSION: &str = "3.2.1";

/// `p2pRequestSizeLimit`.
const REQUEST_SIZE_LIMIT: usize = 2 * 1024 * 1024;

/// How long a client has to finish its TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum concurrent in-flight TLS handshakes to bound tasks and sockets
/// under connection floods.
const MAX_CONCURRENT_HANDSHAKES: usize = 256;
/// Maximum concurrent outbound peer probes triggered by `PUT <network>/peer`.
const MAX_CONCURRENT_PROBES: usize = 32;
/// How long a `PUT <network>/peer` request waits for a probe slot before
/// shedding load with 503.
const PROBE_QUEUE_TIMEOUT: Duration = Duration::from_secs(5);

/// Checks that a peer not known yet answers as a Chainweb node.
pub type Probe = Arc<dyn Fn(&PeerInfo, NetworkId) -> Result<(), String> + Send + Sync>;

/// What the P2P routes need besides the backend.
pub struct P2p {
  pub backend: Arc<dyn Backend>,
  pub peers: Peers,
  /// Where cuts peers put go.
  pub offered: Sender<CutHashes>,
  pub probe: Probe,
  pub throttles: Throttles,
}

struct P2pState {
  p2p: P2p,
  probe_limit: Arc<Semaphore>,
}

/// The P2P API over `p2p.backend`.
pub fn p2p_router(p2p: P2p) -> Router {
  let state = Arc::new(P2pState {
    p2p,
    probe_limit: Arc::new(Semaphore::new(MAX_CONCURRENT_PROBES)),
  });
  Router::new().fallback(handle).with_state(state)
}

/// Serves `router` over TLS on `listener`. Handshakes run beside the
/// accept loop, so a slow client holds up no other.
///
/// # Errors
///
/// The listener failing to register with the runtime.
pub async fn serve_tls(
  listener: std::net::TcpListener,
  tls: Arc<rustls::ServerConfig>,
  router: Router,
) -> io::Result<()> {
  listener.set_nonblocking(true)?;
  let listener = TcpListener::from_std(listener)?;
  let local = listener.local_addr()?;
  let (ready, accepted) = mpsc::channel(64);
  tokio::spawn(accept(listener, TlsAcceptor::from(tls), ready));
  let tls = TlsListener { accepted, local };
  // `tap_io` makes the client's address the connection's information,
  // as for a plain TCP listener.
  axum::serve(
    tls.tap_io(|_| {}),
    router.into_make_service_with_connect_info::<SocketAddr>(),
  )
  .await
}

async fn accept(listener: TcpListener, acceptor: TlsAcceptor, ready: mpsc::Sender<(TlsStream<TcpStream>, SocketAddr)>) {
  let handshakes = Arc::new(Semaphore::new(MAX_CONCURRENT_HANDSHAKES));
  loop {
    let Ok((tcp, client)) = listener.accept().await else {
      tokio::time::sleep(Duration::from_millis(50)).await;
      continue;
    };
    let Ok(permit) = Arc::clone(&handshakes).try_acquire_owned() else {
      drop(tcp);
      continue;
    };
    let (acceptor, ready) = (acceptor.clone(), ready.clone());
    tokio::spawn(async move {
      let _permit = permit;
      if let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
        let _ = ready.send((tls, client)).await;
      }
    });
  }
}

struct TlsListener {
  accepted: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
  local: SocketAddr,
}

impl Listener for TlsListener {
  type Io = TlsStream<TcpStream>;
  type Addr = SocketAddr;

  async fn accept(&mut self) -> (Self::Io, Self::Addr) {
    match self.accepted.recv().await {
      Some(connection) => connection,
      None => std::future::pending().await,
    }
  }

  fn local_addr(&self) -> io::Result<SocketAddr> {
    Ok(self.local)
  }
}

async fn handle(
  State(state): State<Arc<P2pState>>,
  ConnectInfo(client): ConnectInfo<SocketAddr>,
  req: Request,
) -> Response {
  let p2p = &state.p2p;
  let segments = segments(req.uri().path());
  if !p2p
    .throttles
    .allow(client.ip(), req.method(), &segments, Instant::now())
  {
    return too_many_requests();
  }
  let declared = req
    .headers()
    .get(CONTENT_LENGTH)
    .and_then(|v| v.to_str().ok())
    .and_then(|v| v.parse::<usize>().ok());
  if declared.is_some_and(|n| n > REQUEST_SIZE_LIMIT) {
    return too_large();
  }
  let mut r = route(&state, segments, req).await.unwrap_or_else(Failure::response);
  stamp(&mut r, PROTOCOL_VERSION);
  if let Ok(v) = HeaderValue::from_str(&client.to_string()) {
    r.headers_mut().insert("x-peer-addr", v);
  }
  r
}

/// wai-extra's `requestSizeLimitMiddleware` refusal.
fn too_large() -> Response {
  typed(
    StatusCode::PAYLOAD_TOO_LARGE,
    "text/plain",
    "Request body too large to be processed.",
  )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Endpoint {
  Config,
  Cut,
  Peer(NetworkId),
  Headers(ChainId),
  Header(ChainId, BlockHash),
  BadHeader(ChainId),
  Branch(ChainId),
  Payload(ChainId, PayloadHash),
  Outputs(ChainId, PayloadHash),
  BadPayload(ChainId),
  PayloadBatch(ChainId),
  OutputsBatch(ChainId),
  Insert(ChainId),
  Member(ChainId),
  Lookup(ChainId),
  Pending(ChainId),
  ProviderPayload(ChainId, u64, PayloadHash),
  ProviderBatch(ChainId),
}

fn endpoint(b: &dyn Backend, s: &[&str]) -> Option<Endpoint> {
  let version = b.version();
  let (name, graph) = (&version.name, &version.graph);
  if s == ["config"] {
    return (!version.is_revolution()).then_some(Endpoint::Config);
  }
  let ["chainweb", "0.0", v, rest @ ..] = s else {
    return None;
  };
  if *v != name {
    return None;
  }
  match rest {
    ["cut"] => Some(Endpoint::Cut),
    ["cut", "peer"] => Some(Endpoint::Peer(NetworkId::Cut)),
    ["chain", cid, rest @ ..] => {
      let cid = cid.parse::<u32>().ok().map(ChainId).filter(|c| graph.contains(*c))?;
      let payload_hash = |hash: &str, f: fn(ChainId, PayloadHash) -> Endpoint| {
        PayloadHash::parse(hash).map_or(Endpoint::BadPayload(cid), |h| f(cid, h))
      };
      if version.is_revolution() {
        return revolution_endpoint(b, cid, rest);
      }
      match rest {
        ["header"] => Some(Endpoint::Headers(cid)),
        ["header", "branch"] => Some(Endpoint::Branch(cid)),
        ["header", hash] => Some(BlockHash::parse(hash).map_or(Endpoint::BadHeader(cid), |h| Endpoint::Header(cid, h))),
        ["payload", "batch"] => Some(Endpoint::PayloadBatch(cid)),
        ["payload", "outputs", "batch"] => Some(Endpoint::OutputsBatch(cid)),
        ["payload", hash] => Some(payload_hash(hash, Endpoint::Payload)),
        ["payload", hash, "outputs"] => Some(payload_hash(hash, Endpoint::Outputs)),
        ["mempool", "peer"] => Some(Endpoint::Peer(NetworkId::Mempool(cid))),
        ["mempool", "insert"] => Some(Endpoint::Insert(cid)),
        ["mempool", "member"] => Some(Endpoint::Member(cid)),
        ["mempool", "lookup"] => Some(Endpoint::Lookup(cid)),
        ["mempool", "getPending"] => Some(Endpoint::Pending(cid)),
        _ => None,
      }
    },
    _ => None,
  }
}

/// A chain's P2P routes on a network only the Chainweb Revolution branch
/// defines, which has no mempool P2P: headers on every chain, and where a
/// provider runs, the chain's payload network's peers and its provider's
/// payload routes, Pact's own besides for Pact.
fn revolution_endpoint(b: &dyn Backend, cid: ChainId, rest: &[&str]) -> Option<Endpoint> {
  let provider = b.provider(cid);
  let pact = provider == Some(ProviderKind::Pact);
  let other = provider.is_some() && !pact;
  match rest {
    ["header"] => Some(Endpoint::Headers(cid)),
    ["header", "branch"] => Some(Endpoint::Branch(cid)),
    ["header", hash] => Some(BlockHash::parse(hash).map_or(Endpoint::BadHeader(cid), |h| Endpoint::Header(cid, h))),
    ["peer"] if provider.is_some() => Some(Endpoint::Peer(NetworkId::Chain(cid))),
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

async fn route(state: &P2pState, segments: Vec<String>, req: Request) -> Result<Response, Failure> {
  let p2p = &state.p2p;
  let b = &*p2p.backend;
  let s: Vec<&str> = segments.iter().map(String::as_str).collect();
  let Some(ep) = endpoint(b, &s) else {
    return Ok(status(StatusCode::NOT_FOUND));
  };
  let method = req.method().clone();
  let get = method == Method::GET || method == Method::HEAD;
  let accept = req.headers().get(ACCEPT).map(|v| v.as_bytes().to_vec());
  let accept = accept.as_deref();
  let q = query(&req);
  match ep {
    Endpoint::Config if get => match b.config() {
      Some(config) => Ok(json_get(accept, config)),
      None => Ok(status(StatusCode::NOT_FOUND)),
    },
    Endpoint::Cut if get => parsed(&q, "maxheight", natural)
      .and_then(|max| backend(cut_json(b, max)))
      .map(|cut| json_get(accept, cut)),
    Endpoint::Cut if method == Method::PUT => {
      let text = body_within(req, &API, REQUEST_SIZE_LIMIT).await?;
      Ok(put_cut(p2p, &text))
    },
    Endpoint::Peer(network) if get => {
      let limit = parsed(&q, "limit", natural)?.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
      let next = parsed(&q, "next", PeerCursor::parse)?;
      let (items, next) = p2p.peers.lock().page(network, limit, next);
      Ok(json_get(accept, peer_page_json(&items, next)))
    },
    Endpoint::Peer(network) if method == Method::PUT => {
      let text = body_within(req, &API, REQUEST_SIZE_LIMIT).await?;
      Ok(put_peer(state, network, &text).await)
    },
    Endpoint::Headers(cid) if get => headers(b, accept, &q, cid, P2P_HEADERS, Items::Headers),
    Endpoint::Header(cid, hash) if get => header(b, accept, cid, hash, P2P_HEADERS),
    Endpoint::BadHeader(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockHash")),
    Endpoint::Branch(cid) if method == Method::POST => {
      let body = body_within(req, &API, REQUEST_SIZE_LIMIT);
      branch_request(b, accept, &q, cid, P2P_HEADERS, Items::Headers, body).await
    },
    Endpoint::Payload(cid, hash) if get => payload(b, accept, &q, cid, hash, false),
    Endpoint::Outputs(cid, hash) if get => payload(b, accept, &q, cid, hash, true),
    Endpoint::BadPayload(_) if get => Ok(plain(StatusCode::BAD_REQUEST, "invalid BlockPayloadHash")),
    Endpoint::PayloadBatch(cid) if method == Method::POST => payload_batch(b, req, accept, cid, false, 0).await,
    Endpoint::OutputsBatch(cid) if method == Method::POST => payload_batch(b, req, accept, cid, true, 0).await,
    Endpoint::ProviderPayload(cid, height, hash) if get => providers::payload(b, accept, cid, height, hash),
    Endpoint::ProviderBatch(cid) if method == Method::POST => providers::batch(b, req, accept, cid).await,
    Endpoint::Insert(cid) if method == Method::PUT => {
      let text = body_within(req, &API, REQUEST_SIZE_LIMIT).await?;
      insert(p2p, cid, &text).await
    },
    Endpoint::Member(cid) if method == Method::POST => {
      let hashes = hashes_body(req).await?;
      Ok(mempool(b.mempool_member(cid, &hashes).map(|m| members_json(&m))))
    },
    Endpoint::Lookup(cid) if method == Method::POST => {
      let hashes = hashes_body(req).await?;
      Ok(mempool(b.mempool_lookup(cid, &hashes).map(|r| lookups_json(&r))))
    },
    Endpoint::Pending(cid) if method == Method::POST => {
      let nonce = parsed(&q, "nonce", integer)?;
      let since = parsed(&q, "since", integer)?;
      let mark = nonce.zip(since).map(|(nonce, tx_id)| HighwaterMark { nonce, tx_id });
      Ok(mempool(b.mempool_pending(cid, mark).map(|p| p.to_json())))
    },
    _ => Ok(status(StatusCode::METHOD_NOT_ALLOWED)),
  }
}

/// http-api-data's signed integers.
fn integer(v: &str) -> Result<i64, String> {
  v.parse().map_err(|_| format!("could not parse: `{v}'"))
}

/// `PUT cut`: a cut from a peer the node knows, handed to the node.
fn put_cut(p2p: &P2p, text: &str) -> Response {
  let Some(cut) = CutHashes::parse(text) else {
    return decode_failure("Error in $: parsing CutHashes failed");
  };
  let Some(origin) = &cut.origin else {
    return typed(StatusCode::BAD_REQUEST, TEXT, "Cut is missing an origin entry");
  };
  if p2p.peers.lock().get(&origin.address).is_none() {
    return typed(StatusCode::UNAUTHORIZED, TEXT, "Unknown peer");
  }
  // A node that has stopped following takes no cuts; the peer need not
  // know.
  let _ = p2p.offered.send(cut);
  status(StatusCode::NO_CONTENT)
}

/// `PUT <network>/peer`: a peer joins the database on `network` once it is
/// known, or answers as a node from an address peers may use
/// (`guardPeerDb`).
async fn put_peer(state: &P2pState, network: NetworkId, text: &str) -> Response {
  let p2p = &state.p2p;
  let Some(info) = PeerInfo::parse_json(text) else {
    return decode_failure("Error in $: parsing PeerInfo failed");
  };
  let invalid = |why: String| refused(format!("Invalid hostaddress: {why}"));
  let (me, known) = {
    let db = p2p.peers.lock();
    (
      db.local().is_some_and(|l| l.address == info.address),
      db.get(&info.address).is_some(),
    )
  };
  if me {
    return invalid("IsLocalPeerAddress".to_owned());
  }
  if !known {
    let validates = p2p.backend.version().peer_validation;
    if validates && info.address.is_reserved() {
      return invalid("IsReservedHostAddress".to_owned());
    }
    let Ok(Ok(_permit)) =
      tokio::time::timeout(PROBE_QUEUE_TIMEOUT, Arc::clone(&state.probe_limit).acquire_owned()).await
    else {
      return plain(StatusCode::SERVICE_UNAVAILABLE, "too many concurrent peer probes");
    };
    let probe = Arc::clone(&p2p.probe);
    let candidate = info.clone();
    let checked = tokio::task::spawn_blocking(move || probe(&candidate, network)).await;
    match checked {
      Ok(Ok(())) => {},
      Ok(Err(e)) => return invalid(format!("IsNotReachable {e:?}")),
      Err(_) => return status(StatusCode::INTERNAL_SERVER_ERROR),
    }
  }
  p2p.peers.lock().insert(network, info, now());
  status(StatusCode::NO_CONTENT)
}

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

async fn hashes_body(req: Request) -> Result<Vec<PactHash>, Failure> {
  let text = body_within(req, &API, REQUEST_SIZE_LIMIT).await?;
  parse_hashes(&text).ok_or_else(|| Failure::from(decode_failure("Error in $: parsing [TransactionHash] failed")))
}

/// `insert`: each transaction decoded as the mempool's codec does, then
/// handed to the chain's mempool and its checks.
async fn insert(p2p: &P2p, cid: ChainId, text: &str) -> Result<Response, Failure> {
  let encoded =
    parse_transactions(text).ok_or_else(|| Failure::from(decode_failure("Error in $: parsing [Text] failed")))?;
  let schemes = pactbox_chainweb_pact::sig_schemes(p2p.backend.version(), cid);
  let txs = encoded
    .iter()
    .map(|t| Transaction::decode(t.as_bytes(), schemes))
    .collect::<Result<Vec<_>, _>>()
    .map_err(|e| Failure::from(refused(format!("DecodeException {e:?}"))))?;
  let b = Arc::clone(&p2p.backend);
  let res = tokio::task::spawn_blocking(move || b.mempool_insert(cid, txs).map(|()| String::new()))
    .await
    .map_err(|_| Failure::from(status(StatusCode::INTERNAL_SERVER_ERROR)))?;
  Ok(mempool(res))
}

/// A mempool answer, or Chainweb's `handleErrs`: a 400 with the failure's
/// text.
fn mempool(result: Result<String, Internal>) -> Response {
  match result {
    Ok(json) => typed(StatusCode::OK, JSON_UTF8.header, json),
    Err(e) => refused(e.0),
  }
}

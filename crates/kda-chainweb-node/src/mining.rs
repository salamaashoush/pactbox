//! Mining coordination, as chainweb-node's (`Chainweb.Miner.Coordinator`,
//! `Chainweb.Miner.RestAPI.Server`, `Chainweb.Chainweb.MinerResources`):
//! the service API's `mining/work`, `mining/solved` and `mining/updates`.
//!
//! For each chain the node keeps a block primed on the chain's executed
//! head, built for the configured miner from the mempool by the Pact
//! service; it is built again whenever the head moves and refilled with
//! what the mempool gained every refresh period. `mining/work` picks at
//! random a chain whose primed block sits on the cut's header there and
//! whose next block the cut lets through (`Cut::extension`), and answers
//! with the new header's work, its creation time the node's clock and its
//! nonce zero. The payload is kept under its hash until the miner returns
//! the header solved: `mining/solved` checks its proof of work, extends
//! the cut with it, then validates it as any header, stores it with its
//! payload and runs it, which moves the chain's head. `mining/updates`
//! streams an event whenever a chain's primed block changes, so a miner
//! drops work that went stale.
//!
//! With in-node mining (chainweb-node's `nodeMining`, for testing
//! networks) the node mines for a miner of its own through the same work
//! and solved paths, when the mining schedule (`MiningSchedule`) wants a
//! block: the transactions its mempools take in and the cuts it moves to
//! drive it. Without proof of work the work goes back as it is; with it,
//! the mining client's CPU worker solves it, off the node's thread.
//!
//! Everything else here runs on the node's thread, as the node does: the
//! routes and the update streams reach the coordinator there,
//! synchronously.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::net::SocketAddr;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::any;
use http_body::Frame;
use kda_chainweb_genesis::genesis_payload;
use kda_chainweb_header::{
  BlockHash, BlockHeader, Cut, Extension, Headers, Versions, WorkHeader, child_fields, decode_chain, genesis_header,
  validate,
};
use kda_chainweb_miner::log::{Level, Logger};
use kda_chainweb_miner::worker::{Cpu, Job, Stop, Worker};
use kda_chainweb_pact::{Miner, MiningPolicy, MiningSchedule, MiningStep};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_rest::AccessLog;
use kda_chainweb_rest::http::{logged, plain, typed};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::Command;
use kda_pact_value::json::Json;
use tokio::sync::{Notify, futures::OwnedNotified};
use tokio::time::Sleep;

use crate::node::Node;

/// How mining coordination runs: chainweb-node's `CoordinationConfig`
/// with its defaults.
#[derive(Clone, Debug)]
pub struct MiningConfig {
  /// The miners whose blocks the node primes, and the only ones whose
  /// work requests it answers.
  pub miners: Vec<Miner>,
  /// Work handed out and not solved, beyond which requests are refused.
  pub request_limit: usize,
  /// Update streams open at once.
  pub update_stream_limit: usize,
  /// How long an update stream stays open, give or take a tenth.
  pub update_stream_timeout: Duration,
  /// How often primed blocks take in what the mempool gained.
  pub payload_refresh: Duration,
  /// Hold back the vote for the next fork number: new headers target the
  /// version's fork number less one (`targetForkOverride`).
  pub target_fork_override: bool,
  /// Where cuts the node extended with a block it mined go, for whatever
  /// follows the network to take them in.
  pub mined: Option<mpsc::Sender<Cut>>,
  /// The in-node miner, whose miner is one of `miners`.
  pub in_node: Option<InNode>,
}

/// In-node mining: blocks for `miner` when `policy` schedules them.
#[derive(Clone, Debug)]
pub struct InNode {
  pub miner: Miner,
  pub policy: MiningPolicy,
}

impl MiningConfig {
  #[must_use]
  pub fn new(miner: Miner) -> Self {
    Self {
      miners: vec![miner],
      request_limit: 1200,
      update_stream_limit: 2000,
      update_stream_timeout: Duration::from_secs(240),
      payload_refresh: Duration::from_secs(15),
      target_fork_override: false,
      mined: None,
      in_node: None,
    }
  }
}

/// Work handed out is forgotten after this long.
const WORK_MAX_AGE: Duration = Duration::from_secs(300);
/// The largest request body read.
const BODY_LIMIT: usize = 1 << 20;

/// A chain's primed block.
enum Primed {
  Ready(Box<Ready>),
  /// A block on this parent has been mined: nothing more to mine on it.
  AlreadyMined(BlockHash),
  /// None yet on the chain's current head.
  Stale,
}

struct Ready {
  parent: BlockHeader,
  commands: Vec<Command>,
  payload: PayloadWithOutputs,
}

/// What an update stream compares: a primed block, by its parent and how
/// many transactions it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Seen {
  Ready { parent: BlockHash, transactions: usize },
  AlreadyMined,
  Stale,
}

impl Primed {
  fn seen(&self) -> Seen {
    match self {
      Self::Ready(r) => Seen::Ready {
        parent: r.parent.hash(),
        transactions: r.commands.len(),
      },
      Self::AlreadyMined(_) => Seen::AlreadyMined,
      Self::Stale => Seen::Stale,
    }
  }
}

/// The in-node miner's schedule, on a clock from when it started.
struct Producer {
  miner: Miner,
  schedule: MiningSchedule,
  started: Instant,
  wake: Arc<Notify>,
}

impl Producer {
  fn now(&self) -> Duration {
    self.started.elapsed()
  }
}

struct Coordinator {
  node: Rc<RefCell<Node>>,
  config: MiningConfig,
  version: ChainwebVersion,
  versions: Versions,
  genesis: BTreeMap<ChainId, BlockHeader>,
  /// The executed cut work is made on.
  cut: Option<Cut>,
  /// Each miner's block on each chain, by the miner's place among the
  /// configured ones.
  primed: BTreeMap<(usize, ChainId), Primed>,
  /// Work handed out, by its payload hash, with its miner and when.
  issued: BTreeMap<PayloadHash, (usize, PayloadWithOutputs, Instant)>,
  /// Woken whenever a primed block changes.
  changed: Arc<Notify>,
  /// Woken whenever blocks are added, for `/listen`.
  blocks: Arc<Notify>,
  streams: Arc<AtomicUsize>,
  random: RandomState,
  draws: u64,
  producer: Option<Producer>,
}

thread_local! {
  static COORDINATOR: RefCell<Option<Coordinator>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Coordinator) -> T) -> Option<T> {
  COORDINATOR.with_borrow_mut(|c| c.as_mut().map(f))
}

/// Starts coordinating on this thread, the node's: primes a block on every
/// chain.
pub(crate) fn install(node: Rc<RefCell<Node>>, mut config: MiningConfig, blocks: Arc<Notify>) {
  let version = node.borrow().version().clone();
  let producer = config.in_node.clone().map(|n| {
    if !config.miners.contains(&n.miner) {
      config.miners.push(n.miner.clone());
    }
    let mut schedule = MiningSchedule::new(n.policy, version.graph.chains().collect(), Duration::ZERO);
    schedule.start();
    Producer {
      miner: n.miner,
      schedule,
      started: Instant::now(),
      wake: Arc::new(Notify::new()),
    }
  });
  let streams = Arc::new(AtomicUsize::new(config.update_stream_limit));
  let genesis = version
    .graph
    .chains()
    .filter_map(|c| {
      let payload = genesis_payload(&version, c)?.ok()?;
      Some((c, genesis_header(&version, c, payload.payload.hash)?))
    })
    .collect();
  let coordinator = Coordinator {
    node,
    config,
    versions: Versions::new(vec![version.clone()]),
    genesis,
    version,
    cut: None,
    primed: BTreeMap::new(),
    issued: BTreeMap::new(),
    changed: Arc::new(Notify::new()),
    blocks,
    streams,
    random: RandomState::new(),
    draws: 0,
    producer,
  };
  COORDINATOR.set(Some(coordinator));
  refresh();
}

/// Primes the chains whose heads moved since they were last primed; the
/// node calls this after every cut it runs.
pub(crate) fn refresh() {
  with(Coordinator::refresh);
}

/// Tells the in-node miner's schedule that `chain`'s mempool took in
/// transactions.
pub(crate) fn inserted(chain: ChainId) {
  with(|c| {
    if let Some(p) = &mut c.producer {
      let now = p.now();
      p.schedule.inserted(chain, now);
      p.wake.notify_one();
    }
  });
}

/// The in-node miner: produces the blocks its schedule wants, for as long
/// as the node serves.
pub(crate) async fn produce() {
  let Some((wake, pow)) = with(|c| {
    let pow = !c.version.cheats.disable_pow;
    c.producer.as_ref().map(|p| (Arc::clone(&p.wake), pow))
  })
  .flatten() else {
    return;
  };
  let cpu = pow.then(|| {
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    Arc::new(Cpu::new(Logger::new(Level::Warn).tagged("in-node miner"), threads))
  });
  loop {
    let Some((step, now)) = with(|c| {
      c.producer.as_mut().map(|p| {
        let now = p.now();
        (p.schedule.step(now), now)
      })
    })
    .flatten() else {
      return;
    };
    match step {
      MiningStep::Produce(chains) => {
        for chain in chains {
          produce_on(chain, cpu.as_ref()).await;
        }
      },
      MiningStep::Wait(at) => {
        let _ = tokio::time::timeout(at.saturating_sub(now), wake.notified()).await;
      },
      MiningStep::Rest => wake.notified().await,
    }
  }
}

/// A block on `chain` from the in-node miner. Until the cut lets it
/// through, the lowest chains it can extend get blocks first, which
/// brings `chain`'s neighbours up to it; that is at most a block on every
/// chain.
async fn produce_on(chain: ChainId, cpu: Option<&Arc<Cpu>>) {
  let Some(start) = with(|c| c.height(chain)).flatten() else {
    return;
  };
  let chains = with(|c| c.version.graph.order()).unwrap_or(0);
  for _ in 0..=chains {
    let Some(next) = with(|c| c.towards(chain)).flatten() else {
      return;
    };
    if !mine_once(next, cpu).await {
      return;
    }
    if with(|c| c.height(chain)).flatten().is_none_or(|h| h > start) {
      return;
    }
  }
}

/// One block from the in-node miner on `chain`, which the cut lets
/// through; whether one was mined.
async fn mine_once(chain: ChainId, cpu: Option<&Arc<Cpu>>) -> bool {
  let work = with(|c| {
    let miner = c.producer.as_ref()?.miner.clone();
    Some(c.work(&miner, Some(chain)))
  })
  .flatten();
  let work = match work {
    Some(Ok(Some(work))) => work,
    Some(Ok(None)) | None => return false,
    Some(Err(refused)) => {
      tracing::warn!(target: "miner", "in-node miner refused work: {}", refused.status());
      return false;
    },
  };
  let solved = match cpu {
    None => work.work,
    Some(cpu) => {
      let cpu = Arc::clone(cpu);
      let job = Job {
        chain: work.chain,
        target: work.target,
        work: work.work,
      };
      match tokio::task::spawn_blocking(move || cpu.solve(&job, &Stop::new())).await {
        Ok(Ok(Some(solved))) => solved,
        Ok(Ok(None)) => return false,
        Ok(Err(e)) => {
          tracing::warn!(target: "miner", "in-node miner: {e}");
          return false;
        },
        Err(e) => {
          tracing::warn!(target: "miner", "in-node miner: {e}");
          return false;
        },
      }
    },
  };
  let Some(header) = BlockHeader::decode_without_hash(solved.as_bytes()) else {
    return false;
  };
  match with(|c| c.solve(&header)) {
    Some(Ok(())) => true,
    Some(Err(refused)) => {
      tracing::warn!(target: "miner", "in-node miner's block refused: {}", refused.status());
      false
    },
    None => false,
  }
}

/// `cut` joined into the cut the node runs, as Chainweb joins every cut
/// into its own, so that a cut from peers that has not caught up with a
/// block the node mined does not take it back out.
pub(crate) fn joined(cut: Cut) -> Cut {
  with(|c| c.join(&cut)).flatten().unwrap_or(cut)
}

/// Refills primed blocks from the mempool and forgets old work, every
/// refresh period, for as long as the node serves.
pub(crate) async fn run() {
  let Some(period) = with(|c| c.config.payload_refresh) else {
    return;
  };
  let mut ticks = tokio::time::interval(period);
  ticks.tick().await;
  loop {
    ticks.tick().await;
    with(Coordinator::refill);
  }
}

/// The mining API's routes under the version's path.
pub(crate) fn router(version: &str, log: Arc<AccessLog>) -> Router {
  let base = format!("/chainweb/0.0/{version}/mining");
  let route = |log: Arc<AccessLog>, f: fn(Request) -> Handled| {
    any(move |ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
      let log = Arc::clone(&log);
      async move { logged(&log, peer, req, f).await }
    })
  };
  Router::new()
    .route(&format!("{base}/work"), route(Arc::clone(&log), |r| Box::pin(work(r))))
    .route(
      &format!("{base}/solved"),
      route(Arc::clone(&log), |r| Box::pin(solved(r))),
    )
    .route(&format!("{base}/updates"), route(log, |r| Box::pin(updates(r))))
}

type Handled = Pin<Box<dyn Future<Output = Response> + Send>>;

/// A response that refuses a request, boxed: a `Response` is large to
/// return by value.
type Refusal = Box<Response>;

/// A refusal, with servant's plain-text body.
fn refuse(status: StatusCode, text: impl Into<String>) -> Response {
  typed(status, "text/plain;charset=utf-8", text.into())
}

/// The request's body when its content type is one servant takes for
/// the endpoint, `octet` for binary bodies (which may say none); a 415
/// otherwise.
async fn read_body(req: Request, octet: bool) -> Result<Bytes, Refusal> {
  let media = req
    .headers()
    .get(CONTENT_TYPE)
    .and_then(|v| v.to_str().ok())
    .map(|v| v.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
  let takes = match media.as_deref() {
    None | Some("application/octet-stream") => octet,
    Some("application/json") => !octet,
    Some(_) => false,
  };
  if !takes {
    return Err(Box::new(plain(StatusCode::UNSUPPORTED_MEDIA_TYPE, Body::empty())));
  }
  axum::body::to_bytes(req.into_body(), BODY_LIMIT)
    .await
    .map_err(|e| Box::new(refuse(StatusCode::BAD_REQUEST, e.to_string())))
}

/// `GET mining/work?chain=<id>`, the miner as JSON in the body: work on
/// a chain, the suggested one if it can be mined.
async fn work(req: Request) -> Response {
  let suggested = match chain_parameter(req.uri().query().unwrap_or("")) {
    Ok(c) => c,
    Err(r) => return *r,
  };
  let body = match read_body(req, false).await {
    Ok(b) => b,
    Err(r) => return *r,
  };
  let miner = match parse_miner(&body) {
    Ok(m) => m,
    Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
  };
  loop {
    let Some(changed) = with(|c| c.changed.clone()) else {
      return refuse(StatusCode::NOT_FOUND, "");
    };
    let wake = changed.notified_owned();
    match with(|c| c.work(&miner, suggested)) {
      Some(Ok(Some(work))) => return typed(StatusCode::OK, "application/octet-stream", work.encode()),
      Some(Ok(None)) => wake.await,
      Some(Err(r)) => return *r,
      None => return refuse(StatusCode::NOT_FOUND, ""),
    }
  }
}

/// The `chain` query parameter, as servant reads a `ChainId`.
fn chain_parameter(query: &str) -> Result<Option<ChainId>, Refusal> {
  let Some(value) = query
    .split('&')
    .filter_map(|p| p.split_once('=').or(Some((p, ""))))
    .find(|(k, _)| *k == "chain")
    .map(|(_, v)| v)
  else {
    return Ok(None);
  };
  value.parse::<u32>().map(|c| Some(ChainId(c))).map_err(|_| {
    Box::new(refuse(
      StatusCode::BAD_REQUEST,
      "Error parsing query parameter chain failed: TextFormatException \"Prelude.read: no parse\"",
    ))
  })
}

/// A miner as a work request names it, and aeson's error for one that is
/// not: `account`, `public-keys` and `predicate`, read in that order.
fn parse_miner(body: &[u8]) -> Result<Miner, String> {
  let json = match Json::read(body) {
    Ok(l) if !l.trailing => l.json,
    Ok(_) => return Err("Error in $: Trailing garbage".to_owned()),
    Err(e) => return Err(e.to_string()),
  };
  let Json::Object(o) = &json else {
    return Err(format!(
      "Error in $: parsing Miner failed, expected Object, but encountered {}",
      kind(&json)
    ));
  };
  let field = |key: &str| o.get(key).ok_or_else(|| format!("Error in $: key \"{key}\" not found"));
  let text = |at: &str, j: &Json| {
    j.as_str().map(str::to_owned).ok_or_else(|| {
      format!(
        "Error in $.{at}: parsing Text failed, expected String, but encountered {}",
        kind(j)
      )
    })
  };
  let account = text("account", field("account")?)?;
  let keys = field("public-keys")?;
  let Json::Array(keys) = keys else {
    return Err(format!(
      "Error in $['public-keys']: parsing Set failed, expected Array, but encountered {}",
      kind(keys)
    ));
  };
  let keys = keys
    .iter()
    .enumerate()
    .map(|(i, k)| text(&format!("['public-keys'][{i}]"), k))
    .collect::<Result<Vec<_>, _>>()?;
  let predicate = text("predicate", field("predicate")?)?;
  let mut miner = Miner::new(account, keys);
  miner.predicate = predicate;
  Ok(miner)
}

/// aeson's name for a value's kind.
fn kind(j: &Json) -> &'static str {
  match j {
    Json::Null => "Null",
    Json::Bool(_) => "Boolean",
    Json::Number(_) => "Number",
    Json::String(_) => "String",
    Json::Array(_) => "Array",
    Json::Object(_) => "Object",
  }
}

/// Why header bytes do not decode, as Chainweb's decoder says it: too few
/// for the header they start, or more than it.
fn decoding_error(bytes: &[u8]) -> &'static str {
  let adjacents = bytes
    .get(48..50)
    .map_or(0, |c| usize::from(u16::from_le_bytes([c[0], c[1]])));
  if bytes.len() < 178 + 36 * adjacents {
    "Decoding error: not enough bytes"
  } else {
    "Decoding error: pending bytes in input"
  }
}

/// `POST mining/solved`: the solved header's bytes, without its hash.
async fn solved(req: Request) -> Response {
  let body = match read_body(req, true).await {
    Ok(b) => b,
    Err(r) => return *r,
  };
  let Some(header) = BlockHeader::decode_without_hash(&body) else {
    return refuse(StatusCode::BAD_REQUEST, decoding_error(&body));
  };
  match with(|c| c.solve(&header)) {
    Some(Ok(())) => typed(StatusCode::OK, "application/json;charset=utf-8", Body::empty()),
    Some(Err(r)) => *r,
    None => refuse(StatusCode::NOT_FOUND, ""),
  }
}

/// `mining/updates`, the chain id's four bytes in the body: an event
/// stream that names each change of the chain's primed block, `New Cut`
/// when it moved to another parent and `Refreshed Block` when it took in
/// transactions, until the stream times out.
async fn updates(req: Request) -> Response {
  let body = match read_body(req, true).await {
    Ok(b) => b,
    Err(r) => return *r,
  };
  let Some(chain) = decode_chain(&body) else {
    // Chainweb decodes the chain id inside the stream's handler, where a
    // failure is warp's generic 500.
    return typed(
      StatusCode::INTERNAL_SERVER_ERROR,
      "text/plain; charset=utf-8",
      "Something went wrong",
    );
  };
  let Some((streams, changed, timeout)) = with(|c| {
    let jitter = 900 + draw(&c.random, &mut c.draws) % 201;
    let millis = u64::try_from(c.config.update_stream_timeout.as_millis()).unwrap_or(u64::MAX);
    (
      Arc::clone(&c.streams),
      Arc::clone(&c.changed),
      Duration::from_millis(millis.saturating_mul(jitter) / 1000),
    )
  }) else {
    return refuse(StatusCode::NOT_FOUND, "");
  };
  if streams
    .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
    .is_err()
  {
    return refuse(
      StatusCode::SERVICE_UNAVAILABLE,
      "No more update streams available currently. Retry later.",
    );
  }
  let slot = StreamSlot(streams);
  let first = loop {
    let wake = Arc::clone(&changed).notified_owned();
    match with(|c| c.primed.get(&(0, chain)).map(Primed::seen)) {
      Some(Some(seen @ Seen::Ready { .. })) => break seen,
      Some(_) => wake.await,
      None => return refuse(StatusCode::NOT_FOUND, ""),
    }
  };
  let events = Events {
    chain,
    last: first,
    wake: Box::pin(Arc::clone(&changed).notified_owned()),
    changed,
    deadline: Box::pin(tokio::time::sleep(timeout)),
    _slot: slot,
  };
  let mut r = plain(StatusCode::OK, Body::new(events));
  r.headers_mut()
    .insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
  r
}

/// An update stream's place among those allowed, given back when it
/// closes.
struct StreamSlot(Arc<AtomicUsize>);

impl Drop for StreamSlot {
  fn drop(&mut self) {
    self.0.fetch_add(1, Ordering::SeqCst);
  }
}

/// An update stream's body: server-sent events with a name and nothing
/// else, as wai-extra writes Chainweb's `ServerEvent (Just name) Nothing
/// []`.
struct Events {
  chain: ChainId,
  last: Seen,
  changed: Arc<Notify>,
  wake: Pin<Box<OwnedNotified>>,
  deadline: Pin<Box<Sleep>>,
  _slot: StreamSlot,
}

impl http_body::Body for Events {
  type Data = Bytes;
  type Error = std::convert::Infallible;

  fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
    loop {
      if self.deadline.as_mut().poll(cx).is_ready() {
        return Poll::Ready(None);
      }
      let Some(Some(current)) = with(|c| c.primed.get(&(0, self.chain)).map(Primed::seen)) else {
        return Poll::Ready(None);
      };
      let event = match (self.last, current) {
        (Seen::Stale, Seen::Stale) | (Seen::AlreadyMined, Seen::AlreadyMined) => None,
        (
          Seen::Ready {
            parent: a,
            transactions: m,
          },
          Seen::Ready {
            parent: b,
            transactions: n,
          },
        ) => {
          if a != b {
            Some("New Cut")
          } else if m != n {
            Some("Refreshed Block")
          } else {
            None
          }
        },
        _ => Some("New Cut"),
      };
      if let Some(name) = event {
        self.last = current;
        return Poll::Ready(Some(Ok(Frame::data(Bytes::from(format!("event: {name}\n\n"))))));
      }
      match self.wake.as_mut().poll(cx) {
        Poll::Ready(()) => {
          let next = Arc::clone(&self.changed).notified_owned();
          self.wake = Box::pin(next);
        },
        Poll::Pending => return Poll::Pending,
      }
    }
  }
}

/// The headers solved work is checked against: its parent, its adjacent
/// parents and the genesis headers.
struct Known {
  code: u32,
  headers: BTreeMap<BlockHash, BlockHeader>,
  genesis: BTreeMap<ChainId, BlockHeader>,
}

impl Headers for Known {
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Option<&BlockHeader> {
    self
      .headers
      .get(hash)
      .or_else(|| self.genesis.values().find(|g| g.hash() == *hash))
      .filter(|h| h.chain() == chain)
  }

  fn genesis(&self, code: u32, chain: ChainId) -> Option<&BlockHeader> {
    (code == self.code).then(|| self.genesis.get(&chain)).flatten()
  }
}

/// Why solved work went nowhere, for the log.
enum Outcome {
  Mined,
  Orphaned(String),
  Refused(String),
}

impl fmt::Display for Outcome {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Mined => f.write_str("mined"),
      Self::Orphaned(why) => write!(f, "orphaned: {why}"),
      Self::Refused(why) => write!(f, "refused: {why}"),
    }
  }
}

impl Coordinator {
  /// The executed cut, and a block primed on every head that moved.
  fn refresh(&mut self) {
    let heads = match self.node.borrow().store().cut() {
      Ok(heads) => heads,
      Err(e) => {
        tracing::warn!(target: "miner", "no cut to mine on: {e}");
        return;
      },
    };
    let cut = match Cut::new(&self.versions, heads) {
      Ok(cut) => cut,
      Err(e) => {
        tracing::warn!(target: "miner", "the executed heads are not a cut: {e}");
        return;
      },
    };
    let mut changed = false;
    for miner in 0..self.config.miners.len() {
      for (&chain, head) in cut.headers() {
        let current = match self.primed.get(&(miner, chain)) {
          Some(Primed::Ready(r)) => r.parent.hash() == head.hash(),
          Some(Primed::AlreadyMined(parent)) => *parent == head.hash(),
          Some(Primed::Stale) | None => false,
        };
        if !current {
          let primed = self
            .prime(miner, chain, &[])
            .map_or(Primed::Stale, |r| Primed::Ready(Box::new(r)));
          self.primed.insert((miner, chain), primed);
          changed = true;
        }
      }
    }
    self.cut = Some(cut);
    if changed {
      self.changed.notify_waiters();
      if let Some(p) = &mut self.producer {
        let now = p.now();
        p.schedule.advanced(now);
        p.wake.notify_one();
      }
    }
  }

  /// A block for `miner` on `chain`'s head, starting with `start`.
  fn prime(&self, miner: usize, chain: ChainId, start: &[Command]) -> Option<Ready> {
    match self
      .node
      .borrow_mut()
      .new_block(chain, &self.config.miners[miner], start)
    {
      Ok((parent, block)) => Some(Ready {
        parent,
        commands: block.commands,
        payload: block.payload,
      }),
      Err(e) => {
        tracing::warn!(target: "miner", "no block on chain {chain}: {e}");
        None
      },
    }
  }

  /// Every primed block takes in what the mempool gained; work older than
  /// [`WORK_MAX_AGE`] is forgotten.
  fn refill(&mut self) {
    let now = Instant::now();
    self
      .issued
      .retain(|_, (_, _, at)| now.saturating_duration_since(*at) < WORK_MAX_AGE);
    let keys: Vec<(usize, ChainId)> = self.primed.keys().copied().collect();
    let mut changed = false;
    for (miner, chain) in keys {
      let Some(Primed::Ready(r)) = self.primed.get(&(miner, chain)) else {
        continue;
      };
      let (parent, held) = (r.parent.hash(), r.commands.clone());
      let Some(refilled) = self.prime(miner, chain, &held) else {
        continue;
      };
      if refilled.parent.hash() == parent && refilled.commands.len() != held.len() {
        self.primed.insert((miner, chain), Primed::Ready(Box::new(refilled)));
        changed = true;
      }
    }
    if changed {
      self.changed.notify_waiters();
    }
  }

  /// `chain`'s height in the cut work is made on.
  fn height(&self, chain: ChainId) -> Option<u64> {
    self.cut.as_ref()?.get(chain).map(BlockHeader::height)
  }

  /// The chains whose primed block for the miner at `index` the cut lets
  /// through, with how it would extend the cut.
  fn mineable(&self, index: usize) -> Vec<(ChainId, Extension)> {
    let Some(cut) = &self.cut else {
      return Vec::new();
    };
    self
      .primed
      .iter()
      .filter(|((m, _), _)| *m == index)
      .filter_map(|(&(_, chain), primed)| match primed {
        Primed::Ready(r) => cut
          .extension(&self.version, chain)
          .filter(|e| e.parent.hash() == r.parent.hash())
          .map(|e| (chain, e)),
        Primed::AlreadyMined(_) | Primed::Stale => None,
      })
      .collect()
  }

  /// The chain the in-node miner mines next on the way to a block on
  /// `chain`: `chain` itself once the cut lets it through, and the
  /// lowest that it does before that.
  fn towards(&self, chain: ChainId) -> Option<ChainId> {
    let miner = &self.producer.as_ref()?.miner;
    let index = self.config.miners.iter().position(|m| m == miner)?;
    let mineable = self.mineable(index);
    if mineable.iter().any(|(c, _)| *c == chain) {
      return Some(chain);
    }
    mineable
      .iter()
      .min_by_key(|(c, e)| (e.parent.height(), *c))
      .map(|(c, _)| *c)
  }

  /// Work for `miner`, on `suggested` if it can be mined; `None` when no
  /// chain can be mined yet.
  fn work(&mut self, miner: &Miner, suggested: Option<ChainId>) -> Result<Option<WorkHeader>, Refusal> {
    if self.issued.len() > self.config.request_limit {
      return Err(Box::new(refuse(
        StatusCode::SERVICE_UNAVAILABLE,
        "Too many work requests",
      )));
    }
    let Some(index) = self.config.miners.iter().position(|m| m == miner) else {
      return Err(Box::new(refuse(
        StatusCode::FORBIDDEN,
        format!("Unauthorized Miner: {}", miner.account),
      )));
    };
    let mineable = self.mineable(index);
    let Some(cut) = &self.cut else {
      return Ok(None);
    };
    if mineable.is_empty() {
      return Ok(None);
    }
    let pick = if let Some(i) = suggested.and_then(|s| mineable.iter().position(|(c, _)| *c == s)) {
      i
    } else {
      let n = u64::try_from(mineable.len()).unwrap_or(u64::MAX);
      usize::try_from(draw(&self.random, &mut self.draws) % n).unwrap_or(0)
    };
    let (chain, extension) = &mineable[pick];
    let Some(Primed::Ready(ready)) = self.primed.get(&(index, *chain)) else {
      return Ok(None);
    };
    let node = self.node.borrow();
    let mut adjacents = Vec::with_capacity(extension.adjacents.len());
    for (c, hash) in &extension.adjacents {
      match cut.get(*c).filter(|h| h.hash() == *hash) {
        Some(h) => adjacents.push(h.clone()),
        None => match node.store().header(hash) {
          Ok(Some(h)) => adjacents.push(h),
          _ => return Ok(None),
        },
      }
    }
    let adjacents: Vec<&BlockHeader> = adjacents.iter().collect();
    let fields = child_fields(
      &self.version,
      &extension.parent,
      &adjacents,
      ready.payload.payload.hash,
      now_micros(),
      0,
      self.target_fork(),
    )
    .map_err(|e| Box::new(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?;
    let header = BlockHeader::new(fields);
    self.issued.insert(
      ready.payload.payload.hash,
      (index, ready.payload.clone(), Instant::now()),
    );
    Ok(Some(WorkHeader::of(&header)))
  }

  /// Takes solved work into the cut, as chainweb-node's `solve` and
  /// `publish` do, then validates, stores and runs the block.
  fn solve(&mut self, header: &BlockHeader) -> Result<(), Refusal> {
    let Some((miner, payload, _)) = self.issued.remove(&header.payload_hash()) else {
      return Err(Box::new(refuse(StatusCode::NOT_FOUND, "No associated Payload")));
    };
    if !(self.version.cheats.disable_pow || meets(header)) {
      return Err(Box::new(refuse(
        StatusCode::BAD_REQUEST,
        "Invalid solved work: Invalid POW hash",
      )));
    }
    let outcome = self.publish(miner, header, &payload);
    tracing::info!(
      target: "miner",
      "chain {} block {} {} with {} transactions: {outcome}",
      header.chain(),
      header.height(),
      header.hash(),
      payload.transactions.transactions.len()
    );
    Ok(())
  }

  /// The fork number new headers vote for.
  fn target_fork(&self) -> u32 {
    if self.config.target_fork_override {
      self.version.fork_number.max(1) - 1
    } else {
      self.version.fork_number
    }
  }

  fn publish(&mut self, miner: usize, header: &BlockHeader, payload: &PayloadWithOutputs) -> Outcome {
    let Some(cut) = &self.cut else {
      return Outcome::Orphaned("no cut".to_owned());
    };
    let known = match self.known(cut, header) {
      Ok(k) => k,
      Err(e) => return Outcome::Orphaned(e),
    };
    let extended = match cut.extend(&self.versions, header.clone(), &known) {
      Ok(c) => c,
      Err(e) => return Outcome::Orphaned(e.to_string()),
    };
    self
      .primed
      .insert((miner, header.chain()), Primed::AlreadyMined(header.parent()));
    self.changed.notify_waiters();
    if let Err(e) = validate(&self.versions, now_micros(), &known, header, header.hash()) {
      return Outcome::Refused(e.to_string());
    }
    let advanced = {
      let mut node = self.node.borrow_mut();
      let stored = node
        .store()
        .insert_payload(payload)
        .and_then(|()| node.store().insert_header(header));
      if let Err(e) = stored {
        return Outcome::Refused(e.to_string());
      }
      node.advance(&extended)
    };
    self.blocks.notify_waiters();
    if let Some(Err(e)) = advanced.get(&header.chain()) {
      return Outcome::Refused(e.to_string());
    }
    if let Some(mined) = &self.config.mined {
      let _ = mined.send(extended);
    }
    self.refresh();
    Outcome::Mined
  }

  fn join(&self, theirs: &Cut) -> Option<Cut> {
    let ours = self.cut.as_ref()?;
    let node = self.node.borrow();
    let store = node.store();
    let mut known = self.base(ours);
    let step = |h: &BlockHeader| store.header(&h.parent()).ok().flatten();
    for (chain, b) in theirs.headers() {
      let Some(a) = ours.get(*chain) else {
        known.headers.insert(b.hash(), b.clone());
        continue;
      };
      let (mut a, mut b) = (a.clone(), b.clone());
      known.headers.insert(b.hash(), b.clone());
      while a.hash() != b.hash() {
        match a.height().cmp(&b.height()) {
          std::cmp::Ordering::Greater => a = step(&a)?,
          std::cmp::Ordering::Less => b = step(&b)?,
          std::cmp::Ordering::Equal => (a, b) = (step(&a)?, step(&b)?),
        }
        known.headers.insert(a.hash(), a.clone());
        known.headers.insert(b.hash(), b.clone());
      }
    }
    match ours.join_into_heavier(&self.versions, theirs.headers(), &known) {
      Ok(joined) => Some(joined),
      Err(e) => {
        tracing::warn!(target: "miner", "a cut that does not join the node's: {e}");
        None
      },
    }
  }

  /// The parent and adjacent parents `header` names, from the cut or the
  /// store, and the genesis headers.
  fn known(&self, cut: &Cut, header: &BlockHeader) -> Result<Known, String> {
    let mut known = self.base(cut);
    let node = self.node.borrow();
    let named = std::iter::once(header.parent()).chain(header.fields().adjacents.iter().map(|(_, h)| *h));
    for hash in named {
      if known.headers.contains_key(&hash) {
        continue;
      }
      if let Some(h) = node.store().header(&hash).map_err(|e| e.to_string())? {
        known.headers.insert(hash, h);
      }
    }
    Ok(known)
  }

  /// The cut's headers and the genesis headers.
  fn base(&self, cut: &Cut) -> Known {
    Known {
      code: self.version.code,
      headers: cut.headers().values().map(|h| (h.hash(), h.clone())).collect(),
      genesis: self.genesis.clone(),
    }
  }
}

/// A random number: which chain to mine when several can be, and the
/// jitter of update streams' timeouts.
fn draw(random: &RandomState, draws: &mut u64) -> u64 {
  *draws = draws.wrapping_add(1);
  random.hash_one(*draws)
}

/// Whether the header's proof-of-work hash meets its target.
fn meets(header: &BlockHeader) -> bool {
  kda_chainweb_header::difficulty::meets_target(header.target(), &header.pow_hash())
}

fn now_micros() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

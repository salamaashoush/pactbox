//! Mining coordination, as chainweb-node's (`Chainweb.Miner.Coordinator`,
//! `Chainweb.Miner.RestAPI.Server`, `Chainweb.Chainweb.MinerResources`):
//! the service API's `mining/work`, `mining/solved` and `mining/updates`.
//!
//! For each chain the node keeps a block primed on the chain's executed
//! head, built for the configured miner from the mempool by the chain's
//! worker thread in parallel across all chains; it is built again whenever
//! the head moves and refilled with what the mempool gained every refresh
//! period. `mining/work` picks at random a chain whose primed block sits on
//! the cut's header there and whose next block the cut lets through
//! (`Cut::extension`), and answers with the new header's work, its creation
//! time the node's clock and its nonce zero. The payload is kept under its
//! hash until the miner returns the header solved: `mining/solved` checks
//! its proof of work, extends the cut with it, then validates it as any
//! header, stores it with its payload and runs it, which moves the chain's
//! head. `mining/updates` streams an event whenever a chain's primed block
//! changes, so a miner drops work that went stale.

use std::collections::BTreeMap;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::any;
use http_body::Frame;
use pactbox_api::Command;
use pactbox_chainweb_genesis::genesis_payload_hash;
use pactbox_chainweb_header::{
  BlockHash, BlockHeader, Cut, Extension, Headers, Versions, Work, WorkHeader, child_fields, decode_chain,
  genesis_header, validate,
};
use pactbox_chainweb_miner::log::{Level, Logger};
use pactbox_chainweb_miner::worker::{Cpu, Job, Stop, Worker};
use pactbox_chainweb_pact::{Miner, MiningPolicy, MiningSchedule, MiningStep};
use pactbox_chainweb_payload::{MinimalPayload, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_rest::AccessLog;
use pactbox_chainweb_rest::http::{logged, plain, typed};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_value::json::Json;
use tokio::sync::{Notify, futures::OwnedNotified};
use tokio::time::Sleep;

use crate::node::{Node, ProviderPayload};
use crate::provider::ChainProvider;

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
      ..Self::revolution()
    }
  }

  /// Mining coordination defaults for a Chainweb Revolution network, where
  /// miner identities live in per-provider configuration rather than in the
  /// mining API's request body.
  #[must_use]
  pub fn revolution() -> Self {
    Self {
      miners: Vec::new(),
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
/// How long Revolution `GET mining/work` waits for any chain to become ready
/// before failing with 500 (`staleMiningStateDelay` in upstream `Coordinator.hs`).
const REVOLUTION_WORK_TIMEOUT: Duration = Duration::from_secs(2);
/// How often Revolution polls active EVM Engine API payload jobs for fresher
/// blocks with new mempool transactions.
const EVM_PAYLOAD_REFRESH: Duration = Duration::from_secs(1);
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

#[derive(Clone)]
enum MinedPayload {
  Pact {
    commands: Vec<Command>,
    payload: PayloadWithOutputs,
  },
  Minimal {
    hash: PayloadHash,
    payload: MinimalPayload,
  },
  Evm {
    hash: PayloadHash,
    rlp: Vec<u8>,
    transactions: usize,
  },
}

impl MinedPayload {
  fn from_provider(p: ProviderPayload) -> Self {
    match p {
      ProviderPayload::Minimal { hash, payload } => Self::Minimal { hash, payload },
      ProviderPayload::Evm {
        hash,
        rlp,
        transactions,
      } => Self::Evm {
        hash,
        rlp,
        transactions,
      },
    }
  }

  fn hash(&self) -> PayloadHash {
    match self {
      Self::Pact { payload, .. } => payload.payload.hash,
      Self::Minimal { hash, .. } | Self::Evm { hash, .. } => *hash,
    }
  }

  fn transactions(&self) -> usize {
    match self {
      Self::Pact { commands, .. } => commands.len(),
      Self::Minimal { .. } => 0,
      Self::Evm { transactions, .. } => *transactions,
    }
  }
}

struct Ready {
  parent: BlockHeader,
  payload: MinedPayload,
}

/// What an update stream compares: a primed block, by its parent, its payload
/// hash, and how many transactions it holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Seen {
  Ready {
    parent: BlockHash,
    payload: PayloadHash,
    transactions: usize,
  },
  AlreadyMined,
  Stale,
}

impl Primed {
  fn seen(&self) -> Seen {
    match self {
      Self::Ready(r) => Seen::Ready {
        parent: r.parent.hash(),
        payload: r.payload.hash(),
        transactions: r.payload.transactions(),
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

type BuiltPactBlock = (
  usize,
  ChainId,
  Result<(BlockHeader, pactbox_chainweb_pact::NewBlock), crate::node::NodeError>,
);

/// Work handed out: its miner, payload and header, and when.
struct Issued {
  miner: usize,
  payload: MinedPayload,
  header: BlockHeader,
  at: Instant,
}

struct CoordinatorState {
  /// The executed cut work is made on.
  cut: Option<Cut>,
  /// Each miner's block on each chain, by the miner's place among the
  /// configured ones.
  primed: BTreeMap<(usize, ChainId), Primed>,
  /// Work handed out, by its payload hash.
  issued: BTreeMap<PayloadHash, Issued>,
  draws: u64,
  producer: Option<Producer>,
}

/// Thread-safe handle to the node's mining coordinator.
#[derive(Clone)]
pub(crate) struct Mining(Arc<Coordinator>);

struct Coordinator {
  node: Arc<Node>,
  config: MiningConfig,
  version: ChainwebVersion,
  versions: Versions,
  genesis: BTreeMap<ChainId, BlockHeader>,
  /// Woken whenever a primed block changes.
  changed: Arc<Notify>,
  /// Woken whenever blocks are added, for `/listen`.
  blocks: Arc<Notify>,
  streams: Arc<AtomicUsize>,
  random: RandomState,
  state: Mutex<CoordinatorState>,
}

impl Mining {
  /// Creates the mining coordinator and primes a block on every chain in
  /// parallel.
  pub(crate) fn start(node: Arc<Node>, mut config: MiningConfig, blocks: Arc<Notify>) -> Self {
    let version = node.version().clone();
    let producer = config.in_node.clone().map(|n| {
      if !version.is_revolution() && !config.miners.contains(&n.miner) {
        config.miners.push(n.miner.clone());
      }
      let enabled: Vec<ChainId> = version
        .graph
        .chains()
        .filter(|&c| node.provider(c) != ChainProvider::Disabled)
        .collect();
      let mut schedule = MiningSchedule::new(n.policy, enabled, Duration::ZERO);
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
        let pin = genesis_payload_hash(&version, c)?;
        Some((c, genesis_header(&version, c, pin)?))
      })
      .collect();
    let mining = Self(Arc::new(Coordinator {
      node,
      config,
      versions: Versions::new(vec![version.clone()]),
      genesis,
      version,
      changed: Arc::new(Notify::new()),
      blocks,
      streams,
      random: RandomState::new(),
      state: Mutex::new(CoordinatorState {
        cut: None,
        primed: BTreeMap::new(),
        issued: BTreeMap::new(),
        draws: 0,
        producer,
      }),
    }));
    mining.refresh();
    mining
  }

  /// Primes the chains whose heads moved since they were last primed, in
  /// parallel across all chains.
  pub(crate) fn refresh(&self) {
    self.0.refresh();
  }

  /// Tells the in-node miner's schedule that `chain`'s mempool took in
  /// transactions.
  pub(crate) fn inserted(&self, chain: ChainId) {
    let mut state = self.0.lock();
    if let Some(p) = &mut state.producer {
      let now = p.now();
      p.schedule.inserted(chain, now);
      p.wake.notify_one();
    }
  }

  /// `cut` joined into the cut the node runs, as Chainweb joins every cut
  /// into its own, so that a cut from peers that has not caught up with a
  /// block the node mined does not take it back out.
  pub(crate) fn joined(&self, cut: Cut) -> Cut {
    self.0.join(&cut).unwrap_or(cut)
  }

  /// Refills primed blocks from the mempool and forgets old work, every
  /// refresh period (and every second for active EVM payload jobs on
  /// Revolution networks), for as long as the node serves.
  pub(crate) async fn run(self) {
    let period = self.0.config.payload_refresh;
    let mut ticks = tokio::time::interval(period);
    ticks.tick().await;
    if !self.0.version.is_revolution() {
      loop {
        ticks.tick().await;
        let coord = Arc::clone(&self.0);
        let _ = tokio::task::spawn_blocking(move || coord.refill()).await;
      }
    }
    let mut evm_ticks = tokio::time::interval(EVM_PAYLOAD_REFRESH);
    evm_ticks.tick().await;
    loop {
      tokio::select! {
        _ = ticks.tick() => {
          let coord = Arc::clone(&self.0);
          let _ = tokio::task::spawn_blocking(move || coord.refill()).await;
        }
        _ = evm_ticks.tick() => {
          let coord = Arc::clone(&self.0);
          let _ = tokio::task::spawn_blocking(move || coord.refresh_evm()).await;
        }
      }
    }
  }

  /// The in-node miner: produces the blocks its schedule wants, for as long
  /// as the node serves.
  pub(crate) async fn produce(self) {
    let wake = {
      let state = self.0.lock();
      let Some(p) = &state.producer else {
        return;
      };
      Arc::clone(&p.wake)
    };
    let pow = !self.0.version.cheats.disable_pow;
    let cpu = pow.then(|| {
      let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
      Arc::new(Cpu::new(Logger::new(Level::Warn).tagged("in-node miner"), threads))
    });
    loop {
      let step = {
        let mut state = self.0.lock();
        let Some(p) = &mut state.producer else {
          return;
        };
        let now = p.now();
        (p.schedule.step(now), now)
      };
      match step {
        (MiningStep::Produce(chains), _) => {
          for chain in chains {
            self.produce_on(chain, cpu.as_ref()).await;
          }
        },
        (MiningStep::Wait(at), now) => {
          let _ = tokio::time::timeout(at.saturating_sub(now), wake.notified()).await;
        },
        (MiningStep::Rest, _) => wake.notified().await,
      }
    }
  }

  async fn produce_on(&self, chain: ChainId, cpu: Option<&Arc<Cpu>>) {
    let Some(start) = self.0.height(chain) else {
      return;
    };
    let chains = self.0.version.graph.order();
    for _ in 0..=chains {
      let Some(next) = self.0.towards(chain) else {
        return;
      };
      if !self.mine_once(next, cpu).await {
        return;
      }
      if self.0.height(chain).is_none_or(|h| h > start) {
        return;
      }
    }
  }

  async fn mine_once(&self, chain: ChainId, cpu: Option<&Arc<Cpu>>) -> bool {
    let work_res = if self.0.version.is_revolution() {
      self.0.work_revolution(Some(chain))
    } else {
      let miner = {
        let state = self.0.lock();
        let Some(p) = &state.producer else {
          return false;
        };
        p.miner.clone()
      };
      self.0.work(&miner, Some(chain))
    };
    let work = match work_res {
      Ok(Some(work)) => work,
      Ok(None) => return false,
      Err(refused) => {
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
    let coord = Arc::clone(&self.0);
    match tokio::task::spawn_blocking(move || coord.solved_header(solved.as_bytes()).and_then(|h| coord.solve(&h)))
      .await
    {
      Ok(Ok(())) => true,
      Ok(Err(refused)) => {
        tracing::warn!(target: "miner", "in-node miner's block refused: {}", refused.status());
        false
      },
      Err(_) => false,
    }
  }
}

/// The mining API's routes under the version's path.
pub(crate) fn router(version: &str, log: Arc<AccessLog>, mining: Mining) -> Router {
  let base = format!("/chainweb/0.0/{version}/mining");
  let work_log = Arc::clone(&log);
  let solved_log = Arc::clone(&log);
  let updates_log = log;
  Router::new()
    .route(
      &format!("{base}/work"),
      any(
        move |State(m): State<Mining>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
          let log = Arc::clone(&work_log);
          async move { logged(&log, peer, req, |r| work(m, r)).await }
        },
      ),
    )
    .route(
      &format!("{base}/solved"),
      any(
        move |State(m): State<Mining>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
          let log = Arc::clone(&solved_log);
          async move { logged(&log, peer, req, |r| solved(m, r)).await }
        },
      ),
    )
    .route(
      &format!("{base}/updates"),
      any(
        move |State(m): State<Mining>, ConnectInfo(peer): ConnectInfo<SocketAddr>, req: Request| {
          let log = Arc::clone(&updates_log);
          async move { logged(&log, peer, req, |r| updates(m, r)).await }
        },
      ),
    )
    .with_state(mining)
}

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

/// `GET mining/work?chain=<id>`: on 3.2.1 networks, the miner as JSON in the
/// body; on Revolution networks, no body is required and work is drawn from
/// every enabled provider (waiting up to 2 s before returning 500).
async fn work(mining: Mining, req: Request) -> Response {
  let suggested = match chain_parameter(req.uri().query().unwrap_or("")) {
    Ok(c) => c,
    Err(r) => return *r,
  };
  if mining.0.version.is_revolution() {
    let deadline = tokio::time::Instant::now() + REVOLUTION_WORK_TIMEOUT;
    loop {
      let wake = Arc::clone(&mining.0.changed).notified_owned();
      match mining.0.work_revolution(suggested) {
        Ok(Some(work)) => return typed(StatusCode::OK, "application/octet-stream", work.encode()),
        Ok(None) => {
          if tokio::time::timeout_at(deadline, wake).await.is_err() {
            return refuse(
              StatusCode::INTERNAL_SERVER_ERROR,
              "Chainweb.Miner.Coordinator.randomWork: timeout while waiting for work to become ready",
            );
          }
        },
        Err(r) => return *r,
      }
    }
  }
  let body = match read_body(req, false).await {
    Ok(b) => b,
    Err(r) => return *r,
  };
  let miner = match parse_miner(&body) {
    Ok(m) => m,
    Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
  };
  loop {
    let wake = Arc::clone(&mining.0.changed).notified_owned();
    match mining.0.work(&miner, suggested) {
      Ok(Some(work)) => return typed(StatusCode::OK, "application/octet-stream", work.encode()),
      Ok(None) => wake.await,
      Err(r) => return *r,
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
async fn solved(mining: Mining, req: Request) -> Response {
  let body = match read_body(req, true).await {
    Ok(b) => b,
    Err(r) => return *r,
  };
  let coord = Arc::clone(&mining.0);
  match tokio::task::spawn_blocking(move || coord.solved_header(&body).and_then(|h| coord.solve(&h))).await {
    Ok(Ok(())) => typed(StatusCode::OK, "application/json;charset=utf-8", Body::empty()),
    Ok(Err(r)) => *r,
    Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "mining task failed"),
  }
}

/// `mining/updates`, the chain id's four bytes in the body: an event
/// stream that names each change of the chain's primed block, `New Cut`
/// when it moved to another parent and `Refreshed Block` when it took in
/// transactions, until the stream times out.
async fn updates(mining: Mining, req: Request) -> Response {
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
  let (streams, changed, timeout) = {
    let mut state = mining.0.lock();
    let jitter = 900 + draw(&mining.0.random, &mut state.draws) % 201;
    let millis = u64::try_from(mining.0.config.update_stream_timeout.as_millis()).unwrap_or(u64::MAX);
    (
      Arc::clone(&mining.0.streams),
      Arc::clone(&mining.0.changed),
      Duration::from_millis(millis.saturating_mul(jitter) / 1000),
    )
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
    let seen = mining.0.seen(chain);
    if let Some(seen @ Seen::Ready { .. }) = seen {
      break seen;
    }
    wake.await;
  };
  let events = Events {
    mining,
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
  mining: Mining,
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
      let Some(current) = self.mining.0.seen(self.chain) else {
        return Poll::Ready(None);
      };
      let event = match (self.last, current) {
        (Seen::Stale, Seen::Stale) | (Seen::AlreadyMined, Seen::AlreadyMined) => None,
        (
          Seen::Ready {
            parent: a,
            payload: pa,
            transactions: m,
          },
          Seen::Ready {
            parent: b,
            payload: pb,
            transactions: n,
          },
        ) => {
          if a != b {
            Some("New Cut")
          } else if pa != pb || m != n {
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
  fn lock(&self) -> std::sync::MutexGuard<'_, CoordinatorState> {
    self.state.lock().unwrap_or_else(PoisonError::into_inner)
  }

  fn seen(&self, chain: ChainId) -> Option<Seen> {
    self.lock().primed.get(&(0, chain)).map(Primed::seen)
  }

  /// The node's cut, and a block primed on every head that moved, built
  /// in parallel across all chains without holding the coordinator lock.
  fn refresh(&self) {
    let cut = match Cut::new(&self.versions, self.node.cut()) {
      Ok(cut) => cut,
      Err(e) => {
        tracing::warn!(target: "miner", "the executed heads are not a cut: {e}");
        return;
      },
    };
    let requests: Vec<(usize, ChainId, Miner, Vec<Command>)> = {
      let state = self.lock();
      let mut list = Vec::new();
      for (miner_idx, miner) in self.config.miners.iter().enumerate() {
        for (&chain, head) in cut.headers() {
          if self.node.provider(chain) != ChainProvider::Pact {
            continue;
          }
          let current = match state.primed.get(&(miner_idx, chain)) {
            Some(Primed::Ready(r)) => r.parent.hash() == head.hash(),
            Some(Primed::AlreadyMined(parent)) => *parent == head.hash(),
            Some(Primed::Stale) | None => false,
          };
          if !current {
            list.push((miner_idx, chain, miner.clone(), Vec::new()));
          }
        }
      }
      list
    };
    let built = self.node.new_blocks_parallel(requests);
    let mut changed = self.apply_pact_primed(built);
    if self.refresh_providers(&cut) {
      changed = true;
    }
    let mut state = self.lock();
    state.cut = Some(cut);
    if changed {
      self.changed.notify_waiters();
      if let Some(p) = &mut state.producer {
        let now = p.now();
        p.schedule.advanced(now);
        p.wake.notify_one();
      }
    }
  }

  fn apply_pact_primed(&self, built: Vec<BuiltPactBlock>) -> bool {
    let mut state = self.lock();
    let mut changed = false;
    for (miner_idx, chain, res) in built {
      let primed = match res {
        Ok((parent, block)) => {
          // Do not overwrite a chain that was already mined on this parent
          // while priming ran.
          if matches!(state.primed.get(&(miner_idx, chain)), Some(Primed::AlreadyMined(p)) if *p == parent.hash()) {
            continue;
          }
          Primed::Ready(Box::new(Ready {
            parent,
            payload: MinedPayload::Pact {
              commands: block.commands,
              payload: block.payload,
            },
          }))
        },
        Err(e) => {
          tracing::warn!(target: "miner", "no block on chain {chain}: {e}");
          Primed::Stale
        },
      };
      state.primed.insert((miner_idx, chain), primed);
      changed = true;
    }
    changed
  }

  /// Primes non-Pact chains (Minimal and EVM) whose heads moved since they
  /// were last primed, calling each provider outside the coordinator lock.
  fn refresh_providers(&self, cut: &Cut) -> bool {
    let todo: Vec<(ChainId, BlockHeader)> = {
      let state = self.lock();
      cut
        .headers()
        .iter()
        .filter_map(|(&chain, head)| {
          if !matches!(self.node.provider(chain), ChainProvider::Minimal | ChainProvider::Evm) {
            return None;
          }
          let current = match state.primed.get(&(0, chain)) {
            Some(Primed::Ready(r)) => r.parent.hash() == head.hash(),
            Some(Primed::AlreadyMined(parent)) => *parent == head.hash(),
            Some(Primed::Stale) | None => false,
          };
          (!current).then(|| (chain, head.clone()))
        })
        .collect()
    };
    if todo.is_empty() {
      return false;
    }
    let offered: Vec<_> = self
      .node
      .offer_provider_payloads(todo.into_iter().map(|(_, head)| head).collect())
      .into_iter()
      .map(|(head, res)| (head.chain(), head, res))
      .collect();
    let mut state = self.lock();
    let mut changed = false;
    for (chain, parent, res) in offered {
      if matches!(state.primed.get(&(0, chain)), Some(Primed::AlreadyMined(p)) if *p == parent.hash()) {
        continue;
      }
      let primed = match res {
        Ok(Some(payload)) => Primed::Ready(Box::new(Ready {
          parent,
          payload: MinedPayload::from_provider(payload),
        })),
        Ok(None) => Primed::Stale,
        Err(e) => {
          tracing::warn!(target: "miner", "no block on chain {chain}: {e}");
          Primed::Stale
        },
      };
      state.primed.insert((0, chain), primed);
      changed = true;
    }
    changed
  }

  /// Polls active EVM payload build jobs for fresher blocks (new mempool
  /// transactions or better fees) and forgets expired work.
  fn refresh_evm(&self) {
    let now = Instant::now();
    let todo: Vec<(ChainId, BlockHeader, Option<PayloadHash>)> = {
      let mut state = self.lock();
      state
        .issued
        .retain(|_, issued| now.saturating_duration_since(issued.at) < WORK_MAX_AGE);
      let Some(cut) = state.cut.as_ref() else {
        return;
      };
      cut
        .headers()
        .iter()
        .filter_map(|(&chain, head)| {
          if self.node.provider(chain) != ChainProvider::Evm {
            return None;
          }
          let prev_hash = match state.primed.get(&(0, chain)) {
            Some(Primed::AlreadyMined(p)) if *p == head.hash() => return None,
            Some(Primed::Ready(r)) if r.parent.hash() == head.hash() => Some(r.payload.hash()),
            _ => None,
          };
          Some((chain, head.clone(), prev_hash))
        })
        .collect()
    };
    if todo.is_empty() {
      return;
    }
    let prev: BTreeMap<ChainId, Option<PayloadHash>> = todo.iter().map(|(c, _, p)| (*c, *p)).collect();
    let offered: Vec<_> = self
      .node
      .offer_provider_payloads(todo.into_iter().map(|(_, head, _)| head).collect())
      .into_iter()
      .map(|(head, res)| (head.chain(), prev.get(&head.chain()).copied().flatten(), head, res))
      .map(|(chain, prev, head, res)| (chain, head, prev, res))
      .collect();
    let mut state = self.lock();
    let mut changed = false;
    for (chain, parent, prev_hash, res) in offered {
      let Ok(Some(payload)) = res else {
        if let Err(e) = res {
          tracing::warn!(target: "miner", "EVM payload refresh on chain {chain}: {e}");
        }
        continue;
      };
      let still_head = state
        .cut
        .as_ref()
        .and_then(|c| c.get(chain))
        .is_some_and(|h| h.hash() == parent.hash());
      if !still_head || matches!(state.primed.get(&(0, chain)), Some(Primed::AlreadyMined(p)) if *p == parent.hash()) {
        continue;
      }
      let mined = MinedPayload::from_provider(payload);
      if prev_hash != Some(mined.hash()) {
        state
          .primed
          .insert((0, chain), Primed::Ready(Box::new(Ready { parent, payload: mined })));
        changed = true;
      }
    }
    if changed {
      self.changed.notify_waiters();
    }
  }

  /// Every primed block takes in what the mempool gained in parallel across
  /// all chains; work older than [`WORK_MAX_AGE`] is forgotten.
  fn refill(&self) {
    let now = Instant::now();
    let snapshot: Vec<(usize, ChainId, BlockHash, Miner, Vec<Command>)> = {
      let mut state = self.lock();
      state
        .issued
        .retain(|_, issued| now.saturating_duration_since(issued.at) < WORK_MAX_AGE);
      state
        .primed
        .iter()
        .filter_map(|(&(miner_idx, chain), p)| match p {
          Primed::Ready(r) => match &r.payload {
            MinedPayload::Pact { commands, .. } => self
              .config
              .miners
              .get(miner_idx)
              .map(|miner| (miner_idx, chain, r.parent.hash(), miner.clone(), commands.clone())),
            MinedPayload::Minimal { .. } | MinedPayload::Evm { .. } => None,
          },
          Primed::AlreadyMined(_) | Primed::Stale => None,
        })
        .collect()
    };
    let expected: BTreeMap<(usize, ChainId), (BlockHash, usize)> = snapshot
      .iter()
      .map(|(m, c, p, _, cmds)| ((*m, *c), (*p, cmds.len())))
      .collect();
    let requests: Vec<_> = snapshot
      .into_iter()
      .map(|(m, c, _, miner, cmds)| (m, c, miner, cmds))
      .collect();
    let built = self.node.new_blocks_parallel(requests);
    let mut state = self.lock();
    let mut changed = false;
    for (miner_idx, chain, res) in built {
      let Ok((parent, block)) = res else {
        continue;
      };
      let Some(&(prev_parent, prev_len)) = expected.get(&(miner_idx, chain)) else {
        continue;
      };
      let still_same = matches!(
        state.primed.get(&(miner_idx, chain)),
        Some(Primed::Ready(r)) if r.parent.hash() == prev_parent
      );
      if still_same && parent.hash() == prev_parent && block.commands.len() != prev_len {
        state.primed.insert(
          (miner_idx, chain),
          Primed::Ready(Box::new(Ready {
            parent,
            payload: MinedPayload::Pact {
              commands: block.commands,
              payload: block.payload,
            },
          })),
        );
        changed = true;
      }
    }
    if changed {
      self.changed.notify_waiters();
    }
  }

  /// `chain`'s height in the cut work is made on.
  fn height(&self, chain: ChainId) -> Option<u64> {
    self.lock().cut.as_ref()?.get(chain).map(BlockHeader::height)
  }

  /// The chains whose primed block for the miner at `index` the cut lets
  /// through, with how it would extend the cut.
  fn mineable_in(&self, state: &CoordinatorState, index: usize) -> Vec<(ChainId, Extension)> {
    let Some(cut) = &state.cut else {
      return Vec::new();
    };
    state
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
    let state = self.lock();
    let index = if self.version.is_revolution() {
      0
    } else {
      let miner = &state.producer.as_ref()?.miner;
      self.config.miners.iter().position(|m| m == miner)?
    };
    let mineable = self.mineable_in(&state, index);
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
  fn work(&self, miner: &Miner, suggested: Option<ChainId>) -> Result<Option<WorkHeader>, Refusal> {
    let mut state = self.lock();
    if state.issued.len() > self.config.request_limit {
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
    self.issue_work(&mut state, index, suggested)
  }

  /// Work for a Revolution network across all enabled providers (slot 0), on
  /// `suggested` if it can be mined; `None` when no chain can be mined yet.
  fn work_revolution(&self, suggested: Option<ChainId>) -> Result<Option<WorkHeader>, Refusal> {
    let mut state = self.lock();
    self.issue_work(&mut state, 0, suggested)
  }

  fn issue_work(
    &self,
    state: &mut CoordinatorState,
    index: usize,
    suggested: Option<ChainId>,
  ) -> Result<Option<WorkHeader>, Refusal> {
    let mineable = self.mineable_in(state, index);
    let Some(cut) = state.cut.clone() else {
      return Ok(None);
    };
    if mineable.is_empty() {
      return Ok(None);
    }
    let pick = if let Some(i) = suggested.and_then(|s| mineable.iter().position(|(c, _)| *c == s)) {
      i
    } else {
      let n = u64::try_from(mineable.len()).unwrap_or(u64::MAX);
      usize::try_from(draw(&self.random, &mut state.draws) % n).unwrap_or(0)
    };
    let (chain, extension) = &mineable[pick];
    let Some(Primed::Ready(ready)) = state.primed.get(&(index, *chain)) else {
      return Ok(None);
    };
    let payload = ready.payload.clone();
    let payload_hash = payload.hash();
    let mut adjacents = Vec::with_capacity(extension.adjacents.len());
    for (c, hash) in &extension.adjacents {
      match cut.get(*c).filter(|h| h.hash() == *hash) {
        Some(h) => adjacents.push(h.clone()),
        None => match self.node.store().header(hash) {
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
      payload_hash,
      now_micros(),
      0,
      self.target_fork(),
    )
    .map_err(|e| Box::new(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?;
    let header = BlockHeader::new(fields);
    let work = WorkHeader::of(&header, &self.version);
    state.issued.insert(
      payload_hash,
      Issued {
        miner: index,
        payload,
        header,
        at: Instant::now(),
      },
    );
    Ok(Some(work))
  }

  /// The header solved work makes: the work's own bytes where they are a
  /// header's, else the header the work was issued for with the miner's
  /// nonce and creation time.
  fn solved_header(&self, bytes: &[u8]) -> Result<BlockHeader, Refusal> {
    let Some(work) = Work::new(bytes.to_vec()).filter(|w| w.hashed_on(&self.version)) else {
      return BlockHeader::decode_without_hash(bytes)
        .ok_or_else(|| Box::new(refuse(StatusCode::BAD_REQUEST, decoding_error(bytes))));
    };
    let issued = work
      .payload_hash()
      .and_then(|p| self.lock().issued.get(&p).map(|i| i.header.clone()));
    let Some(issued) = issued else {
      return Err(Box::new(refuse(StatusCode::NOT_FOUND, "No associated Payload")));
    };
    work.solve(&issued, &self.version).ok_or_else(|| {
      Box::new(refuse(
        StatusCode::BAD_REQUEST,
        "Invalid solved work: it differs from the work issued in more than its nonce and creation time",
      ))
    })
  }

  /// Takes solved work into the cut, as chainweb-node's `solve` and
  /// `publish` do, then validates, stores and runs the block.
  fn solve(&self, header: &BlockHeader) -> Result<(), Refusal> {
    let Some(Issued { miner, payload, .. }) = self.lock().issued.remove(&header.payload_hash()) else {
      return Err(Box::new(refuse(StatusCode::NOT_FOUND, "No associated Payload")));
    };
    if !(self.version.cheats.disable_pow || meets(header, &self.version)) {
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
      payload.transactions()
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

  fn publish(&self, miner: usize, header: &BlockHeader, payload: &MinedPayload) -> Outcome {
    let (known, extended) = {
      let mut state = self.lock();
      let Some(cut) = state.cut.clone() else {
        return Outcome::Orphaned("no cut".to_owned());
      };
      let known = match self.known(&cut, header) {
        Ok(k) => k,
        Err(e) => return Outcome::Orphaned(e),
      };
      let extended = match cut.extend(&self.versions, header.clone(), &known) {
        Ok(c) => c,
        Err(e) => return Outcome::Orphaned(e.to_string()),
      };
      state
        .primed
        .insert((miner, header.chain()), Primed::AlreadyMined(header.parent()));
      self.changed.notify_waiters();
      (known, extended)
    };
    if let Err(e) = validate(&self.versions, now_micros(), &known, header, header.hash()) {
      return Outcome::Refused(e.to_string());
    }
    let store = self.node.store();
    let stored = match payload {
      MinedPayload::Pact { payload, .. } => store.insert_payload(payload),
      MinedPayload::Minimal { payload, .. } => store.insert_minimal_candidate(payload),
      MinedPayload::Evm { hash, rlp, .. } => store.insert_evm_candidate(hash, rlp),
    }
    .and_then(|()| store.insert_header(header));
    if let Err(e) = stored {
      return Outcome::Refused(e.to_string());
    }
    let advanced = self.node.advance(&extended);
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
    let ours = self.lock().cut.clone()?;
    let store = self.node.store();
    let mut known = self.base(&ours);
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
    let named = std::iter::once(header.parent()).chain(header.fields().adjacents.iter().map(|(_, h)| *h));
    for hash in named {
      if known.headers.contains_key(&hash) {
        continue;
      }
      if let Some(h) = self.node.store().header(&hash).map_err(|e| e.to_string())? {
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
fn meets(header: &BlockHeader, version: &ChainwebVersion) -> bool {
  pactbox_chainweb_header::difficulty::meets_target(header.target(), &header.pow_hash(version))
}

fn now_micros() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

//! The mining loop, as chainweb-mining-client runs it on each of its
//! mining threads: get work, hand it to the worker, and post what the
//! worker solves, unless the work goes stale first. Work is stale once the
//! node's update stream for its chain sends an event, or after five block
//! times without one, in case a stream stalled without failing. The
//! threads share one update stream per chain, opened again when the node
//! closes it.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::ChainId;

use crate::client::Client;
use crate::log::Logger;
use crate::ui;
use crate::worker::{Job, Stop, Worker, WorkerError};

/// How long work is mined without an update before it is taken as stale:
/// five times the block time.
const STALE_AFTER: Duration = Duration::from_secs(150);
/// The pause before a loop starts again after a failure.
const RECOVERY: Duration = Duration::from_millis(500);

/// Woken when anything a mining thread waits on happens: its worker
/// finishing, or its chain's update stream sending an event or ending.
#[derive(Debug, Default)]
struct Wake {
  ticks: Mutex<u64>,
  rung: Condvar,
}

impl Wake {
  fn ring(&self) {
    *self.ticks.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    self.rung.notify_all();
  }

  /// Waits for a ring after `seen` until `deadline`; the ticks now.
  fn wait(&self, seen: u64, deadline: Instant) -> u64 {
    let ticks = self.ticks.lock().unwrap_or_else(PoisonError::into_inner);
    let left = deadline.saturating_duration_since(Instant::now());
    *self
      .rung
      .wait_timeout_while(ticks, left, |t| *t == seen)
      .unwrap_or_else(PoisonError::into_inner)
      .0
  }
}

/// How a chain's update stream stands.
#[derive(Debug, Default)]
struct Stream {
  state: Mutex<StreamState>,
}

#[derive(Debug, Default)]
struct StreamState {
  events: u64,
  /// `Some(Ok)` once the node closed it, `Some(Err)` once it failed.
  ended: Option<Result<(), String>>,
  listeners: Vec<Weak<Wake>>,
}

impl Stream {
  fn update(&self, f: impl FnOnce(&mut StreamState)) {
    let mut s = self.state.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut s);
    s.listeners.retain(|l| match l.upgrade() {
      Some(wake) => {
        wake.ring();
        true
      },
      None => false,
    });
  }
}

/// The update streams, one per chain.
pub struct Streams {
  client: Arc<Client>,
  log: Logger,
  open: Mutex<BTreeMap<ChainId, Arc<Stream>>>,
}

impl Streams {
  #[must_use]
  pub fn new(client: Arc<Client>, log: Logger) -> Self {
    Self {
      client,
      log,
      open: Mutex::new(BTreeMap::new()),
    }
  }

  /// The chain's live stream, opened if there is none, with `wake` told
  /// of its events, and how many it has sent.
  fn listen(&self, chain: ChainId, wake: &Arc<Wake>) -> (Arc<Stream>, u64) {
    let mut streams = self.open.lock().unwrap_or_else(PoisonError::into_inner);
    let live = streams
      .get(&chain)
      .filter(|s| s.state.lock().unwrap_or_else(PoisonError::into_inner).ended.is_none());
    let stream = if let Some(s) = live {
      self.log.debug("use existing update stream");
      Arc::clone(s)
    } else {
      self.log.debug("create new update stream");
      let s = Arc::new(Stream::default());
      self.open(chain, Arc::clone(&s));
      streams.insert(chain, Arc::clone(&s));
      s
    };
    let mut state = stream.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.listeners.push(Arc::downgrade(wake));
    let events = state.events;
    drop(state);
    (stream, events)
  }

  fn open(&self, chain: ChainId, stream: Arc<Stream>) {
    let client = Arc::clone(&self.client);
    let log = self.log.clone();
    let spawned = std::thread::Builder::new()
      .name(format!("updates-{chain}"))
      .spawn(move || {
        let ended = match client.updates(chain) {
          Err(e) => Err(e.to_string()),
          Ok(mut updates) => loop {
            match updates.next_event() {
              Ok(Some(_)) => {
                log.debug(format!("got update on chain {chain}"));
                stream.update(|s| s.events += 1);
              },
              Ok(None) => break Ok(()),
              Err(e) => break Err(e.to_string()),
            }
          },
        };
        stream.update(|s| s.ended = Some(ended));
      });
    if let Err(e) = spawned {
      self.log.error(format!("no thread for the update stream: {e}"));
    }
  }
}

/// Live session counters shared across mining threads.
#[derive(Debug, Default)]
struct Stats {
  submitted: AtomicU64,
  rejected: AtomicU64,
  preempted: AtomicU64,
}

/// What ended a mining round.
enum Round {
  Solved {
    chain: ChainId,
    work: Work,
    elapsed: Duration,
  },
  Preempted(ChainId),
}

/// Runs a mining thread's loop until the process ends.
pub fn mining_loop(client: &Client, streams: &Streams, worker: &dyn Worker, miner: &str, log: &Logger) {
  let stats = Stats::default();
  mining_loop_with_stats(client, streams, worker, miner, log, &stats);
}

fn mining_loop_with_stats(
  client: &Client,
  streams: &Streams,
  worker: &dyn Worker,
  miner: &str,
  log: &Logger,
  stats: &Stats,
) {
  loop {
    match round(client, streams, worker, miner, log) {
      Ok(Round::Solved { chain, work, elapsed }) => {
        log.debug(format!("submitting solved work for chain {chain}"));
        match client.solved(&work) {
          Ok(()) => {
            let total = stats.submitted.fetch_add(1, Ordering::Relaxed) + 1;
            log_block_solved(log, chain, elapsed, total);
          },
          Err(e) => {
            let rejected = stats.rejected.fetch_add(1, Ordering::Relaxed) + 1;
            log.error(format!(
              "failed to submit solved block on chain {chain} (rejected #{rejected}): {e}"
            ));
          },
        }
      },
      Ok(Round::Preempted(chain)) => {
        stats.preempted.fetch_add(1, Ordering::Relaxed);
        log.debug(format!("work on chain {chain} preempted; fetching updated work"));
      },
      Err(Failure::Update(e)) => {
        log.error(format!("update stream failed: {e}"));
        std::thread::sleep(RECOVERY);
      },
      Err(Failure::Other(e)) => {
        log.warn(format!("mining loop error (retrying): {e}"));
        std::thread::sleep(RECOVERY);
      },
    }
  }
}

fn log_block_solved(log: &Logger, chain: ChainId, elapsed: Duration, total: u64) {
  let dur = ui::format_duration(elapsed);
  if ui::is_rich_tty() {
    log.solved(format!(
      "Solved block on {} in {} {} submitted ({})",
      ui::cyan(&format!("chain {chain}")),
      ui::number(&dur),
      ui::dim("·"),
      ui::dim(&format!("#{} total", ui::format_int(total))),
    ));
  } else {
    log.solved(format!(
      "Solved block on chain {chain} in {dur} (submitted, total={total})"
    ));
  }
}

enum Failure {
  Update(String),
  Other(String),
}

fn round(client: &Client, streams: &Streams, worker: &dyn Worker, miner: &str, log: &Logger) -> Result<Round, Failure> {
  let w = client.work(miner).map_err(|e| Failure::Other(e.to_string()))?;
  log.debug(format!("got new work for chain {}", w.chain));
  let chain = w.chain;
  let began = Instant::now();
  let job = Job {
    chain,
    target: w.target,
    work: w.work,
  };
  let stop = Stop::new();
  let wake = Arc::new(Wake::default());
  let (done, finished) = mpsc::channel::<Result<Option<Work>, WorkerError>>();
  std::thread::scope(|s| {
    let solver = Arc::clone(&wake);
    let (job, stop_worker) = (&job, stop.clone());
    s.spawn(move || {
      let result = worker.solve(job, &stop_worker);
      // The loop may have stopped listening; then nothing waits.
      let _ = done.send(result);
      solver.ring();
    });
    let outcome = watch(streams, chain, began, &wake, &finished);
    if !matches!(outcome, Ok(Round::Solved { .. })) {
      stop.raise();
    }
    outcome
  })
}

/// Waits for the worker or the chain's update stream, whichever speaks
/// first.
fn watch(
  streams: &Streams,
  chain: ChainId,
  began: Instant,
  wake: &Arc<Wake>,
  finished: &mpsc::Receiver<Result<Option<Work>, WorkerError>>,
) -> Result<Round, Failure> {
  let deadline = Instant::now() + STALE_AFTER;
  let (mut stream, mut seen) = streams.listen(chain, wake);
  let mut ticks = 0;
  loop {
    match finished.try_recv() {
      Ok(Ok(Some(work))) => {
        return Ok(Round::Solved {
          chain,
          work,
          elapsed: began.elapsed(),
        });
      },
      Ok(Ok(None)) | Err(TryRecvError::Disconnected) => return Ok(Round::Preempted(chain)),
      Ok(Err(e)) => return Err(Failure::Other(e.to_string())),
      Err(TryRecvError::Empty) => {},
    }
    let (events, ended) = {
      let s = stream.state.lock().unwrap_or_else(PoisonError::into_inner);
      (s.events, s.ended.clone())
    };
    if events != seen {
      return Ok(Round::Preempted(chain));
    }
    match ended {
      Some(Ok(())) => {
        (stream, seen) = streams.listen(chain, wake);
        continue;
      },
      Some(Err(e)) => return Err(Failure::Update(e)),
      None => {},
    }
    if Instant::now() >= deadline {
      return Ok(Round::Preempted(chain));
    }
    ticks = wake.wait(ticks, deadline);
  }
}

/// A miner as a work request names it: the account (`k:` and the key by
/// default), the key, and `keys-all`.
#[must_use]
pub fn miner_json(public_key: &str, account: Option<&str>) -> String {
  let account = account.map_or_else(|| format!("k:{public_key}"), str::to_owned);
  let mut out = String::from("{\"account\":");
  pactbox_value::json::string(&mut out, &account);
  out.push_str(",\"predicate\":\"keys-all\",\"public-keys\":[");
  pactbox_value::json::string(&mut out, public_key);
  out.push_str("]}");
  out
}

/// Runs `threads` mining loops with `worker`, forever.
pub fn run(client: &Arc<Client>, worker: &dyn Worker, miner: &str, threads: u64, log: &Logger) {
  let streams = Streams::new(Arc::clone(client), log.clone());
  let stats = Stats::default();
  std::thread::scope(|s| {
    for i in 0..threads {
      let (streams, stats, log) = (&streams, &stats, log.tagged(format!("Thread {i}")));
      s.spawn(move || mining_loop_with_stats(client, streams, worker, miner, &log, stats));
    }
  });
}

//! The Stratum server and its worker, as chainweb-mining-client runs
//! them.
//!
//! Each mining thread's worker turns its work into jobs: a job now, and
//! another every `rate` with the creation time moved on by as much, all
//! of them open until one is solved or the work goes stale. Each new job
//! is the current one, which every subscribed session is notified of.
//!
//! A session gets a two-byte nonce prefix of its own, derived from its
//! addresses, and searches the six bytes above it. Its share target starts
//! at the easier of the current job's target and level 42, and follows
//! the job's target (`block`) or a fixed level after every valid share. A
//! share for a job no longer open is stale (`false`); one that misses the
//! easier of the job's and the session's target is refused as an invalid
//! nonce; one that meets the job's target solves the block.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::HashTarget;
use pactbox_value::json::Json;

use super::protocol::{self, NONCE1_SIZE, Request};
use crate::log::Logger;
use crate::target::{easier, level_target};
use crate::worker::{Job as Work_, Stop, Worker, WorkerError};

/// The easiest share target a session is given: ASICs on a network of
/// low difficulty would otherwise flood the server with shares.
const MAX_SESSION_LEVEL: u32 = 42;
/// The longest request line read.
const MAX_LINE: usize = 16 * 1024;
/// How often a waiting worker looks whether its work went stale.
const LOOK: Duration = Duration::from_millis(50);

/// How a session's share target is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difficulty {
  /// The target of the most recent job.
  Block,
  /// `2^(256 - level) - 1`.
  Level(u32),
}

impl std::str::FromStr for Difficulty {
  type Err = String;

  fn from_str(s: &str) -> Result<Self, String> {
    if s == "block" {
      return Ok(Self::Block);
    }
    match s.parse::<i64>() {
      Ok(n) if (0..=256).contains(&n) => Ok(Self::Level(u32::try_from(n).unwrap_or(256))),
      Ok(n) => Err(format!(
        "Illegal value for stratum difficulty level. Expected a number between 0 and 256 but got {n}"
      )),
      Err(_) => Err(format!("failed to read stratum difficulty specification: {s}")),
    }
  }
}

impl std::fmt::Display for Difficulty {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Self::Block => f.write_str("block"),
      Self::Level(l) => write!(f, "{l}"),
    }
  }
}

/// Work handed to sessions under an id, and the nonce that solved it.
struct Job {
  id: i64,
  target: HashTarget,
  work: Work,
  result: Mutex<Option<u64>>,
}

/// What every session and worker share.
struct Ctx {
  log: Logger,
  difficulty: Difficulty,
  rate: Duration,
  /// Open jobs by id.
  jobs: Mutex<BTreeMap<i64, Arc<Job>>>,
  /// The most recent job, and a count of changes to it.
  current: Mutex<(Option<Arc<Job>>, u64)>,
  /// Woken when a job is created, solved or the server's sessions should
  /// look again.
  changed: Condvar,
  next_id: AtomicI64,
  salt: RandomState,
}

impl Ctx {
  fn notify(&self) {
    let _guard = self.current.lock().unwrap_or_else(PoisonError::into_inner);
    self.changed.notify_all();
  }
}

/// The Stratum server; as a worker it hands mining threads' work to its
/// sessions.
#[derive(Clone)]
pub struct Stratum {
  ctx: Arc<Ctx>,
  address: SocketAddr,
}

impl Stratum {
  /// The server, accepting sessions on `address` on a thread of its own.
  ///
  /// # Errors
  ///
  /// The address not taking connections.
  pub fn start(log: &Logger, address: SocketAddr, difficulty: Difficulty, rate: Duration) -> std::io::Result<Self> {
    let listener = TcpListener::bind(address)?;
    let address = listener.local_addr()?;
    let ctx = Arc::new(Ctx {
      log: log.tagged("Stratum Server"),
      difficulty,
      rate,
      jobs: Mutex::new(BTreeMap::new()),
      current: Mutex::new((None, 0)),
      changed: Condvar::new(),
      next_id: AtomicI64::new(-1),
      salt: RandomState::new(),
    });
    let server = Arc::clone(&ctx);
    std::thread::Builder::new().name("stratum".to_owned()).spawn(move || {
      server.log.info("Start stratum server");
      for stream in listener.incoming() {
        match stream {
          Ok(stream) => {
            let ctx = Arc::clone(&server);
            let spawned = std::thread::Builder::new()
              .name("stratum-session".to_owned())
              .spawn(move || Session::run(&ctx, stream));
            if let Err(e) = spawned {
              server.log.error(format!("no thread for a session: {e}"));
            }
          },
          Err(e) => server.log.warn(format!("accepting a session failed: {e}")),
        }
      }
      server.log.error("server exited unexpectedly");
    })?;
    Ok(Self { ctx, address })
  }

  /// The address sessions connect to.
  #[must_use]
  pub fn address(&self) -> SocketAddr {
    self.address
  }

  /// A new job, the current one from now on.
  fn new_job(&self, target: HashTarget, work: Work, log: &Logger) -> Arc<Job> {
    let id = self.ctx.next_id.fetch_add(1, Ordering::SeqCst);
    let job = Arc::new(Job {
      id,
      target,
      work,
      result: Mutex::new(None),
    });
    self
      .ctx
      .jobs
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(id, Arc::clone(&job));
    {
      let mut current = self.ctx.current.lock().unwrap_or_else(PoisonError::into_inner);
      *current = (Some(Arc::clone(&job)), current.1 + 1);
      self.ctx.changed.notify_all();
    }
    log.info(format!("created new job {id}"));
    job
  }

  fn remove(&self, jobs: &[Arc<Job>]) {
    let mut open = self.ctx.jobs.lock().unwrap_or_else(PoisonError::into_inner);
    for j in jobs {
      open.remove(&j.id);
    }
  }
}

impl Worker for Stratum {
  fn solve(&self, job: &Work_, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let log = self.ctx.log.tagged("Stratum Worker");
    let rate_micros = i64::try_from(self.ctx.rate.as_micros()).unwrap_or(i64::MAX);
    let mut work = job.work.clone();
    let mut open = vec![self.new_job(job.target, work.clone(), &log)];
    let mut next = Instant::now() + self.ctx.rate;
    loop {
      if stop.raised() {
        for j in &open {
          log.info(format!("discarded unfinished job: {}", j.id));
        }
        self.remove(&open);
        return Ok(None);
      }
      for j in &open {
        let Some(nonce) = j.result.lock().unwrap_or_else(PoisonError::into_inner).take() else {
          continue;
        };
        let mut solved = j.work.clone();
        solved.set_nonce(nonce);
        if solved.meets(&j.target) {
          log.info(format!("submitted job {}", j.id));
          self.remove(&open);
          return Ok(Some(solved));
        }
        log.error(format!("rejected job: invalid result {}", j.id));
        log.info(format!(
          "invalid nonce: {nonce:x}, target: {}. Continue with job",
          crate::target::hex_be(&j.target)
        ));
      }
      if Instant::now() >= next {
        work.set_creation_time(work.creation_time().saturating_add(rate_micros));
        open.push(self.new_job(job.target, work.clone(), &log));
        next += self.ctx.rate;
      }
      let current = self.ctx.current.lock().unwrap_or_else(PoisonError::into_inner);
      let wait = next.saturating_duration_since(Instant::now()).min(LOOK);
      drop(
        self
          .ctx
          .changed
          .wait_timeout(current, wait)
          .unwrap_or_else(PoisonError::into_inner),
      );
    }
  }
}

/// One miner's connection.
struct Session {
  ctx: Arc<Ctx>,
  log: Logger,
  out: Mutex<TcpStream>,
  nonce1: u64,
  /// Held across sending `mining.set_target`, so the target the miner was
  /// sent last is the one its shares are checked against.
  target: Mutex<HashTarget>,
  /// Subscribed, so notified of jobs; or closed.
  state: Mutex<State>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
  New,
  Subscribed,
  Closed,
}

/// Why a session ended.
enum Ended {
  Parse(String),
  Invalid(String),
  Closed(String),
}

impl Session {
  fn run(ctx: &Arc<Ctx>, stream: TcpStream) {
    let (peer, local) = (stream.peer_addr().ok(), stream.local_addr().ok());
    let log = ctx
      .log
      .tagged("Stratum Session")
      .tagged(peer.map_or_else(|| "?".to_owned(), |p| p.to_string()));
    let Ok(out) = stream.try_clone() else {
      return;
    };
    let seed = ctx.salt.hash_one(format!("{peer:?}{local:?}"));
    let session = Session {
      ctx: Arc::clone(ctx),
      log,
      out: Mutex::new(out),
      nonce1: seed >> (64 - 8 * NONCE1_SIZE),
      target: Mutex::new(level_target(MAX_SESSION_LEVEL)),
      state: Mutex::new(State::New),
    };
    session
      .log
      .info(format!("new session; sessionNonce1 {:x}", session.nonce1));
    std::thread::scope(|s| {
      s.spawn(|| session.notify_jobs());
      let ended = session.requests(stream);
      *session.state.lock().unwrap_or_else(PoisonError::into_inner) = State::Closed;
      session.ctx.notify();
      let (code, name, msg) = match &ended {
        Ended::Parse(m) => (-32700, "Parse Error", m),
        Ended::Invalid(m) => (-32600, "Invalid Request", m),
        Ended::Closed(m) => (-2, "Connection Error", m),
      };
      session.send(&protocol::error(code, name, &Json::String(msg.clone())));
      session.log.warn(format!("session terminated with {name}: {msg}"));
    });
  }

  fn send(&self, line: &str) {
    let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
    // A miner gone away ends its session when its requests stop.
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.write_all(b"\n"));
  }

  fn requests(&self, stream: TcpStream) -> Ended {
    let mut lines = BufReader::new(stream);
    loop {
      let mut line = Vec::new();
      match Read::take(&mut lines, u64::try_from(MAX_LINE).unwrap_or(u64::MAX)).read_until(b'\n', &mut line) {
        Ok(0) => return Ended::Closed("Connection closed unexpectedly".to_owned()),
        Ok(_) => {},
        Err(e) => return Ended::Closed(e.to_string()),
      }
      let text = String::from_utf8_lossy(&line);
      if text.trim().is_empty() {
        continue;
      }
      let json = match Json::read(text.as_bytes()) {
        Ok(l) if !l.trailing => l.json,
        Ok(_) => return Ended::Parse("Failed to parse JSON RPC message: trailing input".to_owned()),
        Err(e) => return Ended::Parse(format!("Failed to parse JSON RPC message: {e}")),
      };
      match protocol::parse_request(&json) {
        Ok(r) => self.handle(r),
        Err(e) => {
          return Ended::Invalid(format!(
            "Unrecognized message: {e}. {}",
            pactbox_value::show::json(&json)
          ));
        },
      }
    }
  }

  fn handle(&self, request: Request) {
    match request {
      Request::Authorize { id, user, .. } => {
        self.log.info(format!("authorized {user}"));
        self.send(&protocol::authorized(&id));
      },
      Request::Subscribe { id, agent } => {
        self.send(&protocol::subscribed(&id, self.nonce1));
        self.log.info(format!("subscribed {agent}"));
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *state == State::New {
          *state = State::Subscribed;
        }
        drop(state);
        self.ctx.notify();
      },
      Request::Submit { id, job, nonce2, .. } => self.submit(&id, job, nonce2),
    }
  }

  fn submit(&self, id: &Json, job: i64, nonce2: u64) {
    let log = self.log.tagged(format!("job-{}", protocol::hex_job(job)));
    let open = self
      .ctx
      .jobs
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .get(&job)
      .cloned();
    let Some(job) = open else {
      log.info("Discarded stale share");
      self.send(&protocol::submitted(id, false));
      return;
    };
    let nonce = protocol::compose_nonce(self.nonce1, nonce2);
    let mut work = job.work.clone();
    work.set_nonce(nonce);
    let session_target = *self.target.lock().unwrap_or_else(PoisonError::into_inner);
    let share_target = easier(job.target, session_target);
    if !work.meets(&share_target) {
      log.warn("reject invalid nonce");
      self.send(&protocol::submit_refused(id, 31, "invalid nonce"));
      return;
    }
    self.retarget(&job, &log);
    log.info(format!("got valid share; nonce2: {nonce2:x}; nonce: {nonce:x}"));
    if work.meets(&job.target) {
      log.solved(format!("solved block: nonce2: {nonce2:x}; nonce: {nonce:x}"));
      let mut result = job.result.lock().unwrap_or_else(PoisonError::into_inner);
      if result.is_none() {
        *result = Some(nonce);
      }
      drop(result);
      self.ctx.notify();
    }
    self.send(&protocol::submitted(id, true));
  }

  /// The share target after a valid share.
  fn retarget(&self, job: &Job, log: &Logger) {
    let new = match self.ctx.difficulty {
      Difficulty::Block => job.target,
      Difficulty::Level(l) => level_target(l),
    };
    let mut target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
    if *target == new {
      log.info("session target unchanged");
      return;
    }
    log.info(format!("setting session target {}", crate::target::hex_be(&new)));
    *target = new;
    self.send(&protocol::set_target(&new));
  }

  /// Once subscribed, sets the share target and notifies the miner of
  /// each job made after that.
  fn notify_jobs(&self) {
    let mut current = self.ctx.current.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
      match *self.state.lock().unwrap_or_else(PoisonError::into_inner) {
        State::Closed => return,
        State::Subscribed => break,
        State::New => {},
      }
      current = self.ctx.changed.wait(current).unwrap_or_else(PoisonError::into_inner);
    }
    let job_target = current.0.as_ref().map_or([0; 32], |j| j.target);
    let mut seen = current.0.as_ref().map(|j| j.id);
    drop(current);
    let target = easier(job_target, level_target(MAX_SESSION_LEVEL));
    self.log.info(format!(
      "setting initial session target: {}",
      crate::target::hex_be(&target)
    ));
    let mut session_target = self.target.lock().unwrap_or_else(PoisonError::into_inner);
    *session_target = target;
    self.send(&protocol::set_target(&target));
    drop(session_target);
    let mut current = self.ctx.current.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
      if *self.state.lock().unwrap_or_else(PoisonError::into_inner) == State::Closed {
        return;
      }
      if let Some(job) = current.0.clone().filter(|j| Some(j.id) != seen) {
        seen = Some(job.id);
        drop(current);
        self.log.info("sending notification");
        self.send(&protocol::notify(job.id, &job.work));
        current = self.ctx.current.lock().unwrap_or_else(PoisonError::into_inner);
        continue;
      }
      current = self.ctx.changed.wait(current).unwrap_or_else(PoisonError::into_inner);
    }
  }
}

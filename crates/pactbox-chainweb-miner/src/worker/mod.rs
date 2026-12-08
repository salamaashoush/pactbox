//! Mining workers: what solves a chain's work. Each mining thread hands
//! its worker one job at a time and stops it, through [`Stop`], when the
//! node's update stream says the work went stale.
//!
//! - `cpu`: proof of work on the CPU's cores.
//! - `gpu`: proof of work on GPUs.
//! - `simulation`: no work; returns after a solve time drawn for an
//!   assumed hash rate.
//! - `constant-delay`: no work; returns after a fixed delay.
//! - `on-demand`: no work; returns when `POST /make-blocks` asks for a
//!   block.
//! - `external`: a program given the target, which prints the nonce.
//! - `stratum`: ASICs connected to the Stratum server (`crate::stratum`).

mod constant_delay;
mod cpu;
mod external;
pub mod gpu;
mod on_demand;
mod simulation;

use std::fmt;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use pactbox_chainweb_header::Work;
use pactbox_chainweb_version::{ChainId, HashTarget};

pub use constant_delay::ConstantDelay;
pub use cpu::{Cpu, Round, Search};
pub use external::External;
pub use on_demand::{Goals, OnDemand};
pub use simulation::Simulation;

/// A chain's work and the target its hash must meet.
#[derive(Clone, Debug)]
pub struct Job {
  pub chain: ChainId,
  pub target: HashTarget,
  pub work: Work,
}

#[derive(Debug)]
pub struct WorkerError(pub String);

impl fmt::Display for WorkerError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl std::error::Error for WorkerError {}

pub trait Worker: Send + Sync {
  /// The job's work solved, or `None` once `stop` is raised.
  ///
  /// # Errors
  ///
  /// The worker failing.
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError>;
}

/// Raised to stop a worker whose job went stale.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<(Mutex<bool>, Condvar)>);

impl Stop {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  pub fn raise(&self) {
    let (raised, wake) = &*self.0;
    *raised.lock().unwrap_or_else(PoisonError::into_inner) = true;
    wake.notify_all();
  }

  #[must_use]
  pub fn raised(&self) -> bool {
    *self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Waits `timeout` or until raised; whether it was raised.
  #[must_use]
  pub fn wait(&self, timeout: Duration) -> bool {
    let (raised, wake) = &*self.0;
    let guard = raised.lock().unwrap_or_else(PoisonError::into_inner);
    let (guard, _) = wake
      .wait_timeout_while(guard, timeout, |r| !*r)
      .unwrap_or_else(PoisonError::into_inner);
    *guard
  }
}

/// Several workers on one job, nonce ranges apart: the first solution
/// wins and stops the rest.
pub struct Race(pub Vec<Box<dyn Worker>>);

impl Worker for Race {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let rest = Stop::new();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|s| {
      for w in &self.0 {
        let (tx, rest) = (tx.clone(), rest.clone());
        s.spawn(move || {
          // Nobody listens once a solution came in.
          let _ = tx.send(w.solve(job, &rest));
        });
      }
      drop(tx);
      let mut failure = None;
      loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
          Ok(Ok(Some(work))) => {
            rest.raise();
            return Ok(Some(work));
          },
          Ok(Ok(None)) => {},
          Ok(Err(e)) => failure = Some(e),
          Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            if stop.raised() {
              rest.raise();
            }
          },
          Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return failure.map_or(Ok(None), Err),
        }
      }
    })
  }
}

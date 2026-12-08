//! A worker that does no work: it returns the work unchanged after a fixed
//! delay, each mining thread's share of the block time spread over the
//! chains.

use std::time::Duration;

use pactbox_chainweb_header::Work;

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;

pub struct ConstantDelay {
  log: Logger,
  delay: Duration,
}

impl ConstantDelay {
  /// Blocks every `block_time` on each of `chains` chains, from
  /// `threads` mining threads.
  #[must_use]
  pub fn new(log: Logger, block_time: Duration, threads: u64, chains: u64) -> Self {
    let micros = u128::from(threads) * block_time.as_micros() / u128::from(chains.max(1));
    Self {
      log,
      delay: Duration::from_micros(u64::try_from(micros).unwrap_or(u64::MAX)),
    }
  }
}

impl Worker for ConstantDelay {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    self
      .log
      .info(format!("solve time (microseconds): {}", self.delay.as_micros()));
    if stop.wait(self.delay) {
      return Ok(None);
    }
    Ok(Some(job.work.clone()))
  }
}

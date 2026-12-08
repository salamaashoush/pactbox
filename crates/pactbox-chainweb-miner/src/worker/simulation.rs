//! A worker that does no work: it takes as long as a miner of the given
//! hash rate would, a solve time drawn from the exponential distribution
//! whose mean is the target's expected hashes over the rate, and returns
//! the work unchanged. The draw is in fixed point: `-ln u` of a uniform
//! `u` in `(0, 1]`, to 32 fractional bits.

use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use pactbox_chainweb_header::Work;

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;
use crate::target::expected_hashes;

/// `ln 2` to 32 fractional bits.
const LN_2: u128 = 2_977_044_472;

pub struct Simulation {
  log: Logger,
  /// Hashes a second, of this mining thread.
  rate: u128,
  random: RandomState,
  draws: AtomicU64,
}

impl Simulation {
  #[must_use]
  pub fn new(log: Logger, rate: u128) -> Self {
    Self {
      log,
      rate: rate.max(1),
      random: RandomState::new(),
      draws: AtomicU64::new(0),
    }
  }

  /// `-ln u` for a uniform `u` in `(0, 1]`, to 32 fractional bits.
  fn exponential(&self) -> u128 {
    let n = self.draws.fetch_add(1, Ordering::Relaxed);
    let k = (self.random.hash_one(n) >> 11) + 1;
    (((53u128 << 32) - log2(k)) * LN_2) >> 32
  }
}

/// `log2 x` to 32 fractional bits, for `x` at least 1.
fn log2(x: u64) -> u128 {
  let whole = x.ilog2();
  let mut y = u128::from(x) << (62 - whole);
  let mut out = u128::from(whole) << 32;
  for bit in (0..32).rev() {
    y = (y * y) >> 62;
    if y >= 2 << 62 {
      y >>= 1;
      out |= 1 << bit;
    }
  }
  out
}

impl Worker for Simulation {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let mean = expected_hashes(&job.target).saturating_mul(1_000_000) / self.rate;
    let micros = mean.saturating_mul(self.exponential()) >> 32;
    let delay = Duration::from_micros(u64::try_from(micros).unwrap_or(u64::MAX));
    self
      .log
      .info(format!("solve time (microseconds): {}", delay.as_micros()));
    if stop.wait(delay) {
      return Ok(None);
    }
    Ok(Some(job.work.clone()))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fixed_point_logarithm() {
    assert_eq!(log2(1), 0);
    assert_eq!(log2(2), 1 << 32);
    assert_eq!(log2(1 << 40), 40 << 32);
    // log2 3 = 1.584962500721156...
    assert!(log2(3).abs_diff(6_807_354_998) < 1 << 16);
  }

  #[test]
  fn draws_average_one() {
    let s = Simulation::new(Logger::new(crate::log::Level::Error), 1);
    let n = 20_000u128;
    let sum: u128 = (0..n).map(|_| s.exponential()).sum();
    let mean = sum / n;
    assert!(mean.abs_diff(1 << 32) < (1 << 32) / 20, "{mean}");
  }
}

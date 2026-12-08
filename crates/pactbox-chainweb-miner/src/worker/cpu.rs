//! Proof of work on the CPU.
//!
//! Chainweb's work is a header's bytes without its hash, the nonce its
//! last eight bytes and the creation time eight bytes in; its hash is
//! Blake2s-256 of them, which meets the target when, read as a 256-bit
//! little-endian number, it is at most the target. In the usual 286-byte
//! work the nonce sits in the final 30-byte block, so the four blocks
//! before it are compressed once into a midstate and every nonce costs one
//! compression, [`BLAKE2S_LANES`] nonces at a time on the vector unit.
//!
//! A job is searched by `threads` threads taking batches of nonces from
//! one counter. As chainweb-mining-client's worker does, the creation
//! time is set to the clock about once a second, which starts a new
//! midstate; the threads stop at the first solution or when the job goes
//! stale.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pactbox_chainweb_header::{NONCE_LEN, Work};
use pactbox_chainweb_version::HashTarget;
use pactbox_crypto::{BLAKE2S_LANES, Blake2sMidstate, block_words};

use super::{Job, Stop, Worker, WorkerError};
use crate::log::Logger;
use crate::ui;

/// Nonces a thread takes at once.
const BATCH: u64 = 1 << 16;
/// How long the creation time stands before the clock is read again.
const ROUND: Duration = Duration::from_secs(1);
/// How often live hashrate stats are reported during a long solve.
const REPORT_INTERVAL: Duration = Duration::from_secs(15);

pub struct Cpu {
  log: Logger,
  threads: usize,
}

impl Cpu {
  /// A worker searching each job on `threads` threads.
  #[must_use]
  pub fn new(log: Logger, threads: usize) -> Self {
    Self {
      log,
      threads: threads.max(1),
    }
  }
}

impl Worker for Cpu {
  fn solve(&self, job: &Job, stop: &Stop) -> Result<Option<Work>, WorkerError> {
    let search = Search::new(&job.work, &job.target);
    let cursor = AtomicU64::new(0);
    let found = Mutex::new(None);
    let done = AtomicBool::new(false);
    let began = Instant::now();
    let mut last_report = began;
    let mut last_tried = 0u64;
    let mut work = job.work.clone();
    while !stop.raised() {
      work.set_creation_time(now_micros());
      let round = search.with(&work);
      let until = Instant::now() + ROUND;
      std::thread::scope(|s| {
        for _ in 0..self.threads {
          s.spawn(|| {
            while !done.load(Ordering::Relaxed) && !stop.raised() && Instant::now() < until {
              let start = cursor.fetch_add(BATCH, Ordering::Relaxed);
              if let Some(n) = round.batch(start, BATCH) {
                done.store(true, Ordering::Relaxed);
                *found.lock().unwrap_or_else(PoisonError::into_inner) = Some(n);
              }
            }
          });
        }
      });
      if let Some(nonce) = *found.lock().unwrap_or_else(PoisonError::into_inner) {
        work.set_nonce(nonce);
        let tried = cursor.load(Ordering::Relaxed);
        let elapsed = began.elapsed();
        let ms = elapsed.as_millis().max(1);
        let rate = u128::from(tried) * 1000 / ms;
        log_cpu_solved(&self.log, job.chain, tried, rate, elapsed);
        return Ok(Some(work));
      }
      if !stop.raised() && last_report.elapsed() >= REPORT_INTERVAL {
        let tried = cursor.load(Ordering::Relaxed);
        let delta = tried.saturating_sub(last_tried);
        let span = last_report.elapsed();
        let rate = u128::from(delta) * 1000 / span.as_millis().max(1);
        log_cpu_hashrate(&self.log, job.chain, tried, rate, began.elapsed());
        last_report = Instant::now();
        last_tried = tried;
      }
    }
    Ok(None)
  }
}

fn log_cpu_solved(log: &Logger, chain: pactbox_chainweb_version::ChainId, tried: u64, rate: u128, elapsed: Duration) {
  let dur = ui::format_duration(elapsed);
  let hr = ui::format_hashrate(rate);
  if ui::is_rich_tty() {
    log.solved(format!(
      "Solved header for {} in {} {} {} hashes ({})",
      ui::cyan(&format!("chain {chain}")),
      ui::number(&dur),
      ui::dim("·"),
      ui::format_int(tried),
      ui::green(&hr),
    ));
  } else {
    log.solved(format!(
      "Solved header for chain {chain} in {dur} ({tried} hashes, {hr})"
    ));
  }
}

fn log_cpu_hashrate(log: &Logger, chain: pactbox_chainweb_version::ChainId, tried: u64, rate: u128, elapsed: Duration) {
  let dur = ui::format_duration(elapsed);
  let hr = ui::format_hashrate(rate);
  if ui::is_rich_tty() {
    log.info(format!(
      "{} {} {} {} {} hashes ({})",
      ui::cyan(&format!("chain {chain}")),
      ui::dim("·"),
      ui::number(&hr),
      ui::dim("·"),
      ui::format_int(tried),
      ui::dim(&dur),
    ));
  } else {
    log.info(format!("hashrate chain={chain} rate={hr} hashes={tried} elapsed={dur}"));
  }
}

/// How one piece of work is searched: the final block's words with the
/// nonce's place in them, and the target's words.
#[derive(Clone)]
pub struct Search {
  leading: usize,
  /// Where the nonce starts in the final block, when it is all in it.
  offset: Option<usize>,
  target: [u32; 8],
}

/// [`Search`] for one creation time.
pub struct Round {
  search: Search,
  bytes: Vec<u8>,
  midstate: Option<Blake2sMidstate>,
  template: [u32; 16],
  last_len: usize,
}

impl Search {
  #[must_use]
  pub fn new(work: &Work, target: &HashTarget) -> Self {
    let len = work.as_bytes().len();
    let leading = (len - 1) / 64 * 64;
    let at = work.nonce_offset();
    Self {
      leading,
      offset: (at >= leading).then(|| at - leading),
      target: std::array::from_fn(|i| {
        u32::from_le_bytes([target[4 * i], target[4 * i + 1], target[4 * i + 2], target[4 * i + 3]])
      }),
    }
  }

  /// The search of `work` as it stands.
  #[must_use]
  pub fn with(&self, work: &Work) -> Round {
    let bytes = work.as_bytes().to_vec();
    let last = &bytes[self.leading..];
    Round {
      search: self.clone(),
      midstate: Blake2sMidstate::new(&bytes[..self.leading]),
      template: block_words(last),
      last_len: last.len(),
      bytes,
    }
  }
}

impl Round {
  /// The first of `count` nonces from `start` whose hash meets the
  /// target.
  #[must_use]
  pub fn batch(&self, start: u64, count: u64) -> Option<u64> {
    let (Some(mid), Some(offset)) = (self.midstate, self.search.offset) else {
      return self.scalar(start, count);
    };
    let lanes = BLAKE2S_LANES as u64;
    let mut base = start;
    let end = start.wrapping_add(count);
    while base != end {
      let blocks = std::array::from_fn(|l| self.block(offset, base.wrapping_add(l as u64)));
      let digests = mid.finish_lanes(&blocks, self.last_len);
      for (l, d) in digests.iter().enumerate() {
        if meets(d, &self.search.target) {
          return Some(base.wrapping_add(l as u64));
        }
      }
      base = base.wrapping_add(lanes);
    }
    None
  }

  /// The final block's words with `nonce` in place.
  fn block(&self, offset: usize, nonce: u64) -> [u32; 16] {
    let mut words = self.template;
    let bytes = nonce.to_le_bytes();
    for (i, b) in bytes.iter().enumerate() {
      let p = offset + i;
      let shift = 8 * (p % 4);
      words[p / 4] = (words[p / 4] & !(0xff << shift)) | (u32::from(*b) << shift);
    }
    words
  }

  /// Without a midstate: the whole work hashed per nonce.
  fn scalar(&self, start: u64, count: u64) -> Option<u64> {
    let mut bytes = self.bytes.clone();
    let at = bytes.len() - NONCE_LEN;
    (0..count).map(|i| start.wrapping_add(i)).find(|n| {
      bytes[at..].copy_from_slice(&n.to_le_bytes());
      let h = pactbox_crypto::blake2s_256(&bytes);
      let words = std::array::from_fn(|i| u32::from_le_bytes([h[4 * i], h[4 * i + 1], h[4 * i + 2], h[4 * i + 3]]));
      meets(&words, &self.search.target)
    })
  }
}

/// Whether a digest, as a 256-bit little-endian number, is at most the
/// target; its words compared most significant first.
fn meets(digest: &[u32; 8], target: &[u32; 8]) -> bool {
  for i in (0..8).rev() {
    if digest[i] != target[i] {
      return digest[i] < target[i];
    }
  }
  true
}

fn now_micros() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn work() -> Work {
    Work::new((0..286u32).map(|i| u8::try_from(i * 13 % 256).unwrap_or(0)).collect()).expect("work")
  }

  #[test]
  fn lanes_find_what_one_at_a_time_finds() {
    let mut target = [0xff; 32];
    target[31] = 0;
    target[30] = 0x3f;
    let w = work();
    let round = Search::new(&w, &target).with(&w);
    let found = round.batch(0, 1 << 16).expect("a nonce");
    assert_eq!(round.scalar(0, 1 << 16), Some(found));
    let mut solved = w.clone();
    solved.set_nonce(found);
    assert!(solved.meets(&target));
  }

  #[test]
  fn threads_solve_a_job() {
    let mut target = [0xff; 32];
    target[31] = 0;
    target[30] = 0x0f;
    let job = Job {
      chain: pactbox_chainweb_version::ChainId(0),
      target,
      work: work(),
    };
    let solved = Cpu::new(Logger::new(crate::log::Level::Error), 4)
      .solve(&job, &Stop::new())
      .expect("no failure")
      .expect("solved");
    assert!(solved.meets(&target));
  }
}

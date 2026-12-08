//! Hashes per second of each way this machine can search Chainweb work:
//! Blake2s of the whole work per nonce, the final block from a midstate
//! one nonce at a time, the vector lanes on one thread and on every core,
//! and each GPU.
//!
//! `cargo run --release -p pactbox-chainweb-miner --example hashrate`

use std::time::{Duration, Instant};

use pactbox_chainweb_header::Work;
use pactbox_chainweb_miner::log::{Level, Logger};
use pactbox_chainweb_miner::worker::gpu::{Gpu, adapters, describe};
use pactbox_chainweb_miner::worker::{Search, Stop};
use pactbox_crypto::{Blake2sMidstate, blake2s_256};

/// A target nothing meets, so every search runs its full count.
const NEVER: [u8; 32] = [0; 32];
const SPAN: Duration = Duration::from_secs(3);

fn work() -> Work {
  Work::new((0..286u32).map(|i| u8::try_from(i * 31 % 256).unwrap_or(0)).collect()).unwrap_or_else(|| unreachable!())
}

fn report(name: &str, hashes: u64, took: Duration) {
  let rate = u128::from(hashes) * 1_000_000 / took.as_micros().max(1);
  println!(
    "{name:<44} {:>10} MH/s",
    format!("{}.{:02}", rate / 1_000_000, rate % 1_000_000 / 10_000)
  );
}

/// Runs `step`, which hashes and returns how many, for [`SPAN`].
fn timed(mut step: impl FnMut() -> u64) -> (u64, Duration) {
  let began = Instant::now();
  let mut hashes = 0;
  while began.elapsed() < SPAN {
    hashes += step();
  }
  (hashes, began.elapsed())
}

fn main() {
  let w = work();
  let bytes = w.as_bytes().to_vec();

  let (n, t) = timed(|| {
    let mut b = bytes.clone();
    for nonce in 0..4096u64 {
      b[278..].copy_from_slice(&nonce.to_le_bytes());
      std::hint::black_box(blake2s_256(&b));
    }
    4096
  });
  report("CPU, 1 thread, whole work per nonce", n, t);

  let mid = Blake2sMidstate::new(&bytes[..256]).unwrap_or_else(|| unreachable!());
  let (n, t) = timed(|| {
    let mut last = bytes[256..].to_vec();
    for nonce in 0..4096u64 {
      last[22..].copy_from_slice(&nonce.to_le_bytes());
      std::hint::black_box(mid.finish(&last));
    }
    4096
  });
  report("CPU, 1 thread, midstate, scalar", n, t);

  let round = Search::new(&w, &NEVER).with(&w);
  let mut start = 0u64;
  let (n, t) = timed(|| {
    std::hint::black_box(round.batch(start, 1 << 14));
    start += 1 << 14;
    1 << 14
  });
  report("CPU, 1 thread, midstate, SIMD lanes", n, t);

  let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
  let began = Instant::now();
  let total: u64 = std::thread::scope(|s| {
    let handles: Vec<_> = (0..cores)
      .map(|i| {
        let round = &round;
        s.spawn(move || {
          let mut start = u64::try_from(i).unwrap_or(0) << 40;
          let mut hashes = 0u64;
          while began.elapsed() < SPAN {
            std::hint::black_box(round.batch(start, 1 << 14));
            start += 1 << 14;
            hashes += 1 << 14;
          }
          hashes
        })
      })
      .collect();
    handles.into_iter().map(|h| h.join().unwrap_or(0)).sum()
  });
  report(
    &format!("CPU, {cores} threads, midstate, SIMD lanes"),
    total,
    began.elapsed(),
  );

  for (i, adapter) in adapters().iter().enumerate() {
    let gpu = match Gpu::new(&Logger::new(Level::Info), adapter, 0) {
      Ok(g) => g,
      Err(e) => {
        println!("GPU {i}: {e}");
        continue;
      },
    };
    // A first second tunes the dispatch size.
    let _ = gpu.search(&w, &NEVER, 0, Instant::now() + Duration::from_secs(1), &Stop::new());
    let began = Instant::now();
    match gpu.search(&w, &NEVER, 1 << 40, began + SPAN, &Stop::new()) {
      Ok((_, tried)) => report(&format!("GPU {i}: {}", describe(adapter)), tried, began.elapsed()),
      Err(e) => println!("GPU {i}: {e}"),
    }
  }
}

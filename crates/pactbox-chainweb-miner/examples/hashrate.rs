//! Hashes per second of each way this machine can search Chainweb work:
//! Blake2s of the whole work per nonce, the final block from a midstate
//! one nonce at a time, the vector lanes on one thread and on every core,
//! and each GPU.
//!
//! `cargo run --release -p pactbox-chainweb-miner --example hashrate`

use std::time::{Duration, Instant};

use pactbox_chainweb_header::Work;
use pactbox_chainweb_miner::log::{Level, Logger};
use pactbox_chainweb_miner::ui::{self, ColorMode, Table};
use pactbox_chainweb_miner::worker::gpu::{Gpu, adapters, describe};
use pactbox_chainweb_miner::worker::{Search, Stop};
use pactbox_crypto::{Blake2sMidstate, blake2s_256};

/// A target nothing meets, so every search runs its full count.
const NEVER: [u8; 32] = [0; 32];
const SPAN: Duration = Duration::from_secs(3);

fn work() -> Work {
  Work::new((0..286u32).map(|i| u8::try_from(i * 31 % 256).unwrap_or(0)).collect()).unwrap_or_else(|| unreachable!())
}

fn rate_of(hashes: u64, took: Duration) -> u128 {
  u128::from(hashes) * 1_000_000 / took.as_micros().max(1)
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
  ui::init(ColorMode::Auto, false);
  let w = work();
  let bytes = w.as_bytes().to_vec();
  let mut rows: Vec<(String, u128)> = Vec::new();

  let (n, t) = timed(|| {
    let mut b = bytes.clone();
    for nonce in 0..4096u64 {
      b[278..].copy_from_slice(&nonce.to_le_bytes());
      std::hint::black_box(blake2s_256(&b));
    }
    4096
  });
  rows.push(("CPU, 1 thread, whole work per nonce".to_owned(), rate_of(n, t)));

  let mid = Blake2sMidstate::new(&bytes[..256]).unwrap_or_else(|| unreachable!());
  let (n, t) = timed(|| {
    let mut last = bytes[256..].to_vec();
    for nonce in 0..4096u64 {
      last[22..].copy_from_slice(&nonce.to_le_bytes());
      std::hint::black_box(mid.finish(&last));
    }
    4096
  });
  rows.push(("CPU, 1 thread, midstate, scalar".to_owned(), rate_of(n, t)));

  let round = Search::new(&w, &NEVER).with(&w);
  let mut start = 0u64;
  let (n, t) = timed(|| {
    std::hint::black_box(round.batch(start, 1 << 14));
    start += 1 << 14;
    1 << 14
  });
  rows.push(("CPU, 1 thread, midstate, SIMD lanes".to_owned(), rate_of(n, t)));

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
  rows.push((
    format!("CPU, {cores} threads, midstate, SIMD lanes"),
    rate_of(total, began.elapsed()),
  ));

  for (i, adapter) in adapters().iter().enumerate() {
    let gpu = match Gpu::new(&Logger::new(Level::Error), adapter, 0) {
      Ok(g) => g,
      Err(e) => {
        ui::print_error(&format!("GPU {i}: {e}"));
        continue;
      },
    };
    // A first second tunes the dispatch size.
    let _ = gpu.search(&w, &NEVER, 0, Instant::now() + Duration::from_secs(1), &Stop::new());
    let began = Instant::now();
    match gpu.search(&w, &NEVER, 1 << 40, began + SPAN, &Stop::new()) {
      Ok((_, tried)) => rows.push((
        format!("GPU {i}: {}", describe(adapter)),
        rate_of(tried, began.elapsed()),
      )),
      Err(e) => ui::print_error(&format!("GPU {i}: {e}")),
    }
  }

  if ui::is_rich_tty() {
    ui::print_header("Hashrate Benchmark");
    let mut table = Table::new(&["Method", "Hashrate"]).flex(0).right_align(1);
    for (name, rate) in &rows {
      table.row([name.clone(), ui::green(&ui::format_hashrate(*rate))]);
    }
    table.print();
  } else {
    for (name, rate) in &rows {
      pactbox_chainweb_miner::outln!("{name}: {}", ui::format_hashrate(*rate));
    }
  }
}

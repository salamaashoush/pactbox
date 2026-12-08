//! Proof-of-work search on one thread: Blake2s of the whole work per
//! nonce, the final block from a midstate one nonce at a time, and the
//! final block in vector lanes. `examples/hashrate.rs` measures all cores
//! and the GPUs.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use pactbox_chainweb_header::Work;
use pactbox_chainweb_miner::worker::Search;
use pactbox_crypto::{Blake2sMidstate, blake2s_256};

const NONCES: u64 = 4096;

fn work() -> Work {
  Work::new((0..286u32).map(|i| u8::try_from(i * 31 % 256).unwrap_or(0)).collect()).unwrap_or_else(|| unreachable!())
}

fn search(c: &mut Criterion) {
  let w = work();
  let bytes = w.as_bytes().to_vec();
  let mut group = c.benchmark_group("search");
  group.throughput(Throughput::Elements(NONCES));
  group.bench_function("whole work per nonce", |b| {
    let mut buffer = bytes.clone();
    b.iter(|| {
      for nonce in 0..NONCES {
        buffer[278..].copy_from_slice(&nonce.to_le_bytes());
        std::hint::black_box(blake2s_256(&buffer));
      }
    });
  });
  let mid = Blake2sMidstate::new(&bytes[..256]).unwrap_or_else(|| unreachable!());
  group.bench_function("midstate, scalar", |b| {
    let mut last = bytes[256..].to_vec();
    b.iter(|| {
      for nonce in 0..NONCES {
        last[22..].copy_from_slice(&nonce.to_le_bytes());
        std::hint::black_box(mid.finish(&last));
      }
    });
  });
  let round = Search::new(&w, &[0; 32]).with(&w);
  group.bench_function("midstate, vector lanes", |b| {
    b.iter(|| std::hint::black_box(round.batch(0, NONCES)));
  });
  group.finish();
}

criterion_group!(benches, search);
criterion_main!(benches);

//! SLH-DSA key generation, reading a secret key (its root checked),
//! signing and verification per parameter set, signing on one thread and
//! on every core.

use criterion::{Criterion, criterion_group, criterion_main};
use pactbox_crypto::{PactHash, SlhDsa, SlhDsaKeypair, SlhDsaRandomness, verify_chainweb_slh_dsa};

fn slh_dsa(c: &mut Criterion) {
  let hash = PactHash::of(b"a command");
  let all = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
  for scheme in SlhDsa::ALL {
    let name = scheme.name();
    let seeds = vec![7u8; 3 * scheme.n()];
    let mut group = c.benchmark_group(name);
    group.sample_size(10);
    group.bench_function("keygen 1 thread", |b| b.iter(|| scheme.keypair_from_seeds(&seeds, 1)));
    group.bench_function("keygen all threads", |b| {
      b.iter(|| scheme.keypair_from_seeds(&seeds, all));
    });
    let key = scheme.keypair_from_seeds(&seeds, all);
    group.bench_function("from_secret_key", |b| {
      b.iter(|| SlhDsaKeypair::from_secret_key(scheme, key.secret_key()));
    });
    let msg: [&[u8]; 1] = [hash.as_bytes()];
    for (label, threads) in [("sign 1 thread", 1), ("sign all threads", all)] {
      group.bench_function(label, |b| {
        b.iter(|| key.sign_internal(&msg, SlhDsaRandomness::Deterministic, threads));
      });
    }
    let Ok(sig) = key.sign_chainweb(&hash, SlhDsaRandomness::Hedged) else {
      return;
    };
    group.sample_size(100);
    group.bench_function("verify", |b| {
      b.iter(|| verify_chainweb_slh_dsa(scheme, key.public_key(), hash.as_bytes(), &sig));
    });
    group.finish();
  }
}

criterion_group!(benches, slh_dsa);
criterion_main!(benches);

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use pactbox_crypto::{ed448_public_key, ed448_sign, ed25519_public_key, ed25519_sign, verify_ed448, verify_ed25519};

fn bench_ed448(c: &mut Criterion) {
  let msg = [0x42u8; 32];

  let sk25519 = [0x11u8; 32];
  let pk25519 = ed25519_public_key(&sk25519);
  let sig25519 = ed25519_sign(&sk25519, &msg);

  let sk448 = [0x22u8; 57];
  let pk448 = ed448_public_key(&sk448);
  let sig448 = ed448_sign(&sk448, &msg);

  let mut group = c.benchmark_group("eddsa");
  group.bench_function("ed25519_verify", |b| {
    b.iter(|| {
      assert!(verify_ed25519(
        black_box(&pk25519),
        black_box(&msg),
        black_box(&sig25519)
      ));
    });
  });
  group.bench_function("ed448_public_key", |b| {
    b.iter(|| black_box(ed448_public_key(black_box(&sk448))));
  });
  group.bench_function("ed448_sign", |b| {
    b.iter(|| black_box(ed448_sign(black_box(&sk448), black_box(&msg))));
  });
  group.bench_function("ed448_verify", |b| {
    b.iter(|| {
      assert!(verify_ed448(black_box(&pk448), black_box(&msg), black_box(&sig448)));
    });
  });
  group.finish();
}

criterion_group!(benches, bench_ed448);
criterion_main!(benches);

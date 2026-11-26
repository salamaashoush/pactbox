//! Criterion timings of every workload through our pipeline (command
//! decoding and verification, then the machine over in-memory SQLite with
//! free gas), plus parsing and checking coin-v5.
//!
//! `cargo bench -p kda-pact-bench -- coin-transfer` runs one workload.

use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use kda_pact_bench::fixtures::{pact_tests, read};
use kda_pact_bench::node::{Backend, Gas};
use kda_pact_bench::workload::Workload;

fn workloads(c: &mut Criterion) {
  let mut group = c.benchmark_group("pipeline");
  group.measurement_time(Duration::from_secs(8));
  for w in Workload::ALL {
    if w == Workload::DeployCorpus {
      continue;
    }
    let prepared = match w.prepare(w.default_ops().min(500), "criterion") {
      Ok(p) => p,
      Err(e) => panic!("{}: {e}", w.name()),
    };
    let mut node = match prepared.node(Backend::Sqlite, Gas::Free) {
      Ok(n) => n,
      Err(e) => panic!("{e}"),
    };
    let mut round = 0u64;
    group.bench_function(w.name(), |b| {
      b.iter_custom(|iters| {
        let fresh;
        let p = if w == Workload::Defpact {
          round += 1;
          fresh = match w.prepare(
            usize::try_from(iters).unwrap_or(usize::MAX),
            &format!("criterion-{round}"),
          ) {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
          };
          &fresh
        } else {
          &prepared
        };
        let start = Instant::now();
        for i in 0..iters {
          let i = usize::try_from(i).unwrap_or(0) % p.ops.len();
          if let Err(e) = p.run_op(&mut node, i) {
            panic!("{e}");
          }
        }
        start.elapsed()
      });
    });
  }
  group.finish();
}

fn frontend(c: &mut Criterion) {
  let dir = pact_tests().join("coin-v5");
  let coin = match read(&dir.join("coin-v5.pact")) {
    Ok(s) => s,
    Err(e) => panic!("{e}"),
  };
  let script = format!("(load \"fungible-v2.pact\")\n(load \"fungible-xchain-v1.pact\")\n{coin}");
  let name = dir.join("bench.repl").to_string_lossy().into_owned();
  let mut group = c.benchmark_group("frontend");
  group.bench_function("parse coin-v5", |b| {
    b.iter(|| kda_pact_syntax::parse(&coin, kda_pact_syntax::Entry::Program));
  });
  group.bench_function("check coin-v5 with its interfaces", |b| {
    b.iter(|| kda_pact_repl::check::check(&name, &script));
  });
  group.finish();
}

criterion_group!(benches, workloads, frontend);
criterion_main!(benches);

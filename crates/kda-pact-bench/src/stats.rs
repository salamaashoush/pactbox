//! Latency summaries in integer nanoseconds.

use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Samples(Vec<u64>);

/// What a run of operations took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Summary {
  pub count: u64,
  pub total_ns: u64,
  pub mean_ns: u64,
  pub p50_ns: u64,
  pub p90_ns: u64,
  pub p99_ns: u64,
  pub max_ns: u64,
}

impl Samples {
  pub fn push(&mut self, d: Duration) {
    self.0.push(u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
  }

  #[must_use]
  pub fn summary(&self) -> Summary {
    let mut s = self.0.clone();
    s.sort_unstable();
    let count = s.len() as u64;
    if count == 0 {
      return Summary::default();
    }
    let total_ns = s.iter().sum();
    let at = |permille: u64| s[usize::try_from((count - 1) * permille / 1000).unwrap_or(0)];
    Summary {
      count,
      total_ns,
      mean_ns: total_ns / count,
      p50_ns: at(500),
      p90_ns: at(900),
      p99_ns: at(990),
      max_ns: s[s.len() - 1],
    }
  }
}

impl Summary {
  /// Operations per second over the summed latencies.
  #[must_use]
  pub fn ops_per_sec(&self) -> u64 {
    if self.total_ns == 0 {
      return 0;
    }
    u64::try_from(u128::from(self.count) * 1_000_000_000 / u128::from(self.total_ns)).unwrap_or(u64::MAX)
  }
}

/// `ns` as microseconds with one decimal.
#[must_use]
pub fn micros(ns: u64) -> String {
  format!("{}.{}", ns / 1000, ns % 1000 / 100)
}

/// `a / b` with one decimal, for speed-up ratios.
#[must_use]
pub fn ratio(a: u64, b: u64) -> String {
  if b == 0 {
    return "-".to_owned();
  }
  let tenths = u128::from(a) * 10 / u128::from(b);
  format!("{}.{}", tenths / 10, tenths % 10)
}

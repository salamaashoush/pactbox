//! Prometheus metrics for the native indexer (`GET /metrics`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axum::Router;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use pactbox_chainweb_version::ChainId;

/// Live counters and per-chain gauges updated by [`crate::Writer`].
#[derive(Debug)]
pub struct Metrics {
  started: Instant,
  blocks_indexed: AtomicU64,
  transactions_indexed: AtomicU64,
  events_indexed: AtomicU64,
  reorgs: AtomicU64,
  balance_refreshes: AtomicU64,
  errors: AtomicU64,
  chains: Mutex<BTreeMap<ChainId, ChainGauge>>,
}

#[derive(Clone, Copy, Debug, Default)]
struct ChainGauge {
  indexed_height: u64,
  source_height: u64,
}

/// Point-in-time height progress for one chain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChainProgress {
  pub indexed_height: u64,
  pub source_height: u64,
}

impl ChainProgress {
  /// Blocks behind the source head on this chain.
  #[must_use]
  pub const fn lag(self) -> u64 {
    self.source_height.saturating_sub(self.indexed_height)
  }

  /// Whether the indexed head has reached the known source head.
  #[must_use]
  pub const fn is_synced(self) -> bool {
    self.indexed_height >= self.source_height
  }
}

/// Point-in-time snapshot of live indexer counters and per-chain heights.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
  pub uptime_secs: u64,
  pub blocks_indexed: u64,
  pub transactions_indexed: u64,
  pub events_indexed: u64,
  pub reorgs: u64,
  pub balance_refreshes: u64,
  pub errors: u64,
  pub chains: BTreeMap<ChainId, ChainProgress>,
}

impl Snapshot {
  /// Total blocks behind source heads across all tracked chains.
  #[must_use]
  pub fn total_lag(&self) -> u64 {
    self.chains.values().fold(0u64, |acc, c| acc.saturating_add(c.lag()))
  }

  /// Count of tracked chains whose indexed head has reached the source head.
  #[must_use]
  pub fn synced_chains(&self) -> usize {
    self.chains.values().filter(|c| c.is_synced()).count()
  }

  /// Lowest indexed height across tracked chains.
  #[must_use]
  pub fn min_indexed_height(&self) -> Option<u64> {
    self.chains.values().map(|c| c.indexed_height).min()
  }

  /// Highest indexed height across tracked chains.
  #[must_use]
  pub fn max_indexed_height(&self) -> Option<u64> {
    self.chains.values().map(|c| c.indexed_height).max()
  }

  /// Highest known source head across tracked chains.
  #[must_use]
  pub fn max_source_height(&self) -> Option<u64> {
    self.chains.values().map(|c| c.source_height).max()
  }

  /// Whether at least `expected_chains` chains are tracked and none lag.
  #[must_use]
  pub fn is_caught_up(&self, expected_chains: usize) -> bool {
    !self.chains.is_empty() && self.chains.len() >= expected_chains && self.total_lag() == 0
  }
}

impl Default for Metrics {
  fn default() -> Self {
    Self::new()
  }
}

impl Metrics {
  #[must_use]
  pub fn new() -> Self {
    Self {
      started: Instant::now(),
      blocks_indexed: AtomicU64::new(0),
      transactions_indexed: AtomicU64::new(0),
      events_indexed: AtomicU64::new(0),
      reorgs: AtomicU64::new(0),
      balance_refreshes: AtomicU64::new(0),
      errors: AtomicU64::new(0),
      chains: Mutex::new(BTreeMap::new()),
    }
  }

  pub fn record_commit(&self, chain: ChainId, blocks: u64, txs: u64, events: u64, head_height: u64) {
    self.blocks_indexed.fetch_add(blocks, Ordering::Relaxed);
    self.transactions_indexed.fetch_add(txs, Ordering::Relaxed);
    self.events_indexed.fetch_add(events, Ordering::Relaxed);
    if let Ok(mut map) = self.chains.lock() {
      let entry = map.entry(chain).or_default();
      entry.indexed_height = head_height;
      if entry.source_height < head_height {
        entry.source_height = head_height;
      }
    }
  }

  pub fn record_source_head(&self, chain: ChainId, source_height: u64) {
    if let Ok(mut map) = self.chains.lock() {
      map.entry(chain).or_default().source_height = source_height;
    }
  }

  pub fn record_reorg(&self, chain: ChainId, new_height: u64) {
    self.reorgs.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut map) = self.chains.lock() {
      map.entry(chain).or_default().indexed_height = new_height;
    }
  }

  pub fn record_refresh(&self, count: u64) {
    self.balance_refreshes.fetch_add(count, Ordering::Relaxed);
  }

  pub fn record_error(&self) {
    self.errors.fetch_add(1, Ordering::Relaxed);
  }

  #[must_use]
  pub fn blocks_indexed(&self) -> u64 {
    self.blocks_indexed.load(Ordering::Relaxed)
  }

  #[must_use]
  pub fn transactions_indexed(&self) -> u64 {
    self.transactions_indexed.load(Ordering::Relaxed)
  }

  #[must_use]
  pub fn reorgs(&self) -> u64 {
    self.reorgs.load(Ordering::Relaxed)
  }

  /// Captures a point-in-time snapshot of counters and per-chain heights.
  #[must_use]
  pub fn snapshot(&self) -> Snapshot {
    let chains = self.chains.lock().map_or_default(|map| {
      map
        .iter()
        .map(|(&chain, g)| {
          (
            chain,
            ChainProgress {
              indexed_height: g.indexed_height,
              source_height: g.source_height,
            },
          )
        })
        .collect()
    });
    Snapshot {
      uptime_secs: self.started.elapsed().as_secs(),
      blocks_indexed: self.blocks_indexed.load(Ordering::Relaxed),
      transactions_indexed: self.transactions_indexed.load(Ordering::Relaxed),
      events_indexed: self.events_indexed.load(Ordering::Relaxed),
      reorgs: self.reorgs.load(Ordering::Relaxed),
      balance_refreshes: self.balance_refreshes.load(Ordering::Relaxed),
      errors: self.errors.load(Ordering::Relaxed),
      chains,
    }
  }

  /// Renders all indexer counters and gauges in Prometheus 0.0.4 text format.
  #[must_use]
  pub fn render_prometheus(&self) -> String {
    let blocks = self.blocks_indexed.load(Ordering::Relaxed);
    let txs = self.transactions_indexed.load(Ordering::Relaxed);
    let events = self.events_indexed.load(Ordering::Relaxed);
    let reorgs = self.reorgs.load(Ordering::Relaxed);
    let refreshes = self.balance_refreshes.load(Ordering::Relaxed);
    let errors = self.errors.load(Ordering::Relaxed);
    let uptime_secs = self.started.elapsed().as_secs();

    let mut out = String::with_capacity(1024);
    let _ = writeln!(
      out,
      "# HELP indexer_blocks_indexed_total Total canonical blocks indexed\n\
       # TYPE indexer_blocks_indexed_total counter\n\
       indexer_blocks_indexed_total {blocks}\n\
       # HELP indexer_transactions_indexed_total Total transactions indexed\n\
       # TYPE indexer_transactions_indexed_total counter\n\
       indexer_transactions_indexed_total {txs}\n\
       # HELP indexer_events_indexed_total Total events indexed\n\
       # TYPE indexer_events_indexed_total counter\n\
       indexer_events_indexed_total {events}\n\
       # HELP indexer_reorgs_total Total chain reorganisations handled\n\
       # TYPE indexer_reorgs_total counter\n\
       indexer_reorgs_total {reorgs}\n\
       # HELP indexer_balance_refreshes_total Total account balance refreshes completed\n\
       # TYPE indexer_balance_refreshes_total counter\n\
       indexer_balance_refreshes_total {refreshes}\n\
       # HELP indexer_errors_total Total transient writer errors encountered\n\
       # TYPE indexer_errors_total counter\n\
       indexer_errors_total {errors}\n\
       # HELP indexer_uptime_seconds Seconds since the indexer started\n\
       # TYPE indexer_uptime_seconds gauge\n\
       indexer_uptime_seconds {uptime_secs}"
    );

    if let Ok(map) = self.chains.lock()
      && !map.is_empty()
    {
      out.push_str(
        "# HELP indexer_chain_head_height Latest indexed height per chain\n\
         # TYPE indexer_chain_head_height gauge\n",
      );
      for (chain, g) in &*map {
        let _ = writeln!(
          out,
          "indexer_chain_head_height{{chain=\"{}\"}} {}",
          chain.0, g.indexed_height
        );
      }
      out.push_str(
        "# HELP indexer_chain_lag_blocks Blocks behind source head per chain\n\
         # TYPE indexer_chain_lag_blocks gauge\n",
      );
      for (chain, g) in &*map {
        let lag = g.source_height.saturating_sub(g.indexed_height);
        let _ = writeln!(out, "indexer_chain_lag_blocks{{chain=\"{}\"}} {lag}", chain.0);
      }
    }
    out
  }
}

/// Mounts `GET /metrics` serving Prometheus text exposition format.
pub fn router(metrics: Arc<Metrics>) -> Router {
  Router::new()
    .route("/metrics", axum::routing::get(serve_metrics))
    .with_state(metrics)
}

async fn serve_metrics(State(metrics): State<Arc<Metrics>>) -> impl IntoResponse {
  (
    [(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
    metrics.render_prometheus(),
  )
}

#[cfg(test)]
mod tests {
  use std::path::PathBuf;

  use pactbox_chainweb_version::{ChainId, ChainwebVersion};

  use super::*;
  use crate::ingest::Config;

  #[test]
  fn prometheus_metrics_render_counters_and_lag() {
    let m = Metrics::new();
    m.record_source_head(ChainId(0), 100);
    m.record_commit(ChainId(0), 10, 25, 40, 80);
    m.record_reorg(ChainId(0), 75);
    m.record_refresh(3);
    m.record_error();

    let text = m.render_prometheus();
    assert!(text.contains("indexer_blocks_indexed_total 10\n"));
    assert!(text.contains("indexer_transactions_indexed_total 25\n"));
    assert!(text.contains("indexer_events_indexed_total 40\n"));
    assert!(text.contains("indexer_reorgs_total 1\n"));
    assert!(text.contains("indexer_balance_refreshes_total 3\n"));
    assert!(text.contains("indexer_errors_total 1\n"));
    assert!(text.contains("indexer_chain_head_height{chain=\"0\"} 75\n"));
    assert!(text.contains("indexer_chain_lag_blocks{chain=\"0\"} 25\n"));
  }

  #[test]
  fn snapshot_reports_lag_and_caught_up_state() {
    let m = Metrics::new();
    m.record_source_head(ChainId(0), 100);
    m.record_source_head(ChainId(1), 100);
    m.record_commit(ChainId(0), 100, 12, 30, 100);
    m.record_commit(ChainId(1), 80, 5, 10, 80);

    let snap = m.snapshot();
    assert_eq!(snap.blocks_indexed, 180);
    assert_eq!(snap.transactions_indexed, 17);
    assert_eq!(snap.events_indexed, 40);
    assert_eq!(snap.synced_chains(), 1);
    assert_eq!(snap.total_lag(), 20);
    assert_eq!(snap.min_indexed_height(), Some(80));
    assert_eq!(snap.max_indexed_height(), Some(100));
    assert!(!snap.is_caught_up(2));

    m.record_commit(ChainId(1), 20, 2, 4, 100);
    let snap = m.snapshot();
    assert_eq!(snap.synced_chains(), 2);
    assert_eq!(snap.total_lag(), 0);
    assert!(snap.is_caught_up(2));
  }

  #[test]
  fn config_from_genesis_starts_at_genesis_height() {
    let v = ChainwebVersion::mainnet01();
    let mut cfg = Config::new(PathBuf::from("index.db"), v.clone());
    assert!(cfg.floor(ChainId(0)).is_some_and(|h| h > 0));
    cfg.from_genesis = true;
    assert_eq!(cfg.floor(ChainId(0)), Some(0));
    assert_eq!(cfg.floor(ChainId(10)), v.genesis_height(ChainId(10)));
  }
}

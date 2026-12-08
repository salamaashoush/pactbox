//! The node's metrics, served as Prometheus's text exposition format at
//! `GET /metrics` on the service API: each chain's executed and followed
//! height, blocks run and refused with how long running them took, each
//! chain's pending transactions, the peers known and in session, and the
//! requests the service and P2P APIs answered and the node sent to peers.
//!
//! Durations are counted in whole microseconds, so nothing here needs
//! floating point.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::routing::get;
use pactbox_chainweb_rest::http::typed;
use pactbox_chainweb_sync::{Peers, Requests};
use pactbox_chainweb_version::ChainId;

/// Upper bounds of the block execution histogram's buckets, in
/// microseconds.
const BUCKETS: [u64; 8] = [1_000, 5_000, 10_000, 50_000, 100_000, 500_000, 1_000_000, 5_000_000];

#[derive(Clone, Debug, Default)]
struct Execution {
  count: u64,
  micros: u64,
  /// Blocks at or under each of [`BUCKETS`].
  buckets: [u64; BUCKETS.len()],
  refused: u64,
}

/// What the node counts, shared by its threads.
#[derive(Debug, Default)]
pub struct Metrics {
  executions: Mutex<BTreeMap<ChainId, Execution>>,
  followed: Mutex<BTreeMap<ChainId, u64>>,
  requests: Mutex<BTreeMap<(&'static str, u16), u64>>,
  sent: AtomicU64,
  refused: AtomicU64,
  peers: Mutex<Option<Peers>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
  m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the node's thread knows at the moment of a scrape.
#[derive(Clone, Debug, Default)]
pub(crate) struct Scrape {
  pub executed: BTreeMap<ChainId, u64>,
  pub pending: BTreeMap<ChainId, usize>,
}

impl Metrics {
  #[must_use]
  pub fn new() -> Arc<Self> {
    Arc::new(Self::default())
  }

  /// A block of `chain` run in `took`.
  pub fn executed(&self, chain: ChainId, took: Duration) {
    let micros = u64::try_from(took.as_micros()).unwrap_or(u64::MAX);
    let mut all = lock(&self.executions);
    let e = all.entry(chain).or_default();
    e.count += 1;
    e.micros = e.micros.saturating_add(micros);
    for (bound, n) in BUCKETS.iter().zip(&mut e.buckets) {
      if micros <= *bound {
        *n += 1;
      }
    }
  }

  /// A block of `chain` Pact refused.
  pub fn refused(&self, chain: ChainId) {
    lock(&self.executions).entry(chain).or_default().refused += 1;
  }

  /// The cut the node was last handed, by height per chain.
  pub fn followed(&self, heights: impl IntoIterator<Item = (ChainId, u64)>) {
    *lock(&self.followed) = heights.into_iter().collect();
  }

  /// A request `api` answered with `status`.
  pub fn answered(&self, api: &'static str, status: StatusCode) {
    *lock(&self.requests).entry((api, status.as_u16())).or_default() += 1;
  }

  /// The requests the node has sent to peers so far.
  pub fn sent(&self, requests: Requests) {
    self.sent.store(requests.sent, Ordering::Relaxed);
    self.refused.store(requests.refused, Ordering::Relaxed);
  }

  /// The peer database whose size is reported.
  pub fn watch_peers(&self, peers: Peers) {
    *lock(&self.peers) = Some(peers);
  }

  /// The exposition, with what the node's thread knows now.
  pub(crate) fn render(&self, now: &Scrape) -> String {
    let mut out = String::new();
    let o = &mut out;
    let name = "chainweb_block_height";
    family(
      o,
      name,
      "gauge",
      "The height of the last block the node ran on each chain.",
    );
    for (chain, h) in &now.executed {
      line(o, format_args!("{name}{{chain=\"{chain}\"}} {h}"));
    }
    let name = "chainweb_cut_height";
    family(
      o,
      name,
      "gauge",
      "The height of each chain's block in the cut the node follows.",
    );
    for (chain, h) in lock(&self.followed).iter() {
      line(o, format_args!("{name}{{chain=\"{chain}\"}} {h}"));
    }
    let executions = lock(&self.executions).clone();
    let name = "chainweb_blocks_refused_total";
    family(o, name, "counter", "Blocks Pact refused, by chain.");
    for (chain, e) in &executions {
      line(o, format_args!("{name}{{chain=\"{chain}\"}} {}", e.refused));
    }
    let name = "chainweb_block_execution_microseconds";
    family(o, name, "histogram", "How long running a block took, by chain.");
    for (chain, e) in &executions {
      for (bound, n) in BUCKETS.iter().zip(&e.buckets) {
        line(o, format_args!("{name}_bucket{{chain=\"{chain}\",le=\"{bound}\"}} {n}"));
      }
      line(
        o,
        format_args!("{name}_bucket{{chain=\"{chain}\",le=\"+Inf\"}} {}", e.count),
      );
      line(o, format_args!("{name}_sum{{chain=\"{chain}\"}} {}", e.micros));
      line(o, format_args!("{name}_count{{chain=\"{chain}\"}} {}", e.count));
    }
    let name = "chainweb_mempool_pending";
    family(o, name, "gauge", "Transactions pending in each chain's mempool.");
    for (chain, n) in &now.pending {
      line(o, format_args!("{name}{{chain=\"{chain}\"}} {n}"));
    }
    if let Some(peers) = lock(&self.peers).as_ref() {
      let db = peers.lock();
      let name = "chainweb_peers";
      family(o, name, "gauge", "Peers in the peer database.");
      line(o, format_args!("{name} {}", db.entries().len()));
      let name = "chainweb_peer_sessions";
      family(o, name, "gauge", "Sessions open with peers, over every P2P network.");
      let sessions: u64 = db.entries().iter().map(|e| u64::from(e.active_sessions)).sum();
      line(o, format_args!("{name} {sessions}"));
    }
    let name = "chainweb_http_requests_total";
    family(
      o,
      name,
      "counter",
      "Requests the service and P2P APIs answered, by status.",
    );
    for ((api, status), n) in lock(&self.requests).iter() {
      line(o, format_args!("{name}{{api=\"{api}\",status=\"{status}\"}} {n}"));
    }
    let name = "chainweb_peer_requests_total";
    family(
      o,
      name,
      "counter",
      "Requests the node sent to peers, and those the peers refused.",
    );
    line(
      o,
      format_args!("{name}{{result=\"sent\"}} {}", self.sent.load(Ordering::Relaxed)),
    );
    line(
      o,
      format_args!("{name}{{result=\"refused\"}} {}", self.refused.load(Ordering::Relaxed)),
    );
    out
  }
}

fn family(out: &mut String, name: &str, kind: &str, help: &str) {
  let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} {kind}");
}

fn line(out: &mut String, text: std::fmt::Arguments<'_>) {
  let _ = out.write_fmt(text);
  out.push('\n');
}

/// Counts every response of `router` under `api`.
pub(crate) fn counted(router: Router, api: &'static str, metrics: Arc<Metrics>) -> Router {
  router.layer(axum::middleware::from_fn(move |req: Request, next: Next| {
    let metrics = Arc::clone(&metrics);
    async move {
      let response = next.run(req).await;
      metrics.answered(api, response.status());
      response
    }
  }))
}

/// `GET /metrics`, scraping `node` directly.
pub(crate) fn router(scrape: Arc<dyn Fn() -> String + Send + Sync>) -> Router {
  Router::new().route(
    "/metrics",
    get(move || {
      let scrape = Arc::clone(&scrape);
      async move {
        let text = tokio::task::spawn_blocking(move || scrape()).await;
        match text {
          Ok(text) => typed(StatusCode::OK, "text/plain; version=0.0.4; charset=utf-8", text),
          Err(_) => typed(
            StatusCode::SERVICE_UNAVAILABLE,
            "text/plain;charset=utf-8",
            Body::empty(),
          ),
        }
      }
    }),
  )
}

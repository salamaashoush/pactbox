//! The P2P API's rate limits, as Chainweb configures them by default
//! (`defaultThrottlingConfig`, `mkThrottler`, wai-middleware-throttle): a
//! token bucket per client address for each of three throttles, every
//! request that one selects drawing from its bucket. A bucket holds four
//! seconds' worth of requests and refills at the throttle's rate; one that
//! is empty refuses the request with a 429. Buckets live in a cache whose
//! entries expire 30 seconds after they were made, used or not, so a
//! client's bucket starts full again every 30 seconds.
//!
//! The throttles apply outermost first: `PUT` to a `peer` endpoint, then
//! anything under `mempool`, then every request.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{Method, StatusCode};
use axum::response::Response;

use crate::http::typed;

/// How long a bucket lives in the cache.
const EXPIRY: Duration = Duration::from_secs(30);
/// Maximum distinct client IP buckets retained per throttle to bound memory
/// under distributed/spoofed floods.
const MAX_TRACKED_CLIENTS: usize = 16_384;
/// Minimum interval between opportunistic full-table sweeps of expired buckets.
const PRUNE_INTERVAL: Duration = Duration::from_secs(1);

/// Which requests a throttle draws on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selects {
  /// `PUT` with a `peer` segment (`mkPutPeerThrottler`).
  PutPeer,
  /// A `mempool` segment (`mkMempoolThrottler`).
  Mempool,
  /// Every request (`mkGenericThrottler`).
  All,
}

impl Selects {
  fn applies(self, method: &Method, segments: &[String]) -> bool {
    match self {
      Self::PutPeer => method == Method::PUT && segments.iter().any(|s| s == "peer"),
      Self::Mempool => segments.iter().any(|s| s == "mempool"),
      Self::All => true,
    }
  }
}

#[derive(Clone, Copy, Debug)]
struct Bucket {
  made: Instant,
  /// When the bucket would be full again: each request pushes it one
  /// interval later.
  full_at: Instant,
}

#[derive(Debug)]
struct BucketTable {
  entries: BTreeMap<IpAddr, Bucket>,
  last_prune: Option<Instant>,
}

#[derive(Debug)]
struct Throttle {
  selects: Selects,
  /// The time a request's token takes to come back.
  interval: Duration,
  /// Requests a full bucket holds.
  burst: u32,
  buckets: Mutex<BucketTable>,
}

impl Throttle {
  /// `rate` requests a second, a bucket of four times as many. A zero
  /// rate refuses every request it selects.
  fn new(selects: Selects, rate: u32) -> Self {
    Self {
      selects,
      interval: Duration::from_secs(1).checked_div(rate).unwrap_or(Duration::ZERO),
      burst: rate.saturating_mul(4),
      buckets: Mutex::new(BucketTable {
        entries: BTreeMap::new(),
        last_prune: None,
      }),
    }
  }

  fn allow(&self, client: IpAddr, now: Instant) -> bool {
    if self.burst == 0 {
      return false;
    }
    let mut table = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
    if table
      .entries
      .get(&client)
      .is_none_or(|b| now.duration_since(b.made) >= EXPIRY)
    {
      let should_prune = table.entries.len() >= MAX_TRACKED_CLIENTS
        || table
          .last_prune
          .is_none_or(|t| now.saturating_duration_since(t) >= PRUNE_INTERVAL);
      if should_prune {
        table.entries.retain(|_, b| now.duration_since(b.made) < EXPIRY);
        table.last_prune = Some(now);
      }
      if table.entries.len() >= MAX_TRACKED_CLIENTS
        && !table.entries.contains_key(&client)
        && let Some(oldest) = table.entries.iter().min_by_key(|(_, b)| b.made).map(|(ip, _)| *ip)
      {
        table.entries.remove(&oldest);
      }
      table.entries.insert(
        client,
        Bucket {
          made: now,
          full_at: now,
        },
      );
    }
    let Some(bucket) = table.entries.get_mut(&client) else {
      return true;
    };
    let full_at = bucket.full_at.max(now);
    let used = full_at.duration_since(now) + self.interval;
    if used > self.interval * self.burst {
      return false;
    }
    bucket.full_at = full_at + self.interval;
    true
  }
}

/// The P2P API's three throttles.
#[derive(Debug)]
pub struct Throttles(Vec<Throttle>);

impl Default for Throttles {
  /// Chainweb's defaults: 11 `PUT`s to `peer` a second (one for each P2P
  /// network), 20 mempool requests and 50 requests in all.
  fn default() -> Self {
    Self::new(11, 20, 50)
  }
}

impl Throttles {
  /// Requests a second for each throttle.
  #[must_use]
  pub fn new(put_peer: u32, mempool: u32, all: u32) -> Self {
    Self(vec![
      Throttle::new(Selects::PutPeer, put_peer),
      Throttle::new(Selects::Mempool, mempool),
      Throttle::new(Selects::All, all),
    ])
  }

  /// Whether a request from `client` may go through, drawing on each
  /// throttle that selects it until one refuses.
  #[must_use]
  pub fn allow(&self, client: IpAddr, method: &Method, segments: &[String], now: Instant) -> bool {
    self
      .0
      .iter()
      .filter(|t| t.selects.applies(method, segments))
      .all(|t| t.allow(client, now))
  }
}

/// wai-middleware-throttle's refusal.
#[must_use]
pub(crate) fn too_many_requests() -> Response {
  typed(
    StatusCode::TOO_MANY_REQUESTS,
    "application/json",
    "{\"message\":\"Too many requests.\"}",
  )
}

#[cfg(test)]
mod tests {
  use std::net::Ipv4Addr;

  use super::*;

  fn path(p: &str) -> Vec<String> {
    p.split('/').map(str::to_owned).collect()
  }

  #[test]
  fn a_full_bucket_holds_four_seconds_and_refills_at_the_rate() {
    let throttles = Throttles::default();
    let (a, b) = (IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)), IpAddr::V4(Ipv4Addr::LOCALHOST));
    let cut = path("chainweb/0.0/development/cut");
    let t0 = Instant::now();
    for _ in 0..200 {
      assert!(throttles.allow(a, &Method::GET, &cut, t0));
    }
    assert!(!throttles.allow(a, &Method::GET, &cut, t0));
    // Another client has its own bucket.
    assert!(throttles.allow(b, &Method::GET, &cut, t0));
    // One token comes back every 20 ms.
    assert!(!throttles.allow(a, &Method::GET, &cut, t0 + Duration::from_millis(19)));
    assert!(throttles.allow(a, &Method::GET, &cut, t0 + Duration::from_millis(20)));
    assert!(!throttles.allow(a, &Method::GET, &cut, t0 + Duration::from_millis(20)));
    // The cache forgets the bucket 30 seconds after making it.
    for _ in 0..200 {
      assert!(throttles.allow(a, &Method::GET, &cut, t0 + EXPIRY));
    }
  }

  #[test]
  fn peer_announcements_and_mempools_have_tighter_buckets() {
    let throttles = Throttles::default();
    let a = IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4));
    let t0 = Instant::now();
    let peer = path("chainweb/0.0/development/cut/peer");
    for _ in 0..44 {
      assert!(throttles.allow(a, &Method::PUT, &peer, t0));
    }
    assert!(!throttles.allow(a, &Method::PUT, &peer, t0));
    assert!(throttles.allow(a, &Method::GET, &peer, t0));
    let pending = path("chainweb/0.0/development/chain/0/mempool/getPending");
    for _ in 0..80 {
      assert!(throttles.allow(a, &Method::POST, &pending, t0));
    }
    assert!(!throttles.allow(a, &Method::POST, &pending, t0));
  }

  #[test]
  fn a_zero_rate_refuses_without_panicking() {
    let throttles = Throttles::new(0, 20, 50);
    let a = IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4));
    let t0 = Instant::now();
    let peer = path("chainweb/0.0/development/cut/peer");
    assert!(!throttles.allow(a, &Method::PUT, &peer, t0));
    assert!(throttles.allow(a, &Method::GET, &peer, t0));
    let closed = Throttles::new(0, 0, 0);
    assert!(!closed.allow(a, &Method::GET, &peer, t0));
  }

  #[test]
  fn tracked_client_table_stays_bounded_under_ip_flood() {
    let throttle = Throttle::new(Selects::All, 50);
    let t0 = Instant::now();
    let total = u32::try_from(MAX_TRACKED_CLIENTS)
      .unwrap_or(u32::MAX)
      .saturating_add(250);
    for i in 0..total {
      let ip = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + i));
      assert!(throttle.allow(ip, t0));
    }
    let table = throttle.buckets.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(table.entries.len() <= MAX_TRACKED_CLIENTS);
  }
}

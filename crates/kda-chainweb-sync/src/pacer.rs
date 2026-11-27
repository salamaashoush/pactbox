//! Pacing requests to a node by what its responses say.
//!
//! chainweb-node publishes no quota: its throttle (`mkThrottler`, from
//! `wai-middleware-throttle`) is a token bucket per client address,
//! refilled over a one-second period, and a request over it gets a bare
//! 429 with no `Retry-After` and no rate-limit headers. A gateway in front
//! of a node may send either. So the pacer reads a quota when a response
//! carries one (`RateLimit-Remaining`/`RateLimit-Reset`, their `X-`
//! forms, or the structured `RateLimit` field) and spreads the remaining
//! requests over the window; honours `Retry-After`; and otherwise
//! measures: requests go out back to back until the node refuses one, the
//! gap between requests then becomes the period over the number sent in
//! it, doubling on each further refusal and narrowing again while
//! requests succeed. A pacer for a node whose throttle is known
//! ([`Pacer::at_most`]) never narrows below that node's rate.
//!
//! Time is the caller's monotonic clock in milliseconds, since
//! `wasm32-unknown-unknown` has no `Instant`; `monotonic_ms` is that
//! clock natively.

use std::collections::VecDeque;
use std::time::Duration;

/// chainweb-node's throttle period: its token buckets refill over one
/// second (`throttleSettingsPeriod = 1_000_000` microseconds).
const THROTTLE_PERIOD: Duration = Duration::from_secs(1);
/// The longest wait after refusals without `Retry-After`.
const MAX_BACKOFF: Duration = Duration::from_secs(64);

/// What a response said about the rate it may be sent at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observed {
  /// The node refused the request for its rate (429) or was unavailable
  /// (503).
  pub refused: bool,
  pub retry_after: Option<Duration>,
  /// Requests left in the current window, and when it resets.
  pub quota: Option<(u64, Duration)>,
}

impl Observed {
  /// Reads a response's status and headers; `header` looks a header up by
  /// its lower-case name. `unix_now` is the wall clock in seconds, for an
  /// `X-RateLimit-Reset` given as a time rather than a delay.
  #[must_use]
  pub fn read(status: u16, header: impl Fn(&str) -> Option<String>, unix_now: u64) -> Self {
    let number = |name: &str| header(name).and_then(|v| v.trim().parse::<u64>().ok());
    let reset = |seconds: u64| {
      // Some gateways send the reset as a POSIX time, not a delay.
      if seconds > 1_000_000_000 {
        Duration::from_secs(seconds.saturating_sub(unix_now))
      } else {
        Duration::from_secs(seconds)
      }
    };
    let quota = match (number("ratelimit-remaining"), number("ratelimit-reset")) {
      (Some(r), Some(t)) => Some((r, reset(t))),
      _ => match (number("x-ratelimit-remaining"), number("x-ratelimit-reset")) {
        (Some(r), Some(t)) => Some((r, reset(t))),
        _ => header("ratelimit").and_then(|v| structured(&v)),
      },
    };
    Self {
      refused: status == 429 || status == 503,
      retry_after: number("retry-after").map(Duration::from_secs),
      quota,
    }
  }
}

/// The structured `RateLimit` field: `"policy";r=<remaining>;t=<reset>`.
fn structured(value: &str) -> Option<(u64, Duration)> {
  let mut remaining = None;
  let mut reset = None;
  for param in value.split([';', ',']) {
    match param.trim().split_once('=') {
      Some(("r", v)) => remaining = v.trim().parse().ok(),
      Some(("t", v)) => reset = v.trim().parse().ok().map(Duration::from_secs),
      _ => {},
    }
  }
  Some((remaining?, reset?))
}

#[derive(Debug, Default)]
pub struct Pacer {
  /// The least time between two requests.
  gap: Duration,
  /// The gap never narrows below this.
  floor: Duration,
  /// No request before this, on the caller's clock.
  not_before: Option<Duration>,
  backoff: Duration,
  /// When the requests of the last throttle period went out.
  recent: VecDeque<Duration>,
}

impl Pacer {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// A pacer that sends at most `per_second` requests a second.
  #[must_use]
  pub fn at_most(per_second: u32) -> Self {
    let floor = THROTTLE_PERIOD / per_second.max(1);
    Self {
      gap: floor,
      floor,
      ..Self::default()
    }
  }

  /// How long to wait at `now_ms` before sending the next request.
  #[must_use]
  pub fn delay(&self, now_ms: u64) -> Duration {
    let now = Duration::from_millis(now_ms);
    let after_last = self.recent.back().map(|&t| t + self.gap);
    [self.not_before, after_last]
      .into_iter()
      .flatten()
      .max()
      .map_or(Duration::ZERO, |at| at.saturating_sub(now))
  }

  /// Records a request sent at `now_ms`.
  pub fn sent(&mut self, now_ms: u64) {
    let now = Duration::from_millis(now_ms);
    while self
      .recent
      .front()
      .is_some_and(|&t| now.saturating_sub(t) > THROTTLE_PERIOD)
    {
      self.recent.pop_front();
    }
    self.recent.push_back(now);
  }

  /// Learns from the response to the request last sent, received at
  /// `now_ms`.
  pub fn observe(&mut self, now_ms: u64, observed: Observed) {
    let now = Duration::from_millis(now_ms);
    if observed.refused {
      self.backoff = (self.backoff * 2).clamp(THROTTLE_PERIOD, MAX_BACKOFF);
      self.not_before = Some(now + observed.retry_after.unwrap_or(self.backoff));
      self.gap = if self.gap.is_zero() {
        THROTTLE_PERIOD / u32::try_from(self.recent.len().max(1)).unwrap_or(u32::MAX)
      } else {
        (self.gap * 2).min(MAX_BACKOFF)
      };
      return;
    }
    self.backoff = Duration::ZERO;
    if let Some(after) = observed.retry_after {
      self.not_before = Some(now + after);
    }
    match observed.quota {
      Some((0, reset)) => self.not_before = Some(now + reset),
      Some((remaining, reset)) => {
        self.gap = reset / u32::try_from(remaining.saturating_add(1)).unwrap_or(u32::MAX);
      },
      None => {
        self.gap = self.gap * 7 / 8;
        if self.gap < Duration::from_millis(1) {
          self.gap = Duration::ZERO;
        }
      },
    }
    self.gap = self.gap.max(self.floor);
  }
}

/// Milliseconds on a monotonic clock that starts at the process's first
/// reading.
#[cfg(feature = "native")]
#[must_use]
pub fn monotonic_ms() -> u64 {
  static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
  let start = *START.get_or_init(std::time::Instant::now);
  u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(feature = "native")]
#[must_use]
pub fn unix_seconds() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::SystemTime::UNIX_EPOCH)
    .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
  use super::*;

  fn headers(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let pairs: Vec<(String, String)> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    move |name| pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
  }

  #[test]
  fn a_known_rate_is_a_floor() {
    let t0 = 5_000;
    let mut p = Pacer::at_most(50);
    assert_eq!(p.delay(t0), Duration::ZERO);
    for i in 0..20 {
      let t = t0 + i * 20;
      p.sent(t);
      p.observe(t, Observed::default());
    }
    assert_eq!(p.gap, Duration::from_millis(20));
    let last = t0 + 380;
    assert_eq!(p.delay(last), Duration::from_millis(20));
  }

  #[test]
  fn reads_quotas_in_every_spelling() {
    let ietf = Observed::read(
      200,
      headers(&[("ratelimit-remaining", "9"), ("ratelimit-reset", "30")]),
      0,
    );
    assert_eq!(ietf.quota, Some((9, Duration::from_secs(30))));
    let legacy = Observed::read(
      200,
      headers(&[("x-ratelimit-remaining", "4"), ("x-ratelimit-reset", "1700000010")]),
      1_700_000_000,
    );
    assert_eq!(legacy.quota, Some((4, Duration::from_secs(10))));
    let field = Observed::read(200, headers(&[("ratelimit", "\"default\";r=50;t=30")]), 0);
    assert_eq!(field.quota, Some((50, Duration::from_secs(30))));
    let refused = Observed::read(429, headers(&[("retry-after", "3")]), 0);
    assert!(refused.refused);
    assert_eq!(refused.retry_after, Some(Duration::from_secs(3)));
    assert_eq!(Observed::read(200, headers(&[]), 0), Observed::default());
  }

  #[test]
  fn a_quota_spreads_the_remaining_requests_over_the_window() {
    let t0 = 5_000;
    let mut p = Pacer::new();
    p.sent(t0);
    p.observe(
      t0,
      Observed {
        quota: Some((9, Duration::from_secs(10))),
        ..Observed::default()
      },
    );
    assert_eq!(p.delay(t0), Duration::from_secs(1));
    p.observe(
      t0,
      Observed {
        quota: Some((0, Duration::from_secs(7))),
        ..Observed::default()
      },
    );
    assert_eq!(p.delay(t0), Duration::from_secs(7));
  }

  #[test]
  fn refusals_without_headers_measure_the_rate_and_back_off() {
    let t0 = 5_000;
    let mut p = Pacer::new();
    assert_eq!(p.delay(t0), Duration::ZERO);
    for i in 0..4 {
      p.sent(t0 + i * 10);
      p.observe(t0 + i * 10, Observed::default());
    }
    let refused = t0 + 40;
    p.observe(
      refused,
      Observed {
        refused: true,
        ..Observed::default()
      },
    );
    // Four requests went out in the throttle period: one every 250 ms,
    // after waiting out the period.
    assert_eq!(p.gap, Duration::from_millis(250));
    assert_eq!(p.delay(refused), THROTTLE_PERIOD);
    p.observe(
      refused,
      Observed {
        refused: true,
        retry_after: Some(Duration::from_secs(5)),
        quota: None,
      },
    );
    assert_eq!(p.gap, Duration::from_millis(500));
    assert_eq!(p.delay(refused), Duration::from_secs(5));
    let later = refused + 5_000;
    p.sent(later);
    p.observe(later, Observed::default());
    assert_eq!(p.gap, Duration::from_millis(437) + Duration::from_micros(500));
  }
}

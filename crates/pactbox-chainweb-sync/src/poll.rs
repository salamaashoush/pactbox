//! How long to wait between polls for a sent command's result: once at
//! once, then doubling from a first wait up to a ceiling, until a deadline
//! (the command's TTL, or the caller's limit). One schedule for every
//! client: the deploy driver natively, the JavaScript client in a browser.

/// The waits between polls, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollSchedule {
  pub first_ms: u64,
  pub max_ms: u64,
}

impl PollSchedule {
  /// A public network's: a second, doubling to sixteen. Blocks come every
  /// thirty seconds, so polling faster only spends the node's rate limit.
  pub const PUBLIC: Self = Self {
    first_ms: 1_000,
    max_ms: 16_000,
  };

  /// A local network's, which seals a block as soon as a command arrives.
  pub const LOCAL: Self = Self {
    first_ms: 100,
    max_ms: 100,
  };

  /// The wait before poll `attempt` (the first is attempt 0, sent at
  /// once) at `now_ms`, or `None` once that wait would end past
  /// `deadline_ms`.
  #[must_use]
  pub fn wait(&self, attempt: u32, now_ms: u64, deadline_ms: Option<u64>) -> Option<u64> {
    let wait = match attempt {
      0 => 0,
      n => self
        .first_ms
        .saturating_mul(1_u64.checked_shl(n - 1).unwrap_or(u64::MAX))
        .min(self.max_ms),
    };
    match deadline_ms {
      Some(d) if now_ms.saturating_add(wait) > d => None,
      _ => Some(wait),
    }
  }
}

#[cfg(test)]
mod tests {
  use super::PollSchedule;

  #[test]
  fn waits_double_to_the_ceiling_until_the_deadline() {
    let waits: Vec<Option<u64>> = (0..8).map(|a| PollSchedule::PUBLIC.wait(a, 0, None)).collect();
    assert_eq!(waits, [0, 1_000, 2_000, 4_000, 8_000, 16_000, 16_000, 16_000].map(Some));
    assert_eq!(PollSchedule::LOCAL.wait(5, 0, None), Some(100));
    assert_eq!(PollSchedule::PUBLIC.wait(64, 0, None), Some(16_000));
    assert_eq!(PollSchedule::PUBLIC.wait(3, 10_000, Some(14_000)), Some(4_000));
    assert_eq!(PollSchedule::PUBLIC.wait(3, 10_001, Some(14_000)), None);
  }
}

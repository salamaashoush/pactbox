//! When a development network produces blocks: the policy of devnet's
//! mining trigger (`devnet/nix/pkgs/mining-trigger`), driven by the
//! transactions a mempool takes in and the cuts a network moves to rather
//! than by a proxy in front of `/send`.
//!
//! A transaction on a chain asks for that chain to get the confirmation
//! count of blocks, plus one that takes it in. Transactions arriving within
//! the batch period of the first are taken together. Then the chains owing
//! blocks each get one, two at the first round after new transactions
//! (the first flushes work built before they arrived), and another every
//! confirmation period until none is owed, the blocks of a round a cooldown
//! apart. With nothing happening for the idle period, every chain gets a
//! block. A service starts with two blocks on every chain.
//!
//! The trigger asks chainweb-mining-client for one block on a random chain
//! every 0.616 idle periods, which the client's on-demand worker and the
//! braiding of the chains turn into about one block height a period; the
//! producers here make blocks themselves, so an idle period is that one
//! height.
//!
//! The state machine reads no clock: every call takes the time, as a
//! duration since any fixed point, so a producer can run it on the system
//! clock or on a simulated one.

use std::collections::BTreeMap;
use std::time::Duration;

use pactbox_chainweb_version::ChainId;

/// The trigger's knobs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiningPolicy {
  /// How long to wait for more transactions after the first.
  pub batch_period: Duration,
  /// Blocks after the one that takes a transaction in; with none, a
  /// batch gets that one block alone.
  pub confirmations: u64,
  /// The time between rounds of confirmation blocks.
  pub confirmation_period: Duration,
  /// How long the network may sit without blocks or transactions before
  /// a block height is produced anyway; zero for never.
  pub idle_period: Duration,
  /// The least time between two blocks of a round.
  pub cooldown: Duration,
}

impl MiningPolicy {
  /// The mining trigger's defaults.
  #[must_use]
  pub const fn devnet() -> Self {
    Self {
      batch_period: Duration::from_millis(50),
      confirmations: 5,
      confirmation_period: Duration::from_secs(1),
      idle_period: Duration::from_secs(10),
      cooldown: Duration::from_millis(50),
    }
  }

  /// One block for each batch of transactions, as soon as it arrives,
  /// and no other: what a script stepping through transactions expects.
  #[must_use]
  pub const fn immediate() -> Self {
    Self {
      batch_period: Duration::ZERO,
      confirmations: 0,
      confirmation_period: Duration::ZERO,
      idle_period: Duration::ZERO,
      cooldown: Duration::ZERO,
    }
  }
}

/// What a producer does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MiningStep {
  /// Produce a block on each of these chains now.
  Produce(Vec<ChainId>),
  /// Nothing to do before this time, unless a transaction or a cut comes
  /// first.
  Wait(Duration),
  /// Nothing to do until a transaction or a cut comes.
  Rest,
}

/// Blocks of one round still to produce.
#[derive(Clone, Debug)]
struct Round {
  chains: Vec<ChainId>,
  left: u64,
}

/// The trigger's state.
#[derive(Clone, Debug)]
pub struct MiningSchedule {
  policy: MiningPolicy,
  chains: Vec<ChainId>,
  /// Blocks each chain is owed.
  owed: BTreeMap<ChainId, u64>,
  /// When the next round starts, while blocks are owed.
  next_round: Option<Duration>,
  /// Transactions arrived since the last round.
  flush: bool,
  round: Option<Round>,
  /// The earliest time of the next block of a round, after the cooldown.
  ready: Duration,
  /// The last transaction, round or cut, from which the idle period runs.
  active: Duration,
}

impl MiningSchedule {
  /// A schedule over `chains`, with nothing owed, idle from `now`.
  #[must_use]
  pub fn new(policy: MiningPolicy, chains: Vec<ChainId>, now: Duration) -> Self {
    Self {
      policy,
      chains,
      owed: BTreeMap::new(),
      next_round: None,
      flush: false,
      round: None,
      ready: now,
      active: now,
    }
  }

  #[must_use]
  pub fn policy(&self) -> &MiningPolicy {
    &self.policy
  }

  /// A service starting: two blocks on every chain.
  pub fn start(&mut self) {
    self.round = Some(Round {
      chains: self.chains.clone(),
      left: 2,
    });
  }

  /// A transaction taken into `chain`'s mempool at `now`.
  pub fn inserted(&mut self, chain: ChainId, now: Duration) {
    let owed = self.policy.confirmations.saturating_add(1);
    let entry = self.owed.entry(chain).or_default();
    *entry = (*entry).max(owed);
    let due = now.saturating_add(self.policy.batch_period);
    self.next_round = Some(self.next_round.map_or(due, |t| t.min(due)));
    self.flush = true;
    self.active = now;
  }

  /// The network moved to a new cut at `now`, by a block of this
  /// schedule's or any other.
  pub fn advanced(&mut self, now: Duration) {
    self.active = self.active.max(now);
  }

  /// Whether transactions are still owed blocks.
  #[must_use]
  pub fn pending(&self) -> bool {
    self.round.is_some() || !self.owed.is_empty()
  }

  /// What to do at `now`.
  pub fn step(&mut self, now: Duration) -> MiningStep {
    if self.round.is_none()
      && let Some(at) = self.next_round
      && now >= at.max(self.ready)
    {
      self.start_round(now);
    }
    if let Some(round) = &mut self.round {
      if now < self.ready {
        return MiningStep::Wait(self.ready);
      }
      round.left -= 1;
      let chains = if round.left == 0 {
        self.round.take().map(|r| r.chains).unwrap_or_default()
      } else {
        round.chains.clone()
      };
      self.ready = now.saturating_add(self.policy.cooldown);
      self.active = now;
      return MiningStep::Produce(chains);
    }
    let idle = (!self.policy.idle_period.is_zero()).then(|| self.active.saturating_add(self.policy.idle_period));
    if let Some(at) = idle
      && now >= at
    {
      self.active = now;
      return MiningStep::Produce(self.chains.clone());
    }
    let round = self.next_round.map(|t| t.max(self.ready));
    match (round, idle) {
      (Some(a), Some(b)) => MiningStep::Wait(a.min(b)),
      (Some(t), None) | (None, Some(t)) => MiningStep::Wait(t),
      (None, None) => MiningStep::Rest,
    }
  }

  /// Takes a round off what is owed: two blocks on every chain owing any
  /// after new transactions, one otherwise.
  fn start_round(&mut self, now: Duration) {
    let most = self.owed.values().copied().max().unwrap_or(0);
    let blocks = if self.flush { most.min(2) } else { 1 };
    let chains: Vec<ChainId> = self.owed.keys().copied().collect();
    self.owed.retain(|_, owed| {
      *owed = owed.saturating_sub(blocks);
      *owed > 0
    });
    self.next_round = (!self.owed.is_empty()).then(|| now.saturating_add(self.policy.confirmation_period));
    self.flush = false;
    self.active = now;
    if blocks > 0 && !chains.is_empty() {
      self.round = Some(Round { chains, left: blocks });
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
  }

  fn policy() -> MiningPolicy {
    MiningPolicy {
      batch_period: ms(50),
      confirmations: 3,
      confirmation_period: ms(1000),
      idle_period: Duration::ZERO,
      cooldown: ms(10),
    }
  }

  fn chains(ids: &[u32]) -> Vec<ChainId> {
    ids.iter().copied().map(ChainId).collect()
  }

  /// Every block produced from `from` until nothing is owed, by time and
  /// chains, stepping the clock to each wait.
  fn run(s: &mut MiningSchedule, from: Duration) -> Vec<(u64, Vec<ChainId>)> {
    let mut now = from;
    let mut produced = Vec::new();
    while s.pending() {
      match s.step(now) {
        MiningStep::Produce(c) => produced.push((u64::try_from(now.as_millis()).unwrap_or(0), c)),
        MiningStep::Wait(t) => now = t,
        MiningStep::Rest => break,
      }
    }
    produced
  }

  #[test]
  fn a_batch_gets_a_flush_and_its_confirmations() {
    let mut s = MiningSchedule::new(policy(), chains(&[0, 1, 2]), ms(0));
    s.inserted(ChainId(1), ms(100));
    assert_eq!(s.step(ms(120)), MiningStep::Wait(ms(150)));
    // Two blocks at the batch's end, a cooldown apart, then one a period.
    assert_eq!(
      run(&mut s, ms(120)),
      [
        (150, chains(&[1])),
        (160, chains(&[1])),
        (1150, chains(&[1])),
        (2150, chains(&[1])),
      ]
    );
    assert_eq!(s.step(ms(5000)), MiningStep::Rest);
  }

  #[test]
  fn transactions_within_the_batch_period_are_taken_together() {
    let mut s = MiningSchedule::new(policy(), chains(&[0, 1, 2]), ms(0));
    s.inserted(ChainId(0), ms(0));
    s.inserted(ChainId(2), ms(30));
    s.inserted(ChainId(0), ms(40));
    assert_eq!(
      run(&mut s, ms(0)),
      [
        (50, chains(&[0, 2])),
        (60, chains(&[0, 2])),
        (1050, chains(&[0, 2])),
        (2050, chains(&[0, 2])),
      ]
    );
  }

  #[test]
  fn a_transaction_during_confirmations_flushes_again_and_tops_up() {
    let mut s = MiningSchedule::new(policy(), chains(&[0, 1]), ms(0));
    s.inserted(ChainId(0), ms(0));
    assert_eq!(s.step(ms(50)), MiningStep::Produce(chains(&[0])));
    assert_eq!(s.step(ms(55)), MiningStep::Wait(ms(60)));
    assert_eq!(s.step(ms(60)), MiningStep::Produce(chains(&[0])));
    // Chain 0 owes two more; chain 1 arrives before the next round, which
    // moves forward to its batch's end and flushes both.
    s.inserted(ChainId(1), ms(500));
    assert_eq!(s.step(ms(510)), MiningStep::Wait(ms(550)));
    assert_eq!(
      run(&mut s, ms(550)),
      [
        (550, chains(&[0, 1])),
        (560, chains(&[0, 1])),
        (1550, chains(&[1])),
        (2550, chains(&[1])),
      ]
    );
  }

  #[test]
  fn without_confirmations_a_batch_gets_one_block() {
    let mut s = MiningSchedule::new(MiningPolicy::immediate(), chains(&[0, 1]), ms(0));
    s.inserted(ChainId(0), ms(0));
    s.inserted(ChainId(1), ms(0));
    assert_eq!(s.step(ms(0)), MiningStep::Produce(chains(&[0, 1])));
    assert!(!s.pending());
    assert_eq!(s.step(ms(0)), MiningStep::Rest);
  }

  #[test]
  fn the_cooldown_holds_back_the_next_round() {
    let mut s = MiningSchedule::new(
      MiningPolicy {
        confirmation_period: Duration::ZERO,
        cooldown: ms(100),
        ..policy()
      },
      chains(&[0]),
      ms(0),
    );
    s.inserted(ChainId(0), ms(0));
    assert_eq!(
      run(&mut s, ms(0)),
      [
        (50, chains(&[0])),
        (150, chains(&[0])),
        (250, chains(&[0])),
        (350, chains(&[0]))
      ]
    );
  }

  #[test]
  fn an_idle_network_gets_a_block_height() {
    let mut s = MiningSchedule::new(
      MiningPolicy {
        idle_period: ms(10_000),
        ..policy()
      },
      chains(&[0, 1, 2]),
      ms(0),
    );
    assert_eq!(s.step(ms(0)), MiningStep::Wait(ms(10_000)));
    assert_eq!(s.step(ms(10_000)), MiningStep::Produce(chains(&[0, 1, 2])));
    assert_eq!(s.step(ms(10_001)), MiningStep::Wait(ms(20_000)));
    // A cut from elsewhere, and a transaction, put the idle blocks off.
    s.advanced(ms(13_000));
    assert_eq!(s.step(ms(20_000)), MiningStep::Wait(ms(23_000)));
    s.inserted(ChainId(2), ms(22_000));
    assert_eq!(s.step(ms(22_000)), MiningStep::Wait(ms(22_050)));
    assert_eq!(s.step(ms(22_050)), MiningStep::Produce(chains(&[2])));
    assert_eq!(s.step(ms(22_060)), MiningStep::Produce(chains(&[2])));
    run(&mut s, ms(22_060));
    assert_eq!(s.step(ms(24_060)), MiningStep::Wait(ms(34_050)));
    assert_eq!(s.step(ms(34_050)), MiningStep::Produce(chains(&[0, 1, 2])));
  }

  #[test]
  fn a_service_starts_with_two_blocks_on_every_chain() {
    let mut s = MiningSchedule::new(policy(), chains(&[0, 1]), ms(0));
    s.start();
    assert_eq!(run(&mut s, ms(0)), [(0, chains(&[0, 1])), (10, chains(&[0, 1]))]);
  }
}

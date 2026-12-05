//! Chainweb's forks and where each activates: at genesis, at a block
//! height on each chain, once the network reaches a fork number, or never.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::chain::ChainId;

/// Chainweb's forks, in its order, which is the order they were added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fork {
  SlowEpoch,
  Vuln797Fix,
  CoinV2,
  PactBackCompatV16,
  ModuleNameFix,
  SkipTxTimingValidation,
  OldTargetGuard,
  SkipFeatureFlagValidation,
  ModuleNameFix2,
  OldDaGuard,
  PactEvents,
  SpvBridge,
  Pact4Coin3,
  EnforceKeysetFormats,
  Pact42,
  CheckTxHash,
  Chainweb213Pact,
  Chainweb214Pact,
  Chainweb215Pact,
  Pact44NewTrans,
  Chainweb216Pact,
  Chainweb217Pact,
  Chainweb218Pact,
  Chainweb219Pact,
  Chainweb220Pact,
  Chainweb221Pact,
  Chainweb222Pact,
  Chainweb223Pact,
  Chainweb224Pact,
  Chainweb225Pact,
  Pact5,
  Chainweb228Pact,
  /// The proof-of-work input replaces the adjacent parent record with
  /// a hash of it, so work has one size whatever the graph's degree.
  HashedAdjacentRecord,
  Chainweb230Pact,
  Chainweb231Pact,
  Chainweb31,
  Chainweb32,
  Chainweb33,
  MigratePlatformShare,
}

impl Fork {
  pub const ALL: [Self; 39] = [
    Self::SlowEpoch,
    Self::Vuln797Fix,
    Self::CoinV2,
    Self::PactBackCompatV16,
    Self::ModuleNameFix,
    Self::SkipTxTimingValidation,
    Self::OldTargetGuard,
    Self::SkipFeatureFlagValidation,
    Self::ModuleNameFix2,
    Self::OldDaGuard,
    Self::PactEvents,
    Self::SpvBridge,
    Self::Pact4Coin3,
    Self::EnforceKeysetFormats,
    Self::Pact42,
    Self::CheckTxHash,
    Self::Chainweb213Pact,
    Self::Chainweb214Pact,
    Self::Chainweb215Pact,
    Self::Pact44NewTrans,
    Self::Chainweb216Pact,
    Self::Chainweb217Pact,
    Self::Chainweb218Pact,
    Self::Chainweb219Pact,
    Self::Chainweb220Pact,
    Self::Chainweb221Pact,
    Self::Chainweb222Pact,
    Self::Chainweb223Pact,
    Self::Chainweb224Pact,
    Self::Chainweb225Pact,
    Self::Pact5,
    Self::Chainweb228Pact,
    Self::HashedAdjacentRecord,
    Self::Chainweb230Pact,
    Self::Chainweb231Pact,
    Self::Chainweb31,
    Self::Chainweb32,
    Self::Chainweb33,
    Self::MigratePlatformShare,
  ];

  /// Chainweb's name for the fork, as its configuration spells it.
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::SlowEpoch => "slowEpoch",
      Self::Vuln797Fix => "vuln797Fix",
      Self::CoinV2 => "coinV2",
      Self::PactBackCompatV16 => "pactBackCompat_v16",
      Self::ModuleNameFix => "moduleNameFix",
      Self::SkipTxTimingValidation => "skipTxTimingValidation",
      Self::OldTargetGuard => "oldTargetGuard",
      Self::SkipFeatureFlagValidation => "skipFeatureFlagValidation",
      Self::ModuleNameFix2 => "moduleNameFix2",
      Self::OldDaGuard => "oldDaGuard",
      Self::PactEvents => "pactEvents",
      Self::SpvBridge => "spvBridge",
      Self::Pact4Coin3 => "pact4Coin3",
      Self::EnforceKeysetFormats => "enforceKeysetFormats",
      Self::Pact42 => "Pact42",
      Self::CheckTxHash => "checkTxHash",
      Self::Chainweb213Pact => "chainweb213Pact",
      Self::Chainweb214Pact => "chainweb214Pact",
      Self::Chainweb215Pact => "chainweb215Pact",
      Self::Pact44NewTrans => "pact44NewTrans",
      Self::Chainweb216Pact => "chainweb216Pact",
      Self::Chainweb217Pact => "chainweb217Pact",
      Self::Chainweb218Pact => "chainweb218Pact",
      Self::Chainweb219Pact => "chainweb219Pact",
      Self::Chainweb220Pact => "chainweb220Pact",
      Self::Chainweb221Pact => "chainweb221Pact",
      Self::Chainweb222Pact => "chainweb222Pact",
      Self::Chainweb223Pact => "chainweb223Pact",
      Self::Chainweb224Pact => "chainweb224Pact",
      Self::Chainweb225Pact => "chainweb225Pact",
      Self::Pact5 => "pact5",
      Self::Chainweb228Pact => "chainweb228Pact",
      Self::HashedAdjacentRecord => "hashedAdjacentRecord",
      Self::Chainweb230Pact => "chainweb230Pact",
      Self::Chainweb231Pact => "chainweb231Pact",
      Self::Chainweb31 => "Chainweb31",
      Self::Chainweb32 => "Chainweb32",
      Self::Chainweb33 => "Chainweb33",
      Self::MigratePlatformShare => "migratePlatformShare",
    }
  }

  /// Chainweb checks this fork against the network's fork number rather
  /// than the block height (`checkFork'`): the forks added since fork
  /// voting began. Every fork is listed, so a new one has to say which.
  #[must_use]
  pub fn by_fork_number(self) -> bool {
    match self {
      Self::Chainweb32 | Self::Chainweb33 => true,
      Self::SlowEpoch
      | Self::HashedAdjacentRecord
      | Self::Vuln797Fix
      | Self::CoinV2
      | Self::PactBackCompatV16
      | Self::ModuleNameFix
      | Self::SkipTxTimingValidation
      | Self::OldTargetGuard
      | Self::SkipFeatureFlagValidation
      | Self::ModuleNameFix2
      | Self::OldDaGuard
      | Self::PactEvents
      | Self::SpvBridge
      | Self::Pact4Coin3
      | Self::EnforceKeysetFormats
      | Self::Pact42
      | Self::CheckTxHash
      | Self::Chainweb213Pact
      | Self::Chainweb214Pact
      | Self::Chainweb215Pact
      | Self::Pact44NewTrans
      | Self::Chainweb216Pact
      | Self::Chainweb217Pact
      | Self::Chainweb218Pact
      | Self::Chainweb219Pact
      | Self::Chainweb220Pact
      | Self::Chainweb221Pact
      | Self::Chainweb222Pact
      | Self::Chainweb223Pact
      | Self::Chainweb224Pact
      | Self::Chainweb225Pact
      | Self::Pact5
      | Self::Chainweb228Pact
      | Self::Chainweb230Pact
      | Self::Chainweb231Pact
      | Self::Chainweb31
      | Self::MigratePlatformShare => false,
    }
  }
}

/// When a fork activates: at genesis, at a block height, once the network
/// reaches a fork number, or never. Ordered as Chainweb orders them:
/// genesis, fork number 0, heights, fork numbers from 1, never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkHeight {
  Genesis,
  Height(u64),
  Number(u32),
  Never,
}

impl Ord for ForkHeight {
  fn cmp(&self, other: &Self) -> Ordering {
    use ForkHeight::{Genesis, Height, Never, Number};
    match (*self, *other) {
      (Genesis, Genesis) | (Never, Never) => Ordering::Equal,
      (Genesis, _) | (_, Never) => Ordering::Less,
      (_, Genesis) | (Never, _) => Ordering::Greater,
      (Height(a), Height(b)) => a.cmp(&b),
      (Number(a), Number(b)) => a.cmp(&b),
      (Number(n), Height(_)) => {
        if n == 0 {
          Ordering::Less
        } else {
          Ordering::Greater
        }
      },
      (Height(_), Number(n)) => {
        if n == 0 {
          Ordering::Greater
        } else {
          Ordering::Less
        }
      },
    }
  }
}

impl ForkHeight {
  /// Whether a rule keyed by this point is in force for the block at
  /// `height` with the parent at `fork_number`: Chainweb's search key is
  /// the greater of the two, compared in this order.
  #[must_use]
  pub fn reached(self, height: u64, fork_number: u32) -> bool {
    ForkHeight::Height(height).max(ForkHeight::Number(fork_number)) >= self
  }
}

impl PartialOrd for ForkHeight {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

/// A value for every chain, or for each chain its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OnChains<T> {
  All(T),
  Each(BTreeMap<ChainId, T>),
}

impl<T> OnChains<T> {
  #[must_use]
  pub fn get(&self, chain: ChainId) -> Option<&T> {
    match self {
      Self::All(v) => Some(v),
      Self::Each(m) => m.get(&chain),
    }
  }
}

/// Where each fork activates on each chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forks(BTreeMap<Fork, OnChains<ForkHeight>>);

impl Forks {
  /// The table with `fork` activating at `at` on every chain.
  #[must_use]
  pub fn with(mut self, fork: Fork, at: ForkHeight) -> Self {
    self.0.insert(fork, OnChains::All(at));
    self
  }

  #[must_use]
  pub fn new(forks: impl IntoIterator<Item = (Fork, OnChains<ForkHeight>)>) -> Self {
    Self(forks.into_iter().collect())
  }

  /// Whether the table says where `fork` activates on `chain`.
  #[must_use]
  pub fn defines(&self, fork: Fork, chain: ChainId) -> bool {
    self.0.get(&fork).and_then(|h| h.get(chain)).is_some()
  }

  /// Where `fork` activates on `chain`; a fork the table leaves out never
  /// does.
  #[must_use]
  pub fn height(&self, fork: Fork, chain: ChainId) -> ForkHeight {
    self
      .0
      .get(&fork)
      .and_then(|h| h.get(chain))
      .copied()
      .unwrap_or(ForkHeight::Never)
  }

  /// Every height at which a fork activates, on any chain.
  pub fn block_heights(&self) -> impl Iterator<Item = u64> + '_ {
    self.0.values().flat_map(|on| {
      let heights: Vec<ForkHeight> = match on {
        OnChains::All(h) => vec![*h],
        OnChains::Each(m) => m.values().copied().collect(),
      };
      heights.into_iter().filter_map(|h| match h {
        ForkHeight::Height(h) => Some(h),
        ForkHeight::Genesis | ForkHeight::Number(_) | ForkHeight::Never => None,
      })
    })
  }

  /// Whether `fork` is in force for the block at `height` on `chain`, the
  /// network being at `fork_number`: Chainweb's `atOrAfter` guard.
  #[must_use]
  pub fn active(&self, fork: Fork, chain: ChainId, height: u64, fork_number: u32) -> bool {
    let at = if fork.by_fork_number() {
      ForkHeight::Number(fork_number)
    } else {
      ForkHeight::Height(height)
    };
    at >= self.height(fork, chain)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn forks_activate_by_height_or_fork_number() {
    let forks = Forks::new([
      (Fork::Chainweb230Pact, OnChains::All(ForkHeight::Height(10))),
      (
        Fork::Chainweb231Pact,
        OnChains::Each(BTreeMap::from([(ChainId(1), ForkHeight::Genesis)])),
      ),
      (Fork::Chainweb32, OnChains::All(ForkHeight::Number(1))),
    ]);
    assert!(!forks.active(Fork::Chainweb230Pact, ChainId(0), 9, 0));
    assert!(forks.active(Fork::Chainweb230Pact, ChainId(0), 10, 0));
    assert!(forks.active(Fork::Chainweb231Pact, ChainId(1), 0, 0));
    assert!(!forks.active(Fork::Chainweb231Pact, ChainId(0), u64::MAX, 0));
    assert!(!forks.active(Fork::Chainweb32, ChainId(0), u64::MAX, 0));
    assert!(forks.active(Fork::Chainweb32, ChainId(0), 0, 1));
    assert!(!forks.active(Fork::Pact5, ChainId(0), u64::MAX, u32::MAX));
  }

  #[test]
  fn forks_since_voting_activate_by_fork_number() {
    let by_number: Vec<Fork> = Fork::ALL.into_iter().filter(|f| f.by_fork_number()).collect();
    assert_eq!(by_number, [Fork::Chainweb32, Fork::Chainweb33]);
    let forks = Forks::new([(Fork::Chainweb33, OnChains::All(ForkHeight::Number(2)))]);
    assert!(!forks.active(Fork::Chainweb33, ChainId(0), u64::MAX, 1));
    assert!(forks.active(Fork::Chainweb33, ChainId(0), 0, 2));
    assert_eq!(Fork::Chainweb33.name(), "Chainweb33");
  }

  #[test]
  fn fork_heights_order_as_chainwebs() {
    use ForkHeight::{Genesis, Height, Never, Number};
    let ordered = [
      Genesis,
      Number(0),
      Height(0),
      Height(1),
      Height(u64::MAX),
      Number(1),
      Number(2),
      Never,
    ];
    for (i, a) in ordered.iter().enumerate() {
      for (j, b) in ordered.iter().enumerate() {
        assert_eq!(a.cmp(b), i.cmp(&j), "{a:?} against {b:?}");
      }
    }
  }
}

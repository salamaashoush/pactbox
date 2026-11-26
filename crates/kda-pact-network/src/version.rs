//! A Chainweb network's identity and history: the name commands carry as
//! their `networkId`, the code its block headers commit to, its chain
//! graph, the requests its genesis blocks are built from, and where each
//! fork activates.
//!
//! Only `development` is defined. It has every fork at genesis except
//! `migratePlatformShare`, which never activates, and no upgrade
//! transactions. Every upgrade any other version schedules is a Pact 4
//! command run before the Pact 5 fork, so replaying one needs a Pact 4
//! evaluator.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use kda_pact_vm::{Flag, Flags};

use crate::genesis::{DEVELOPMENT_FILES, GenesisFiles};
use crate::graph::{ChainGraph, ChainId};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainwebVersion {
  pub name: String,
  pub code: u32,
  pub graph: ChainGraph,
  pub genesis: &'static GenesisRecipe,
  pub forks: Forks,
}

impl ChainwebVersion {
  /// Chainweb's `development` network.
  #[must_use]
  pub fn development() -> Self {
    Self {
      name: "development".to_owned(),
      code: 0x0000_0002,
      graph: ChainGraph::twenty(),
      genesis: &DEVELOPMENT_GENESIS,
      forks: Forks::new(Fork::ALL.into_iter().map(|fork| {
        let height = match fork {
          Fork::MigratePlatformShare => ForkHeight::Never,
          _ => ForkHeight::Genesis,
        };
        (fork, OnChains::All(height))
      })),
    }
  }

  /// The development network's name, code, genesis and forks over another
  /// graph.
  #[must_use]
  pub fn development_with(graph: ChainGraph) -> Self {
    Self {
      graph,
      ..Self::development()
    }
  }
}

/// What each chain's genesis block holds: request files, in block order,
/// and the version's genesis directory they and the files they name are
/// read from.
#[derive(Debug, PartialEq, Eq)]
pub struct GenesisRecipe {
  pub requests: &'static [GenesisRequest],
  pub files: GenesisFiles,
}

/// A genesis transaction as Chainweb's `ea` tool builds it: a request
/// YAML file, relative to the version's genesis directory, and the chains
/// whose genesis block holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenesisRequest {
  pub file: &'static str,
  pub first: ChainId,
  pub last: ChainId,
}

impl GenesisRequest {
  #[must_use]
  pub fn holds(&self, chain: ChainId) -> bool {
    (self.first..=self.last).contains(&chain)
  }
}

const fn every_chain(file: &'static str) -> GenesisRequest {
  GenesisRequest {
    file,
    first: ChainId(0),
    last: ChainId(19),
  }
}

/// `fastDevelopment0` and `fastDevelopmentN` in `Ea/Genesis.hs`, in `ea`'s
/// order: coin contracts, namespaces, keysets, allocations, grants.
static DEVELOPMENT_GENESIS: GenesisRecipe = GenesisRecipe {
  requests: &[
    every_chain("pact/coin-contract/v1/load-fungible-asset.yaml"),
    every_chain("pact/coin-contract/v4/load-fungible-xchain-v1.yaml"),
    every_chain("pact/coin-contract/v2/load-fungible-asset-v2.yaml"),
    every_chain("pact/coin-contract/install-coin-contract.yaml"),
    every_chain("pact/gas-payer/load-gas-payer.yaml"),
    every_chain("pact/genesis/ns-v2.yaml"),
    every_chain("pact/genesis/devnet/keysets.yaml"),
    every_chain("pact/genesis/devnet/allocations.yaml"),
    GenesisRequest {
      file: "pact/genesis/devnet/grants0.yaml",
      first: ChainId(0),
      last: ChainId(0),
    },
    GenesisRequest {
      file: "pact/genesis/devnet/grantsN.yaml",
      first: ChainId(1),
      last: ChainId(19),
    },
  ],
  files: DEVELOPMENT_FILES,
};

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
  Chainweb230Pact,
  Chainweb231Pact,
  Chainweb31,
  Chainweb32,
  MigratePlatformShare,
}

impl Fork {
  pub const ALL: [Self; 37] = [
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
    Self::Chainweb230Pact,
    Self::Chainweb231Pact,
    Self::Chainweb31,
    Self::Chainweb32,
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
      Self::Chainweb230Pact => "chainweb230Pact",
      Self::Chainweb231Pact => "chainweb231Pact",
      Self::Chainweb31 => "Chainweb31",
      Self::Chainweb32 => "Chainweb32",
      Self::MigratePlatformShare => "migratePlatformShare",
    }
  }

  /// The execution flags that keep what the fork introduced turned off
  /// before it: Chainweb's `guardDisablePact*Flags`.
  #[must_use]
  pub fn disabled_before(self) -> &'static [Flag] {
    match self {
      Self::Chainweb228Pact => &[Flag::DisablePact51],
      Self::Chainweb230Pact => &[Flag::DisablePact52, Flag::DisablePact53, Flag::DisableReentrancyCheck],
      Self::Chainweb231Pact => &[Flag::DisablePact54],
      Self::Chainweb32 => &[Flag::DisablePact54Fix],
      _ => &[],
    }
  }

  /// Chainweb checks this fork against the network's fork number rather
  /// than the block height.
  fn by_fork_number(self) -> bool {
    self == Self::Chainweb32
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
  #[must_use]
  pub fn new(forks: impl IntoIterator<Item = (Fork, OnChains<ForkHeight>)>) -> Self {
    Self(forks.into_iter().collect())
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

  /// `base` with the flags that turn off what those of `forks` not yet in
  /// force introduced, for the block at `height` on `chain`: Chainweb's
  /// `aggregateFlags`.
  #[must_use]
  pub fn flags(&self, base: Flags, forks: &[Fork], chain: ChainId, height: u64, fork_number: u32) -> Flags {
    forks
      .iter()
      .filter(|&&f| !self.active(f, chain, height, fork_number))
      .flat_map(|f| f.disabled_before())
      .fold(base, |flags, &flag| flags.with(flag))
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn development_has_every_fork_at_genesis_but_the_platform_share_migration() {
    let v = ChainwebVersion::development();
    for chain in (0..20).map(ChainId) {
      for fork in Fork::ALL {
        let expected = if fork == Fork::MigratePlatformShare {
          ForkHeight::Never
        } else {
          ForkHeight::Genesis
        };
        assert_eq!(v.forks.height(fork, chain), expected, "{} on {chain}", fork.name());
        assert_eq!(v.forks.active(fork, chain, 0, 0), fork != Fork::MigratePlatformShare);
      }
      let all = [
        Fork::Chainweb228Pact,
        Fork::Chainweb230Pact,
        Fork::Chainweb231Pact,
        Fork::Chainweb32,
      ];
      assert_eq!(v.forks.flags(Flags::default(), &all, chain, 0, 0), Flags::default());
    }
  }

  #[test]
  fn forks_not_in_force_disable_what_they_introduced() {
    let forks = Forks::new([
      (Fork::Chainweb230Pact, OnChains::All(ForkHeight::Height(10))),
      (
        Fork::Chainweb231Pact,
        OnChains::Each(BTreeMap::from([(ChainId(1), ForkHeight::Genesis)])),
      ),
      (Fork::Chainweb32, OnChains::All(ForkHeight::Number(1))),
    ]);
    let guarded = [Fork::Chainweb230Pact, Fork::Chainweb231Pact, Fork::Chainweb32];
    let before = forks.flags(Flags::default(), &guarded, ChainId(0), 9, 0);
    for flag in [
      Flag::DisablePact52,
      Flag::DisablePact53,
      Flag::DisableReentrancyCheck,
      Flag::DisablePact54,
      Flag::DisablePact54Fix,
    ] {
      assert!(before.has(flag), "{}", flag.name());
    }
    let after = forks.flags(Flags::default(), &guarded, ChainId(1), 10, 1);
    assert_eq!(after, Flags::default());
    assert!(forks.active(Fork::Chainweb230Pact, ChainId(0), 10, 0));
    assert!(!forks.active(Fork::Pact5, ChainId(0), u64::MAX, u32::MAX));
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

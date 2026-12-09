//! The Pact 5 execution flags each fork's absence turns on: Chainweb's
//! `guardDisablePact*Flags` and `aggregateFlags`.

use pactbox_chainweb_version::{ChainId, Fork, Forks};
use pactbox_vm::{Flag, Flags};

/// The flags that keep what `fork` introduced turned off before it.
#[must_use]
pub fn disabled_before(fork: Fork) -> &'static [Flag] {
  match fork {
    Fork::Chainweb228Pact => &[Flag::DisablePact51],
    Fork::Chainweb230Pact => &[Flag::DisablePact52, Flag::DisablePact53, Flag::DisableReentrancyCheck],
    Fork::Chainweb231Pact => &[Flag::DisablePact54],
    Fork::Chainweb32 => &[Flag::DisablePact54Fix],
    Fork::Chainweb33 => &[Flag::DisableSlhDsaSignatures, Flag::DisableEd448Signatures],
    _ => &[],
  }
}

/// The opt-out flags of upstream changes that no Chainweb fork turns on
/// yet: pact-5's time overflow checks (#12). Every code path sets them.
const UNFORKED: &[Flag] = &[Flag::DisableSafeTime];

/// `base` with the flags that turn off what those of `guarded` not yet in
/// force introduced, for the block at `height` on `chain` whose parent is
/// at `fork_number`, and the flags of changes no fork turns on.
#[must_use]
pub fn fork_flags(
  table: &Forks,
  base: Flags,
  guarded: &[Fork],
  chain: ChainId,
  height: u64,
  fork_number: u32,
) -> Flags {
  guarded
    .iter()
    .filter(|&&f| !table.active(f, chain, height, fork_number))
    .flat_map(|&f| disabled_before(f))
    .chain(UNFORKED)
    .fold(base, |flags, &flag| flags.with(flag))
}

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;

  use pactbox_chainweb_version::{ChainwebVersion, ForkHeight, OnChains};

  use super::*;

  /// Development has every released fork, so only the changes no
  /// release has stay off: post-quantum signatures until `Chainweb33`, and
  /// safe times, which no fork turns on.
  #[test]
  fn development_disables_only_unreleased_changes() {
    let all = [
      Fork::Chainweb228Pact,
      Fork::Chainweb230Pact,
      Fork::Chainweb231Pact,
      Fork::Chainweb32,
      Fork::Chainweb33,
    ];
    let unreleased = Flags::default()
      .with(Flag::DisableSafeTime)
      .with(Flag::DisableSlhDsaSignatures)
      .with(Flag::DisableEd448Signatures);
    let v = ChainwebVersion::development();
    let pq = ChainwebVersion::development().with_chainweb33(ForkHeight::Genesis);
    for chain in v.graph.chains() {
      assert_eq!(fork_flags(&v.forks, Flags::default(), &all, chain, 0, 0), unreleased);
      assert_eq!(
        fork_flags(&pq.forks, Flags::default(), &all, chain, 0, 0),
        Flags::default().with(Flag::DisableSafeTime)
      );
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
    let before = fork_flags(&forks, Flags::default(), &guarded, ChainId(0), 9, 0);
    for flag in [
      Flag::DisablePact52,
      Flag::DisablePact53,
      Flag::DisableReentrancyCheck,
      Flag::DisablePact54,
      Flag::DisablePact54Fix,
    ] {
      assert!(before.has(flag), "{}", flag.name());
    }
    let after = fork_flags(&forks, Flags::default(), &guarded, ChainId(1), 10, 1);
    assert_eq!(after, Flags::default().with(Flag::DisableSafeTime));
  }
}

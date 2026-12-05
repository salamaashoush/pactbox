//! Networks leased to test workers, one per worker id over a shared base:
//! made from the base on a worker's first lease and reset to how it was
//! made on every later one, so each test file starts from the deployed
//! state. A new base (a redeploy) drops every lease and bumps the
//! generation, so the next lease is made from it.
//!
//! The policy is the same wherever a lease is served: the native host forks
//! a network onto its own thread and port, the browser playground forks one
//! in its wasm module, and a remote target deploys into a namespace of the
//! worker's own. Each supplies how a lease is made and how it resets.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use crate::network::{Network, NetworkError, NetworkSnapshot};
use crate::snapshot::SnapshotId;

/// A network handed to one worker.
pub trait Leased {
  type Error;

  /// Returns the network to the state it was in when it was made.
  ///
  /// # Errors
  ///
  /// The network could not go back.
  fn reset(&mut self) -> Result<(), Self::Error>;
}

/// The networks leased to workers over one base.
pub struct Leases<B, N> {
  base: B,
  generation: u64,
  held: BTreeMap<String, N>,
}

/// One worker's lease: its network, and whether it was made by this lease
/// rather than reset.
pub struct Lease<'a, N> {
  pub network: &'a mut N,
  pub generation: u64,
  pub made: bool,
}

impl<B, N: Leased> Leases<B, N> {
  #[must_use]
  pub fn new(base: B) -> Self {
    Self {
      base,
      generation: 1,
      held: BTreeMap::new(),
    }
  }

  /// `worker`'s network: reset when it holds one from this generation,
  /// otherwise made from the base by `create`.
  ///
  /// # Errors
  ///
  /// `create` or the reset failing. A network whose reset fails is dropped,
  /// so the next lease makes a fresh one.
  pub fn lease(
    &mut self,
    worker: &str,
    create: impl FnOnce(&B, u64) -> Result<N, N::Error>,
  ) -> Result<Lease<'_, N>, N::Error> {
    let generation = self.generation;
    let (network, made) = match self.held.entry(worker.to_owned()) {
      Entry::Occupied(mut held) => {
        if let Err(e) = held.get_mut().reset() {
          held.remove();
          return Err(e);
        }
        (held.into_mut(), false)
      },
      Entry::Vacant(free) => (free.insert(create(&self.base, generation)?), true),
    };
    Ok(Lease {
      network,
      generation,
      made,
    })
  }

  /// Resets `worker`'s network when it holds one; `None` when it holds
  /// none, for a caller that makes networks outside its lock and hands
  /// them over with [`adopt`](Self::adopt).
  ///
  /// # Errors
  ///
  /// The reset failing; the network is dropped.
  pub fn reset(&mut self, worker: &str) -> Option<Result<Lease<'_, N>, N::Error>> {
    let generation = self.generation;
    let Entry::Occupied(mut held) = self.held.entry(worker.to_owned()) else {
      return None;
    };
    Some(match held.get_mut().reset() {
      Ok(()) => Ok(Lease {
        network: held.into_mut(),
        generation,
        made: false,
      }),
      Err(e) => {
        held.remove();
        Err(e)
      },
    })
  }

  /// Holds `network`, made from the base of `generation`, as `worker`'s.
  /// `None` when the base has changed since, and the network is dropped;
  /// a network the worker already holds is kept over it.
  pub fn adopt(&mut self, worker: &str, generation: u64, network: N) -> Option<Lease<'_, N>> {
    if generation != self.generation {
      return None;
    }
    let (network, made) = match self.held.entry(worker.to_owned()) {
      Entry::Occupied(held) => (held.into_mut(), false),
      Entry::Vacant(free) => (free.insert(network), true),
    };
    Some(Lease {
      network,
      generation,
      made,
    })
  }

  /// Replaces the base and drops every lease made from the old one.
  pub fn rebase(&mut self, base: B) {
    self.base = base;
    self.generation += 1;
    self.held.clear();
  }

  #[must_use]
  pub fn base(&self) -> &B {
    &self.base
  }

  #[must_use]
  pub fn generation(&self) -> u64 {
    self.generation
  }

  /// The network `worker` holds, if it has leased one this generation.
  pub fn get_mut(&mut self, worker: &str) -> Option<&mut N> {
    self.held.get_mut(worker)
  }

  /// Drops every lease, keeping the base and generation.
  pub fn clear(&mut self) {
    self.held.clear();
  }
}

/// A copy of an in-memory network that resets by reverting to the
/// snapshot taken when it was made.
pub struct Fork {
  pub network: Network,
  /// The snapshot a reset reverts to.
  pub start: SnapshotId,
}

impl Fork {
  /// A fresh network from `base`, with its starting snapshot taken.
  ///
  /// # Errors
  ///
  /// The snapshot could not be taken.
  pub fn of(base: &NetworkSnapshot) -> Result<Self, NetworkError> {
    let mut network = base.to_network();
    let start = network.take_snapshot()?;
    Ok(Self { network, start })
  }
}

impl Leased for Fork {
  type Error = NetworkError;

  fn reset(&mut self) -> Result<(), NetworkError> {
    self.network.revert_snapshot(self.start)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  struct Counter {
    made_from: u32,
    resets: u32,
    fail: bool,
  }

  impl Leased for Counter {
    type Error = String;

    fn reset(&mut self) -> Result<(), String> {
      if self.fail {
        return Err("cannot".to_owned());
      }
      self.resets += 1;
      Ok(())
    }
  }

  fn counter(made_from: u32) -> Counter {
    Counter {
      made_from,
      resets: 0,
      fail: false,
    }
  }

  /// A version of what the networks are made from.
  struct Base(u32);

  fn from_base(base: &Base, _: u64) -> Result<Counter, String> {
    if base.0 == 0 {
      return Err("no base".to_owned());
    }
    Ok(counter(base.0))
  }

  #[test]
  fn makes_once_per_worker_then_resets() {
    let mut leases = Leases::new(Base(7));
    let first = leases.lease("1", from_base).unwrap();
    assert!(first.made);
    assert_eq!(first.generation, 1);
    assert_eq!(first.network.made_from, 7);
    let again = leases.lease("1", |_, _| unreachable!("held")).unwrap();
    assert!(!again.made);
    assert_eq!(again.network.resets, 1);
    assert!(leases.lease("2", from_base).unwrap().made);
  }

  #[test]
  fn a_new_base_drops_every_lease() {
    let mut leases = Leases::new(Base(1));
    leases.lease("1", from_base).unwrap();
    leases.rebase(Base(2));
    assert_eq!(leases.generation(), 2);
    assert!(leases.get_mut("1").is_none());
    let lease = leases.lease("1", from_base).unwrap();
    assert!(lease.made);
    assert_eq!(lease.generation, 2);
    assert_eq!(lease.network.made_from, 2);
  }

  #[test]
  fn adopts_networks_made_outside_only_for_their_generation() {
    let mut leases = Leases::new(Base(1));
    assert!(leases.reset("1").is_none());
    let generation = leases.generation();
    let made = counter(leases.base().0);
    assert!(leases.adopt("1", generation, made).unwrap().made);
    let second = counter(leases.base().0);
    assert!(!leases.adopt("1", generation, second).unwrap().made);
    assert_eq!(leases.reset("1").unwrap().unwrap().network.resets, 1);
    leases.rebase(Base(2));
    let stale = counter(1);
    assert!(leases.adopt("1", generation, stale).is_none());
  }

  #[test]
  fn a_failed_reset_drops_the_network() {
    let mut leases = Leases::new(Base(1));
    leases.lease("1", from_base).unwrap().network.fail = true;
    assert_eq!(leases.lease("1", from_base).err(), Some("cannot".to_owned()));
    assert!(leases.lease("1", from_base).unwrap().made);
  }

  #[test]
  fn a_fork_resets_to_where_it_was_made() {
    let base = Network::new(crate::NetworkConfig::development())
      .unwrap()
      .snapshot()
      .unwrap();
    let mut fork = Fork::of(&base).unwrap();
    let height = fork.network.chains()[0].height();
    fork.network.advance_time(3600).unwrap();
    assert!(fork.network.chains()[0].height() > height);
    fork.reset().unwrap();
    assert_eq!(fork.network.chains()[0].height(), height);
  }
}

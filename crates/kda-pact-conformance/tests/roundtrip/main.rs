//! The reference's generated round-trip suites (`SerialiseTests`,
//! `PersistenceTests`, `JSONRoundtripTests` and
//! `TransitiveDependencyTests`), each property run over 100 generated
//! cases from a fixed seed, with values shaped as the reference's
//! generators shape them.

#[cfg(test)]
mod generate;
#[cfg(test)]
mod json;
#[cfg(test)]
mod persistence;
#[cfg(test)]
mod serialise;
#[cfg(test)]
mod transitive;

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use generate::Gen;

const CASES: u64 = 100;

/// Runs `property` over [`CASES`] generated cases seeded by `name`, naming
/// the case that fails.
fn run(name: &str, mut property: impl FnMut(&mut Gen)) {
  let digest = kda_pact_crypto::blake2b_256(name.as_bytes());
  let seed = u64::from_le_bytes(digest[..8].try_into().unwrap_or_default());
  for case in 0..CASES {
    let mut g = Gen::case(seed, case);
    if let Err(e) = catch_unwind(AssertUnwindSafe(|| property(&mut g))) {
      eprintln!("{name}: case {case} of {CASES} failed");
      resume_unwind(e);
    }
  }
}

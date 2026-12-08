//! Chain ids.

use std::fmt;
use std::str::FromStr;

/// A chain within a network. Pact sees it as the decimal text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChainId(pub u32);

impl ChainId {
  /// The index of the chain in a graph whose chains are `0..order`.
  #[must_use]
  pub fn index(self) -> usize {
    self.0 as usize
  }
}

impl fmt::Display for ChainId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(f)
  }
}

impl FromStr for ChainId {
  type Err = std::num::ParseIntError;

  fn from_str(s: &str) -> Result<Self, Self::Err> {
    s.parse().map(Self)
  }
}

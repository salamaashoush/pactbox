//! A Chainweb network's identity: the name commands carry as their
//! `networkId`, the code its block headers commit to, and its chain graph.

use crate::graph::ChainGraph;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainwebVersion {
  pub name: String,
  pub code: u32,
  pub graph: ChainGraph,
}

impl ChainwebVersion {
  /// Chainweb's `development` network.
  #[must_use]
  pub fn development() -> Self {
    Self {
      name: "development".to_owned(),
      code: 0x0000_0002,
      graph: ChainGraph::twenty(),
    }
  }

  #[must_use]
  pub fn mainnet() -> Self {
    Self {
      name: "mainnet01".to_owned(),
      code: 0x0000_0005,
      graph: ChainGraph::twenty(),
    }
  }

  #[must_use]
  pub fn testnet() -> Self {
    Self {
      name: "testnet04".to_owned(),
      code: 0x0000_0007,
      graph: ChainGraph::twenty(),
    }
  }

  /// The development network's name and code over another graph.
  #[must_use]
  pub fn development_with(graph: ChainGraph) -> Self {
    Self {
      graph,
      ..Self::development()
    }
  }
}

//! Chain ids and the graph that braids the chains: each block header
//! commits to the previous header of every adjacent chain, which is the
//! path an SPV proof walks from one chain to another.

use std::collections::VecDeque;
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

/// An undirected, connected graph over the chains `0..order`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainGraph {
  name: String,
  /// Each chain's neighbours, ascending.
  adjacency: Vec<Vec<ChainId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
  Empty,
  UnknownChain { chain: u32, order: usize },
  SelfLoop(u32),
  NotSymmetric { from: u32, to: u32 },
  Disconnected,
}

impl fmt::Display for GraphError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Empty => f.write_str("a chain graph needs at least one chain"),
      Self::UnknownChain { chain, order } => {
        write!(f, "chain {chain} is not in a graph of {order} chains")
      },
      Self::SelfLoop(c) => write!(f, "chain {c} is adjacent to itself"),
      Self::NotSymmetric { from, to } => write!(f, "chain {from} is adjacent to {to} but not the reverse"),
      Self::Disconnected => f.write_str("the chain graph is not connected"),
    }
  }
}

impl std::error::Error for GraphError {}

/// Mainnet's ten chains until it forked to twenty (`digraph`'s
/// `petersenGraph`).
const PETERSEN: [[u32; 3]; 10] = [
  [2, 3, 5],
  [3, 4, 6],
  [0, 4, 7],
  [0, 1, 8],
  [1, 2, 9],
  [0, 6, 9],
  [1, 5, 7],
  [2, 6, 8],
  [3, 7, 9],
  [4, 5, 8],
];

/// Mainnet's and the development network's twenty chains: degree three,
/// diameter three (`digraph`'s `twentyChainGraph`).
const TWENTY: [[u32; 3]; 20] = [
  [5, 10, 15],
  [6, 11, 16],
  [7, 12, 17],
  [8, 13, 18],
  [9, 14, 19],
  [0, 7, 8],
  [1, 8, 9],
  [2, 5, 9],
  [3, 5, 6],
  [4, 6, 7],
  [0, 11, 19],
  [1, 10, 12],
  [2, 11, 13],
  [3, 12, 14],
  [4, 13, 15],
  [0, 14, 16],
  [1, 15, 17],
  [2, 16, 18],
  [3, 17, 19],
  [4, 10, 18],
];

impl ChainGraph {
  /// A graph from each chain's neighbours, chain `i` being `adjacency[i]`.
  ///
  /// # Errors
  ///
  /// No chains, a neighbour outside the graph, a chain adjacent to itself,
  /// an edge in one direction only, or chains that cannot reach each other.
  pub fn new(name: impl Into<String>, adjacency: &[Vec<u32>]) -> Result<Self, GraphError> {
    let order = adjacency.len();
    if order == 0 {
      return Err(GraphError::Empty);
    }
    let mut lists = Vec::with_capacity(order);
    for (c, neighbours) in adjacency.iter().enumerate() {
      let c = u32::try_from(c).map_err(|_| GraphError::UnknownChain { chain: u32::MAX, order })?;
      let mut list: Vec<ChainId> = neighbours.iter().copied().map(ChainId).collect();
      list.sort_unstable();
      list.dedup();
      for &n in &list {
        if n.index() >= order {
          return Err(GraphError::UnknownChain { chain: n.0, order });
        }
        if n.0 == c {
          return Err(GraphError::SelfLoop(c));
        }
        if !adjacency[n.index()].contains(&c) {
          return Err(GraphError::NotSymmetric { from: c, to: n.0 });
        }
      }
      lists.push(list);
    }
    let graph = Self {
      name: name.into(),
      adjacency: lists,
    };
    let reachable = graph.distances(ChainId(0));
    if reachable.iter().any(Option::is_none) {
      return Err(GraphError::Disconnected);
    }
    Ok(graph)
  }

  fn known(name: &str, adjacency: &[[u32; 3]]) -> Self {
    Self {
      name: name.to_owned(),
      adjacency: adjacency
        .iter()
        .map(|n| n.iter().copied().map(ChainId).collect())
        .collect(),
    }
  }

  #[must_use]
  pub fn singleton() -> Self {
    Self {
      name: "singleton".to_owned(),
      adjacency: vec![Vec::new()],
    }
  }

  #[must_use]
  pub fn pair() -> Self {
    Self {
      name: "pair".to_owned(),
      adjacency: vec![vec![ChainId(1)], vec![ChainId(0)]],
    }
  }

  #[must_use]
  pub fn triangle() -> Self {
    Self {
      name: "triangle".to_owned(),
      adjacency: vec![
        vec![ChainId(1), ChainId(2)],
        vec![ChainId(0), ChainId(2)],
        vec![ChainId(0), ChainId(1)],
      ],
    }
  }

  #[must_use]
  pub fn petersen() -> Self {
    Self::known("petersen", &PETERSEN)
  }

  #[must_use]
  pub fn twenty() -> Self {
    Self::known("twenty", &TWENTY)
  }

  /// A known graph by Chainweb's name for it.
  #[must_use]
  pub fn by_name(name: &str) -> Option<Self> {
    match name {
      "singleton" => Some(Self::singleton()),
      "pair" => Some(Self::pair()),
      "triangle" => Some(Self::triangle()),
      "petersen" => Some(Self::petersen()),
      "twenty" => Some(Self::twenty()),
      _ => None,
    }
  }

  /// The known graph over `order` chains.
  #[must_use]
  pub fn of_order(order: usize) -> Option<Self> {
    match order {
      1 => Some(Self::singleton()),
      2 => Some(Self::pair()),
      3 => Some(Self::triangle()),
      10 => Some(Self::petersen()),
      20 => Some(Self::twenty()),
      _ => None,
    }
  }

  /// A known graph by its name or its number of chains, as `--chains`
  /// takes it.
  #[must_use]
  pub fn parse(spec: &str) -> Option<Self> {
    match spec.parse::<usize>() {
      Ok(order) => Self::of_order(order),
      Err(_) => Self::by_name(spec),
    }
  }

  #[must_use]
  pub fn name(&self) -> &str {
    &self.name
  }

  #[must_use]
  pub fn order(&self) -> usize {
    self.adjacency.len()
  }

  pub fn chains(&self) -> impl Iterator<Item = ChainId> + '_ {
    (0..self.adjacency.len()).filter_map(|c| u32::try_from(c).ok().map(ChainId))
  }

  #[must_use]
  pub fn contains(&self, chain: ChainId) -> bool {
    chain.index() < self.adjacency.len()
  }

  /// The chain's neighbours, ascending: the order of the adjacent parent
  /// hashes in its block headers.
  #[must_use]
  pub fn adjacent(&self, chain: ChainId) -> &[ChainId] {
    self.adjacency.get(chain.index()).map_or(&[], Vec::as_slice)
  }

  /// Each chain's distance from `from`, `None` when unreachable.
  fn distances(&self, from: ChainId) -> Vec<Option<usize>> {
    self.search(from).into_iter().map(|p| p.map(|(d, _)| d)).collect()
  }

  /// Breadth-first from `from`, each chain's distance and predecessor;
  /// neighbours are visited in ascending order, so paths are deterministic.
  fn search(&self, from: ChainId) -> Vec<Option<(usize, ChainId)>> {
    let mut seen = vec![None; self.order()];
    if !self.contains(from) {
      return seen;
    }
    seen[from.index()] = Some((0, from));
    let mut queue = VecDeque::from([from]);
    while let Some(c) = queue.pop_front() {
      let d = seen[c.index()].map_or(0, |(d, _)| d);
      for &n in self.adjacent(c) {
        if seen[n.index()].is_none() {
          seen[n.index()] = Some((d + 1, c));
          queue.push_back(n);
        }
      }
    }
    seen
  }

  /// The chains a shortest path from `from` visits after it, ending with
  /// `to`; empty when they are the same chain.
  #[must_use]
  pub fn shortest_path(&self, from: ChainId, to: ChainId) -> Option<Vec<ChainId>> {
    let seen = self.search(to);
    seen.get(from.index()).copied().flatten()?;
    let mut path = Vec::new();
    let mut c = from;
    while c != to {
      let (_, next) = seen[c.index()]?;
      path.push(next);
      c = next;
    }
    Some(path)
  }

  #[must_use]
  pub fn distance(&self, from: ChainId, to: ChainId) -> Option<usize> {
    self.distances(from).get(to.index()).copied().flatten()
  }

  #[must_use]
  pub fn diameter(&self) -> usize {
    self
      .chains()
      .flat_map(|c| self.distances(c))
      .map(Option::unwrap_or_default)
      .max()
      .unwrap_or_default()
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn known_graphs_are_regular_symmetric_and_have_their_diameters() {
    for (graph, order, degree, diameter) in [
      (ChainGraph::singleton(), 1, 0, 0),
      (ChainGraph::pair(), 2, 1, 1),
      (ChainGraph::triangle(), 3, 2, 1),
      (ChainGraph::petersen(), 10, 3, 2),
      (ChainGraph::twenty(), 20, 3, 3),
    ] {
      let adjacency: Vec<Vec<u32>> = graph
        .chains()
        .map(|c| graph.adjacent(c).iter().map(|n| n.0).collect())
        .collect();
      assert_eq!(ChainGraph::new(graph.name(), &adjacency), Ok(graph.clone()));
      assert_eq!(graph.order(), order, "{}", graph.name());
      assert!(
        graph.chains().all(|c| graph.adjacent(c).len() == degree),
        "{}",
        graph.name()
      );
      assert_eq!(graph.diameter(), diameter, "{}", graph.name());
    }
  }

  #[test]
  fn shortest_paths_step_through_adjacent_chains() {
    let g = ChainGraph::twenty();
    assert_eq!(g.shortest_path(ChainId(0), ChainId(0)), Some(vec![]));
    assert_eq!(g.shortest_path(ChainId(0), ChainId(5)), Some(vec![ChainId(5)]));
    for from in g.chains() {
      for to in g.chains() {
        let path = g.shortest_path(from, to).expect("connected");
        assert_eq!(Some(path.len()), g.distance(from, to));
        let mut at = from;
        for next in path {
          assert!(g.adjacent(at).contains(&next), "{at} -> {next}");
          at = next;
        }
        assert_eq!(at, to);
      }
    }
  }

  #[test]
  fn invalid_graphs_are_rejected() {
    assert_eq!(ChainGraph::new("x", &[]), Err(GraphError::Empty));
    assert_eq!(
      ChainGraph::new("x", &[vec![1], vec![]]),
      Err(GraphError::NotSymmetric { from: 0, to: 1 })
    );
    assert_eq!(ChainGraph::new("x", &[vec![0]]), Err(GraphError::SelfLoop(0)));
    assert_eq!(
      ChainGraph::new("x", &[vec![2], vec![]]),
      Err(GraphError::UnknownChain { chain: 2, order: 2 })
    );
    assert_eq!(ChainGraph::new("x", &[vec![], vec![]]), Err(GraphError::Disconnected));
  }
}

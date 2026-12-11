//! Cuts: one header per chain, braided with each other. A set of headers
//! is a cut when it holds exactly the chains of the graph in force at its
//! lowest height (so the chains a later graph adds join only once every
//! chain has reached that graph), and every header and each adjacent
//! chain's header in the cut are at most one block apart and braid:
//! either each names the other's parent, or the higher one names the lower
//! one itself. Adjacency is directed, as headers at different heights can
//! follow different graphs during a transition.
//!
//! A cut grows by monotonic extension, Chainweb's
//! `isMonotonicCutExtension`: a header joins a cut when its parent is the
//! cut's header on its chain and each adjacent parent it names is the
//! cut's header on that chain or that header's parent.
//!
//! Two cuts join as Chainweb's `joinIntoHeavier` joins them: from the
//! headers both share, the blocks of either branch extend the shared cut in
//! height order, the heavier cut's first, so the result keeps the heavier
//! cut's blocks wherever the two conflict and adds whatever of the lighter
//! one still braids.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt;

use pactbox_chainweb_version::{ChainId, ChainwebVersion};

use crate::difficulty::{add_weight, cmp_weight};
use crate::genesis::genesis_parent_hash;
use crate::header::{BlockHash, BlockHeader};
use crate::validation::{Headers, Versions};

/// Why a set of headers is not a cut, or a header does not extend one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CutError {
  Empty,
  UnknownVersion(u32),
  /// A header of another network than the cut's.
  VersionMismatch {
    chain: ChainId,
  },
  /// A header filed under another chain than its own.
  ChainMismatch {
    chain: ChainId,
  },
  /// The cut's chains are not those of the graph at its lowest height.
  Chains {
    expected: Vec<ChainId>,
    actual: Vec<ChainId>,
  },
  /// Two adjacent headers more than one block apart or not braided:
  /// Chainweb's `InvalidCutPair`.
  InvalidPair {
    source: BlockHash,
    target: BlockHash,
  },
  /// A header whose adjacent chains are not its graph's.
  AdjacentChainMismatch {
    chain: ChainId,
  },
  /// A header whose parent is not the cut's header on its chain.
  NonMonotonic {
    header: BlockHash,
  },
  /// A header naming an adjacent parent that is neither the cut's header on
  /// that chain nor its parent.
  InvalidExtension {
    header: BlockHash,
    chain: ChainId,
  },
  /// A genesis header the store does not have.
  MissingGenesis {
    chain: ChainId,
  },
  /// A header between a cut's header and the fork point that the store
  /// does not have.
  MissingAncestor {
    chain: ChainId,
    hash: BlockHash,
  },
}

impl fmt::Display for CutError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Empty => f.write_str("a cut needs at least one header"),
      Self::UnknownVersion(code) => write!(f, "version not registered with code {code}"),
      Self::VersionMismatch { chain } => write!(f, "the header on chain {chain} is of another version"),
      Self::ChainMismatch { chain } => write!(f, "the header under chain {chain} is on another chain"),
      Self::Chains { expected, actual } => write!(f, "the cut has chains {actual:?}, its graph {expected:?}"),
      Self::InvalidPair { source, target } => write!(f, "InvalidCutPair {source} {target}"),
      Self::AdjacentChainMismatch { chain } => write!(f, "the header on chain {chain} has the wrong adjacent chains"),
      Self::NonMonotonic { header } => write!(f, "{header} does not extend the cut's header on its chain"),
      Self::InvalidExtension { header, chain } => {
        write!(
          f,
          "{header} names a parent on chain {chain} that does not braid with the cut"
        )
      },
      Self::MissingGenesis { chain } => write!(f, "no genesis header for chain {chain}"),
      Self::MissingAncestor { chain, hash } => write!(f, "no header {hash} on chain {chain}"),
    }
  }
}

impl std::error::Error for CutError {}

/// A cut: a header per chain, checked to braid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
  headers: BTreeMap<ChainId, BlockHeader>,
}

/// Where a new block on a chain of a cut goes: on the cut's header there,
/// naming for each adjacent chain the parent that braids it with the cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
  pub parent: BlockHeader,
  pub adjacents: Vec<(ChainId, BlockHash)>,
}

impl Cut {
  /// The headers as a cut, if they form one.
  ///
  /// # Errors
  ///
  /// The first way they do not, checking chains in ascending order.
  pub fn new(versions: &Versions, headers: BTreeMap<ChainId, BlockHeader>) -> Result<Self, CutError> {
    let v = cut_version(versions, &headers)?;
    let min = headers.values().map(BlockHeader::height).min().ok_or(CutError::Empty)?;
    let expected: Vec<ChainId> = v.graph_at(min).chains().collect();
    let actual: Vec<ChainId> = headers.keys().copied().collect();
    if expected != actual {
      return Err(CutError::Chains { expected, actual });
    }
    for (chain, h) in &headers {
      let genesis = v.genesis_height(*chain) == Some(h.height());
      for (adjacent, _) in &h.fields().adjacents {
        if let Some(x) = headers.get(adjacent) {
          check_pair(*chain, h, x, genesis)?;
        }
      }
    }
    Ok(Self { headers })
  }

  /// The highest cut at or below `headers`: while two of them do not
  /// braid, the higher steps back to its parent, or at one height both
  /// do, `keep`'s excepted.
  ///
  /// # Errors
  ///
  /// A parent `parent` does not find, or headers that are no cut whatever
  /// their heights.
  pub fn braid<E: From<CutError>>(
    versions: &Versions,
    mut headers: BTreeMap<ChainId, BlockHeader>,
    keep: Option<ChainId>,
    mut parent: impl FnMut(&BlockHeader) -> Result<BlockHeader, E>,
  ) -> Result<Self, E> {
    loop {
      let (source, target) = match Self::new(versions, headers.clone()) {
        Ok(cut) => return Ok(cut),
        Err(CutError::InvalidPair { source, target }) => (source, target),
        Err(e) => return Err(e.into()),
      };
      let find = |hash: BlockHash| {
        headers
          .iter()
          .find(|(_, h)| h.hash() == hash)
          .map(|(c, h)| (*c, h.height()))
      };
      let (Some(a), Some(b)) = (find(source), find(target)) else {
        return Err(CutError::InvalidPair { source, target }.into());
      };
      let back: Vec<ChainId> = match a.1.cmp(&b.1) {
        Ordering::Greater => vec![a.0],
        Ordering::Less => vec![b.0],
        Ordering::Equal => [a.0, b.0].into_iter().filter(|c| Some(*c) != keep).collect(),
      };
      if back.is_empty() {
        return Err(CutError::InvalidPair { source, target }.into());
      }
      for c in back {
        if let Some(h) = headers.get(&c) {
          let p = parent(h)?;
          headers.insert(c, p);
        }
      }
    }
  }

  /// The genesis cut: every chain of the first graph at its genesis.
  ///
  /// # Errors
  ///
  /// A genesis header `genesis` does not have.
  pub fn genesis(v: &ChainwebVersion, genesis: &impl Headers) -> Result<Self, CutError> {
    let headers = v
      .graph_at(0)
      .chains()
      .map(|c| {
        genesis
          .genesis(v.code, c)
          .cloned()
          .map(|h| (c, h))
          .ok_or(CutError::MissingGenesis { chain: c })
      })
      .collect::<Result<_, _>>()?;
    Ok(Self { headers })
  }

  #[must_use]
  pub fn headers(&self) -> &BTreeMap<ChainId, BlockHeader> {
    &self.headers
  }

  #[must_use]
  pub fn get(&self, chain: ChainId) -> Option<&BlockHeader> {
    self.headers.get(&chain)
  }

  /// The sum of the heights, Chainweb's cut height.
  #[must_use]
  pub fn height(&self) -> u64 {
    self
      .headers
      .values()
      .map(BlockHeader::height)
      .fold(0, u64::wrapping_add)
  }

  /// The sum of the headers' weights, wrapping as Chainweb's 256-bit words
  /// do: Chainweb's cut weight.
  #[must_use]
  pub fn weight(&self) -> [u8; 32] {
    weight(&self.headers)
  }

  /// Chainweb's `getCutExtension`: where a new block on `chain` goes, or
  /// `None` while the chain is blocked, because an adjacent chain is a
  /// block behind or because the cut is in a graph transition and the
  /// chain has already reached the new graph. Adjacent chains are those of
  /// the graph at the parent's height; one a block ahead is named by its
  /// parent, one level with the parent by itself.
  #[must_use]
  pub fn extension(&self, v: &ChainwebVersion, chain: ChainId) -> Option<Extension> {
    let parent = self.headers.get(&chain)?;
    let height = parent.height();
    let heights = self.headers.values().map(BlockHeader::height);
    let (min, max) = (heights.clone().min()?, heights.max()?);
    let changes = || std::iter::once(0).chain(v.earlier_graphs.iter().map(|(_, until)| *until));
    let last_change = changes().filter(|h| *h <= max).max().unwrap_or(0);
    if min < last_change && changes().any(|h| h == height) {
      return None;
    }
    let adjacents = v
      .graph_at(height)
      .adjacent(chain)
      .iter()
      .map(|&c| {
        let b = self.headers.get(&c)?;
        if b.height() == height + 1 {
          Some((c, b.parent()))
        } else if b.height() == height {
          Some((c, b.hash()))
        } else {
          None
        }
      })
      .collect::<Option<Vec<_>>>()?;
    Some(Extension {
      parent: parent.clone(),
      adjacents,
    })
  }

  /// Chainweb's `joinIntoHeavier`: this cut joined with the headers of
  /// `other`, which need not braid. On each chain the two branches are
  /// walked back to where they meet, which gives the shared cut; then the
  /// blocks above it extend it in height order, the heavier side's before
  /// the lighter's at a height, and where both branches have a block at a
  /// height only the heavier side's is tried. A block that does not extend
  /// the cut so far is left out, so the result braids. Chains a side does
  /// not have yet stand at their genesis headers while joining and are left
  /// out of the result unless the graph at its lowest height has them.
  ///
  /// The heavier side has the greater weight, then the greater height, then
  /// the greater list of block hashes in ascending order.
  ///
  /// # Errors
  ///
  /// A header between either side and the fork point that `headers` does
  /// not have, or a genesis header it does not have.
  pub fn join_into_heavier(
    &self,
    versions: &Versions,
    other: &BTreeMap<ChainId, BlockHeader>,
    headers: &impl Headers,
  ) -> Result<Self, CutError> {
    let v = cut_version(versions, &self.headers)?;
    let ours_heavier = heavier(&self.headers, other) != Ordering::Less;
    let (ours_priority, theirs_priority) = if ours_heavier { (0, 1) } else { (1, 0) };
    // Both sides then have the same chains, so they zip.
    let ours = with_genesis(v, &self.headers, other, headers)?;
    let theirs = with_genesis(v, other, &self.headers, headers)?;
    let parent = |h: &BlockHeader| {
      headers
        .header(h.chain(), &h.parent())
        .cloned()
        .ok_or(CutError::MissingAncestor {
          chain: h.chain(),
          hash: h.parent(),
        })
    };
    let mut base = BTreeMap::new();
    let mut queue: Vec<(u64, u8, ChainId, BlockHeader)> = Vec::new();
    for ((&chain, a), b) in ours.iter().zip(theirs.values()) {
      let (mut a, mut b) = (a.clone(), b.clone());
      while a.hash() != b.hash() {
        match a.height().cmp(&b.height()) {
          Ordering::Greater => {
            let next = parent(&a)?;
            queue.push((a.height(), ours_priority, chain, a));
            a = next;
          },
          Ordering::Less => {
            let next = parent(&b)?;
            queue.push((b.height(), theirs_priority, chain, b));
            b = next;
          },
          Ordering::Equal => {
            let (next_a, next_b) = (parent(&a)?, parent(&b)?);
            let kept = if ours_heavier { a } else { b };
            queue.push((kept.height(), 0, chain, kept));
            a = next_a;
            b = next_b;
          },
        }
      }
      base.insert(chain, a);
    }
    queue.sort_by_key(|(height, priority, chain, _)| (*height, *priority, *chain));
    let mut cut = Self { headers: base };
    for (_, _, _, header) in queue {
      if let Ok(extended) = cut.extend(versions, header, headers) {
        cut = extended;
      }
    }
    let min = cut
      .headers
      .values()
      .map(BlockHeader::height)
      .min()
      .ok_or(CutError::Empty)?;
    cut.headers.retain(|c, _| v.graph_at(min).contains(*c));
    Ok(cut)
  }

  /// The cut with `header` in place of its parent, and the genesis headers
  /// of any chains its new lowest height brings in, from `genesis`.
  ///
  /// # Errors
  ///
  /// A header that does not extend the cut, or whose adjacent chains are
  /// not its graph's.
  pub fn extend(&self, versions: &Versions, header: BlockHeader, genesis: &impl Headers) -> Result<Self, CutError> {
    let v = versions
      .get(header.version())
      .ok_or(CutError::UnknownVersion(header.version()))?;
    let own_genesis = v.genesis_height(header.chain());
    let graph = v.graph_at(if own_genesis == Some(header.height()) {
      header.height()
    } else {
      header.height().wrapping_sub(1)
    });
    let named: Vec<ChainId> = header.fields().adjacents.iter().map(|(c, _)| *c).collect();
    if !graph.contains(header.chain()) || named != graph.adjacent(header.chain()) {
      return Err(CutError::AdjacentChainMismatch { chain: header.chain() });
    }
    let current = self.headers.get(&header.chain()).ok_or(CutError::Chains {
      expected: vec![header.chain()],
      actual: self.headers.keys().copied().collect(),
    })?;
    if current.hash() != header.parent() {
      return Err(CutError::NonMonotonic { header: header.hash() });
    }
    for &(chain, named) in &header.fields().adjacents {
      let braids = match self.headers.get(&chain) {
        Some(b) => b.hash() == named || b.parent() == named,
        None if v.genesis_height(chain) == Some(header.height()) => named == genesis_parent_hash(v.code, chain),
        None => false,
      };
      if !braids {
        return Err(CutError::InvalidExtension {
          header: header.hash(),
          chain,
        });
      }
    }
    let mut headers = self.headers.clone();
    headers.insert(header.chain(), header);
    let min = headers.values().map(BlockHeader::height).min().unwrap_or(0);
    for chain in v.graph.chains() {
      if headers.contains_key(&chain) || v.genesis_height(chain).is_none_or(|g| g > min) {
        continue;
      }
      let g = genesis
        .genesis(v.code, chain)
        .ok_or(CutError::MissingGenesis { chain })?;
      headers.insert(chain, g.clone());
    }
    Ok(Self { headers })
  }
}

fn weight(headers: &BTreeMap<ChainId, BlockHeader>) -> [u8; 32] {
  headers.values().fold([0; 32], |w, h| add_weight(&w, h.weight()))
}

/// Chainweb's order of cuts by weight (`prioritizeHeavier`): weight, then
/// height, then the sorted block hashes, so that joining is commutative.
fn heavier(a: &BTreeMap<ChainId, BlockHeader>, b: &BTreeMap<ChainId, BlockHeader>) -> Ordering {
  let height = |c: &BTreeMap<ChainId, BlockHeader>| c.values().map(|h| u128::from(h.height())).sum::<u128>();
  let hashes = |c: &BTreeMap<ChainId, BlockHeader>| {
    let mut hashes: Vec<BlockHash> = c.values().map(BlockHeader::hash).collect();
    hashes.sort_unstable();
    hashes
  };
  cmp_weight(&weight(a), &weight(b))
    .then_with(|| height(a).cmp(&height(b)))
    .then_with(|| hashes(a).cmp(&hashes(b)))
}

/// `side` with the genesis header of every chain only `other` has
/// (Chainweb's `joinChains`).
fn with_genesis(
  v: &ChainwebVersion,
  side: &BTreeMap<ChainId, BlockHeader>,
  other: &BTreeMap<ChainId, BlockHeader>,
  headers: &impl Headers,
) -> Result<BTreeMap<ChainId, BlockHeader>, CutError> {
  let mut joined = side.clone();
  for &chain in other.keys() {
    if let Entry::Vacant(slot) = joined.entry(chain) {
      let g = headers
        .genesis(v.code, chain)
        .ok_or(CutError::MissingGenesis { chain })?;
      slot.insert(g.clone());
    }
  }
  Ok(joined)
}

fn cut_version<'a>(
  versions: &'a Versions,
  headers: &BTreeMap<ChainId, BlockHeader>,
) -> Result<&'a ChainwebVersion, CutError> {
  let first = headers.values().next().ok_or(CutError::Empty)?;
  let v = versions
    .get(first.version())
    .ok_or(CutError::UnknownVersion(first.version()))?;
  for (chain, h) in headers {
    if h.version() != v.code {
      return Err(CutError::VersionMismatch { chain: *chain });
    }
    if h.chain() != *chain {
      return Err(CutError::ChainMismatch { chain: *chain });
    }
  }
  Ok(v)
}

/// Chainweb's `checkBraidingOfCutPair` for the header `a` on `chain` and
/// the cut's header `b` on one of the chains `a` names: at most a block
/// apart, and each naming the other's parent, or the higher naming the
/// lower.
///
/// During a graph transition `b` may follow the older graph and not name
/// `a`'s chain at all. Chainweb's check (used only in its tests) throws
/// there, though monotonic extension builds such cuts; here `a` alone must
/// name `b` or its parent, as extension requires. A genesis header names
/// only genesis parent hashes and braids with whatever it is joined to.
fn check_pair(chain: ChainId, a: &BlockHeader, b: &BlockHeader, a_is_genesis: bool) -> Result<(), CutError> {
  let invalid = || CutError::InvalidPair {
    source: a.hash(),
    target: b.hash(),
  };
  if a.height().abs_diff(b.height()) > 1 {
    return Err(invalid());
  }
  let Some(ab) = a.adjacent_parent(b.chain()) else {
    return Ok(());
  };
  let braided = match b.adjacent_parent(chain) {
    Some(ba) => {
      (a.parent() == ba && b.parent() == ab) || (a.height() > b.height() && ab == b.hash()) || a.height() < b.height()
    },
    None => {
      a_is_genesis
        || (a.height() > b.height() && ab == b.hash())
        || (a.height() == b.height() && ab == b.parent())
        || a.height() < b.height()
    },
  };
  if braided { Ok(()) } else { Err(invalid()) }
}

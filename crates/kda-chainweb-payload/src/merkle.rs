//! Chainweb's binary Merkle trees, as the merkle-log version Chainweb pins
//! builds and proves them: a hash over a leaf tag `0x00` or a node tag
//! `0x01`, the tree flattened in construction order, and self-contained
//! inclusion proofs whose object encodes each step's side and sibling.
//! Chainweb's own trees hash with SHA-512/256; the SPV API also builds
//! trees over Keccak-256 for proofs checked on Ethereum.
//!
//! A tree's items are either input bytes, hashed as leaves, or the roots of
//! other trees, taken as they are; that nesting is how a block header's
//! tree contains its payload's and a payload's its outputs'.

use std::fmt;

use kda_pact_crypto::{keccak256, sha512_256};

pub const HASH_SIZE: usize = 32;

/// A step: the side byte, then the sibling's hash.
const STEP_SIZE: usize = HASH_SIZE + 1;

/// The step count (`u32`) and the subject's position (`u64`), both
/// big-endian.
const OBJECT_HEADER: usize = 12;

pub type Digest = [u8; HASH_SIZE];

/// Chainweb's Merkle universe: the big-endian tag an input leaf starts
/// with, naming the type of what follows.
pub mod tag {
  pub const CHAIN_ID: u16 = 0x0002;
  pub const BLOCK_HEIGHT: u16 = 0x0003;
  pub const BLOCK_WEIGHT: u16 = 0x0004;
  pub const FORK_STATE: u16 = 0x0006;
  pub const BLOCK_CREATION_TIME: u16 = 0x0007;
  pub const CHAINWEB_VERSION: u16 = 0x0008;
  pub const HASH_TARGET: u16 = 0x0011;
  pub const TRANSACTION: u16 = 0x0013;
  pub const TRANSACTION_OUTPUT: u16 = 0x0014;
  pub const MINER_DATA: u16 = 0x0017;
  pub const COINBASE_OUTPUT: u16 = 0x0018;
  pub const EPOCH_START_TIME: u16 = 0x0019;
  pub const BLOCK_NONCE: u16 = 0x0020;
  pub const OUTPUT_EVENTS: u16 = 0x0030;
  pub const MINIMAL_PAYLOAD: u16 = 0x0035;
  /// The fields of an Ethereum execution header, in the order an EVM
  /// payload's tree lists them, and receipts, which SPV proofs tag.
  pub const ETH_PARENT_HASH: u16 = 0x0040;
  pub const ETH_OMMERS_HASH: u16 = 0x0041;
  pub const ETH_BENEFICIARY: u16 = 0x0042;
  pub const ETH_STATE_ROOT: u16 = 0x0043;
  pub const ETH_TRANSACTIONS_ROOT: u16 = 0x0044;
  pub const ETH_RECEIPTS_ROOT: u16 = 0x0045;
  pub const ETH_BLOOM: u16 = 0x0046;
  pub const ETH_DIFFICULTY: u16 = 0x0047;
  pub const ETH_BLOCK_NUMBER: u16 = 0x0048;
  pub const ETH_GAS_LIMIT: u16 = 0x0049;
  pub const ETH_GAS_USED: u16 = 0x004a;
  pub const ETH_TIMESTAMP: u16 = 0x004b;
  pub const ETH_EXTRA_DATA: u16 = 0x004c;
  pub const ETH_RANDAO: u16 = 0x004d;
  pub const ETH_NONCE: u16 = 0x004e;
  pub const ETH_BASE_FEE_PER_GAS: u16 = 0x004f;
  pub const ETH_WITHDRAWALS_ROOT: u16 = 0x0050;
  pub const ETH_BLOB_GAS_USED: u16 = 0x0051;
  pub const ETH_EXCESS_BLOB_GAS: u16 = 0x0052;
  pub const ETH_PARENT_BEACON_BLOCK_ROOT: u16 = 0x0053;
  pub const ETH_RECEIPT: u16 = 0x0054;
  pub const ETH_REQUESTS_HASH: u16 = 0x0055;
}

/// An input leaf of the type `tag` names.
#[must_use]
pub fn tagged(tag: u16, bytes: &[u8]) -> MerkleNode {
  let mut input = Vec::with_capacity(2 + bytes.len());
  input.extend_from_slice(&tag.to_be_bytes());
  input.extend_from_slice(bytes);
  MerkleNode::Input(input)
}

/// An item of a tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MerkleNode {
  Input(Vec<u8>),
  Tree(Digest),
}

impl MerkleNode {
  fn hash(&self, algorithm: MerkleHash) -> Digest {
    match self {
      Self::Input(bytes) => algorithm.leaf(bytes),
      Self::Tree(root) => *root,
    }
  }
}

/// The hash a tree is built with, named as the SPV API names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MerkleHash {
  #[default]
  Sha512t256,
  Keccak256,
}

impl MerkleHash {
  #[must_use]
  pub fn name(self) -> &'static str {
    match self {
      Self::Sha512t256 => "SHA512t_256",
      Self::Keccak256 => "Keccak_256",
    }
  }

  fn digest(self, parts: &[&[u8]]) -> Digest {
    match self {
      Self::Sha512t256 => sha512_256(parts),
      Self::Keccak256 => keccak256(&parts.concat()),
    }
  }

  #[must_use]
  pub fn leaf(self, bytes: &[u8]) -> Digest {
    self.digest(&[&[0], bytes])
  }

  #[must_use]
  pub fn node(self, left: &Digest, right: &Digest) -> Digest {
    self.digest(&[&[1], left, right])
  }

  /// The root of a tree with no items.
  fn empty(self) -> Digest {
    self.digest(&[])
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MerkleError {
  IndexOutOfBounds {
    position: usize,
    leaves: usize,
  },
  /// The subject's hash is not the tree's item at its position.
  NotInTree {
    position: usize,
  },
  /// A proof object whose size does not match its step count.
  ObjectSize {
    expected: usize,
    actual: usize,
  },
  /// A step whose side byte is neither `0x00` nor `0x01`.
  InvalidSide(u8),
}

impl fmt::Display for MerkleError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::IndexOutOfBounds { position, leaves } => write!(
        f,
        "Index out of bounds. merkleProof. Expected: (0,{}), Actual: {position}",
        leaves.saturating_sub(1)
      ),
      Self::NotInTree { position } => write!(f, "Item not in tree. merkleProof. Position: {position}"),
      Self::ObjectSize { expected, actual } => write!(
        f,
        "Failed to decode MerkleProofObject because the input is of wrong size. Expected: {expected}, Actual: {actual}"
      ),
      Self::InvalidSide(_) => f.write_str("Invalid ProofObject: runMerkleProofInternal"),
    }
  }
}

impl std::error::Error for MerkleError {}

/// A tree's nodes in construction order: each item as it is pushed, each
/// inner node as soon as its two children are complete, the root last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MerkleTree {
  algorithm: MerkleHash,
  nodes: Vec<Digest>,
}

impl MerkleTree {
  /// Chainweb's tree over `items`, with SHA-512/256.
  #[must_use]
  pub fn new(items: &[MerkleNode]) -> Self {
    Self::with_hash(MerkleHash::Sha512t256, items)
  }

  /// The tree over `items` with `algorithm`; with no items, the single
  /// hash of nothing.
  #[must_use]
  pub fn with_hash(algorithm: MerkleHash, items: &[MerkleNode]) -> Self {
    if items.is_empty() {
      return Self {
        algorithm,
        nodes: vec![algorithm.empty()],
      };
    }
    let mut nodes = Vec::with_capacity(2 * items.len() - 1);
    let mut stack: Vec<(u32, usize)> = Vec::new();
    let mut items = items.iter();
    loop {
      if let [.., (left, _), (right, _)] = stack[..]
        && left == right
      {
        merge(algorithm, &mut nodes, &mut stack);
        continue;
      }
      let Some(item) = items.next() else { break };
      stack.push((0, nodes.len()));
      nodes.push(item.hash(algorithm));
    }
    while stack.len() > 1 {
      merge(algorithm, &mut nodes, &mut stack);
    }
    Self { algorithm, nodes }
  }

  #[must_use]
  pub fn root(&self) -> Digest {
    self.nodes[self.nodes.len() - 1]
  }

  #[must_use]
  pub fn leaf_count(&self) -> usize {
    if self.nodes.len() == 1 && self.nodes[0] == self.algorithm.empty() {
      0
    } else {
      self.nodes.len().div_ceil(2)
    }
  }

  /// The proof that `subject` is the item at `position`.
  ///
  /// # Errors
  ///
  /// A position past the last item, or a subject that is not there.
  pub fn proof(&self, subject: MerkleNode, position: usize) -> Result<MerkleProof, MerkleError> {
    let steps = self.steps(&subject, position)?;
    let mut object = Vec::with_capacity(OBJECT_HEADER + STEP_SIZE * steps.len());
    object_header(&mut object, steps.len() / STEP_SIZE, position);
    object.extend_from_slice(&steps);
    Ok(MerkleProof { subject, object })
  }

  /// The encoded steps from the item at `position` to the root.
  fn steps(&self, subject: &MerkleNode, position: usize) -> Result<Vec<u8>, MerkleError> {
    let leaves = self.leaf_count();
    if position >= leaves {
      return Err(MerkleError::IndexOutOfBounds { position, leaves });
    }
    let (at, path) = proof_path(position, leaves);
    if self.nodes[at] != subject.hash(self.algorithm) {
      return Err(MerkleError::NotInTree { position });
    }
    let mut steps = Vec::with_capacity(STEP_SIZE * path.len());
    for (side, index) in path {
      steps.push(side as u8);
      steps.extend_from_slice(&self.nodes[index]);
    }
    Ok(steps)
  }
}

fn merge(algorithm: MerkleHash, nodes: &mut Vec<Digest>, stack: &mut Vec<(u32, usize)>) {
  let (level, right) = stack.pop().unwrap_or_default();
  let (_, left) = stack.pop().unwrap_or_default();
  stack.push((level + 1, nodes.len()));
  let node = algorithm.node(&nodes[left], &nodes[right]);
  nodes.push(node);
}

/// Which side of the path the sibling is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Side {
  Left = 0,
  Right = 1,
}

/// The tree index of the item at `position` among `leaves`, and the
/// sibling at each level from it up to the root.
fn proof_path(mut position: usize, mut leaves: usize) -> (usize, Vec<(Side, usize)>) {
  let mut offset = 0;
  let mut path = Vec::new();
  while leaves > 1 {
    let k = largest_power_of_two_below(leaves);
    if position < k {
      path.push((Side::Right, offset + 2 * leaves - 3));
      leaves = k;
    } else {
      path.push((Side::Left, offset + 2 * k - 2));
      offset += 2 * k - 1;
      position -= k;
      leaves -= k;
    }
  }
  path.reverse();
  (offset, path)
}

fn largest_power_of_two_below(n: usize) -> usize {
  1 << (usize::BITS - 1 - (n - 1).leading_zeros())
}

fn object_header(object: &mut Vec<u8>, steps: usize, position: usize) {
  let steps = u32::try_from(steps).unwrap_or(u32::MAX);
  object.extend_from_slice(&steps.to_be_bytes());
  object.extend_from_slice(&(position as u64).to_be_bytes());
}

/// An inclusion proof: the subject and the object that leads from it to a
/// root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MerkleProof {
  pub subject: MerkleNode,
  object: Vec<u8>,
}

impl MerkleProof {
  /// The proof that `subject` is the item at the first tree's position,
  /// whose root is the item at the second's, and so on: the root it leads
  /// to is the last tree's.
  ///
  /// # Errors
  ///
  /// The first tree in which the subject, or the previous tree's root, is
  /// not at the given position.
  pub fn compose(subject: MerkleNode, trees: &[(usize, &MerkleTree)]) -> Result<Self, MerkleError> {
    let mut steps = Vec::new();
    let mut count = 0;
    let mut current = subject.clone();
    for &(position, tree) in trees {
      let s = tree.steps(&current, position)?;
      count += s.len() / STEP_SIZE;
      steps.extend_from_slice(&s);
      current = MerkleNode::Tree(tree.root());
    }
    let first = trees.first().map_or(0, |(p, _)| *p);
    let mut object = Vec::with_capacity(OBJECT_HEADER + steps.len());
    object_header(&mut object, count, first);
    object.extend_from_slice(&steps);
    Ok(Self { subject, object })
  }

  /// A proof from its subject and encoded object.
  ///
  /// # Errors
  ///
  /// An object whose size does not match the step count it declares.
  pub fn decode(subject: MerkleNode, object: Vec<u8>) -> Result<Self, MerkleError> {
    if object.len() < OBJECT_HEADER {
      return Err(MerkleError::ObjectSize {
        expected: OBJECT_HEADER,
        actual: object.len(),
      });
    }
    let steps = u32::from_be_bytes([object[0], object[1], object[2], object[3]]) as usize;
    let expected = OBJECT_HEADER + STEP_SIZE * steps;
    if object.len() != expected {
      return Err(MerkleError::ObjectSize {
        expected,
        actual: object.len(),
      });
    }
    Ok(Self { subject, object })
  }

  #[must_use]
  pub fn object(&self) -> &[u8] {
    &self.object
  }

  /// The root the proof leads to in Chainweb's trees.
  ///
  /// # Errors
  ///
  /// A step whose side byte is invalid.
  pub fn run(&self) -> Result<Digest, MerkleError> {
    self.run_with(MerkleHash::Sha512t256)
  }

  /// The root the proof leads to in trees built with `algorithm`.
  ///
  /// # Errors
  ///
  /// A step whose side byte is invalid.
  pub fn run_with(&self, algorithm: MerkleHash) -> Result<Digest, MerkleError> {
    let mut current = self.subject.hash(algorithm);
    for step in self.object[OBJECT_HEADER..].as_chunks::<STEP_SIZE>().0 {
      let mut sibling = [0; HASH_SIZE];
      sibling.copy_from_slice(&step[1..]);
      current = match step[0] {
        0 => algorithm.node(&sibling, &current),
        1 => algorithm.node(&current, &sibling),
        b => return Err(MerkleError::InvalidSide(b)),
      };
    }
    Ok(current)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn inputs(n: usize) -> Vec<MerkleNode> {
    (0..n)
      .map(|i| MerkleNode::Input(format!("item {i}").into_bytes()))
      .collect()
  }

  /// RFC 6962's shape: the root of `n` items is the node over the largest
  /// power-of-two prefix and the rest.
  fn reference_root(items: &[MerkleNode]) -> Digest {
    match items {
      [] => sha512_256(&[]),
      [one] => one.hash(MerkleHash::Sha512t256),
      _ => {
        let k = largest_power_of_two_below(items.len());
        MerkleHash::Sha512t256.node(&reference_root(&items[..k]), &reference_root(&items[k..]))
      },
    }
  }

  #[test]
  fn roots_match_the_recursive_definition() {
    for n in 0..40 {
      let items = inputs(n);
      let tree = MerkleTree::new(&items);
      assert_eq!(tree.root(), reference_root(&items), "{n} items");
      assert_eq!(tree.leaf_count(), n);
    }
  }

  #[test]
  fn every_item_proves_to_the_root() {
    for n in 1..40 {
      let items = inputs(n);
      let tree = MerkleTree::new(&items);
      for (i, item) in items.iter().enumerate() {
        let proof = tree.proof(item.clone(), i).expect("item is in the tree");
        assert_eq!(proof.run(), Ok(tree.root()), "item {i} of {n}");
        let decoded = MerkleProof::decode(item.clone(), proof.object().to_vec()).expect("well-formed");
        assert_eq!(decoded, proof);
      }
      assert_eq!(
        tree.proof(items[0].clone(), n),
        Err(MerkleError::IndexOutOfBounds { position: n, leaves: n })
      );
    }
    let tree = MerkleTree::new(&inputs(5));
    assert_eq!(
      tree.proof(MerkleNode::Input(b"other".to_vec()), 2),
      Err(MerkleError::NotInTree { position: 2 })
    );
  }

  #[test]
  fn composed_proofs_reach_the_outer_root() {
    let inner = MerkleTree::new(&inputs(7));
    let mut outer_items = inputs(4);
    outer_items.insert(2, MerkleNode::Tree(inner.root()));
    let outer = MerkleTree::new(&outer_items);
    let subject = inputs(7)[5].clone();
    let proof = MerkleProof::compose(subject.clone(), &[(5, &inner), (2, &outer)]).expect("nested");
    assert_eq!(proof.run(), Ok(outer.root()));
    assert_eq!(&proof.object()[4..12], &5u64.to_be_bytes());
    assert_eq!(
      MerkleProof::decode(subject, proof.object()[..20].to_vec()).map(|_| ()),
      Err(MerkleError::ObjectSize {
        expected: OBJECT_HEADER + STEP_SIZE * 6,
        actual: 20
      })
    );
  }
}

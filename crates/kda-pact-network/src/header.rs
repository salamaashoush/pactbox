//! Block headers as Chainweb hashes them: a header's hash is the root of a
//! Merkle tree over its tagged fields followed by the hashes of the
//! adjacent chains' parent headers, so a header commits to its payload, its
//! parent, and its neighbours' parents.

use std::fmt;

use kda_pact_crypto::{decode_base64url, encode_base64url};

use crate::graph::ChainId;
use crate::merkle::{Digest, MerkleNode, MerkleTree};

/// Chainweb's Merkle universe: the big-endian tag an input leaf starts
/// with, naming the type of what follows.
pub(crate) mod tag {
  pub(crate) const CHAIN_ID: u16 = 0x0002;
  pub(crate) const BLOCK_HEIGHT: u16 = 0x0003;
  pub(crate) const BLOCK_WEIGHT: u16 = 0x0004;
  pub(crate) const FORK_STATE: u16 = 0x0006;
  pub(crate) const BLOCK_CREATION_TIME: u16 = 0x0007;
  pub(crate) const CHAINWEB_VERSION: u16 = 0x0008;
  pub(crate) const HASH_TARGET: u16 = 0x0011;
  pub(crate) const TRANSACTION: u16 = 0x0013;
  pub(crate) const TRANSACTION_OUTPUT: u16 = 0x0014;
  pub(crate) const MINER_DATA: u16 = 0x0017;
  pub(crate) const COINBASE_OUTPUT: u16 = 0x0018;
  pub(crate) const EPOCH_START_TIME: u16 = 0x0019;
  pub(crate) const BLOCK_NONCE: u16 = 0x0020;
}

pub(crate) fn tagged(tag: u16, bytes: &[u8]) -> MerkleNode {
  let mut input = Vec::with_capacity(2 + bytes.len());
  input.extend_from_slice(&tag.to_be_bytes());
  input.extend_from_slice(bytes);
  MerkleNode::Input(input)
}

/// The hash of a block header, or of a payload, a payload's transactions
/// or outputs: a Merkle root, written as unpadded base64url.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockHash(pub Digest);

impl BlockHash {
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    decode_base64url(text.as_bytes()).ok()?.try_into().ok().map(Self)
  }
}

impl fmt::Display for BlockHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&encode_base64url(&self.0))
  }
}

impl fmt::Debug for BlockHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "BlockHash({self})")
  }
}

/// Where the fields sit among a header tree's items; the adjacent parent
/// hashes follow them in chain order.
pub(crate) const PARENT_POSITION: usize = 2;
pub(crate) const PAYLOAD_POSITION: usize = 4;
pub(crate) const HEADER_FIELDS: usize = 11;

/// A header's fields. Times are microseconds since the POSIX epoch; the
/// target and weight are 256-bit little-endian integers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderFields {
  pub fork_state: u64,
  pub creation_time: i64,
  pub parent: BlockHash,
  /// The parent header of each adjacent chain, in chain order.
  pub adjacents: Vec<(ChainId, BlockHash)>,
  pub target: [u8; 32],
  pub payload_hash: BlockHash,
  pub chain: ChainId,
  pub weight: [u8; 32],
  pub height: u64,
  pub version: u32,
  pub epoch_start: i64,
  pub nonce: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockHeader {
  fields: HeaderFields,
  hash: BlockHash,
}

impl BlockHeader {
  #[must_use]
  pub fn new(mut fields: HeaderFields) -> Self {
    fields.adjacents.sort_unstable_by_key(|(c, _)| *c);
    let hash = BlockHash(MerkleTree::new(&items(&fields)).root());
    Self { fields, hash }
  }

  #[must_use]
  pub fn fields(&self) -> &HeaderFields {
    &self.fields
  }

  #[must_use]
  pub fn hash(&self) -> BlockHash {
    self.hash
  }

  #[must_use]
  pub fn height(&self) -> u64 {
    self.fields.height
  }

  #[must_use]
  pub fn chain(&self) -> ChainId {
    self.fields.chain
  }

  #[must_use]
  pub fn creation_time(&self) -> i64 {
    self.fields.creation_time
  }

  #[must_use]
  pub fn parent(&self) -> BlockHash {
    self.fields.parent
  }

  #[must_use]
  pub fn payload_hash(&self) -> BlockHash {
    self.fields.payload_hash
  }

  /// The parent header hash of an adjacent chain.
  #[must_use]
  pub fn adjacent_parent(&self, chain: ChainId) -> Option<BlockHash> {
    self.fields.adjacents.iter().find(|(c, _)| *c == chain).map(|(_, h)| *h)
  }

  /// The position of an adjacent chain's parent hash among the header
  /// tree's items.
  pub(crate) fn adjacent_position(&self, chain: ChainId) -> Option<usize> {
    self
      .fields
      .adjacents
      .iter()
      .position(|(c, _)| *c == chain)
      .map(|i| HEADER_FIELDS + i)
  }

  pub(crate) fn tree(&self) -> MerkleTree {
    MerkleTree::new(&items(&self.fields))
  }
}

fn items(f: &HeaderFields) -> Vec<MerkleNode> {
  let mut items = Vec::with_capacity(HEADER_FIELDS + f.adjacents.len());
  items.extend([
    tagged(tag::FORK_STATE, &f.fork_state.to_le_bytes()),
    tagged(tag::BLOCK_CREATION_TIME, &f.creation_time.to_le_bytes()),
    MerkleNode::Tree(f.parent.0),
    tagged(tag::HASH_TARGET, &f.target),
    MerkleNode::Tree(f.payload_hash.0),
    tagged(tag::CHAIN_ID, &f.chain.0.to_le_bytes()),
    tagged(tag::BLOCK_WEIGHT, &f.weight),
    tagged(tag::BLOCK_HEIGHT, &f.height.to_le_bytes()),
    tagged(tag::CHAINWEB_VERSION, &f.version.to_le_bytes()),
    tagged(tag::EPOCH_START_TIME, &f.epoch_start.to_le_bytes()),
    tagged(tag::BLOCK_NONCE, &f.nonce.to_le_bytes()),
  ]);
  items.extend(f.adjacents.iter().map(|(_, h)| MerkleNode::Tree(h.0)));
  items
}

/// The parent hash of a chain's genesis header, which no header has:
/// untagged leaves over a marker, the version code and the chain.
#[must_use]
pub fn genesis_parent_hash(version: u32, chain: ChainId) -> BlockHash {
  BlockHash(
    MerkleTree::new(&[
      MerkleNode::Input(b"CHAINWEB_GENESIS".to_vec()),
      MerkleNode::Input(version.to_le_bytes().to_vec()),
      MerkleNode::Input(chain.0.to_le_bytes().to_vec()),
    ])
    .root(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hash(text: &str) -> BlockHash {
    BlockHash::parse(text).expect("32-byte base64url")
  }

  fn u256(text: &str) -> [u8; 32] {
    hash(text).0
  }

  /// Mainnet chain 0 at height 1,000,000, from Chainweb's API
  /// documentation.
  #[test]
  fn mainnet_header_hash() {
    let header = BlockHeader::new(HeaderFields {
      fork_state: 0,
      creation_time: 1_602_382_624_629_329,
      parent: hash("HaXABq1PKSKlhncJk0_Mt75_lL7NS3wI627QfXZ_85k"),
      adjacents: vec![
        (ChainId(15), hash("MItdqgHZxf7j6l0oE8X-G9-VyMbnQmZrtSniuRe_EJ8")),
        (ChainId(5), hash("Mpic85rur2MYf3zli8s8bHxTFjriFoMPTr6ZPs8sjxM")),
        (ChainId(10), hash("VBKuhU_hQmuvKlx88A5o-FH0rzNo59NsdxmOGNBQ-yc")),
      ],
      target: u256("QrcsbEm-3WjyCGAGlzIEhLEN3ZMWORoyYy8AAAAAAAA"),
      payload_hash: hash("GpaWbHkHrCjRhY8hKE0qZ1WsBBaG3Y_zkFLV2sYumQA"),
      chain: ChainId(0),
      weight: u256("NQn4BGftuWAeAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
      height: 1_000_000,
      version: 5,
      epoch_start: 1_602_381_443_331_834,
      nonce: 13_095_611_958_898_437,
    });
    assert_eq!(header.hash().to_string(), "k0an0qEORusqQg9ZjKrxa-0Bo0-hQVYLXqWi5LHxg3k");
    assert_eq!(header.adjacent_position(ChainId(10)), Some(HEADER_FIELDS + 1));
  }
}

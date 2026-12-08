//! Genesis headers. A chain's genesis header has no parent; it commits
//! instead to a hash of the version and chain, as do its adjacent parents,
//! and carries the version's genesis time, target and the chain's genesis
//! payload. A chain a later graph added starts at the height that graph
//! took over, braided with that graph.

use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_payload::merkle::{MerkleNode, MerkleTree};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

use crate::header::{BlockHash, BlockHeader, HeaderFields};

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

/// The fields of `chain`'s genesis header over `payload`; `None` for a
/// chain the version does not have.
#[must_use]
pub fn genesis_fields(version: &ChainwebVersion, chain: ChainId, payload: PayloadHash) -> Option<HeaderFields> {
  let height = version.genesis_height(chain)?;
  let graph = version.graph_at(height);
  let time = *version.genesis.time.get(chain)?;
  Some(HeaderFields {
    fork_state: 0,
    creation_time: time,
    parent: genesis_parent_hash(version.code, chain),
    adjacents: graph
      .adjacent(chain)
      .iter()
      .map(|&a| (a, genesis_parent_hash(version.code, a)))
      .collect(),
    target: *version.genesis.target.get(chain)?,
    payload_hash: payload,
    chain,
    weight: [0; 32],
    height,
    version: version.code,
    epoch_start: time,
    nonce: 0,
  })
}

/// `chain`'s genesis header over `payload`.
#[must_use]
pub fn genesis_header(version: &ChainwebVersion, chain: ChainId, payload: PayloadHash) -> Option<BlockHeader> {
  genesis_fields(version, chain, payload).map(BlockHeader::new)
}

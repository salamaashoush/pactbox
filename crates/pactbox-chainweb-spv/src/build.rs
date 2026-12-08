//! Building a transaction output proof, as `/spv` does, from the blocks
//! on each chain's branch: from the command's output up through its
//! block's outputs, payload and header trees, up the source chain to the
//! height at which the target chain's header reaches it, and across the
//! adjacent-parent links of the shortest path from the target chain.

use pactbox_chainweb_header::{BlockHash, BlockHeader, PARENT_POSITION, PAYLOAD_POSITION};
use pactbox_chainweb_payload::merkle::{MerkleProof, MerkleTree};
use pactbox_chainweb_payload::{BlockOutputs, BlockPayload, OUTPUTS_POSITION};
use pactbox_chainweb_version::{ChainGraph, ChainId};
use pactbox_crypto::PactHash;

use crate::{OutputProof, ProofError};

/// The blocks a proof is built from.
pub trait ProofSource {
  type Error;

  /// The block on `chain`'s branch holding the command `key`, and the
  /// command's position in it.
  ///
  /// # Errors
  ///
  /// The source failing.
  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<(BlockHeader, usize)>, Self::Error>;

  /// The header at `height` on `chain`'s branch.
  ///
  /// # Errors
  ///
  /// The source failing.
  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Self::Error>;

  /// A header of `chain`.
  ///
  /// # Errors
  ///
  /// The source failing.
  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Self::Error>;

  /// A block's payload and outputs.
  ///
  /// # Errors
  ///
  /// The source failing.
  fn outputs(&self, header: &BlockHeader) -> Result<Option<(BlockPayload, BlockOutputs)>, Self::Error>;
}

/// The proof that the command `key` on `source` produced its output, for
/// redemption on `target`. Its root is the header on `target`'s branch as
/// many blocks above the command's as the chains are apart in `graph`.
///
/// # Errors
///
/// The source failing; inside, an unknown chain, a command not on
/// `source`'s branch, or a target that has not reached the header the
/// proof needs.
pub fn output_proof<S: ProofSource>(
  blocks: &S,
  graph: &ChainGraph,
  source: ChainId,
  key: &PactHash,
  target: ChainId,
) -> Result<Result<OutputProof, ProofError>, S::Error> {
  for chain in [source, target] {
    if !graph.contains(chain) {
      return Ok(Err(ProofError::UnknownChain(chain)));
    }
  }
  let Some((block, index)) = blocks.locate(source, key)? else {
    return Ok(Err(ProofError::TransactionNotFound(*key)));
  };
  let Some(path) = graph.shortest_path(target, source) else {
    return Ok(Err(ProofError::TargetNotReachable));
  };
  let height = block.height();
  let Some(mut current) = blocks.on_branch(target, height + path.len() as u64)? else {
    return Ok(Err(ProofError::TargetNotReachable));
  };
  let mut crossings: Vec<(usize, BlockHeader)> = Vec::with_capacity(path.len());
  for &next in &path {
    let (Some(position), Some(parent)) = (current.adjacent_position(next), current.adjacent_parent(next)) else {
      return Ok(Err(ProofError::TargetNotReachable));
    };
    let Some(parent) = blocks.header(next, &parent)? else {
      return Ok(Err(ProofError::TargetNotReachable));
    };
    crossings.push((position, std::mem::replace(&mut current, parent)));
  }
  crossings.reverse();
  let mut up = Vec::new();
  while current.height() > height {
    let Some(parent) = blocks.header(source, &current.parent())? else {
      return Ok(Err(ProofError::TargetNotReachable));
    };
    up.push(std::mem::replace(&mut current, parent));
  }
  up.reverse();
  let Some((payload, outputs)) = blocks.outputs(&block)? else {
    return Ok(Err(ProofError::TransactionNotFound(*key)));
  };
  let Some((subject, position)) = outputs.output(index) else {
    return Ok(Err(ProofError::TransactionNotFound(*key)));
  };
  let mut trees: Vec<(usize, MerkleTree)> = vec![
    (position, outputs.tree()),
    (OUTPUTS_POSITION, payload.tree()),
    (PAYLOAD_POSITION, block.tree()),
  ];
  trees.extend(up.iter().map(|h| (PARENT_POSITION, h.tree())));
  trees.extend(crossings.iter().map(|(p, h)| (*p, h.tree())));
  let refs: Vec<(usize, &MerkleTree)> = trees.iter().map(|(p, t)| (*p, t)).collect();
  Ok(
    MerkleProof::compose(subject, &refs)
      .map(|proof| OutputProof { chain: target, proof })
      .map_err(ProofError::from),
  )
}

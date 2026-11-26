//! Block payloads as Chainweb hashes them. A payload's hash is the root of
//! a tree over the roots of two more: its transactions (the miner data,
//! then each command's JSON) and its outputs (the coinbase result, then
//! each command's result JSON).

use crate::header::{BlockHash, tag, tagged};
use crate::merkle::{MerkleNode, MerkleTree};

/// The outputs root's position among the payload tree's items.
pub(crate) const OUTPUTS_POSITION: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockTransactions {
  pub miner_data: Vec<u8>,
  pub transactions: Vec<Vec<u8>>,
}

impl BlockTransactions {
  pub(crate) fn tree(&self) -> MerkleTree {
    let mut items = Vec::with_capacity(1 + self.transactions.len());
    items.push(tagged(tag::MINER_DATA, &self.miner_data));
    items.extend(self.transactions.iter().map(|t| tagged(tag::TRANSACTION, t)));
    MerkleTree::new(&items)
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockOutputs {
  pub coinbase: Vec<u8>,
  pub outputs: Vec<Vec<u8>>,
}

impl BlockOutputs {
  pub(crate) fn tree(&self) -> MerkleTree {
    let mut items = Vec::with_capacity(1 + self.outputs.len());
    items.push(tagged(tag::COINBASE_OUTPUT, &self.coinbase));
    items.extend(self.outputs.iter().map(|o| output_node(o)));
    MerkleTree::new(&items)
  }

  /// The tree item of the `index`th output and its position.
  pub(crate) fn output(&self, index: usize) -> Option<(MerkleNode, usize)> {
    self.outputs.get(index).map(|o| (output_node(o), 1 + index))
  }
}

pub(crate) fn output_node(bytes: &[u8]) -> MerkleNode {
  tagged(tag::TRANSACTION_OUTPUT, bytes)
}

/// The output bytes a proof subject carries, if it is tagged as one.
pub(crate) fn output_bytes(subject: &MerkleNode) -> Option<&[u8]> {
  match subject {
    MerkleNode::Input(bytes) => bytes.strip_prefix(&tag::TRANSACTION_OUTPUT.to_be_bytes()[..]),
    MerkleNode::Tree(_) => None,
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockPayload {
  pub hash: BlockHash,
  pub transactions_hash: BlockHash,
  pub outputs_hash: BlockHash,
}

impl BlockPayload {
  #[must_use]
  pub fn new(transactions: &BlockTransactions, outputs: &BlockOutputs) -> Self {
    let transactions_hash = BlockHash(transactions.tree().root());
    let outputs_hash = BlockHash(outputs.tree().root());
    let hash = BlockHash(payload_tree(transactions_hash, outputs_hash).root());
    Self {
      hash,
      transactions_hash,
      outputs_hash,
    }
  }

  pub(crate) fn tree(&self) -> MerkleTree {
    payload_tree(self.transactions_hash, self.outputs_hash)
  }
}

fn payload_tree(transactions: BlockHash, outputs: BlockHash) -> MerkleTree {
  MerkleTree::new(&[MerkleNode::Tree(transactions.0), MerkleNode::Tree(outputs.0)])
}

//! Chainweb's Merkle trees and block payloads: the tree every Chainweb
//! hash is the root of, the tags that type its leaves, and a block's
//! transactions and outputs with the hashes a header commits to.

pub mod merkle;
mod payload;

pub use payload::{
  BlockOutputs, BlockPayload, BlockTransactions, OUTPUTS_POSITION, PayloadData, PayloadError, PayloadHash,
  PayloadWithOutputs, output_bytes, output_node,
};

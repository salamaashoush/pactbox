//! Chainweb's Merkle trees and block payloads: the tree every Chainweb
//! hash is the root of, the tags that type its leaves, a Pact block's
//! transactions and outputs with the hashes a header commits to, and the
//! Minimal provider's payload.

pub mod merkle;
mod minimal;
mod payload;

pub use minimal::{MAX_ACCOUNT, MinimalPayload};
pub use payload::{
  BlockOutputs, BlockPayload, BlockTransactions, OUTPUTS_POSITION, PayloadData, PayloadError, PayloadHash,
  PayloadWithOutputs, output_bytes, output_node,
};

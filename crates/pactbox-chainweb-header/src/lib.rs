//! Chainweb block headers: their fields, Merkle hash, binary and JSON
//! encodings, genesis headers, and consensus: proof of work, the
//! difficulty adjustment, header validation and cuts.

mod cut;
pub mod difficulty;
mod genesis;
mod header;
mod validation;
mod work;

pub use cut::{Cut, CutError, Extension};
pub use genesis::{genesis_fields, genesis_header, genesis_parent_hash};
pub use header::{
  BlockHash, BlockHeader, HEADER_FIELDS, HeaderFields, PARENT_POSITION, PAYLOAD_POSITION, fork_number, fork_state,
  fork_votes,
};
pub use validation::{
  AdjacentParent, Failure, Headers, Step, ValidationError, Versions, child_fields, epoch_start, next_fork_state,
  pow_target, resolve, validate, validate_chain_step, validate_intrinsic, validate_step,
};
pub use work::{
  NONCE_LEN, TIME_OFFSET, Work, WorkHeader, adjacents_hash, decode_chain, encode_chain, hashes_adjacents,
};

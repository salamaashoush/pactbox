//! The mining API's wire format, which the node and a mining client share:
//! work for a chain (`WorkHeader`: the chain id as four little-endian
//! bytes, the target, then the new header's bytes without its hash), the
//! solved work a miner sends back (the same header bytes with its nonce
//! and possibly a later creation time, read with
//! [`BlockHeader::decode_without_hash`]), and the chain id an update
//! stream is asked for, its four bytes alone.
//!
//! A miner touches two fields of the header bytes: the creation time, the
//! eight bytes after the fork state, and the nonce, the last eight bytes,
//! both little endian.

use kda_chainweb_version::{ChainId, HashTarget};

use crate::difficulty::{meets_target, pow_hash};
use crate::header::BlockHeader;

/// Where the creation time sits in the header bytes.
pub const TIME_OFFSET: usize = 8;
/// The length of the nonce at the end of the header bytes.
pub const NONCE_LEN: usize = 8;
/// The shortest header bytes: a header with no adjacent parents.
const MIN_WORK: usize = 178;

/// A header's bytes without its hash, the part proof of work hashes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Work(Vec<u8>);

impl Work {
  /// `bytes` as work, when they are long enough to be a header.
  #[must_use]
  pub fn new(bytes: Vec<u8>) -> Option<Self> {
    (bytes.len() >= MIN_WORK).then_some(Self(bytes))
  }

  #[must_use]
  pub fn of(header: &BlockHeader) -> Self {
    Self(header.encode_without_hash())
  }

  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  #[must_use]
  pub fn into_bytes(self) -> Vec<u8> {
    self.0
  }

  /// Where the nonce starts.
  #[must_use]
  pub fn nonce_offset(&self) -> usize {
    self.0.len() - NONCE_LEN
  }

  #[must_use]
  pub fn nonce(&self) -> u64 {
    u64::from_le_bytes(self.field(self.nonce_offset()))
  }

  pub fn set_nonce(&mut self, nonce: u64) {
    let at = self.nonce_offset();
    self.0[at..].copy_from_slice(&nonce.to_le_bytes());
  }

  /// The creation time, in microseconds since the POSIX epoch.
  #[must_use]
  pub fn creation_time(&self) -> i64 {
    i64::from_le_bytes(self.field(TIME_OFFSET))
  }

  pub fn set_creation_time(&mut self, micros: i64) {
    self.0[TIME_OFFSET..TIME_OFFSET + 8].copy_from_slice(&micros.to_le_bytes());
  }

  /// The proof-of-work hash.
  #[must_use]
  pub fn pow_hash(&self) -> [u8; 32] {
    pow_hash(&self.0)
  }

  /// Whether the proof-of-work hash meets `target`.
  #[must_use]
  pub fn meets(&self, target: &HashTarget) -> bool {
    meets_target(target, &self.pow_hash())
  }

  fn field(&self, at: usize) -> [u8; 8] {
    let mut out = [0; 8];
    out.copy_from_slice(&self.0[at..at + 8]);
    out
  }
}

/// Work for a chain, as `GET mining/work` answers it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkHeader {
  pub chain: ChainId,
  pub target: HashTarget,
  pub work: Work,
}

impl WorkHeader {
  /// The work of a new header, its nonce and creation time still to be
  /// chosen by the miner.
  #[must_use]
  pub fn of(header: &BlockHeader) -> Self {
    Self {
      chain: header.chain(),
      target: *header.target(),
      work: Work::of(header),
    }
  }

  #[must_use]
  pub fn encode(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(36 + self.work.0.len());
    out.extend_from_slice(&encode_chain(self.chain));
    out.extend_from_slice(&self.target);
    out.extend_from_slice(&self.work.0);
    out
  }

  #[must_use]
  pub fn decode(bytes: &[u8]) -> Option<Self> {
    let (chain, rest) = bytes.split_first_chunk::<4>()?;
    let (target, work) = rest.split_first_chunk::<32>()?;
    Some(Self {
      chain: ChainId(u32::from_le_bytes(*chain)),
      target: *target,
      work: Work::new(work.to_vec())?,
    })
  }
}

/// A chain id as the mining API sends it.
#[must_use]
pub fn encode_chain(chain: ChainId) -> [u8; 4] {
  chain.0.to_le_bytes()
}

#[must_use]
pub fn decode_chain(bytes: &[u8]) -> Option<ChainId> {
  Some(ChainId(u32::from_le_bytes(bytes.try_into().ok()?)))
}

#[cfg(test)]
mod tests {
  use kda_chainweb_payload::PayloadHash;

  use super::*;
  use crate::header::{BlockHash, HeaderFields};

  fn header() -> BlockHeader {
    BlockHeader::new(HeaderFields {
      fork_state: 1,
      creation_time: 1_700_000_000_000_000,
      parent: BlockHash([1; 32]),
      adjacents: vec![
        (ChainId(5), BlockHash([5; 32])),
        (ChainId(10), BlockHash([10; 32])),
        (ChainId(15), BlockHash([15; 32])),
      ],
      target: [0xff; 32],
      payload_hash: PayloadHash([2; 32]),
      chain: ChainId(0),
      weight: [3; 32],
      height: 7,
      version: 2,
      epoch_start: 1_699_999_000_000_000,
      nonce: 0,
    })
  }

  #[test]
  fn work_round_trips_with_the_miners_fields() {
    let h = header();
    let work = WorkHeader::of(&h);
    assert_eq!(work.work.as_bytes().len(), 286);
    let bytes = work.encode();
    assert_eq!(bytes.len(), 4 + 32 + 286);
    let mut decoded = WorkHeader::decode(&bytes).expect("work");
    assert_eq!(decoded, work);
    decoded.work.set_nonce(0x0102_0304_0506_0708);
    decoded.work.set_creation_time(1_700_000_000_000_042);
    assert_eq!(decoded.work.nonce_offset(), 278);
    let solved = BlockHeader::decode_without_hash(decoded.work.as_bytes()).expect("a header");
    assert_eq!(solved.fields().nonce, 0x0102_0304_0506_0708);
    assert_eq!(solved.creation_time(), 1_700_000_000_000_042);
    assert_eq!(solved.parent(), h.parent());
    assert_eq!(decoded.work.pow_hash(), solved.pow_hash());
  }

  #[test]
  fn short_work_is_refused() {
    assert_eq!(WorkHeader::decode(&[0; 40]), None);
    assert_eq!(decode_chain(&[3, 0, 0, 0]), Some(ChainId(3)));
    assert_eq!(decode_chain(&[3, 0, 0]), None);
  }
}

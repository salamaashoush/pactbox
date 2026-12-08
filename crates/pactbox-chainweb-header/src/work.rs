//! The mining API's wire format, which the node and a mining client share:
//! work for a chain (`WorkHeader`: the chain id as four little-endian
//! bytes, the target, then the new header's work bytes), the solved work a
//! miner sends back (the same bytes with its nonce and possibly a later
//! creation time), and the chain id an update stream is asked for, its four
//! bytes alone.
//!
//! The work bytes are what proof of work hashes, Chainweb's
//! `encodeAsMiningWork`: the header without its hash, except that where
//! `hashedAdjacentRecord` is in force the adjacent parent record becomes
//! the marker `f0 f0` and three `(0, adjacents hash)` slots, so work is 286
//! bytes whatever the graph's degree. Solved work in that layout no longer
//! carries the adjacent parents; [`Work::solve`] puts it back on the header
//! it was issued for.
//!
//! A miner touches two fields of the work: the creation time, the eight
//! bytes after the fork state, and the nonce, the last eight bytes, both
//! little endian.

use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, HashTarget};
use pactbox_crypto::sha512_256;

use crate::difficulty::{meets_target, pow_hash};
use crate::header::{BlockHash, BlockHeader};

/// Where the creation time sits in the header bytes.
pub const TIME_OFFSET: usize = 8;
/// The length of the nonce at the end of the header bytes.
pub const NONCE_LEN: usize = 8;
/// The shortest work: a header with no adjacent parents.
const MIN_WORK: usize = 178;
/// Where the adjacent parent record starts, and the marker that stands in
/// its count when the record is hashed.
const ADJACENTS_OFFSET: usize = 48;
const HASHED_MARKER: [u8; 2] = [0xf0, 0xf0];
/// The adjacents hash's slots in the hashed layout, and its size.
const HASHED_SLOTS: usize = 3;
const HASHED_WORK: usize = 286;

/// The bytes proof of work hashes and a miner solves.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Work(Vec<u8>);

impl Work {
  /// `bytes` as work, when they are long enough to be a header.
  #[must_use]
  pub fn new(bytes: Vec<u8>) -> Option<Self> {
    (bytes.len() >= MIN_WORK).then_some(Self(bytes))
  }

  /// `header`'s work on `version`: its bytes without the hash, the
  /// adjacent record hashed where `hashedAdjacentRecord` is in force at
  /// the header's chain and height.
  #[must_use]
  pub fn of(header: &BlockHeader, version: &ChainwebVersion) -> Self {
    let mut bytes = header.encode_without_hash();
    if hashes_adjacents(version, header.chain(), header.height()) {
      let record = 2 + 36 * header.fields().adjacents.len();
      let digest = adjacents_hash(&header.fields().adjacents);
      let mut hashed = Vec::with_capacity(2 + 36 * HASHED_SLOTS);
      hashed.extend_from_slice(&HASHED_MARKER);
      for _ in 0..HASHED_SLOTS {
        hashed.extend_from_slice(&[0; 4]);
        hashed.extend_from_slice(&digest);
      }
      bytes.splice(ADJACENTS_OFFSET..ADJACENTS_OFFSET + record, hashed);
    }
    Self(bytes)
  }

  /// Whether the adjacent record is hashed in these bytes.
  #[must_use]
  pub fn hashes_adjacents(&self) -> bool {
    self.0.get(ADJACENTS_OFFSET..ADJACENTS_OFFSET + 2) == Some(&HASHED_MARKER)
  }

  /// Whether these are work bytes of `version` with the adjacent record
  /// hashed: the marker, and the fork in force at the chain and height
  /// the bytes name. Bytes of any other kind are a header's.
  #[must_use]
  pub fn hashed_on(&self, version: &ChainwebVersion) -> bool {
    let read = |at: usize, len: usize| self.0.get(at..at + len);
    let chain = read(222, 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let height = read(258, 8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
    match (chain, height) {
      (Some(chain), Some(height)) => {
        self.0.len() == HASHED_WORK && self.hashes_adjacents() && hashes_adjacents(version, ChainId(chain), height)
      },
      _ => false,
    }
  }

  /// The payload hash the work commits to, which the node keys the work it
  /// issues by.
  #[must_use]
  pub fn payload_hash(&self) -> Option<PayloadHash> {
    let count = if self.hashes_adjacents() {
      HASHED_SLOTS
    } else {
      usize::from(u16::from_le_bytes(
        self.0.get(ADJACENTS_OFFSET..ADJACENTS_OFFSET + 2)?.try_into().ok()?,
      ))
    };
    let at = ADJACENTS_OFFSET + 2 + 36 * count + 32;
    Some(PayloadHash(self.0.get(at..at + 32)?.try_into().ok()?))
  }

  /// The header `issued` becomes with this solution's nonce and creation
  /// time, when nothing else in the work differs from the work issued.
  #[must_use]
  pub fn solve(&self, issued: &BlockHeader, version: &ChainwebVersion) -> Option<BlockHeader> {
    let mut fields = issued.fields().clone();
    fields.nonce = self.nonce();
    fields.creation_time = self.creation_time();
    let header = BlockHeader::new(fields);
    (Self::of(&header, version) == *self).then_some(header)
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
  pub fn of(header: &BlockHeader, version: &ChainwebVersion) -> Self {
    Self {
      chain: header.chain(),
      target: *header.target(),
      work: Work::of(header, version),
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

/// Whether work on `chain` at `height` hashes its adjacent record.
#[must_use]
pub fn hashes_adjacents(version: &ChainwebVersion, chain: ChainId, height: u64) -> bool {
  version.forks.active(Fork::HashedAdjacentRecord, chain, height, 0)
}

/// Chainweb's `adjacentsHash`: SHA-512/256 of the adjacent parent hashes
/// in ascending chain order, with nothing else.
#[must_use]
pub fn adjacents_hash(adjacents: &[(ChainId, BlockHash)]) -> [u8; 32] {
  let mut sorted: Vec<&(ChainId, BlockHash)> = adjacents.iter().collect();
  sorted.sort_unstable_by_key(|(c, _)| *c);
  let parts: Vec<&[u8]> = sorted.iter().map(|(_, h)| h.0.as_slice()).collect();
  sha512_256(&parts)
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
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_version::{ForkHeight, Forks, OnChains};
  use pactbox_crypto::encode_base64url;

  use super::*;
  use crate::header::{BlockHash, HeaderFields};

  fn header(adjacents: &[u32]) -> BlockHeader {
    BlockHeader::new(HeaderFields {
      fork_state: 1,
      creation_time: 1_700_000_000_000_000,
      parent: BlockHash([1; 32]),
      adjacents: adjacents
        .iter()
        .map(|&c| (ChainId(c), BlockHash([u8::try_from(c).expect("small"); 32])))
        .collect(),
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

  /// The development network with `hashedAdjacentRecord` from `at`.
  fn hashing_from(at: ForkHeight) -> ChainwebVersion {
    let mut v = ChainwebVersion::development();
    v.forks = Forks::new(Fork::ALL.into_iter().map(|f| {
      (
        f,
        OnChains::All(if f == Fork::HashedAdjacentRecord {
          at
        } else {
          v.forks.height(f, ChainId(0))
        }),
      )
    }));
    v
  }

  #[test]
  fn work_round_trips_with_the_miners_fields() {
    let v = ChainwebVersion::development();
    let h = header(&[5, 10, 15]);
    let work = WorkHeader::of(&h, &v);
    assert_eq!(work.work.as_bytes(), h.encode_without_hash().as_slice());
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
    assert_eq!(decoded.work.pow_hash(), solved.pow_hash(&v));
    assert_eq!(decoded.work.payload_hash(), Some(h.payload_hash()));
    assert!(!decoded.work.hashes_adjacents());
  }

  /// Chainweb's `hashedAdjacentBlockHashRecordSmokeTest`: one zero hash.
  #[test]
  fn adjacents_hash_is_plain_sha512_256() {
    let one = adjacents_hash(&[(ChainId(0), BlockHash([0; 32]))]);
    assert_eq!(encode_base64url(&one), "rxPASJkSJKXkxmREa2iKr0j7VFbbNilgGwDsFgx05VQ");
    let a = [(ChainId(2), BlockHash([2; 32])), (ChainId(1), BlockHash([1; 32]))];
    let mut joined = [1; 64];
    joined[32..].fill(2);
    assert_eq!(adjacents_hash(&a), sha512_256(&[&joined]));
  }

  #[test]
  fn hashed_work_has_the_fixed_layout_whatever_the_degree() {
    let v = hashing_from(ForkHeight::Genesis);
    for adjacents in [&[5, 10, 15][..], &[31, 49, 65, 91][..], &[3][..]] {
      let h = header(adjacents);
      let work = Work::of(&h, &v);
      let bytes = work.as_bytes();
      assert_eq!(bytes.len(), 286, "{adjacents:?}");
      let digest = adjacents_hash(&h.fields().adjacents);
      assert_eq!(&bytes[..48], &h.encode_without_hash()[..48]);
      assert_eq!(&bytes[48..50], &[0xf0, 0xf0]);
      for slot in [50, 86, 122] {
        assert_eq!(&bytes[slot..slot + 4], &[0; 4]);
        assert_eq!(&bytes[slot + 4..slot + 36], &digest);
      }
      let legacy = h.encode_without_hash();
      assert_eq!(&bytes[158..], &legacy[legacy.len() - 128..]);
      assert_eq!(&bytes[190..222], &h.payload_hash().0);
      assert!(work.hashes_adjacents());
      assert!(work.hashed_on(&v));
      assert!(!work.hashed_on(&ChainwebVersion::development()));
      assert_eq!(work.payload_hash(), Some(h.payload_hash()));
      assert_eq!(h.pow_hash(&v), pow_hash(bytes));
      assert_ne!(h.pow_hash(&v), h.pow_hash(&ChainwebVersion::development()));
    }
  }

  #[test]
  fn hashed_work_follows_the_fork_height() {
    let v = hashing_from(ForkHeight::Height(8));
    let below = header(&[5, 10, 15]);
    assert!(!Work::of(&below, &v).hashes_adjacents());
    let mut fields = below.fields().clone();
    fields.height = 8;
    assert!(Work::of(&BlockHeader::new(fields), &v).hashes_adjacents());
  }

  #[test]
  fn solved_hashed_work_is_the_issued_header_with_the_miners_fields() {
    let v = hashing_from(ForkHeight::Genesis);
    let issued = header(&[31, 49, 65, 91]);
    let mut work = Work::of(&issued, &v);
    work.set_nonce(42);
    work.set_creation_time(1_700_000_000_000_042);
    let solved = work.solve(&issued, &v).expect("the issued header");
    assert_eq!(solved.fields().nonce, 42);
    assert_eq!(solved.creation_time(), 1_700_000_000_000_042);
    assert_eq!(solved.fields().adjacents, issued.fields().adjacents);
    assert_eq!(Work::of(&solved, &v), work);
    let mut other = work.clone().into_bytes();
    other[200] ^= 1;
    assert_eq!(Work::new(other).and_then(|w| w.solve(&issued, &v)), None);
  }

  #[test]
  fn short_work_is_refused() {
    assert_eq!(WorkHeader::decode(&[0; 40]), None);
    assert_eq!(decode_chain(&[3, 0, 0, 0]), Some(ChainId(3)));
    assert_eq!(decode_chain(&[3, 0, 0]), None);
  }
}

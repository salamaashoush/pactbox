//! Ethereum Prague execution headers as Chainweb's EVM payload provider
//! encodes, hashes and commits to them:
//!
//! - EVM block hash = `keccak256(RLP(21-field header list))`
//! - Chainweb `PayloadHash` = untagged SHA-512/256 Merkle root over the 21
//!   RLP-encoded fields tagged `0x0040..0x0053` and `0x0055` (`0x0054` is
//!   reserved for SPV receipts).

use std::fmt;

use alloy_consensus::Header as ConsensusHeader;
use alloy_eips::eip4895::Withdrawal;
use alloy_primitives::{Address, B64, B256, Bloom, Bytes, U256};
use alloy_rlp::{BufMut, Decodable, Encodable, Header as RlpHeader, length_of_length};
use alloy_trie::root::ordered_trie_root_with_encoder;
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_payload::merkle::{MerkleTree, tag, tagged};
use pactbox_crypto::{keccak256, sha256};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `keccak256(RLP([]))`: the constant ommers hash on post-merge Ethereum.
pub const EMPTY_OMMERS_HASH: B256 = B256::new([
  0x1d, 0xcc, 0x4d, 0xe8, 0xde, 0xc7, 0x5d, 0x7a, 0xab, 0x85, 0xb5, 0x67, 0xb6, 0xcc, 0xd4, 0x1a, 0xd3, 0x12, 0x45,
  0x1b, 0x94, 0x8a, 0x74, 0x13, 0xf0, 0xa1, 0x42, 0xfd, 0x40, 0xd4, 0x93, 0x47,
]);

/// `keccak256(RLP(""))`: the empty MPT root.
pub const EMPTY_ROOT_HASH: B256 = B256::new([
  0x56, 0xe8, 0x1f, 0x17, 0x1b, 0xcc, 0x55, 0xa6, 0xff, 0x83, 0x45, 0xe6, 0x92, 0xc0, 0xf8, 0x6e, 0x5b, 0x48, 0xe0,
  0x1b, 0x99, 0x6c, 0xad, 0xc0, 0x01, 0x62, 0x2f, 0xb5, 0xe3, 0x63, 0xb4, 0x21,
]);

/// Error decoding an [`EvmHeader`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeaderError {
  Rlp(String),
  Json(String),
  MissingPragueField(&'static str),
  BaseFeeOverflow,
}

impl fmt::Display for HeaderError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Rlp(e) => write!(f, "invalid EVM header RLP: {e}"),
      Self::Json(e) => write!(f, "invalid EVM header JSON: {e}"),
      Self::MissingPragueField(name) => write!(f, "EVM header missing Prague field `{name}`"),
      Self::BaseFeeOverflow => f.write_str("EVM header baseFeePerGas exceeds u64"),
    }
  }
}

impl std::error::Error for HeaderError {}

/// A 21-field Prague Ethereum execution header.
///
/// Every Kadena EVM chain activates Shanghai, Cancun and Prague at genesis,
/// so all 21 fields are always present.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvmHeader {
  pub parent_hash: B256,
  pub ommers_hash: B256,
  pub beneficiary: Address,
  pub state_root: B256,
  pub transactions_root: B256,
  pub receipts_root: B256,
  pub logs_bloom: Bloom,
  pub difficulty: U256,
  pub number: u64,
  pub gas_limit: u64,
  pub gas_used: u64,
  pub timestamp: u64,
  pub extra_data: Bytes,
  pub mix_hash: B256,
  pub nonce: B64,
  pub base_fee_per_gas: u64,
  pub withdrawals_root: B256,
  pub blob_gas_used: u64,
  pub excess_blob_gas: u64,
  pub parent_beacon_block_root: B256,
  pub requests_hash: B256,
}

impl EvmHeader {
  /// Converts to `alloy_consensus::Header`.
  #[must_use]
  pub fn to_consensus(&self) -> ConsensusHeader {
    ConsensusHeader {
      parent_hash: self.parent_hash,
      ommers_hash: self.ommers_hash,
      beneficiary: self.beneficiary,
      state_root: self.state_root,
      transactions_root: self.transactions_root,
      receipts_root: self.receipts_root,
      logs_bloom: self.logs_bloom,
      difficulty: self.difficulty,
      number: self.number,
      gas_limit: self.gas_limit,
      gas_used: self.gas_used,
      timestamp: self.timestamp,
      extra_data: self.extra_data.clone(),
      mix_hash: self.mix_hash,
      nonce: self.nonce,
      base_fee_per_gas: Some(self.base_fee_per_gas),
      withdrawals_root: Some(self.withdrawals_root),
      blob_gas_used: Some(self.blob_gas_used),
      excess_blob_gas: Some(self.excess_blob_gas),
      parent_beacon_block_root: Some(self.parent_beacon_block_root),
      requests_hash: Some(self.requests_hash),
      block_access_list_hash: None,
      slot_number: None,
    }
  }

  /// Converts from `alloy_consensus::Header`, requiring all Prague fields.
  ///
  /// # Errors
  ///
  /// Missing Prague field (`base_fee_per_gas`, `withdrawals_root`,
  /// `blob_gas_used`, `excess_blob_gas`, `parent_beacon_block_root`, or
  /// `requests_hash`).
  pub fn from_consensus(h: &ConsensusHeader) -> Result<Self, HeaderError> {
    Ok(Self {
      parent_hash: h.parent_hash,
      ommers_hash: h.ommers_hash,
      beneficiary: h.beneficiary,
      state_root: h.state_root,
      transactions_root: h.transactions_root,
      receipts_root: h.receipts_root,
      logs_bloom: h.logs_bloom,
      difficulty: h.difficulty,
      number: h.number,
      gas_limit: h.gas_limit,
      gas_used: h.gas_used,
      timestamp: h.timestamp,
      extra_data: h.extra_data.clone(),
      mix_hash: h.mix_hash,
      nonce: h.nonce,
      base_fee_per_gas: h
        .base_fee_per_gas
        .ok_or(HeaderError::MissingPragueField("baseFeePerGas"))?,
      withdrawals_root: h
        .withdrawals_root
        .ok_or(HeaderError::MissingPragueField("withdrawalsRoot"))?,
      blob_gas_used: h.blob_gas_used.ok_or(HeaderError::MissingPragueField("blobGasUsed"))?,
      excess_blob_gas: h
        .excess_blob_gas
        .ok_or(HeaderError::MissingPragueField("excessBlobGas"))?,
      parent_beacon_block_root: h
        .parent_beacon_block_root
        .ok_or(HeaderError::MissingPragueField("parentBeaconBlockRoot"))?,
      requests_hash: h.requests_hash.ok_or(HeaderError::MissingPragueField("requestsHash"))?,
    })
  }

  /// RLP-encodes the 21-field header list.
  #[must_use]
  pub fn encode_rlp(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(self.length());
    self.encode(&mut out);
    out
  }

  /// Decodes a 21-field RLP-encoded header.
  ///
  /// # Errors
  ///
  /// Malformed RLP or trailing bytes.
  pub fn decode_rlp(mut bytes: &[u8]) -> Result<Self, HeaderError> {
    let header = Self::decode(&mut bytes).map_err(|e| HeaderError::Rlp(e.to_string()))?;
    if !bytes.is_empty() {
      return Err(HeaderError::Rlp(format!("{} trailing bytes", bytes.len())));
    }
    Ok(header)
  }

  /// EVM block hash: `keccak256(RLP(header))`.
  #[must_use]
  pub fn block_hash(&self) -> B256 {
    B256::from(keccak256(&self.encode_rlp()))
  }

  /// Chainweb `BlockPayloadHash`: untagged SHA-512/256 Merkle root over the
  /// 21 tagged RLP-encoded fields (`0x0040..0x0053`, `0x0055`).
  #[must_use]
  pub fn payload_hash(&self) -> PayloadHash {
    let rlp = |v: &dyn Encodable| {
      let mut buf = Vec::with_capacity(v.length());
      v.encode(&mut buf);
      buf
    };
    let leaves = [
      tagged(tag::ETH_PARENT_HASH, &rlp(&self.parent_hash)),
      tagged(tag::ETH_OMMERS_HASH, &rlp(&self.ommers_hash)),
      tagged(tag::ETH_BENEFICIARY, &rlp(&self.beneficiary)),
      tagged(tag::ETH_STATE_ROOT, &rlp(&self.state_root)),
      tagged(tag::ETH_TRANSACTIONS_ROOT, &rlp(&self.transactions_root)),
      tagged(tag::ETH_RECEIPTS_ROOT, &rlp(&self.receipts_root)),
      tagged(tag::ETH_BLOOM, &rlp(&self.logs_bloom)),
      tagged(tag::ETH_DIFFICULTY, &rlp(&self.difficulty)),
      tagged(tag::ETH_BLOCK_NUMBER, &rlp(&self.number)),
      tagged(tag::ETH_GAS_LIMIT, &rlp(&self.gas_limit)),
      tagged(tag::ETH_GAS_USED, &rlp(&self.gas_used)),
      tagged(tag::ETH_TIMESTAMP, &rlp(&self.timestamp)),
      tagged(tag::ETH_EXTRA_DATA, &rlp(&self.extra_data)),
      tagged(tag::ETH_RANDAO, &rlp(&self.mix_hash)),
      tagged(tag::ETH_NONCE, &rlp(&self.nonce)),
      tagged(tag::ETH_BASE_FEE_PER_GAS, &rlp(&self.base_fee_per_gas)),
      tagged(tag::ETH_WITHDRAWALS_ROOT, &rlp(&self.withdrawals_root)),
      tagged(tag::ETH_BLOB_GAS_USED, &rlp(&self.blob_gas_used)),
      tagged(tag::ETH_EXCESS_BLOB_GAS, &rlp(&self.excess_blob_gas)),
      tagged(tag::ETH_PARENT_BEACON_BLOCK_ROOT, &rlp(&self.parent_beacon_block_root)),
      tagged(tag::ETH_REQUESTS_HASH, &rlp(&self.requests_hash)),
    ];
    PayloadHash(MerkleTree::new(&leaves).root())
  }

  /// Renders the header JSON in chainweb-node's exact key order, including
  /// the computed `"hash"` field at the end.
  #[must_use]
  pub fn to_json(&self) -> String {
    serde_json::to_string(self).unwrap_or_default()
  }

  /// Parses header JSON (ignoring any `"hash"` field in the input, as
  /// chainweb-node recomputes it).
  ///
  /// # Errors
  ///
  /// Invalid JSON or missing required Prague field.
  pub fn from_json(text: &str) -> Result<Self, HeaderError> {
    serde_json::from_str(text).map_err(|e| HeaderError::Json(e.to_string()))
  }

  fn payload_length(&self) -> usize {
    self.parent_hash.length()
      + self.ommers_hash.length()
      + self.beneficiary.length()
      + self.state_root.length()
      + self.transactions_root.length()
      + self.receipts_root.length()
      + self.logs_bloom.length()
      + self.difficulty.length()
      + self.number.length()
      + self.gas_limit.length()
      + self.gas_used.length()
      + self.timestamp.length()
      + self.extra_data.length()
      + self.mix_hash.length()
      + self.nonce.length()
      + self.base_fee_per_gas.length()
      + self.withdrawals_root.length()
      + self.blob_gas_used.length()
      + self.excess_blob_gas.length()
      + self.parent_beacon_block_root.length()
      + self.requests_hash.length()
  }
}

impl Encodable for EvmHeader {
  fn encode(&self, out: &mut dyn BufMut) {
    let header = RlpHeader {
      list: true,
      payload_length: self.payload_length(),
    };
    header.encode(out);
    self.parent_hash.encode(out);
    self.ommers_hash.encode(out);
    self.beneficiary.encode(out);
    self.state_root.encode(out);
    self.transactions_root.encode(out);
    self.receipts_root.encode(out);
    self.logs_bloom.encode(out);
    self.difficulty.encode(out);
    self.number.encode(out);
    self.gas_limit.encode(out);
    self.gas_used.encode(out);
    self.timestamp.encode(out);
    self.extra_data.encode(out);
    self.mix_hash.encode(out);
    self.nonce.encode(out);
    self.base_fee_per_gas.encode(out);
    self.withdrawals_root.encode(out);
    self.blob_gas_used.encode(out);
    self.excess_blob_gas.encode(out);
    self.parent_beacon_block_root.encode(out);
    self.requests_hash.encode(out);
  }

  fn length(&self) -> usize {
    let len = self.payload_length();
    len + length_of_length(len)
  }
}

impl Decodable for EvmHeader {
  fn decode(buf: &mut &[u8]) -> alloy_rlp::Result<Self> {
    let rlp_head = RlpHeader::decode(buf)?;
    if !rlp_head.list {
      return Err(alloy_rlp::Error::UnexpectedString);
    }
    let started = buf.len();
    let header = Self {
      parent_hash: Decodable::decode(buf)?,
      ommers_hash: Decodable::decode(buf)?,
      beneficiary: Decodable::decode(buf)?,
      state_root: Decodable::decode(buf)?,
      transactions_root: Decodable::decode(buf)?,
      receipts_root: Decodable::decode(buf)?,
      logs_bloom: Decodable::decode(buf)?,
      difficulty: Decodable::decode(buf)?,
      number: Decodable::decode(buf)?,
      gas_limit: Decodable::decode(buf)?,
      gas_used: Decodable::decode(buf)?,
      timestamp: Decodable::decode(buf)?,
      extra_data: Decodable::decode(buf)?,
      mix_hash: Decodable::decode(buf)?,
      nonce: Decodable::decode(buf)?,
      base_fee_per_gas: Decodable::decode(buf)?,
      withdrawals_root: Decodable::decode(buf)?,
      blob_gas_used: Decodable::decode(buf)?,
      excess_blob_gas: Decodable::decode(buf)?,
      parent_beacon_block_root: Decodable::decode(buf)?,
      requests_hash: Decodable::decode(buf)?,
    };
    let consumed = started - buf.len();
    if consumed != rlp_head.payload_length {
      return Err(alloy_rlp::Error::ListLengthMismatch {
        expected: rlp_head.payload_length,
        got: consumed,
      });
    }
    Ok(header)
  }
}

/// Wire JSON representation matching chainweb-node's `headerProperties`
/// field order verbatim.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeaderJson {
  parent_hash: B256,
  sha3_uncles: B256,
  miner: Address,
  state_root: B256,
  transactions_root: B256,
  receipts_root: B256,
  logs_bloom: Bloom,
  difficulty: U256,
  #[serde(with = "alloy_serde::quantity")]
  number: u64,
  #[serde(with = "alloy_serde::quantity")]
  gas_limit: u64,
  #[serde(with = "alloy_serde::quantity")]
  gas_used: u64,
  #[serde(with = "alloy_serde::quantity")]
  timestamp: u64,
  extra_data: Bytes,
  mix_hash: B256,
  nonce: B64,
  #[serde(with = "alloy_serde::quantity")]
  base_fee_per_gas: u64,
  withdrawals_root: B256,
  #[serde(with = "alloy_serde::quantity")]
  blob_gas_used: u64,
  #[serde(with = "alloy_serde::quantity")]
  excess_blob_gas: u64,
  parent_beacon_block_root: B256,
  requests_hash: B256,
  #[serde(default)]
  hash: Option<B256>,
}

impl Serialize for EvmHeader {
  fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
    let wire = HeaderJson {
      parent_hash: self.parent_hash,
      sha3_uncles: self.ommers_hash,
      miner: self.beneficiary,
      state_root: self.state_root,
      transactions_root: self.transactions_root,
      receipts_root: self.receipts_root,
      logs_bloom: self.logs_bloom,
      difficulty: self.difficulty,
      number: self.number,
      gas_limit: self.gas_limit,
      gas_used: self.gas_used,
      timestamp: self.timestamp,
      extra_data: self.extra_data.clone(),
      mix_hash: self.mix_hash,
      nonce: self.nonce,
      base_fee_per_gas: self.base_fee_per_gas,
      withdrawals_root: self.withdrawals_root,
      blob_gas_used: self.blob_gas_used,
      excess_blob_gas: self.excess_blob_gas,
      parent_beacon_block_root: self.parent_beacon_block_root,
      requests_hash: self.requests_hash,
      hash: Some(self.block_hash()),
    };
    wire.serialize(serializer)
  }
}

impl<'de> Deserialize<'de> for EvmHeader {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
    let wire = HeaderJson::deserialize(deserializer)?;
    Ok(Self {
      parent_hash: wire.parent_hash,
      ommers_hash: wire.sha3_uncles,
      beneficiary: wire.miner,
      state_root: wire.state_root,
      transactions_root: wire.transactions_root,
      receipts_root: wire.receipts_root,
      logs_bloom: wire.logs_bloom,
      difficulty: wire.difficulty,
      number: wire.number,
      gas_limit: wire.gas_limit,
      gas_used: wire.gas_used,
      timestamp: wire.timestamp,
      extra_data: wire.extra_data,
      mix_hash: wire.mix_hash,
      nonce: wire.nonce,
      base_fee_per_gas: wire.base_fee_per_gas,
      withdrawals_root: wire.withdrawals_root,
      blob_gas_used: wire.blob_gas_used,
      excess_blob_gas: wire.excess_blob_gas,
      parent_beacon_block_root: wire.parent_beacon_block_root,
      requests_hash: wire.requests_hash,
    })
  }
}

/// Computes the Ethereum transactions MPT root over raw EIP-2718 encoded
/// transactions.
#[must_use]
pub fn transactions_root(txs: &[Bytes]) -> B256 {
  if txs.is_empty() {
    return EMPTY_ROOT_HASH;
  }
  ordered_trie_root_with_encoder(txs, |tx, buf| buf.put_slice(tx))
}

/// Computes the Ethereum withdrawals MPT root over EIP-4895 withdrawals.
#[must_use]
pub fn withdrawals_root(withdrawals: &[Withdrawal]) -> B256 {
  if withdrawals.is_empty() {
    return EMPTY_ROOT_HASH;
  }
  ordered_trie_root_with_encoder(withdrawals, |w, buf| w.encode(buf))
}

/// Computes the EIP-7685 execution requests hash:
/// `sha256(concat(sha256(r) for r in requests))`.
#[must_use]
pub fn requests_hash(requests: &[Bytes]) -> B256 {
  let mut buf = Vec::with_capacity(requests.len() * 32);
  for req in requests {
    buf.extend_from_slice(&sha256(req));
  }
  B256::from(sha256(&buf))
}

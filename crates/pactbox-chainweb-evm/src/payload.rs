//! Chainweb EVM payloads: header plus optional execution data
//! (`transactions`, `withdrawals`, `expectedBlobVersionedHashes`,
//! `executionRequests`), RLP wire encoding (`[0, hdr]` or `[1, hdr, data]`,
//! and RLP list for batches), exact chainweb-node JSON, and conversions to
//! and from Engine API V3/V4 payloads.

use std::fmt;

use alloy_consensus::{Transaction, TxEnvelope};
use alloy_eips::eip2718::Decodable2718;
use alloy_eips::eip4895::Withdrawal;
use alloy_primitives::{B64, B256, Bytes, U256};
use alloy_rlp::{BufMut, Decodable, Encodable, Header as RlpHeader, length_of_length};
use alloy_rpc_types_engine::{ExecutionPayloadEnvelopeV4, ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3};
use pactbox_chainweb_payload::PayloadHash;
use pactbox_crypto::sha256;
use serde::{Deserialize, Serialize};

use crate::header::{EMPTY_OMMERS_HASH, EvmHeader, HeaderError, requests_hash, transactions_root, withdrawals_root};

/// EIP-4844 versioned hash version byte for KZG commitments.
const VERSIONED_HASH_VERSION_KZG: u8 = 0x01;
const EIP4844_TX_TYPE: u8 = 0x03;

/// Error decoding or converting an [`EvmPayload`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PayloadError {
  Rlp(String),
  Json(String),
  Header(HeaderError),
  BlobsNotSupported,
  BlockHashMismatch {
    expected: B256,
    computed: B256,
  },
  /// Execution data that is not the body the header commits to.
  BodyMismatch(&'static str),
}

impl fmt::Display for PayloadError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Rlp(e) => write!(f, "invalid EVM payload RLP: {e}"),
      Self::Json(e) => write!(f, "invalid EVM payload JSON: {e}"),
      Self::Header(e) => write!(f, "{e}"),
      Self::BlobsNotSupported => f.write_str("blob transactions are not supported on Kadena EVM"),
      Self::BlockHashMismatch { expected, computed } => {
        write!(
          f,
          "EVM block hash mismatch: engine returned {expected}, rebuilt {computed}"
        )
      },
      Self::BodyMismatch(field) => write!(f, "EVM payload data disagrees with its header's {field}"),
    }
  }
}

impl std::error::Error for PayloadError {}

impl From<HeaderError> for PayloadError {
  fn from(e: HeaderError) -> Self {
    Self::Header(e)
  }
}

/// Execution data carried alongside an EVM header so peers can push blocks
/// directly via `engine_newPayloadV4` without devp2p backfill.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPayloadData {
  pub transactions: Vec<Bytes>,
  pub withdrawals: Vec<Withdrawal>,
  pub expected_blob_versioned_hashes: Vec<B256>,
  pub execution_requests: Vec<Bytes>,
}

impl ExecutionPayloadData {
  fn payload_length(&self) -> usize {
    self.transactions.length()
      + self.withdrawals.length()
      + self.expected_blob_versioned_hashes.length()
      + self.execution_requests.length()
  }
}

impl Encodable for ExecutionPayloadData {
  fn encode(&self, out: &mut dyn BufMut) {
    let header = RlpHeader {
      list: true,
      payload_length: self.payload_length(),
    };
    header.encode(out);
    self.transactions.encode(out);
    self.withdrawals.encode(out);
    self.expected_blob_versioned_hashes.encode(out);
    self.execution_requests.encode(out);
  }

  fn length(&self) -> usize {
    let len = self.payload_length();
    len + length_of_length(len)
  }
}

impl Decodable for ExecutionPayloadData {
  fn decode(buf: &mut &[u8]) -> alloy_rlp::Result<Self> {
    let rlp_head = RlpHeader::decode(buf)?;
    if !rlp_head.list {
      return Err(alloy_rlp::Error::UnexpectedString);
    }
    let started = buf.len();
    let data = Self {
      transactions: Decodable::decode(buf)?,
      withdrawals: Decodable::decode(buf)?,
      expected_blob_versioned_hashes: Decodable::decode(buf)?,
      execution_requests: Decodable::decode(buf)?,
    };
    let consumed = started - buf.len();
    if consumed != rlp_head.payload_length {
      return Err(alloy_rlp::Error::ListLengthMismatch {
        expected: rlp_head.payload_length,
        got: consumed,
      });
    }
    Ok(data)
  }
}

/// An EVM block payload as Chainweb stores and gossips it: the 21-field
/// header plus optional execution data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvmPayload {
  pub header: EvmHeader,
  pub data: Option<ExecutionPayloadData>,
}

impl EvmPayload {
  /// Header-only payload (e.g. genesis, or when devp2p supplies the body).
  #[must_use]
  pub fn header_only(header: EvmHeader) -> Self {
    Self { header, data: None }
  }

  /// Chainweb `BlockPayloadHash` committed by the Chainweb block header.
  #[must_use]
  pub fn payload_hash(&self) -> PayloadHash {
    self.header.payload_hash()
  }

  /// EVM block hash (`keccak256(RLP(header))`).
  #[must_use]
  pub fn block_hash(&self) -> B256 {
    self.header.block_hash()
  }

  /// RLP wire encoding: `[0, header]` when `data` is `None`, or
  /// `[1, header, data]` when `Some`.
  #[must_use]
  pub fn encode_rlp(&self) -> Vec<u8> {
    let mut out = Vec::with_capacity(self.length());
    self.encode(&mut out);
    out
  }

  /// Decodes a single RLP-encoded [`EvmPayload`].
  ///
  /// # Errors
  ///
  /// Malformed RLP, unknown tag, or trailing bytes.
  pub fn decode_rlp(mut bytes: &[u8]) -> Result<Self, PayloadError> {
    let payload = Self::decode(&mut bytes).map_err(|e| PayloadError::Rlp(e.to_string()))?;
    if !bytes.is_empty() {
      return Err(PayloadError::Rlp(format!("{} trailing bytes", bytes.len())));
    }
    Ok(payload)
  }

  /// RLP-encodes a batch of payloads as an RLP list (Chainweb's `PayloadList`).
  #[must_use]
  pub fn encode_batch_rlp(payloads: &[Self]) -> Vec<u8> {
    let mut out = Vec::with_capacity(alloy_rlp::list_length(payloads));
    alloy_rlp::encode_list(payloads, &mut out);
    out
  }

  /// Decodes an RLP list of payloads.
  ///
  /// # Errors
  ///
  /// Malformed RLP or trailing bytes.
  pub fn decode_batch_rlp(mut bytes: &[u8]) -> Result<Vec<Self>, PayloadError> {
    let payloads = Vec::<Self>::decode(&mut bytes).map_err(|e| PayloadError::Rlp(e.to_string()))?;
    if !bytes.is_empty() {
      return Err(PayloadError::Rlp(format!("{} trailing bytes", bytes.len())));
    }
    Ok(payloads)
  }

  /// Renders the payload JSON in chainweb-node's exact key order.
  #[must_use]
  pub fn to_json(&self) -> String {
    serde_json::to_string(self).unwrap_or_default()
  }

  /// Parses payload JSON.
  ///
  /// # Errors
  ///
  /// Invalid JSON.
  pub fn from_json(text: &str) -> Result<Self, PayloadError> {
    serde_json::from_str(text).map_err(|e| PayloadError::Json(e.to_string()))
  }

  /// Renders a batch of payloads as a JSON array.
  #[must_use]
  pub fn encode_batch_json(payloads: &[Self]) -> String {
    serde_json::to_string(payloads).unwrap_or_else(|_| "[]".to_owned())
  }

  /// Checks that the execution data is the body the header commits to:
  /// the transactions, withdrawals and requests hash to the header's
  /// roots, and the blob versioned hashes are those of the blob
  /// transactions, which the header does not commit to directly. A
  /// header-only payload has nothing to check.
  ///
  /// # Errors
  ///
  /// The first field the data disagrees on.
  pub fn verify_body(&self) -> Result<(), PayloadError> {
    let Some(data) = &self.data else {
      return Ok(());
    };
    let h = &self.header;
    if transactions_root(&data.transactions) != h.transactions_root {
      return Err(PayloadError::BodyMismatch("transactionsRoot"));
    }
    if withdrawals_root(&data.withdrawals) != h.withdrawals_root {
      return Err(PayloadError::BodyMismatch("withdrawalsRoot"));
    }
    if requests_hash(&data.execution_requests) != h.requests_hash {
      return Err(PayloadError::BodyMismatch("requestsHash"));
    }
    if blob_versioned_hashes(&data.transactions) != data.expected_blob_versioned_hashes {
      return Err(PayloadError::BodyMismatch("blob transactions"));
    }
    Ok(())
  }

  /// Builds the arguments for `engine_newPayloadV4`, or `None` when this
  /// payload carries only a header.
  #[must_use]
  pub fn to_new_payload_v4(&self) -> Option<(ExecutionPayloadV3, Vec<B256>, B256, Vec<Bytes>)> {
    let data = self.data.as_ref()?;
    let h = &self.header;
    let payload_v3 = ExecutionPayloadV3 {
      payload_inner: ExecutionPayloadV2 {
        payload_inner: ExecutionPayloadV1 {
          parent_hash: h.parent_hash,
          fee_recipient: h.beneficiary,
          state_root: h.state_root,
          receipts_root: h.receipts_root,
          logs_bloom: h.logs_bloom,
          prev_randao: h.mix_hash,
          block_number: h.number,
          gas_limit: h.gas_limit,
          gas_used: h.gas_used,
          timestamp: h.timestamp,
          extra_data: h.extra_data.clone(),
          base_fee_per_gas: U256::from(h.base_fee_per_gas),
          block_hash: h.block_hash(),
          transactions: data.transactions.clone(),
        },
        withdrawals: data.withdrawals.clone(),
      },
      blob_gas_used: h.blob_gas_used,
      excess_blob_gas: h.excess_blob_gas,
    };
    Some((
      payload_v3,
      data.expected_blob_versioned_hashes.clone(),
      h.parent_beacon_block_root,
      data.execution_requests.clone(),
    ))
  }

  /// Reconstructs an [`EvmPayload`] from an `engine_getPayloadV4` response
  /// and the `parent_beacon_block_root` supplied in `PayloadAttributesV3`,
  /// checking that no blobs are present and that the rebuilt header hashes to
  /// `executionPayload.blockHash`.
  ///
  /// # Errors
  ///
  /// Non-empty blobs bundle, `baseFeePerGas` overflow, or header hash mismatch.
  pub fn from_get_payload_v4(
    parent_beacon_block_root: B256,
    envelope: &ExecutionPayloadEnvelopeV4,
  ) -> Result<Self, PayloadError> {
    let blobs = &envelope.envelope_inner.blobs_bundle;
    if !blobs.blobs.is_empty() || !blobs.commitments.is_empty() || !blobs.proofs.is_empty() {
      return Err(PayloadError::BlobsNotSupported);
    }
    let v3 = &envelope.envelope_inner.execution_payload;
    let v2 = &v3.payload_inner;
    let v1 = &v2.payload_inner;
    let base_fee_per_gas: u64 = v1
      .base_fee_per_gas
      .try_into()
      .map_err(|_| HeaderError::BaseFeeOverflow)?;
    let requests: Vec<Bytes> = envelope.execution_requests.iter().cloned().collect();
    let header = EvmHeader {
      parent_hash: v1.parent_hash,
      ommers_hash: EMPTY_OMMERS_HASH,
      beneficiary: v1.fee_recipient,
      state_root: v1.state_root,
      transactions_root: transactions_root(&v1.transactions),
      receipts_root: v1.receipts_root,
      logs_bloom: v1.logs_bloom,
      difficulty: U256::ZERO,
      number: v1.block_number,
      gas_limit: v1.gas_limit,
      gas_used: v1.gas_used,
      timestamp: v1.timestamp,
      extra_data: v1.extra_data.clone(),
      mix_hash: v1.prev_randao,
      nonce: B64::ZERO,
      base_fee_per_gas,
      withdrawals_root: withdrawals_root(&v2.withdrawals),
      blob_gas_used: v3.blob_gas_used,
      excess_blob_gas: v3.excess_blob_gas,
      parent_beacon_block_root,
      requests_hash: requests_hash(&requests),
    };
    let computed = header.block_hash();
    if computed != v1.block_hash {
      return Err(PayloadError::BlockHashMismatch {
        expected: v1.block_hash,
        computed,
      });
    }
    let expected_blob_versioned_hashes = blobs
      .commitments
      .iter()
      .map(|c| {
        let mut h = sha256(c.as_slice());
        h[0] = VERSIONED_HASH_VERSION_KZG;
        B256::from(h)
      })
      .collect();
    Ok(Self {
      header,
      data: Some(ExecutionPayloadData {
        transactions: v1.transactions.clone(),
        withdrawals: v2.withdrawals.clone(),
        expected_blob_versioned_hashes,
        execution_requests: requests,
      }),
    })
  }

  fn payload_length(&self) -> usize {
    match &self.data {
      None => 0u8.length() + self.header.length(),
      Some(data) => 1u8.length() + self.header.length() + data.length(),
    }
  }
}

/// The versioned hashes the blob transactions among `transactions` carry,
/// in order. A transaction that does not decode carries none; the engine
/// refuses it on its own.
fn blob_versioned_hashes(transactions: &[Bytes]) -> Vec<B256> {
  let mut hashes = Vec::new();
  for raw in transactions {
    if raw.first() != Some(&EIP4844_TX_TYPE) {
      continue;
    }
    let mut bytes = raw.as_ref();
    if let Ok(tx) = TxEnvelope::decode_2718(&mut bytes)
      && let Some(blobs) = tx.blob_versioned_hashes()
    {
      hashes.extend_from_slice(blobs);
    }
  }
  hashes
}

impl Encodable for EvmPayload {
  fn encode(&self, out: &mut dyn BufMut) {
    let header = RlpHeader {
      list: true,
      payload_length: self.payload_length(),
    };
    header.encode(out);
    match &self.data {
      None => {
        0u8.encode(out);
        self.header.encode(out);
      },
      Some(data) => {
        1u8.encode(out);
        self.header.encode(out);
        data.encode(out);
      },
    }
  }

  fn length(&self) -> usize {
    let len = self.payload_length();
    len + length_of_length(len)
  }
}

impl Decodable for EvmPayload {
  fn decode(buf: &mut &[u8]) -> alloy_rlp::Result<Self> {
    let rlp_head = RlpHeader::decode(buf)?;
    if !rlp_head.list {
      return Err(alloy_rlp::Error::UnexpectedString);
    }
    let started = buf.len();
    let tag: u8 = Decodable::decode(buf)?;
    let payload = match tag {
      0 => Self {
        header: Decodable::decode(buf)?,
        data: None,
      },
      1 => Self {
        header: Decodable::decode(buf)?,
        data: Some(Decodable::decode(buf)?),
      },
      _ => return Err(alloy_rlp::Error::Custom("invalid EVM payload tag")),
    };
    let consumed = started - buf.len();
    if consumed != rlp_head.payload_length {
      return Err(alloy_rlp::Error::ListLengthMismatch {
        expected: rlp_head.payload_length,
        got: consumed,
      });
    }
    Ok(payload)
  }
}

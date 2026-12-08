//! EVM cross-chain SPV events (`CrosschainInitialized`) and Chainweb's
//! `FakeEventProof` JSON response, matching
//! `Chainweb.PayloadProvider.EVM.SPV`, `Chainweb.SPV` and
//! `Chainweb.SPV.RestAPI.Server`.

use std::fmt;

use alloy_primitives::{Address, B256, Bytes};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::encode_base16;
use serde::Serialize;

/// `keccak256("CrosschainInitialized(uint32,address,uint64,bytes)")` as
/// pinned by `Chainweb.PayloadProvider.EVM.SPV.xLogDataSignature`.
pub const CROSSCHAIN_INITIALIZED_TOPIC: B256 = B256::new([
  0x9d, 0x25, 0x28, 0xc2, 0x4e, 0xdd, 0x57, 0x6d, 0xa7, 0x81, 0x6c, 0xa2, 0xbd, 0xaa, 0x28, 0x76, 0x51, 0x77, 0xc5,
  0x4b, 0x32, 0xfb, 0x18, 0xe2, 0xca, 0x18, 0x56, 0x7f, 0xbc, 0x2a, 0x95, 0x50,
]);

/// Base64url encoding of `"SNAKEOIL"`, the placeholder `object` field of
/// Chainweb's `FakeEventProof`.
pub const FAKE_PROOF_OBJECT: &str = "U05BS0VPSUw";

/// Identifies a cross-chain event on its origin chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XEventId {
  pub height: u64,
  pub transaction_index: u64,
  pub event_index: u64,
}

impl XEventId {
  /// JSON form in aeson's `toJSON` alphabetical key order, as embedded in
  /// `PayloadSpvException` error text.
  #[must_use]
  pub fn to_json(self) -> String {
    format!(
      "{{\"eventIndex\":{},\"height\":{},\"transactionIndex\":{}}}",
      self.event_index, self.height, self.transaction_index
    )
  }
}

/// Errors from `event_proof`, carrying chainweb-node's exact text and
/// matching HTTP status mapping (404 vs 422).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpvEventError {
  InvalidBlockHeight(XEventId),
  InvalidTransactionIndex(XEventId),
  InvalidEventIndex(XEventId),
  UnsupportedEventType(XEventId),
  InvalidEvent(XEventId, String),
  ProofPending(XEventId, u64),
  Engine(String),
}

impl SpvEventError {
  /// HTTP status code matching `spvGetEventProofHandler`.
  #[must_use]
  pub fn http_status(&self) -> u16 {
    match self {
      Self::InvalidBlockHeight(_)
      | Self::InvalidTransactionIndex(_)
      | Self::InvalidEventIndex(_)
      | Self::ProofPending(_, _) => 404,
      Self::UnsupportedEventType(_) | Self::InvalidEvent(_, _) => 422,
      Self::Engine(_) => 500,
    }
  }
}

impl fmt::Display for SpvEventError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidBlockHeight(e) => {
        write!(
          f,
          "The chain has not yet produced a block a the requested height. {}",
          e.to_json()
        )
      },
      Self::InvalidTransactionIndex(e) => {
        write!(
          f,
          "A transaction with that index can not be found in the block. {}",
          e.to_json()
        )
      },
      Self::InvalidEventIndex(e) => {
        write!(
          f,
          "An event with that index can not be found in the transaction. {}",
          e.to_json()
        )
      },
      Self::UnsupportedEventType(e) => {
        write!(f, "The event type is not supported by the protocol. {}", e.to_json())
      },
      Self::InvalidEvent(e, msg) => {
        write!(f, "The event is invalid. {}. {msg}", e.to_json())
      },
      Self::ProofPending(e, cur_height) => {
        write!(
          f,
          "The proof is not yet available on the target chain. {}. Current target chain height: {cur_height}",
          e.to_json()
        )
      },
      Self::Engine(e) => write!(f, "EVM engine error: {e}"),
    }
  }
}

impl std::error::Error for SpvEventError {}

/// A decoded `CrosschainInitialized` event log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrosschainEvent {
  pub sender_address: B256,
  pub target_chain: ChainId,
  pub target_contract: B256,
  pub operation_name: u64,
  pub message: Bytes,
}

/// Left-pads a 20-byte EVM address into Chainweb's 32-byte `Address32`.
#[must_use]
pub fn to_address32(addr: Address) -> B256 {
  let mut bytes = [0u8; 32];
  bytes[12..].copy_from_slice(addr.as_slice());
  B256::from(bytes)
}

/// Decodes a `CrosschainInitialized` log entry (`parseXLogData`).
///
/// # Errors
///
/// Fewer than four topics, mismatched `topic0`, or an invalid target chain id.
pub fn parse_crosschain_log(
  version: &ChainwebVersion,
  event: XEventId,
  address: Address,
  topics: &[B256],
  data: &Bytes,
) -> Result<CrosschainEvent, SpvEventError> {
  if topics.len() < 4 {
    return Err(SpvEventError::InvalidEvent(
      event,
      format!("expected at least four topics but got {}", topics.len()),
    ));
  }
  if topics[0] != CROSSCHAIN_INITIALIZED_TOPIC {
    return Err(SpvEventError::UnsupportedEventType(event));
  }
  let t1 = topics[1].as_slice();
  let target_chain_num = u32::from_be_bytes([t1[28], t1[29], t1[30], t1[31]]);
  let target_chain = ChainId(target_chain_num);
  if !version.graph.contains(target_chain) {
    return Err(SpvEventError::InvalidEvent(
      event,
      format!("invalid target chain id {target_chain_num}"),
    ));
  }
  let t3 = topics[3].as_slice();
  let operation_name = u64::from_be_bytes([t3[24], t3[25], t3[26], t3[27], t3[28], t3[29], t3[30], t3[31]]);
  Ok(CrosschainEvent {
    sender_address: to_address32(address),
    target_chain,
    target_contract: topics[2],
    operation_name,
    message: data.clone(),
  })
}

/// Formats Chainweb's `FakeEventProof` JSON response with exact key order:
/// outer declaration order (`chain`, `object`, `subject`, `algorithm`), and
/// alphabetical keys inside `subject` and `subject.origin`.
#[must_use]
pub fn format_fake_event_proof(
  target_chain: ChainId,
  origin_chain: ChainId,
  event: XEventId,
  decoded: &CrosschainEvent,
) -> String {
  #[derive(Serialize)]
  struct Origin {
    #[serde(rename = "chainId")]
    chain_id: u32,
    contract: String,
    #[serde(rename = "eventIdx")]
    event_idx: u64,
    height: u64,
    #[serde(rename = "transactionIdx")]
    transaction_idx: u64,
  }

  #[derive(Serialize)]
  struct Subject {
    data: String,
    #[serde(rename = "operationName")]
    operation_name: u64,
    origin: Origin,
    #[serde(rename = "targetChainId")]
    target_chain_id: u32,
    #[serde(rename = "targetContract")]
    target_contract: String,
  }

  #[derive(Serialize)]
  struct Proof {
    chain: u32,
    object: &'static str,
    subject: Subject,
    algorithm: &'static str,
  }

  let hex = |bytes: &[u8]| format!("0x{}", encode_base16(bytes));
  let proof = Proof {
    chain: target_chain.0,
    object: FAKE_PROOF_OBJECT,
    subject: Subject {
      data: hex(decoded.message.as_ref()),
      operation_name: decoded.operation_name,
      origin: Origin {
        chain_id: origin_chain.0,
        contract: hex(decoded.sender_address.as_slice()),
        event_idx: event.event_index,
        height: event.height,
        transaction_idx: event.transaction_index,
      },
      target_chain_id: decoded.target_chain.0,
      target_contract: hex(decoded.target_contract.as_slice()),
    },
    algorithm: "SHA512t_256",
  };
  serde_json::to_string(&proof).unwrap_or_default()
}

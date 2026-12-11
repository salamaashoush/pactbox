//! The Engine API surface the EVM payload provider uses (`ExecutionEngine`),
//! HS256 JWT minting via `pactbox-crypto`, and the external HTTP client
//! (`engine-client` feature).

use std::fmt;
use std::time::Duration;

use alloy_primitives::{Address, B256, Bytes};
use alloy_rpc_types_engine::{
  ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId,
  PayloadStatus,
};
use pactbox_crypto::{decode_base16, encode_base16, encode_base64url, hmac_sha256};

use crate::header::EvmHeader;

/// How long one Engine API call may take, as upstream bounds each
/// (`EngineAPI.hs`), whichever engine answers it.
pub const FCU_TIMEOUT: Duration = Duration::from_secs(8);
pub const NEW_PAYLOAD_TIMEOUT: Duration = Duration::from_secs(8);
pub const GET_PAYLOAD_TIMEOUT: Duration = Duration::from_secs(1);
pub const ETH_TIMEOUT: Duration = Duration::from_secs(30);

/// Block tag or number for `eth_getBlockByNumber`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockNumberOrTag {
  Number(u64),
  Latest,
  Safe,
  Finalized,
}

impl BlockNumberOrTag {
  #[must_use]
  pub fn to_rpc_str(self) -> String {
    match self {
      Self::Number(n) => format!("0x{n:x}"),
      Self::Latest => "latest".to_owned(),
      Self::Safe => "safe".to_owned(),
      Self::Finalized => "finalized".to_owned(),
    }
  }
}

/// Minimal view of an Ethereum log entry returned by `eth_getLogs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcLog {
  pub address: Address,
  pub topics: Vec<B256>,
  pub data: Bytes,
  pub transaction_index: Option<u64>,
}

/// Error returned by an [`ExecutionEngine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
  Transport(String),
  Decode(String),
  /// JSON-RPC error object `{code, message}`.
  Rpc {
    code: i64,
    message: String,
  },
}

impl EngineError {
  /// Engine API error code `-38003` (`InvalidPayloadAttributes`).
  pub const INVALID_PAYLOAD_ATTRIBUTES: i64 = -38003;
  /// Engine API error code `-38001` (`UnknownPayload`).
  pub const UNKNOWN_PAYLOAD: i64 = -38001;

  #[must_use]
  pub fn is_invalid_payload_attributes(&self) -> bool {
    matches!(
      self,
      Self::Rpc {
        code: Self::INVALID_PAYLOAD_ATTRIBUTES,
        ..
      }
    )
  }
}

impl fmt::Display for EngineError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Transport(e) => write!(f, "engine transport error: {e}"),
      Self::Decode(e) => write!(f, "engine decode error: {e}"),
      Self::Rpc { code, message } => write!(f, "engine JSON-RPC error {code}: {message}"),
    }
  }
}

impl std::error::Error for EngineError {}

/// The Engine API surface `EvmProvider` drives.
///
/// Both the external HTTP+JWT client ([`HttpEngineClient`]) and the embedded
/// reth engine (`pactbox-chainweb-reth`) implement this trait so one provider
/// state machine serves both.
pub trait ExecutionEngine: Send + Sync {
  /// `eth_chainId`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn chain_id(&self) -> Result<u64, EngineError>;

  /// `eth_getBlockByNumber(block, false)`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError>;

  /// `eth_syncing`: `false` when not syncing, `true` when syncing.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn syncing(&self) -> Result<bool, EngineError>;

  /// `eth_getLogs({fromBlock: n, toBlock: n})`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError>;

  /// `engine_forkchoiceUpdatedV3(state, attributes)`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> Result<ForkchoiceUpdated, EngineError>;

  /// `engine_newPayloadV4(payload, versioned_hashes, beacon_root, requests)`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> Result<PayloadStatus, EngineError>;

  /// `engine_getPayloadV4(id)`.
  ///
  /// # Errors
  ///
  /// Transport, decode, or JSON-RPC failure.
  fn get_payload_v4(&self, id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError>;
}

impl<T: ExecutionEngine + ?Sized> ExecutionEngine for Box<T> {
  fn chain_id(&self) -> Result<u64, EngineError> {
    (**self).chain_id()
  }

  fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
    (**self).block_by_number(block)
  }

  fn syncing(&self) -> Result<bool, EngineError> {
    (**self).syncing()
  }

  fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
    (**self).logs(block_number)
  }

  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> Result<ForkchoiceUpdated, EngineError> {
    (**self).forkchoice_updated_v3(state, attributes)
  }

  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> Result<PayloadStatus, EngineError> {
    (**self).new_payload_v4(payload, versioned_hashes, parent_beacon_block_root, execution_requests)
  }

  fn get_payload_v4(&self, id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
    (**self).get_payload_v4(id)
  }
}

impl<T: ExecutionEngine + ?Sized> ExecutionEngine for std::sync::Arc<T> {
  fn chain_id(&self) -> Result<u64, EngineError> {
    (**self).chain_id()
  }

  fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
    (**self).block_by_number(block)
  }

  fn syncing(&self) -> Result<bool, EngineError> {
    (**self).syncing()
  }

  fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
    (**self).logs(block_number)
  }

  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> Result<ForkchoiceUpdated, EngineError> {
    (**self).forkchoice_updated_v3(state, attributes)
  }

  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> Result<PayloadStatus, EngineError> {
    (**self).new_payload_v4(payload, versioned_hashes, parent_beacon_block_root, execution_requests)
  }

  fn get_payload_v4(&self, id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
    (**self).get_payload_v4(id)
  }
}

/// 32-byte Engine API JWT secret (`64` hex characters without `0x`, matching
/// chainweb-node's `JwtSecret`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JwtSecret(pub [u8; 32]);

impl JwtSecret {
  /// All-zero secret, chainweb-node's default (and masked value in `GET /config`).
  pub const ZERO: Self = Self([0u8; 32]);

  /// Parses 64 hex characters (optional `0x` prefix accepted, whitespace trimmed).
  ///
  /// # Errors
  ///
  /// Invalid hex or length other than 32 bytes.
  pub fn parse(text: &str) -> Result<Self, String> {
    let trimmed = text.trim();
    let hex = trimmed
      .strip_prefix("0x")
      .or_else(|| trimmed.strip_prefix("0X"))
      .unwrap_or(trimmed);
    let bytes = decode_base16(hex.as_bytes()).map_err(|e| format!("invalid JWT secret hex: {e}"))?;
    let arr: [u8; 32] = bytes
      .try_into()
      .map_err(|v: Vec<u8>| format!("JWT secret must be 32 bytes (64 hex chars), got {}", v.len()))?;
    Ok(Self(arr))
  }

  /// Lowercase 64-character hex string without `0x`.
  #[must_use]
  pub fn to_hex(self) -> String {
    encode_base16(&self.0)
  }

  /// Mints an HS256 JWT bearer token with header `{"alg":"HS256","typ":"JWT"}`
  /// and claim `{"iat": <iat_secs>}` (unpadded base64url, HMAC-SHA256 via
  /// `pactbox-crypto`), matching `Chainweb.PayloadProvider.EVM.EngineAPI.getJwtToken`.
  #[must_use]
  pub fn mint_token(&self, iat_secs: u64) -> String {
    // Base64url of `{"alg":"HS256","typ":"JWT"}`.
    const HEADER: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9";
    let claims = encode_base64url(format!("{{\"iat\":{iat_secs}}}").as_bytes());
    let signing_input = format!("{HEADER}.{claims}");
    let sig = hmac_sha256(&self.0, signing_input.as_bytes());
    let sig_b64 = encode_base64url(&sig);
    format!("{signing_input}.{sig_b64}")
  }
}

impl Default for JwtSecret {
  fn default() -> Self {
    Self::ZERO
  }
}

impl fmt::Debug for JwtSecret {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("JwtSecret(<redacted>)")
  }
}

#[cfg(feature = "engine-client")]
mod http {
  use std::sync::atomic::{AtomicU64, Ordering};
  use std::time::{Duration, SystemTime, UNIX_EPOCH};

  use alloy_primitives::{B256, Bytes};
  use alloy_rpc_types_engine::{
    ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId,
    PayloadStatus,
  };
  use alloy_rpc_types_eth::Log as EthRpcLog;
  use serde::Deserialize;
  use serde::de::DeserializeOwned;
  use serde_json::{Value, json};

  use super::{
    BlockNumberOrTag, ETH_TIMEOUT, EngineError, ExecutionEngine, FCU_TIMEOUT, GET_PAYLOAD_TIMEOUT, JwtSecret,
    NEW_PAYLOAD_TIMEOUT, RpcLog,
  };
  use crate::header::EvmHeader;

  #[derive(Deserialize)]
  struct RpcEnvelope {
    result: Option<Value>,
    error: Option<RpcErr>,
  }

  #[derive(Deserialize)]
  struct RpcErr {
    code: i64,
    message: String,
  }

  /// External Engine API client over HTTP with per-request HS256 JWT
  /// authentication, matching chainweb-node's `EngineAPI` client.
  pub struct HttpEngineClient {
    uri: String,
    secret: JwtSecret,
    next_id: AtomicU64,
  }

  impl HttpEngineClient {
    #[must_use]
    pub fn new(uri: impl Into<String>, secret: JwtSecret) -> Self {
      Self {
        uri: uri.into(),
        secret,
        next_id: AtomicU64::new(1),
      }
    }

    #[must_use]
    pub fn uri(&self) -> &str {
      &self.uri
    }

    fn call<T: DeserializeOwned>(&self, method: &str, params: &Value, timeout: Duration) -> Result<T, EngineError> {
      let id = self.next_id.fetch_add(1, Ordering::Relaxed);
      let body = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
      });
      let body_str = serde_json::to_string(&body).map_err(|e| EngineError::Decode(e.to_string()))?;
      let iat = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
      let token = self.secret.mint_token(iat);

      let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build();
      let agent = ureq::Agent::new_with_config(config);
      let mut response = agent
        .post(&self.uri)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Authorization", &format!("Bearer {token}"))
        .send(body_str.as_bytes())
        .map_err(|e| EngineError::Transport(format!("{method} to {}: {e}", self.uri)))?;

      let status = response.status().as_u16();
      let text = response
        .body_mut()
        .read_to_string()
        .map_err(|e| EngineError::Transport(format!("{method} read body: {e}")))?;
      if !(200..300).contains(&status) {
        return Err(EngineError::Transport(format!(
          "{method} HTTP {status}: {}",
          text.chars().take(256).collect::<String>()
        )));
      }

      let envelope: RpcEnvelope = serde_json::from_str(&text).map_err(|e| {
        EngineError::Decode(format!(
          "{method}: {e} (body: {})",
          text.chars().take(256).collect::<String>()
        ))
      })?;
      if let Some(err) = envelope.error {
        return Err(EngineError::Rpc {
          code: err.code,
          message: err.message,
        });
      }
      let result = envelope.result.unwrap_or(Value::Null);
      serde_json::from_value(result).map_err(|e| {
        EngineError::Decode(format!(
          "{method} result: {e} (body: {})",
          text.chars().take(256).collect::<String>()
        ))
      })
    }
  }

  impl ExecutionEngine for HttpEngineClient {
    fn chain_id(&self) -> Result<u64, EngineError> {
      let hex: String = self.call("eth_chainId", &json!([]), ETH_TIMEOUT)?;
      let digits = hex.strip_prefix("0x").unwrap_or(&hex);
      u64::from_str_radix(digits, 16).map_err(|e| EngineError::Decode(format!("eth_chainId `{hex}`: {e}")))
    }

    fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
      let val: Value = self.call("eth_getBlockByNumber", &json!([block.to_rpc_str(), false]), ETH_TIMEOUT)?;
      if val.is_null() {
        return Ok(None);
      }
      serde_json::from_value(val)
        .map(Some)
        .map_err(|e| EngineError::Decode(format!("eth_getBlockByNumber: {e}")))
    }

    fn syncing(&self) -> Result<bool, EngineError> {
      let val: Value = self.call("eth_syncing", &json!([]), ETH_TIMEOUT)?;
      match val {
        Value::Bool(b) => Ok(b),
        Value::Object(_) => Ok(true),
        other => Err(EngineError::Decode(format!("unexpected eth_syncing result: {other}"))),
      }
    }

    fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
      let tag = format!("0x{block_number:x}");
      let logs: Vec<EthRpcLog> = self.call(
        "eth_getLogs",
        &json!([{ "fromBlock": tag, "toBlock": tag }]),
        ETH_TIMEOUT,
      )?;
      Ok(
        logs
          .into_iter()
          .map(|l| RpcLog {
            address: l.inner.address,
            topics: l.inner.data.topics().to_vec(),
            data: l.inner.data.data,
            transaction_index: l.transaction_index,
          })
          .collect(),
      )
    }

    fn forkchoice_updated_v3(
      &self,
      state: ForkchoiceState,
      attributes: Option<PayloadAttributes>,
    ) -> Result<ForkchoiceUpdated, EngineError> {
      let attrs = match attributes {
        Some(a) => serde_json::to_value(a).map_err(|e| EngineError::Decode(e.to_string()))?,
        None => Value::Null,
      };
      self.call("engine_forkchoiceUpdatedV3", &json!([state, attrs]), FCU_TIMEOUT)
    }

    fn new_payload_v4(
      &self,
      payload: ExecutionPayloadV3,
      versioned_hashes: Vec<B256>,
      parent_beacon_block_root: B256,
      execution_requests: Vec<Bytes>,
    ) -> Result<PayloadStatus, EngineError> {
      self.call(
        "engine_newPayloadV4",
        &json!([payload, versioned_hashes, parent_beacon_block_root, execution_requests]),
        NEW_PAYLOAD_TIMEOUT,
      )
    }

    fn get_payload_v4(&self, id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
      self.call("engine_getPayloadV4", &json!([id]), GET_PAYLOAD_TIMEOUT)
    }
  }
}

#[cfg(feature = "engine-client")]
pub use http::HttpEngineClient;

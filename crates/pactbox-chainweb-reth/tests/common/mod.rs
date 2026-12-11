//! Helpers the embedded reth tests share: an in-memory payload store,
//! JSON-RPC calls, and the signed transactions of a block that calls the
//! `0x0420` precompile and emits `CrosschainInitialized`.

use std::collections::BTreeMap;

use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
use alloy_eips::eip2718::Encodable2718;
use alloy_primitives::Bytes;
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use pactbox_chainweb_evm::{CROSSCHAIN_INITIALIZED_TOPIC, EvmPayload, EvmStore};
use pactbox_chainweb_payload::PayloadHash;
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct MemStore(BTreeMap<PayloadHash, EvmPayload>);

impl EvmStore for MemStore {
  type Error = std::convert::Infallible;

  fn payload(&self, hash: &PayloadHash) -> Result<Option<EvmPayload>, Self::Error> {
    Ok(self.0.get(hash).cloned())
  }

  fn insert(&mut self, payload: &EvmPayload) -> Result<(), Self::Error> {
    self.0.insert(payload.payload_hash(), payload.clone());
    Ok(())
  }
}

pub(crate) fn eth_rpc(url: &str, method: &str, params: &Value) -> Value {
  let body = json!({
    "jsonrpc": "2.0",
    "id": 1,
    "method": method,
    "params": params,
  });
  let resp: Value = ureq::post(url)
    .header("Content-Type", "application/json")
    .send(body.to_string())
    .expect("rpc post")
    .body_mut()
    .read_json()
    .expect("rpc json");
  assert!(resp.get("error").is_none(), "{method} on {url} failed: {resp}");
  resp["result"].clone()
}

pub(crate) fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
  let sig = key.sign_hash_sync(&tx.signature_hash()).expect("sign tx");
  let _ = tx.rlp_encoded_fields_length();
  let signed = tx.into_signed(sig);
  let env = TxEnvelope::Eip1559(signed);
  Bytes::from(env.encoded_2718())
}

/// Hand-assembled initcode that:
/// 1. Places `"kadena-evm-diff"` (15 bytes) in memory at offset `0x00..0x0f`.
/// 2. `STATICCALL`s Kadena precompile `0x0420` (SHA-512/256), writing the
///    32-byte digest into memory at `0x20..0x40`.
/// 3. Stores that digest in contract storage slot `0`.
/// 4. Emits `LOG4` with `CROSSCHAIN_INITIALIZED_TOPIC`, target chain `0`,
///    target contract `0x0000...deadbeef`, operation `1`, and data `0x20..0x40`.
/// 5. Returns 1-byte runtime code (`0x00` STOP).
pub(crate) fn precompile_and_crosschain_initcode(msg: &[u8; 15]) -> Bytes {
  let mut code = Vec::new();
  // PUSH15 <msg>, PUSH1 136 (17*8 = 136 = 0x88) SHL -> left-aligned in 32-byte word
  // PUSH1 0x00, MSTORE
  code.push(0x6e); // PUSH15
  code.extend_from_slice(msg);
  code.extend_from_slice(&[0x60, 0x88, 0x1b]); // PUSH1 0x88, SHL
  code.extend_from_slice(&[0x60, 0x00, 0x52]); // PUSH1 0x00, MSTORE

  // STATICCALL(gas=0xffff, addr=0x0420, argsOffset=0x00, argsSize=0x0f, retOffset=0x20, retSize=0x20)
  // Stack order (bottom -> top): retSize, retOffset, argsSize, argsOffset, addr, gas
  code.extend_from_slice(&[0x60, 0x20]); // retSize = 32
  code.extend_from_slice(&[0x60, 0x20]); // retOffset = 0x20
  code.extend_from_slice(&[0x60, 0x0f]); // argsSize = 15
  code.extend_from_slice(&[0x60, 0x00]); // argsOffset = 0x00
  code.extend_from_slice(&[0x61, 0x04, 0x20]); // addr = 0x0420
  code.extend_from_slice(&[0x61, 0xff, 0xff]); // gas = 65535
  code.push(0xfa); // STATICCALL
  code.push(0x50); // POP success

  // SSTORE(slot=0, value=MLOAD(0x20))
  code.extend_from_slice(&[0x60, 0x20, 0x51]); // PUSH1 0x20, MLOAD
  code.extend_from_slice(&[0x60, 0x00, 0x55]); // PUSH1 0x00, SSTORE

  // LOG4(offset=0x20, size=0x20, topic0=CROSSCHAIN_INITIALIZED_TOPIC, topic1=0, topic2=0xdeadbeef, topic3=1)
  // Stack order (bottom -> top): topic3, topic2, topic1, topic0, size, offset
  code.extend_from_slice(&[0x60, 0x01]); // topic3 = operation 1
  code.extend_from_slice(&[0x63, 0xde, 0xad, 0xbe, 0xef]); // topic2 = target contract
  code.extend_from_slice(&[0x60, 0x00]); // topic1 = target chain 0
  code.push(0x7f); // PUSH32 topic0
  code.extend_from_slice(CROSSCHAIN_INITIALIZED_TOPIC.as_slice());
  code.extend_from_slice(&[0x60, 0x20]); // size = 32
  code.extend_from_slice(&[0x60, 0x20]); // offset = 0x20
  code.push(0xa4); // LOG4

  // RETURN 1 byte (0x00) from offset 0x40
  code.extend_from_slice(&[0x60, 0x01, 0x60, 0x40, 0xf3]);
  Bytes::from(code)
}

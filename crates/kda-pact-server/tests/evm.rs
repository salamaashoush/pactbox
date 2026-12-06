//! HTTP integration tests for Chainweb Revolution (`evm-development`) on
//! `kda-pact-server`: `POST /evm/{chain}`, `POST /chainweb/0.0/{ver}/chain/{chain}/eth`,
//! CORS preflight, and Chainweb SPV `FakeEventProof` over HTTP.

#![cfg(feature = "evm")]

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
  use alloy_eips::{eip2718::Encodable2718, eip2930::AccessList};
  use alloy_primitives::{Bytes, TxKind, U256};
  use alloy_signer::SignerSync;
  use alloy_signer_local::PrivateKeySigner;
  use kda_chainweb_evm::{CROSSCHAIN_INITIALIZED_TOPIC, SHA512_256_PRECOMPILE_ADDRESS};
  use kda_pact_crypto::{encode_base16, sha512_256};
  use kda_pact_network::MiningPolicy;
  use kda_pact_server::{AccessLog, MiningMode, NodeConfig, Server};
  use serde_json::{Value, json};

  use crate::common::{post, request};

  fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
    let sig = key.sign_hash_sync(&tx.signature_hash()).expect("sign tx");
    let _ = tx.rlp_encoded_fields_length();
    Bytes::from(TxEnvelope::Eip1559(tx.into_signed(sig)).encoded_2718())
  }

  fn precompile_and_crosschain_initcode(msg: &[u8; 15]) -> Bytes {
    let mut code = Vec::new();
    code.push(0x6e); // PUSH15
    code.extend_from_slice(msg);
    code.extend_from_slice(&[0x60, 0x88, 0x1b, 0x60, 0x00, 0x52]);
    code.extend_from_slice(&[0x60, 0x20, 0x60, 0x20, 0x60, 0x0f, 0x60, 0x00]);
    code.push(0x73); // PUSH20 0x0420
    code.extend_from_slice(SHA512_256_PRECOMPILE_ADDRESS.as_slice());
    code.extend_from_slice(&[0x5a, 0xfa, 0x50]);
    code.extend_from_slice(&[0x60, 0x20, 0x51, 0x60, 0x00, 0x55]);
    code.extend_from_slice(&[0x60, 0x01]);
    code.extend_from_slice(&[0x63, 0xde, 0xad, 0xbe, 0xef]);
    code.extend_from_slice(&[0x60, 0x00]);
    code.push(0x7f); // PUSH32 CROSSCHAIN_INITIALIZED_TOPIC
    code.extend_from_slice(CROSSCHAIN_INITIALIZED_TOPIC.as_slice());
    code.extend_from_slice(&[0x60, 0x20, 0x60, 0x20, 0xa4]);
    code.extend_from_slice(&[0x60, 0x00, 0x60, 0x40, 0x53, 0x60, 0x01, 0x60, 0x40, 0xf3]);
    Bytes::from(code)
  }

  #[tokio::test]
  async fn evm_devnet_serves_json_rpc_cors_and_spv_over_http() {
    let mut cfg = NodeConfig::evm_development(0);
    cfg.mining = MiningMode::OnDemand(MiningPolicy::immediate());
    let (server, _events) = Server::bind_dev_node(&cfg, AccessLog::Off).await.expect("bind");
    let port = server.local_addr().unwrap().port();
    tokio::spawn(server.run());

    let opt = request(port, "OPTIONS", "/evm/20", &[], "").await;
    assert_eq!(opt.status, 204);
    assert_eq!(opt.header("access-control-allow-origin"), Some("*"));

    let bad = post(
      port,
      "/evm/0",
      &json!({"jsonrpc": "2.0", "id": 1, "method": "eth_chainId", "params": []}).to_string(),
    )
    .await;
    assert_eq!(bad.status, 404);

    let cid_reply = post(
      port,
      "/evm/20",
      &json!({"jsonrpc": "2.0", "id": 1, "method": "eth_chainId", "params": []}).to_string(),
    )
    .await;
    assert_eq!(cid_reply.status, 200);
    assert_eq!(
      serde_json::from_str::<Value>(&cid_reply.body).unwrap()["result"],
      json!("0x6fd")
    );

    let sender: PrivateKeySigner = "0xe711c50150f500fdebec57e5c299518c2f7b36271c138c55759e5b4515dc7161"
      .parse()
      .unwrap();
    let msg = b"http-evm-devnet";
    let raw_tx = sign_eip1559(
      &sender,
      TxEip1559 {
        chain_id: 1789,
        nonce: 0,
        gas_limit: 250_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Create,
        value: U256::ZERO,
        access_list: AccessList::default(),
        input: precompile_and_crosschain_initcode(msg),
      },
    );
    let send_reply = post(
      port,
      "/evm/20",
      &json!({
        "jsonrpc": "2.0", "id": 2, "method": "eth_sendRawTransaction",
        "params": [format!("0x{}", encode_base16(&raw_tx))]
      })
      .to_string(),
    )
    .await;
    assert_eq!(send_reply.status, 200);
    let tx_hash = serde_json::from_str::<Value>(&send_reply.body).unwrap()["result"]
      .as_str()
      .expect("tx hash")
      .to_owned();

    let rec_reply = post(
      port,
      "/chainweb/0.0/evm-development/chain/20/eth",
      &json!({ "jsonrpc": "2.0", "id": 3, "method": "eth_getTransactionReceipt", "params": [tx_hash] }).to_string(),
    )
    .await;
    assert_eq!(rec_reply.status, 200);
    let rec_json: Value = serde_json::from_str(&rec_reply.body).unwrap();
    assert_eq!(rec_json["result"]["status"], json!("0x1"));
    let block_num = u64::from_str_radix(
      rec_json["result"]["blockNumber"]
        .as_str()
        .unwrap()
        .trim_start_matches("0x"),
      16,
    )
    .unwrap();

    let spv_path =
      format!("/chainweb/0.0/evm-development/chain/0/spv/chain/20/height/{block_num}/transaction/0/event/0");
    let spv_reply = request(port, "GET", &spv_path, &[], "").await;
    assert_eq!(spv_reply.status, 200, "SPV body: {}", spv_reply.body);
    let spv_json: Value = serde_json::from_str(&spv_reply.body).unwrap();
    assert_eq!(spv_json["chain"], json!(0));
    assert_eq!(spv_json["subject"]["targetChainId"], json!(0));
    assert_eq!(
      spv_json["subject"]["data"],
      json!(format!("0x{}", encode_base16(&sha512_256(&[msg.as_slice()]))))
    );
  }
}

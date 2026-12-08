//! Tests for the pure-Rust, wasm-capable `SimEvmChain` executor and Ethereum
//! JSON-RPC subset:
//! - Genesis state root, block hash, and Chainweb payload hash parity against
//!   all 5 `evm-development` and all 5 `evm-testnet` pinned genesis hashes and
//!   recorded `kadena-reth:sha-efd0465` genesis headers (`eth.json`).
//! - Byte-for-byte replay of recorded `kadena-reth` Engine API blocks
//!   (`reth-rewind.json`) via `SimEvmChain::replay_payload`.
//! - Full block production + signed EIP-1559 transfer + `0x420` SHA-512/256
//!   precompile + `CrosschainInitialized` contract deploy + 19-method JSON-RPC
//!   2.0 surface + Chainweb SPV `FakeEventProof`.
//! - Live Check 7 (`#[ignore]`): simulator blocks accepted as `VALID` by live
//!   `kadena-reth:sha-efd0465` with byte-identical `eth_*` JSON-RPC answers.

#![cfg(feature = "sim")]

#[cfg(test)]
mod tests {
  use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
  use alloy_eips::{eip2718::Encodable2718, eip2930::AccessList};
  use alloy_primitives::{Address, B256, Bytes, TxKind, U256, address};
  use alloy_signer::SignerSync;
  use alloy_signer_local::PrivateKeySigner;
  use pactbox_chainweb_evm::{
    CHAIN_ID_CONTRACT, CROSSCHAIN_INITIALIZED_TOPIC, EIP4788_CONTRACT, EvmHeader, EvmPayload,
    SHA512_256_PRECOMPILE_ADDRESS, SimBlock, SimEvmChain, XEventId,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHash, genesis_header};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::{encode_base16, sha512_256};
  use serde_json::{Value, json};

  fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
    let sig = key.sign_hash_sync(&tx.signature_hash()).expect("sign tx");
    let _ = tx.rlp_encoded_fields_length();
    Bytes::from(TxEnvelope::Eip1559(tx.into_signed(sig)).encoded_2718())
  }

  fn rpc_ok(sim: &mut SimEvmChain, method: &str, params: &Value) -> Value {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let resp = sim.rpc_value(&req);
    assert!(resp.get("error").is_none(), "{method} failed: {resp}");
    resp["result"].clone()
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

  fn submit_fixed_tx_pair(
    sim: &mut SimEvmChain,
    key: &PrivateKeySigner,
    recipient: Address,
    msg: &[u8; 15],
  ) -> (Value, Value) {
    let tx0 = sign_eip1559(
      key,
      TxEip1559 {
        chain_id: 1789,
        nonce: 0,
        gas_limit: 21_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Call(recipient),
        value: U256::from(10_000_000_000_000_000u128),
        access_list: AccessList::default(),
        input: Bytes::new(),
      },
    );
    let tx1 = sign_eip1559(
      key,
      TxEip1559 {
        chain_id: 1789,
        nonce: 1,
        gas_limit: 300_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Create,
        value: U256::ZERO,
        access_list: AccessList::default(),
        input: precompile_and_crosschain_initcode(msg),
      },
    );
    let h0 = rpc_ok(
      sim,
      "eth_sendRawTransaction",
      &json!([format!("0x{}", encode_base16(&tx0))]),
    );
    let h1 = rpc_ok(
      sim,
      "eth_sendRawTransaction",
      &json!([format!("0x{}", encode_base16(&tx1))]),
    );
    (h0, h1)
  }

  fn seal_two_test_blocks(
    key: &PrivateKeySigner,
    recipient: Address,
    msg: &[u8; 15],
  ) -> (SimEvmChain, SimBlock, SimBlock, Value, Value, BlockHash) {
    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let miner = key.address();
    let mut sim = SimEvmChain::new(version.clone(), chain, miner).expect("init sim");

    let gen_pin = genesis_payload_hash(&version, chain).expect("pin");
    let cw_gen = genesis_header(&version, chain, gen_pin).expect("cw genesis");
    let reward1 = miner_reward(1, version.graph.order()).0;
    let b1 = sim
      .seal_block(cw_gen.hash(), cw_gen.creation_time(), reward1)
      .expect("seal block 1")
      .clone();

    let (tx0_hash, tx1_hash) = submit_fixed_tx_pair(&mut sim, key, recipient, msg);
    let reward2 = miner_reward(2, version.graph.order()).0;
    let b2 = sim
      .seal_block(BlockHash([0x22; 32]), cw_gen.creation_time() + 1_500_000, reward2)
      .expect("seal block 2")
      .clone();
    (sim, b1, b2, tx0_hash, tx1_hash, cw_gen.hash())
  }

  #[test]
  fn genesis_matches_all_ten_pinned_revolution_chains_and_recorded_reth_headers() {
    for version in [ChainwebVersion::evm_development(), ChainwebVersion::evm_testnet()] {
      for c in 20..=24 {
        let chain = ChainId(c);
        let sim = SimEvmChain::new(version.clone(), chain, Address::ZERO).expect("init sim");
        let pin = genesis_payload_hash(&version, chain).expect("genesis pin");
        assert_eq!(
          sim.head().payload_hash,
          pin,
          "{} chain {c} genesis payload hash must equal pinned Chainweb hash",
          version.name
        );
      }
    }

    let eth_json: Value = serde_json::from_str(
      &std::fs::read_to_string(pactbox_chainweb_fixtures::path("evm-development/eth.json")).unwrap(),
    )
    .unwrap();
    let version = ChainwebVersion::evm_development();
    for (chain_str, entry) in eth_json["chains"].as_object().unwrap() {
      let cid = ChainId(chain_str.parse().unwrap());
      let recorded_block = &entry["blocks"][0];
      let recorded_hdr = EvmHeader::from_json(&recorded_block.to_string()).expect("parse recorded eth header");
      let sim = SimEvmChain::new(version.clone(), cid, Address::ZERO).expect("init sim");
      assert_eq!(
        sim.head().header,
        recorded_hdr,
        "chain {cid} genesis header must match recorded kadena-reth header field for field"
      );
      assert_eq!(sim.head().block_hash, recorded_hdr.block_hash());
    }
  }

  #[test]
  fn replays_recorded_kadena_reth_blocks_byte_for_byte() {
    let raw = std::fs::read_to_string(pactbox_chainweb_fixtures::path("evm-development/reth-rewind.json")).unwrap();
    let fixture: Value = serde_json::from_str(&raw).unwrap();
    let version = ChainwebVersion::evm_development();
    let mut sim = SimEvmChain::new(version, ChainId(20), Address::ZERO).expect("init sim");

    let built = fixture["rewind"]["built"].as_array().expect("built array");
    assert_eq!(built.len(), 2);
    for item in built {
      let envelope: pactbox_chainweb_evm::ExecutionPayloadEnvelopeV4 =
        serde_json::from_value(item["getPayloadV4"]["result"].clone()).expect("parse getPayloadV4");
      let recorded_payload = EvmPayload::from_get_payload_v4(B256::ZERO, &envelope).expect("convert payload");
      let replayed = sim.replay_payload(&recorded_payload).expect("replay kadena-reth block");
      assert_eq!(replayed.header, recorded_payload.header);
      assert_eq!(replayed.block_hash, recorded_payload.block_hash());
      assert_eq!(replayed.payload_hash, recorded_payload.payload_hash());
      assert_eq!(replayed.rlp, recorded_payload.encode_rlp());
    }
  }

  #[test]
  fn seal_txs_precompile_rpc_and_spv_event_proof() {
    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let key: PrivateKeySigner = "0xac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80"
      .parse()
      .expect("key");
    let recipient = address!("1111111111111111111111111111111111111111");
    let msg = *b"kadena-m9-simul";
    let (mut sim, b1, b2, tx0_hash, tx1_hash, cw_gen_hash) = seal_two_test_blocks(&key, recipient, &msg);

    assert_eq!(b1.header.number, 1);
    assert_eq!(b2.header.number, 2);
    assert_eq!(b2.txs.len(), 2);
    assert_eq!(rpc_ok(&mut sim, "eth_chainId", &json!([])), json!("0x6fd"));
    assert_eq!(rpc_ok(&mut sim, "eth_blockNumber", &json!([])), json!("0x2"));

    // Test eth_call on chain-id system contract, EIP-4788, and 0x420 precompile.
    let cid_out = rpc_ok(
      &mut sim,
      "eth_call",
      &json!([{ "to": format!("{CHAIN_ID_CONTRACT:#x}"), "data": "0x" }, "latest"]),
    );
    assert_eq!(cid_out, json!("0x00000014"));

    let mut ts_input = [0u8; 32];
    ts_input[24..].copy_from_slice(&b1.header.timestamp.to_be_bytes());
    let beacon_out = rpc_ok(
      &mut sim,
      "eth_call",
      &json!([{ "to": format!("{EIP4788_CONTRACT:#x}"), "data": format!("0x{}", encode_base16(&ts_input)) }, "latest"]),
    );
    assert_eq!(beacon_out, json!(format!("0x{}", encode_base16(&cw_gen_hash.0))));

    let expected_digest = encode_base16(&sha512_256(&[&msg]));
    let pre_out = rpc_ok(
      &mut sim,
      "eth_call",
      &json!([{ "to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"), "data": format!("0x{}", encode_base16(&msg)) }, "latest"]),
    );
    assert_eq!(pre_out, json!(format!("0x{expected_digest}")));

    assert_eq!(
      rpc_ok(
        &mut sim,
        "eth_getBalance",
        &json!([format!("{recipient:#x}"), "latest"])
      ),
      json!("0x2386f26fc10000")
    );
    let rec0 = rpc_ok(&mut sim, "eth_getTransactionReceipt", &json!([tx0_hash]));
    assert_eq!(rec0["status"], json!("0x1"));
    assert_eq!(rec0["gasUsed"], json!("0x5208"));

    let rec1 = rpc_ok(&mut sim, "eth_getTransactionReceipt", &json!([tx1_hash]));
    assert_eq!(rec1["status"], json!("0x1"));
    let deployed = rec1["contractAddress"].as_str().expect("deployed address");
    assert_eq!(
      rpc_ok(&mut sim, "eth_getStorageAt", &json!([deployed, "0x0", "latest"])),
      json!(format!("0x{expected_digest}"))
    );
    let logs = rpc_ok(
      &mut sim,
      "eth_getLogs",
      &json!([{ "fromBlock": "0x2", "toBlock": "0x2", "topics": [format!("{CROSSCHAIN_INITIALIZED_TOPIC:#x}")] }]),
    );
    assert_eq!(logs.as_array().unwrap().len(), 1);
    let blk2_json = rpc_ok(&mut sim, "eth_getBlockByNumber", &json!(["0x2", true]));
    assert_eq!(blk2_json["hash"], json!(format!("{:#x}", b2.block_hash)));
    assert_eq!(blk2_json["transactions"].as_array().unwrap().len(), 2);
    assert_eq!(
      rpc_ok(
        &mut sim,
        "eth_getBlockByHash",
        &json!([format!("{:#x}", b2.block_hash), false])
      )["number"],
      json!("0x2")
    );
    let fh = rpc_ok(&mut sim, "eth_feeHistory", &json!(["0x2", "latest", [50]]));
    assert_eq!(fh["baseFeePerGas"].as_array().unwrap().len(), 3);

    let proof = sim
      .event_proof(
        ChainId(0),
        XEventId {
          height: 2,
          transaction_index: 1,
          event_index: 0,
        },
      )
      .expect("SPV proof");
    assert!(proof.contains(&expected_digest));

    let mut verifier = SimEvmChain::new(version, chain, Address::ZERO).expect("fresh sim");
    verifier.replay_payload(&b1.payload).expect("replay b1");
    verifier.replay_payload(&b2.payload).expect("replay b2");
    assert_eq!(verifier.head().block_hash, b2.block_hash);
  }

  #[cfg(feature = "engine-client")]
  fn reth_http_rpc(method: &str, params: &Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let mut resp = ureq::post("http://127.0.0.1:18620")
      .header("Content-Type", "application/json")
      .send(body.as_bytes())
      .expect("reth http rpc");
    let v: Value = serde_json::from_str(&resp.body_mut().read_to_string().unwrap()).unwrap();
    assert!(v.get("error").is_none(), "reth {method} failed: {v}");
    v["result"].clone()
  }

  #[cfg(feature = "engine-client")]
  #[test]
  #[ignore = "requires Docker rev-evm-20 (kadena-reth:sha-efd0465) on 127.0.0.1:18620/18720"]
  fn live_check_7_sim_blocks_accepted_by_kadena_reth_and_rpc_parity() {
    use alloy_rpc_types_engine::{ForkchoiceState, PayloadStatusEnum};
    use pactbox_chainweb_evm::{ExecutionEngine, HttpEngineClient, JwtSecret};

    let key: PrivateKeySigner = "0xe711c50150f500fdebec57e5c299518c2f7b36271c138c55759e5b4515dc7161"
      .parse()
      .expect("devnet alloc0 key");
    let sender = key.address();
    let recipient = address!("1111111111111111111111111111111111111111");
    let msg = *b"kadena-m9-live7";
    let (mut sim, b1, b2, tx0_hash, tx1_hash, _) = seal_two_test_blocks(&key, recipient, &msg);

    let jwt_hex = std::fs::read_to_string(
      std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pactbox-chainweb-fixtures/revolution/config/jwtsecret"),
    )
    .expect("read jwtsecret");
    let engine = HttpEngineClient::new("http://127.0.0.1:18720", JwtSecret::parse(jwt_hex.trim()).unwrap());

    for blk in [&b1, &b2] {
      let (v3, blobs, beacon, reqs) = blk.payload.to_new_payload_v4().expect("v4 payload");
      let status = engine.new_payload_v4(v3, blobs, beacon, reqs).expect("newPayloadV4");
      assert_eq!(status.status, PayloadStatusEnum::Valid);
      assert_eq!(status.latest_valid_hash, Some(blk.block_hash));
      let fcu = engine
        .forkchoice_updated_v3(
          ForkchoiceState {
            head_block_hash: blk.block_hash,
            safe_block_hash: blk.block_hash,
            finalized_block_hash: blk.block_hash,
          },
          None,
        )
        .expect("fcuV3");
      assert_eq!(fcu.payload_status.status, PayloadStatusEnum::Valid);
    }

    let rec1_sim = rpc_ok(&mut sim, "eth_getTransactionReceipt", &json!([tx1_hash]));
    let deployed = rec1_sim["contractAddress"].as_str().unwrap().to_owned();
    for (method, params) in [
      ("eth_chainId", json!([])),
      ("eth_blockNumber", json!([])),
      ("eth_getBalance", json!([format!("{sender:#x}"), "latest"])),
      ("eth_getBalance", json!([format!("{recipient:#x}"), "latest"])),
      ("eth_getTransactionCount", json!([format!("{sender:#x}"), "latest"])),
      ("eth_getStorageAt", json!([deployed, "0x0", "latest"])),
      (
        "eth_call",
        json!([{ "to": format!("{CHAIN_ID_CONTRACT:#x}"), "data": "0x" }, "latest"]),
      ),
      (
        "eth_call",
        json!([{ "to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"), "data": format!("0x{}", encode_base16(&msg)) }, "latest"]),
      ),
    ] {
      assert_eq!(
        rpc_ok(&mut sim, method, &params),
        reth_http_rpc(method, &params),
        "{method}"
      );
    }

    let rec0_sim = rpc_ok(&mut sim, "eth_getTransactionReceipt", &json!([tx0_hash]));
    let rec0_reth = reth_http_rpc("eth_getTransactionReceipt", &json!([tx0_hash]));
    let rec1_reth = reth_http_rpc("eth_getTransactionReceipt", &json!([tx1_hash]));
    for key in [
      "status",
      "gasUsed",
      "cumulativeGasUsed",
      "effectiveGasPrice",
      "logsBloom",
      "blockHash",
    ] {
      assert_eq!(rec0_sim[key], rec0_reth[key], "tx0 {key}");
      assert_eq!(rec1_sim[key], rec1_reth[key], "tx1 {key}");
    }
    assert_eq!(rec1_sim["contractAddress"], rec1_reth["contractAddress"]);
    assert_eq!(rec1_sim["logs"][0]["topics"], rec1_reth["logs"][0]["topics"]);
    assert_eq!(rec1_sim["logs"][0]["data"], rec1_reth["logs"][0]["data"]);

    let blk2_sim = rpc_ok(&mut sim, "eth_getBlockByNumber", &json!(["0x2", false]));
    let blk2_reth = reth_http_rpc("eth_getBlockByNumber", &json!(["0x2", false]));
    for key in [
      "hash",
      "parentHash",
      "stateRoot",
      "transactionsRoot",
      "receiptsRoot",
      "withdrawalsRoot",
      "requestsHash",
      "logsBloom",
      "gasUsed",
      "gasLimit",
      "baseFeePerGas",
      "timestamp",
    ] {
      assert_eq!(blk2_sim[key], blk2_reth[key], "blk2 {key}");
    }
  }
}

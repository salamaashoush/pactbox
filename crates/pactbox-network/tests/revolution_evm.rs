//! End-to-end integration tests for Chainweb Revolution (`evm-development`)
//! inside the local `pactbox-network` simulator: 20 Pact chains + 5 EVM
//! chains + 73 Minimal chains sealing rounds together, snapshots/revert,
//! Ethereum JSON-RPC 2.0, SPV `FakeEventProof`, and Chainweb REST `Backend`.

#![cfg(feature = "evm")]

#[cfg(test)]
mod tests {
  use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
  use alloy_eips::{eip2718::Encodable2718, eip2930::AccessList};
  use alloy_primitives::{Address, Bytes, TxKind, U256, address};
  use alloy_signer::SignerSync;
  use alloy_signer_local::PrivateKeySigner;
  use pactbox_api::{CommandResult, LocalOptions, PactResult};
  use pactbox_chainweb_evm::{CROSSCHAIN_INITIALIZED_TOPIC, SHA512_256_PRECOMPILE_ADDRESS, XEventId};
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::MinimalPayload;
  use pactbox_chainweb_version::{ChainId, ProviderKind};
  use pactbox_crypto::{encode_base16, sha512_256};
  use pactbox_network::{Backend, LocalResult, Mining, Network, NetworkConfig, Tx};
  use serde_json::{Value, json};

  const ALLOC0_KEY: &str = "0xe711c50150f500fdebec57e5c299518c2f7b36271c138c55759e5b4515dc7161";

  fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
    let sig = key.sign_hash_sync(&tx.signature_hash()).expect("sign tx");
    let _ = tx.rlp_encoded_fields_length();
    Bytes::from(TxEnvelope::Eip1559(tx.into_signed(sig)).encoded_2718())
  }

  fn signed_eip1559(
    key: &PrivateKeySigner,
    nonce: u64,
    gas_limit: u64,
    to: TxKind,
    value: U256,
    input: Bytes,
  ) -> Bytes {
    sign_eip1559(
      key,
      TxEip1559 {
        chain_id: 1789,
        nonce,
        gas_limit,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to,
        value,
        access_list: AccessList::default(),
        input,
      },
    )
  }

  fn rpc_ok(net: &mut Network, chain: ChainId, method: &str, params: &Value) -> Value {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let raw = net.evm_rpc(chain, &req.to_string()).expect("evm_rpc");
    let resp: Value = serde_json::from_str(&raw).expect("valid json-rpc");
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

  fn balance_u256(net: &mut Network, chain: ChainId, addr: Address) -> U256 {
    let hex = rpc_ok(net, chain, "eth_getBalance", &json!([format!("{addr:#x}"), "latest"]));
    U256::from_str_radix(hex.as_str().unwrap().trim_start_matches("0x"), 16).unwrap()
  }

  fn assert_genesis_invariants(net: &mut Network) {
    assert_eq!(net.chains().len(), 98);
    assert_eq!(net.version().provider(ChainId(0)), Some(ProviderKind::Pact));
    assert_eq!(
      net.version().provider(ChainId(20)),
      Some(ProviderKind::Evm { chain_id: 1789 })
    );
    assert_eq!(net.version().provider(ChainId(25)), Some(ProviderKind::Minimal));
    for cid in 20..=24 {
      let c = ChainId(cid);
      let pin = genesis_payload_hash(net.version(), c).expect("genesis pin");
      assert_eq!(net.evm_chain(c).expect("evm chain").head().payload_hash, pin);
      assert_eq!(net.chain(c).unwrap().head().header.payload_hash(), pin);
    }
    for cid in 25..98 {
      let c = ChainId(cid);
      let expected = MinimalPayload::genesis(net.version().code, c, 0);
      let payload = net.minimal_payload(c, &expected.hash()).expect("minimal genesis");
      assert_eq!(payload.hash(), expected.hash());
    }
    let cmd = net.command(ChainId(0), &Tx::exec("(+ 40 2)")).expect("pact cmd");
    match net.local(ChainId(0), &cmd, LocalOptions::default()) {
      Ok(LocalResult::Legacy(CommandResult {
        result: PactResult::Success(v),
        ..
      })) => assert_eq!(v.to_string(), "42"),
      other => panic!("unexpected pact local result: {other:?}"),
    }
  }

  #[test]
  fn evm_development_98_chains_pact_evm_minimal_and_snapshots() {
    let mut cfg = NetworkConfig::evm_development();
    cfg.backend = Backend::Memory;
    cfg.mining = Mining::Manual;
    let mut net = Network::new(cfg).expect("boot 98-chain evm-development");
    assert_genesis_invariants(&mut net);
    assert_eq!(rpc_ok(&mut net, ChainId(20), "eth_chainId", &json!([])), json!("0x6fd"));

    let snap = net.take_snapshot().expect("snapshot");
    net.mine().expect("mine round 1");
    let min_hash_1 = net.chain(ChainId(25)).unwrap().head().header.payload_hash();
    assert_eq!(
      net.minimal_payload(ChainId(25), &min_hash_1).unwrap().reward,
      miner_reward(1, 98).0
    );

    let sender: PrivateKeySigner = ALLOC0_KEY.parse().unwrap();
    let recipient = address!("0x70997970C51812dc3A010C7d01b50e0d17dc79C8");
    let pre_bal = balance_u256(&mut net, ChainId(20), recipient);
    let msg = b"kadena-evm-net!";
    let raw_tx0 = signed_eip1559(
      &sender,
      0,
      21_000,
      TxKind::Call(recipient),
      U256::from(123_456u64),
      Bytes::new(),
    );
    let raw_tx1 = signed_eip1559(
      &sender,
      1,
      250_000,
      TxKind::Create,
      U256::ZERO,
      precompile_and_crosschain_initcode(msg),
    );

    let h0 = rpc_ok(
      &mut net,
      ChainId(20),
      "eth_sendRawTransaction",
      &json!([format!("0x{}", encode_base16(&raw_tx0))]),
    );
    let h1 = rpc_ok(
      &mut net,
      ChainId(20),
      "eth_sendRawTransaction",
      &json!([format!("0x{}", encode_base16(&raw_tx1))]),
    );
    assert_eq!(net.evm_chain(ChainId(20)).unwrap().pending_count(), 2);

    net.mine().expect("mine round 2");
    assert_eq!(net.evm_chain(ChainId(20)).unwrap().pending_count(), 0);
    assert_eq!(
      rpc_ok(&mut net, ChainId(20), "eth_getTransactionReceipt", &json!([h0]))["status"],
      json!("0x1")
    );
    assert_eq!(
      balance_u256(&mut net, ChainId(20), recipient) - pre_bal,
      U256::from(123_456u64)
    );

    let rec1 = rpc_ok(&mut net, ChainId(20), "eth_getTransactionReceipt", &json!([h1]));
    let expected_digest = format!("0x{}", encode_base16(&sha512_256(&[msg.as_slice()])));
    assert_eq!(
      rpc_ok(
        &mut net,
        ChainId(20),
        "eth_getStorageAt",
        &json!([rec1["contractAddress"], "0x0", "latest"])
      ),
      json!(expected_digest)
    );

    let proof: Value = serde_json::from_str(
      &net
        .evm_event_proof(
          ChainId(20),
          ChainId(0),
          XEventId {
            height: 2,
            transaction_index: 1,
            event_index: 0,
          },
        )
        .expect("event proof"),
    )
    .unwrap();
    assert_eq!(proof["chain"], json!(0));
    assert_eq!(proof["subject"]["targetChainId"], json!(0));
    assert_eq!(proof["subject"]["data"], json!(expected_digest));

    let evm_hash_2 = net.chain(ChainId(20)).unwrap().head().header.payload_hash();
    let forked = net.fork().expect("fork");
    assert_eq!(forked.evm_chain(ChainId(20)).unwrap().head().payload_hash, evm_hash_2);
    assert_eq!(
      forked.minimal_payload(ChainId(25), &min_hash_1).unwrap().reward,
      miner_reward(1, 98).0
    );

    net.revert_snapshot(snap).expect("revert");
    assert_eq!(net.chain(ChainId(20)).unwrap().height(), 0);
    assert_eq!(balance_u256(&mut net, ChainId(20), recipient), pre_bal);
    assert!(net.minimal_payload(ChainId(25), &min_hash_1).is_none());
  }

  #[cfg(feature = "rest")]
  #[test]
  fn network_backend_serves_evm_minimal_and_spv_in_on_demand_mode() {
    use pactbox_chainweb_evm::EvmPayload;
    use pactbox_chainweb_rest::{Backend as RestBackend, EventProofError};
    use pactbox_network::{MiningPolicy, NetworkBackend};

    let mut cfg = NetworkConfig::evm_development();
    cfg.backend = Backend::Memory;
    cfg.mining = Mining::OnDemand(MiningPolicy::immediate());
    let backend = NetworkBackend::spawn(move || Network::new(cfg).map_err(|e| e.to_string())).expect("start backend");

    assert_eq!(backend.provider(ChainId(0)), Some(ProviderKind::Pact));
    assert_eq!(
      backend.provider(ChainId(20)),
      Some(ProviderKind::Evm { chain_id: 1789 })
    );
    assert_eq!(backend.provider(ChainId(25)), Some(ProviderKind::Minimal));

    let sender: PrivateKeySigner = ALLOC0_KEY.parse().unwrap();
    let msg = b"on-demand-test!";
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
    let send_req = json!({
      "jsonrpc": "2.0", "id": 1, "method": "eth_sendRawTransaction",
      "params": [format!("0x{}", encode_base16(&raw_tx))]
    });
    let send_resp: Value = serde_json::from_str(&backend.evm_rpc(ChainId(20), send_req.to_string()).unwrap()).unwrap();
    let tx_hash = send_resp["result"].as_str().unwrap();

    let rec_req = json!({ "jsonrpc": "2.0", "id": 2, "method": "eth_getTransactionReceipt", "params": [tx_hash] });
    let rec_resp: Value = serde_json::from_str(&backend.evm_rpc(ChainId(20), rec_req.to_string()).unwrap()).unwrap();
    assert_eq!(rec_resp["result"]["status"], json!("0x1"));
    assert_eq!(rec_resp["result"]["blockNumber"], json!("0x1"));

    let hdr20 = backend.on_branch(ChainId(20), 1).unwrap().expect("hdr 1");
    let rlp = backend
      .evm_payload(ChainId(20), 1, &hdr20.payload_hash(), true)
      .unwrap()
      .unwrap();
    assert_eq!(
      EvmPayload::decode_rlp(&rlp).unwrap().payload_hash(),
      hdr20.payload_hash()
    );
    let json_bytes = backend
      .evm_payload(ChainId(20), 1, &hdr20.payload_hash(), false)
      .unwrap()
      .unwrap();
    assert_eq!(
      EvmPayload::from_json(std::str::from_utf8(&json_bytes).unwrap())
        .unwrap()
        .payload_hash(),
      hdr20.payload_hash()
    );
    let batch = EvmPayload::decode_batch_rlp(
      &backend
        .evm_payload_batch(ChainId(20), &[(1, hdr20.payload_hash())], true)
        .unwrap(),
    )
    .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].payload_hash(), hdr20.payload_hash());

    let hdr25 = backend.on_branch(ChainId(25), 1).unwrap().expect("chain 25 hdr 1");
    assert_eq!(
      backend
        .minimal_payload(ChainId(25), &hdr25.payload_hash())
        .unwrap()
        .unwrap()
        .reward,
      miner_reward(1, 98).0
    );

    let proof: Value = serde_json::from_str(&backend.event_proof(ChainId(0), ChainId(20), 1, 0, 0).unwrap()).unwrap();
    assert_eq!(proof["chain"], json!(0));
    assert_eq!(proof["subject"]["targetChainId"], json!(0));
    assert_eq!(
      proof["subject"]["data"],
      json!(format!("0x{}", encode_base16(&sha512_256(&[msg.as_slice()]))))
    );
    assert!(matches!(
      backend.event_proof(ChainId(0), ChainId(25), 1, 0, 0),
      Err(EventProofError::Internal(_))
    ));
  }
}

//! Live Engine API differential test against a running `kadena-reth:sha-efd0465`
//! container (`crates/pactbox-chainweb-fixtures/revolution/compose.yaml`).
//!
//! Run with:
//!   `PACTBOX_EVM_ENGINE_URI=http://127.0.0.1:18720 PACTBOX_EVM_RPC_URI=http://127.0.0.1:18620 \
//!    cargo test -p pactbox-chainweb-evm --features engine-client --test live -- --ignored --nocapture`

#![cfg(feature = "engine-client")]

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::time::Duration;

  use alloy_primitives::address;
  use pactbox_chainweb_evm::{
    BlockNumberOrTag, CHAIN_ID_CONTRACT, EIP4788_CONTRACT, EvmPayload, EvmProvider, EvmProviderConfig, EvmStore,
    ExecutionEngine, HttpEngineClient, JwtSecret, SHA512_256_PRECOMPILE_ADDRESS, ValidationPolicy, XEventId,
    beacon_block_root,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHash, genesis_header};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_provider::{
    ConsensusPayload, ConsensusState, EvaluationCtx, ForkInfo, NewBlockCtx, PayloadProvider, SyncState,
  };
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::{encode_base16, sha512_256};

  #[derive(Default)]
  struct MemStore(BTreeMap<PayloadHash, EvmPayload>);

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

  fn eth_rpc(url: &str, method: &str, params: &serde_json::Value) -> serde_json::Value {
    let body = serde_json::json!({
      "jsonrpc": "2.0",
      "id": 1,
      "method": method,
      "params": params,
    });
    let mut resp = ureq::post(url)
      .header("Content-Type", "application/json")
      .send(body.to_string().as_bytes())
      .expect("eth rpc");
    let text = resp.body_mut().read_to_string().expect("body");
    let v: serde_json::Value = serde_json::from_str(&text).expect("json");
    assert!(v.get("error").is_none(), "{method} failed: {v}");
    v["result"].clone()
  }

  fn verify_live_rpc(
    rpc_uri: &str,
    miner: alloy_primitives::Address,
    reward: u64,
    ts: u64,
    cw_genesis_hash: &[u8; 32],
  ) {
    let bal_hex = eth_rpc(
      rpc_uri,
      "eth_getBalance",
      &serde_json::json!([format!("{miner:#x}"), "latest"]),
    );
    let bal = u128::from_str_radix(bal_hex.as_str().expect("str").trim_start_matches("0x"), 16).expect("hex");
    assert_eq!(bal, u128::from(reward) * 1_000_000_000);

    let ts_call = format!("0x{ts:064x}");
    let beacon_out = eth_rpc(
      rpc_uri,
      "eth_call",
      &serde_json::json!([{"to": format!("{EIP4788_CONTRACT:#x}"), "data": ts_call}, "latest"]),
    );
    assert_eq!(
      beacon_out.as_str().expect("str"),
      format!("0x{}", encode_base16(cw_genesis_hash))
    );

    let cid_out = eth_rpc(
      rpc_uri,
      "eth_call",
      &serde_json::json!([{"to": format!("{CHAIN_ID_CONTRACT:#x}"), "data": "0x"}, "latest"]),
    );
    assert_eq!(cid_out.as_str().expect("str"), "0x00000014");

    let sha_out = eth_rpc(
      rpc_uri,
      "eth_call",
      &serde_json::json!([{"to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"), "data": "0x616263"}, "latest"]),
    );
    assert_eq!(
      sha_out.as_str().expect("str"),
      format!("0x{}", encode_base16(&sha512_256(&[b"abc"])))
    );
  }

  fn wait_for_built_payload<E: ExecutionEngine>(provider: &mut EvmProvider<E, MemStore>) -> Vec<u8> {
    for _ in 0..25 {
      if let Ok(Some(np)) = provider.refresh_payload()
        && let Some(data) = &np.data
      {
        return data.clone();
      }
      std::thread::sleep(Duration::from_millis(200));
    }
    panic!("engine did not produce a payload in time");
  }

  #[test]
  #[ignore = "requires live kadena-reth container (PACTBOX_EVM_ENGINE_URI / PACTBOX_EVM_RPC_URI)"]
  fn external_engine_api_full_lifecycle_against_kadena_reth() {
    let engine_uri = std::env::var("PACTBOX_EVM_ENGINE_URI").unwrap_or_else(|_| "http://127.0.0.1:18720".to_owned());
    let rpc_uri = std::env::var("PACTBOX_EVM_RPC_URI").unwrap_or_else(|_| "http://127.0.0.1:18620".to_owned());
    let jwt_hex = std::env::var("PACTBOX_EVM_JWT_SECRET")
      .unwrap_or_else(|_| "10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352".to_owned());

    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let cw_genesis =
      genesis_header(&version, chain, genesis_payload_hash(&version, chain).expect("pin")).expect("cw genesis");
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let reward = miner_reward(1, version.graph.order()).0;

    let client = HttpEngineClient::new(engine_uri, JwtSecret::parse(&jwt_hex).expect("jwt"));
    let cfg = EvmProviderConfig {
      miner_address: Some(miner),
      validation: ValidationPolicy::Strict,
      ..EvmProviderConfig::default()
    };
    let mut provider =
      EvmProvider::new(version, chain, 1789, &cw_genesis, cfg, client, MemStore::default()).expect("startup checks");

    // 1. Trigger block 1 payload build on genesis via sync_to with NewBlockCtx.
    let genesis_sync = SyncState::of(&cw_genesis);
    let genesis_state = ConsensusState {
      latest: genesis_sync,
      safe: genesis_sync,
      finalized: genesis_sync,
    };
    provider
      .sync_to(&ForkInfo {
        trace: Vec::new(),
        base_payload: cw_genesis.payload_hash(),
        target: genesis_state,
        new_block: Some(NewBlockCtx {
          miner_reward: reward,
          parent_creation_time: cw_genesis.creation_time(),
          parent_fork_number: cw_genesis.fork_number(),
        }),
      })
      .expect("fcu build block 1");

    let rlp1 = wait_for_built_payload(&mut provider);
    let p1 = EvmPayload::decode_rlp(&rlp1).expect("decode built block 1");
    assert_eq!(p1.header.number, 1);
    assert_eq!(p1.header.parent_beacon_block_root, beacon_block_root(cw_genesis.hash()));
    assert_eq!(p1.header.extra_data.as_ref(), b"");

    // 2. Sync block 1 through EvmProvider (strict D4 checks + newPayloadV4 + FCU).
    let cw_b1_hash = BlockHash([0x21; 32]);
    let b1_sync = SyncState {
      height: 1,
      hash: cw_b1_hash,
      payload_hash: p1.payload_hash(),
    };
    let sync_b1 = ForkInfo {
      trace: vec![EvaluationCtx {
        parent_creation_time: cw_genesis.creation_time(),
        parent_hash: cw_genesis.hash(),
        parent_height: 0,
        parent_fork_number: cw_genesis.fork_number(),
        miner_reward: reward,
        payload: ConsensusPayload {
          hash: p1.payload_hash(),
          data: Some(rlp1),
        },
      }],
      base_payload: cw_genesis.payload_hash(),
      target: ConsensusState {
        latest: b1_sync,
        safe: genesis_sync,
        finalized: genesis_sync,
      },
      new_block: Some(NewBlockCtx {
        miner_reward: reward,
        parent_creation_time: cw_genesis.creation_time() + 30_000_000,
        parent_fork_number: cw_genesis.fork_number(),
      }),
    };
    let reached = provider.sync_to(&sync_b1).expect("sync block 1");
    assert_eq!(reached.latest, b1_sync);

    // 3. Verify observable EVM state via eth_* JSON-RPC.
    verify_live_rpc(&rpc_uri, miner, reward, p1.header.timestamp, &cw_genesis.hash().0);

    // 4-5. Verify safe/finalized tags and SPV 404 error text.
    verify_tags_and_spv(&provider, p1.block_hash());
  }

  fn verify_tags_and_spv<E: ExecutionEngine>(
    provider: &EvmProvider<E, MemStore>,
    expected_latest: alloy_primitives::B256,
  ) {
    let latest_hdr = provider
      .engine()
      .block_by_number(BlockNumberOrTag::Latest)
      .expect("latest")
      .expect("some");
    let safe_hdr = provider
      .engine()
      .block_by_number(BlockNumberOrTag::Safe)
      .expect("safe")
      .expect("some");
    assert_eq!(latest_hdr.block_hash(), expected_latest);
    assert_eq!(safe_hdr.number, 0);

    let err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 1,
          transaction_index: 0,
          event_index: 0,
        },
      )
      .expect_err("no tx in block 1");
    assert_eq!(err.http_status(), 404);
    assert_eq!(
      err.to_string(),
      r#"A transaction with that index can not be found in the block. {"eventIndex":0,"height":1,"transactionIndex":0}"#
    );
  }
}

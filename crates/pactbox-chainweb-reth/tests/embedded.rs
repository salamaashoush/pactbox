//! Integration tests for `pactbox-chainweb-reth`:
//! - Five `evm-development` chains (20..24) launched together on one shared
//!   `EmbeddedRethRuntime`, verifying every genesis block hash and Chainweb
//!   payload hash matches `kadena-reth:sha-efd0465` (recorded `eth.json` and
//!   `evm-development` genesis headers).
//! - Full `EvmProvider` Engine API lifecycle in-process (FCU -> getPayloadV4
//!   repeatedly with persistent keep-alive -> newPayloadV4 -> FCU under D4
//!   `ValidationPolicy::Strict` -> rewind FCU -> `latest`/`safe`/`finalized`
//!   tags -> SPV 404 exact error text).
//! - HTTP JSON-RPC checks on embedded reth: `eth_chainId`, `eth_getBalance`
//!   (reward withdrawal increment), `eth_call` to `0x420` SHA-512/256
//!   precompile, EIP-4788 beacon root, and Kadena chain-id contract.

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::net::{IpAddr, Ipv4Addr, SocketAddr};
  use std::time::Duration;

  use alloy_primitives::{Address, B256, address};
  use alloy_rpc_types_engine::ForkchoiceState;
  use pactbox_chainweb_evm::{
    BlockNumberOrTag, CHAIN_ID_CONTRACT, EIP4788_CONTRACT, EvmHeader, EvmPayload, EvmProvider, EvmProviderConfig,
    EvmStore, ExecutionEngine, SHA512_256_PRECOMPILE_ADDRESS, ValidationPolicy, XEventId, beacon_block_root,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHash, genesis_header};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_provider::{
    ConsensusPayload, ConsensusState, EvaluationCtx, ForkInfo, NewBlockCtx, PayloadProvider, SyncState,
  };
  use pactbox_chainweb_reth::{EmbeddedReth, EmbeddedRethConfig, EmbeddedRethRuntime};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::{encode_base16, sha512_256};
  use serde_json::{Value, json};
  use tempfile::TempDir;

  #[derive(Default)]
  struct MemEvmStore(BTreeMap<PayloadHash, EvmPayload>);

  impl EvmStore for MemEvmStore {
    type Error = std::convert::Infallible;

    fn payload(&self, hash: &PayloadHash) -> Result<Option<EvmPayload>, Self::Error> {
      Ok(self.0.get(hash).cloned())
    }

    fn insert(&mut self, payload: &EvmPayload) -> Result<(), Self::Error> {
      self.0.insert(payload.payload_hash(), payload.clone());
      Ok(())
    }
  }

  fn rpc_call(addr: SocketAddr, method: &str, params: &Value) -> Value {
    let url = format!("http://{addr}/");
    let body = json!({
      "jsonrpc": "2.0",
      "id": 1,
      "method": method,
      "params": params,
    });
    let resp: Value = ureq::post(&url)
      .header("Content-Type", "application/json")
      .send(body.to_string())
      .expect("rpc post")
      .body_mut()
      .read_json()
      .expect("rpc json");
    assert!(resp.get("error").is_none(), "{method} failed: {resp}");
    resp["result"].clone()
  }

  fn wait_for_built_payload<E: ExecutionEngine>(provider: &mut EvmProvider<E, MemEvmStore>) -> Vec<u8> {
    for _ in 0..25 {
      if let Ok(Some(np)) = provider.refresh_payload()
        && let Some(data) = &np.data
      {
        return data.clone();
      }
      std::thread::sleep(Duration::from_millis(200));
    }
    panic!("embedded engine did not produce a payload in time");
  }

  fn verify_http_rpc(http_addr: SocketAddr, miner: Address, reward: u64, ts: u64, cw_genesis_hash: &[u8; 32]) {
    assert_eq!(rpc_call(http_addr, "eth_chainId", &json!([])), "0x6fd");

    let bal_hex = rpc_call(http_addr, "eth_getBalance", &json!([format!("{miner:#x}"), "latest"]));
    let bal = u128::from_str_radix(bal_hex.as_str().expect("hex").trim_start_matches("0x"), 16).expect("u128");
    assert_eq!(bal, u128::from(reward) * 1_000_000_000u128);

    let msg = b"hello chainweb revolution";
    let precompile_res = rpc_call(
      http_addr,
      "eth_call",
      &json!([{
        "to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"),
        "data": format!("0x{}", encode_base16(msg)),
      }, "latest"]),
    );
    assert_eq!(
      precompile_res,
      format!("0x{}", encode_base16(&sha512_256(&[msg]))),
      "0x420 SHA-512/256 precompile mismatch"
    );

    let ts_call = format!("0x{ts:064x}");
    let beacon_res = rpc_call(
      http_addr,
      "eth_call",
      &json!([{
        "to": format!("{EIP4788_CONTRACT:#x}"),
        "data": ts_call,
      }, "latest"]),
    );
    assert_eq!(
      beacon_res,
      format!("0x{}", encode_base16(cw_genesis_hash)),
      "EIP-4788 beacon root must return Chainweb genesis hash"
    );

    let chain_id_res = rpc_call(
      http_addr,
      "eth_call",
      &json!([{
        "to": format!("{CHAIN_ID_CONTRACT:#x}"),
        "data": "0x",
      }, "latest"]),
    );
    assert_eq!(chain_id_res, "0x00000014", "Kadena chain-id predeploy must return 20");
  }

  fn verify_chain20_lifecycle(version: ChainwebVersion, engine20: EmbeddedReth) {
    let http_addr = engine20.http_rpc_addr().expect("chain 20 HTTP RPC bound");
    let chain = ChainId(20);
    let cw_gen =
      genesis_header(&version, chain, genesis_payload_hash(&version, chain).expect("pin")).expect("cw genesis");
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let reward = miner_reward(1, version.graph.order()).0;

    let cfg = EvmProviderConfig {
      miner_address: Some(miner),
      validation: ValidationPolicy::Strict,
      ..EvmProviderConfig::default()
    };
    let mut provider =
      EvmProvider::new(version, chain, 1789, &cw_gen, cfg, engine20, MemEvmStore::default()).expect("init EvmProvider");
    let gen_eth = provider
      .engine()
      .block_by_number(BlockNumberOrTag::Number(0))
      .expect("genesis")
      .expect("present");
    let gen_hash = gen_eth.block_hash();

    let genesis_sync = SyncState::of(&cw_gen);
    let genesis_state = ConsensusState {
      latest: genesis_sync,
      safe: genesis_sync,
      finalized: genesis_sync,
    };
    provider
      .sync_to(&ForkInfo {
        trace: Vec::new(),
        base_payload: cw_gen.payload_hash(),
        target: genesis_state,
        new_block: Some(NewBlockCtx {
          miner_reward: reward,
          parent_creation_time: cw_gen.creation_time(),
          parent_fork_number: cw_gen.fork_number(),
        }),
      })
      .expect("fcu build block 1");

    let rlp1 = wait_for_built_payload(&mut provider);
    let rlp1_again = provider
      .refresh_payload()
      .expect("second getPayloadV4 must succeed with persistent keep-alive")
      .expect("payload still present")
      .data
      .clone()
      .expect("payload bytes");
    assert_eq!(rlp1, rlp1_again);

    let p1 = EvmPayload::decode_rlp(&rlp1).expect("decode built block 1");
    assert_eq!(p1.header.number, 1);
    assert_eq!(p1.header.parent_beacon_block_root, beacon_block_root(cw_gen.hash()));
    assert!(p1.header.extra_data.is_empty(), "empty extra_data on built block");

    let cw_b1_hash = BlockHash([0x21; 32]);
    let b1_sync = SyncState {
      height: 1,
      hash: cw_b1_hash,
      payload_hash: p1.payload_hash(),
    };
    let state1 = provider
      .sync_to(&ForkInfo {
        trace: vec![EvaluationCtx {
          parent_creation_time: cw_gen.creation_time(),
          parent_hash: cw_gen.hash(),
          parent_height: 0,
          parent_fork_number: cw_gen.fork_number(),
          miner_reward: reward,
          payload: ConsensusPayload {
            hash: p1.payload_hash(),
            data: Some(rlp1),
          },
        }],
        base_payload: cw_gen.payload_hash(),
        target: ConsensusState {
          latest: b1_sync,
          safe: genesis_sync,
          finalized: genesis_sync,
        },
        new_block: Some(NewBlockCtx {
          miner_reward: reward,
          parent_creation_time: cw_gen.creation_time() + 30_000_000,
          parent_fork_number: cw_gen.fork_number(),
        }),
      })
      .expect("sync block 1");
    assert_eq!(state1.latest.height, 1);

    verify_http_rpc(http_addr, miner, reward, p1.header.timestamp, &cw_gen.hash().0);
    verify_spv_and_rewind(&provider, gen_hash, p1.block_hash());
  }

  fn verify_spv_and_rewind(provider: &EvmProvider<EmbeddedReth, MemEvmStore>, gen_hash: B256, b1_hash: B256) {
    let spv_err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 1,
          transaction_index: 0,
          event_index: 0,
        },
      )
      .expect_err("no events in empty block");
    assert_eq!(spv_err.http_status(), 404);
    assert_eq!(
      spv_err.to_string(),
      "A transaction with that index can not be found in the block. {\"eventIndex\":0,\"height\":1,\"transactionIndex\":0}"
    );
    let future_err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 9999,
          transaction_index: 0,
          event_index: 0,
        },
      )
      .expect_err("future height has no events");
    assert_eq!(future_err.http_status(), 404);
    assert_eq!(
      future_err.to_string(),
      "A transaction with that index can not be found in the block. {\"eventIndex\":0,\"height\":9999,\"transactionIndex\":0}"
    );

    let rewind = provider
      .engine()
      .forkchoice_updated_v3(
        ForkchoiceState {
          head_block_hash: gen_hash,
          safe_block_hash: gen_hash,
          finalized_block_hash: gen_hash,
        },
        None,
      )
      .expect("rewind fcu");
    assert!(rewind.payload_status.is_valid());
    assert_eq!(rewind.payload_status.latest_valid_hash, Some(gen_hash));
    assert!(rewind.payload_id.is_none());
    let latest_after_rewind: EvmHeader = provider
      .engine()
      .block_by_number(BlockNumberOrTag::Latest)
      .expect("latest")
      .expect("present");
    assert_eq!(
      latest_after_rewind.block_hash(),
      b1_hash,
      "latest block stays at block 1 after rewind FCU without attributes"
    );
  }

  #[test]
  fn five_chains_in_one_process_match_recorded_genesis_and_lifecycle() {
    let version = ChainwebVersion::evm_development();
    let runtime = EmbeddedRethRuntime::new().expect("embedded reth runtime");
    let dir = TempDir::new().expect("tempdir");

    let eth_fixture: Value = serde_json::from_str(
      &std::fs::read_to_string(pactbox_chainweb_fixtures::path("evm-development/eth.json")).expect("eth.json"),
    )
    .expect("parse eth.json");

    let mut engines = Vec::new();
    for chain_num in 20..=24u32 {
      let chain = ChainId(chain_num);
      let mut cfg = EmbeddedRethConfig::new(version.clone(), chain, dir.path().join(format!("chain-{chain_num}")));
      if chain_num == 20 {
        cfg.http_rpc = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
      }
      let engine = EmbeddedReth::launch(runtime.clone(), cfg).expect("launch embedded reth");

      let expected_chain_id = u64::from(1789 + (chain_num - 20));
      assert_eq!(engine.chain_id().expect("chain_id"), expected_chain_id);
      assert!(!engine.syncing().expect("syncing"));

      let genesis = engine
        .block_by_number(BlockNumberOrTag::Number(0))
        .expect("block 0")
        .expect("genesis present");
      let rec = &eth_fixture["chains"][chain_num.to_string()]["blocks"][0];
      let expected_hash: B256 = rec["hash"].as_str().expect("hash").parse().expect("b256");
      assert_eq!(genesis.block_hash(), expected_hash, "chain {chain_num} genesis hash");

      let pin = genesis_payload_hash(&version, chain).expect("pin");
      let cw_gen = genesis_header(&version, chain, pin).expect("cw genesis header");
      assert_eq!(
        genesis.payload_hash(),
        cw_gen.payload_hash(),
        "chain {chain_num} genesis payload hash"
      );
      assert!(genesis.extra_data.is_empty(), "empty genesis extra_data");
      engines.push(engine);
    }

    let engine20 = engines.remove(0);
    verify_chain20_lifecycle(version, engine20);
  }

  #[test]
  fn evm_testnet_five_chains_match_pinned_genesis_payload_hashes() {
    let version = ChainwebVersion::evm_testnet();
    let runtime = EmbeddedRethRuntime::new().expect("embedded reth runtime");
    let dir = TempDir::new().expect("tempdir");

    for chain_num in 20..=24u32 {
      let chain = ChainId(chain_num);
      let cfg = EmbeddedRethConfig::new(
        version.clone(),
        chain,
        dir.path().join(format!("testnet-chain-{chain_num}")),
      );
      let engine = EmbeddedReth::launch(runtime.clone(), cfg).expect("launch embedded reth");
      let expected_chain_id = u64::from(5920 + (chain_num - 20));
      assert_eq!(engine.chain_id().expect("chain_id"), expected_chain_id);

      let genesis = engine
        .block_by_number(BlockNumberOrTag::Number(0))
        .expect("block 0")
        .expect("genesis present");
      let pin = genesis_payload_hash(&version, chain).expect("evm-testnet pin");
      let cw_gen = genesis_header(&version, chain, pin).expect("cw genesis header");
      assert_eq!(
        genesis.payload_hash(),
        cw_gen.payload_hash(),
        "evm-testnet chain {chain_num} genesis payload hash"
      );
    }
  }
}

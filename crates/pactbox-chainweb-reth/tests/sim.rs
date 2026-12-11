//! The simulator and embedded reth build the same Kadena EVM blocks from
//! the same inputs: an empty block paying the miner's reward, and a block
//! whose transactions move value, call the `0x0420` SHA-512/256
//! precompile and emit `CrosschainInitialized`. Header, roots, block
//! hash, Chainweb payload hash and wire bytes are compared.

#[cfg(test)]
mod common;

#[cfg(test)]
mod tests {
  use std::net::{IpAddr, Ipv4Addr, SocketAddr};
  use std::time::Duration;

  use alloy_consensus::TxEip1559;
  use alloy_eips::eip2930::AccessList;
  use alloy_primitives::{Address, B256, Bytes, TxKind, U256};
  use alloy_signer_local::PrivateKeySigner;
  use pactbox_chainweb_evm::{
    CROSSCHAIN_INITIALIZED_TOPIC, EvmPayload, EvmProvider, EvmProviderConfig, ExecutionEngine, SimEvmChain,
    ValidationPolicy,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHeader, HeaderFields, genesis_header};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_provider::{
    ConsensusPayload, ConsensusState, EvaluationCtx, ForkInfo, NewBlockCtx, PayloadProvider, SyncState,
  };
  use pactbox_chainweb_reth::{EmbeddedReth, EmbeddedRethConfig, EmbeddedRethRuntime};
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::encode_base16;
  use serde_json::json;
  use tempfile::TempDir;

  use crate::common::{MemStore, eth_rpc, precompile_and_crosschain_initcode, sign_eip1559};

  /// The payload the engine builds on its current job once it holds
  /// `txs` transactions.
  fn built<E: ExecutionEngine>(provider: &mut EvmProvider<E, MemStore>, txs: usize) -> EvmPayload {
    for _ in 0..40 {
      if let Ok(Some(np)) = provider.refresh_payload()
        && let Some(data) = &np.data
        && let Ok(p) = EvmPayload::decode_rlp(data)
        && p.data.as_ref().is_some_and(|d| d.transactions.len() == txs)
      {
        return p;
      }
      std::thread::sleep(Duration::from_millis(250));
    }
    panic!("the engine built no block with {txs} transactions in time");
  }

  fn same_block(sim: &SimEvmChain, reth: &EvmPayload) {
    let ours = sim.head();
    assert_eq!(ours.header, reth.header, "header, every field and root");
    assert_eq!(ours.block_hash, reth.block_hash());
    assert_eq!(ours.payload_hash, reth.payload_hash());
    assert_eq!(ours.rlp, reth.encode_rlp(), "wire bytes");
  }

  /// A transfer, and a contract deployment whose constructor calls the
  /// `0x0420` precompile and emits `CrosschainInitialized`, signed by
  /// `key`.
  fn block2_transactions(key: &PrivateKeySigner) -> (Bytes, Bytes) {
    let fee = |nonce, gas_limit, to, value, input| TxEip1559 {
      chain_id: 1789,
      nonce,
      gas_limit,
      max_fee_per_gas: 2_000_000_000,
      max_priority_fee_per_gas: 1_000_000_000,
      to,
      value,
      input,
      access_list: AccessList::default(),
    };
    let transfer = fee(
      0,
      21_000,
      TxKind::Call(Address::repeat_byte(0xab)),
      U256::from(10_000_000_000_000_000u128),
      Bytes::new(),
    );
    let deploy = fee(
      1,
      200_000,
      TxKind::Create,
      U256::ZERO,
      precompile_and_crosschain_initcode(b"kadena-sim-reth"),
    );
    (sign_eip1559(key, transfer), sign_eip1559(key, deploy))
  }

  #[test]
  fn the_simulator_builds_the_blocks_embedded_reth_builds() {
    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let cw_gen =
      genesis_header(&version, chain, genesis_payload_hash(&version, chain).expect("a pin")).expect("genesis");
    let key = PrivateKeySigner::from_bytes(&B256::repeat_byte(0x11)).expect("a key");
    let miner = key.address();
    let reward = |h| miner_reward(h, version.graph.order()).0;

    let dir = TempDir::new().expect("a directory");
    let mut config = EmbeddedRethConfig::new(version.clone(), chain, dir.path().join("chain-20"));
    config.http_rpc = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
    let engine = EmbeddedReth::launch(EmbeddedRethRuntime::new().expect("a runtime"), config).expect("reth");
    let rpc = format!("http://{}/", engine.http_rpc_addr().expect("an RPC address"));
    let mut reth = EvmProvider::new(
      version.clone(),
      chain,
      1789,
      &cw_gen,
      EvmProviderConfig {
        miner_address: Some(miner),
        validation: ValidationPolicy::Strict,
        ..EvmProviderConfig::default()
      },
      engine,
      MemStore::default(),
    )
    .expect("the provider");
    let mut sim = SimEvmChain::new(version.clone(), chain, miner).expect("the simulator");

    let genesis = SyncState::of(&cw_gen);
    let at_genesis = ConsensusState {
      latest: genesis,
      safe: genesis,
      finalized: genesis,
    };
    reth
      .sync_to(&ForkInfo {
        trace: Vec::new(),
        base_payload: cw_gen.payload_hash(),
        target: at_genesis,
        new_block: Some(NewBlockCtx::on(&cw_gen, reward(1))),
      })
      .expect("block 1 building");
    let block1 = built(&mut reth, 0);
    sim
      .seal_block(cw_gen.hash(), cw_gen.creation_time(), reward(1))
      .expect("sealed");
    same_block(&sim, &block1);

    let cw1 = BlockHeader::new(HeaderFields {
      parent: cw_gen.hash(),
      height: 1,
      creation_time: cw_gen.creation_time() + 30_000_000,
      payload_hash: block1.payload_hash(),
      ..cw_gen.fields().clone()
    });
    let at1 = SyncState::of(&cw1);
    reth
      .sync_to(&ForkInfo {
        trace: vec![EvaluationCtx {
          payload: ConsensusPayload {
            hash: block1.payload_hash(),
            data: Some(block1.encode_rlp()),
          },
          ..EvaluationCtx::of(&cw_gen, &cw1, reward(1), None)
        }],
        base_payload: cw_gen.payload_hash(),
        target: ConsensusState {
          latest: at1,
          safe: genesis,
          finalized: genesis,
        },
        new_block: Some(NewBlockCtx::on(&cw1, reward(2))),
      })
      .expect("block 2 building");

    let (transfer, deploy) = block2_transactions(&key);
    for raw in [&transfer, &deploy] {
      let sent = eth_rpc(
        &rpc,
        "eth_sendRawTransaction",
        &json!([format!("0x{}", encode_base16(raw))]),
      );
      let queued = sim.send_raw_transaction(raw).expect("queued");
      assert_eq!(sent, json!(format!("{queued:#x}")));
    }
    let block2 = built(&mut reth, 2);
    sim
      .seal_block(cw1.hash(), cw1.creation_time(), reward(2))
      .expect("sealed");
    same_block(&sim, &block2);
    let logs: Vec<B256> = sim.head().txs[1]
      .receipt
      .logs()
      .iter()
      .flat_map(|l| l.topics().to_vec())
      .collect();
    assert!(logs.contains(&CROSSCHAIN_INITIALIZED_TOPIC), "{logs:?}");
  }
}

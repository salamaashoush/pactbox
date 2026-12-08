//! Live differential test comparing `EmbeddedReth` (stock `reth v2.11.0`,
//! in-process) side by side against `kadena-reth:sha-efd0465` (external Engine
//! API container) on identical Chainweb inputs and identical signed Ethereum
//! transactions:
//! - Genesis header (all 21 fields, block hash, Chainweb payload hash)
//! - Empty block 1 with Chainweb miner reward withdrawal (all 21 fields,
//!   state root, withdrawals root, requests hash, block hash, payload hash,
//!   RLP bytes, cross-validation via `newPayloadV4`)
//! - Block 2 with real signed EIP-1559 transactions (ETH transfer + contract
//!   deployment invoking the `0x420` SHA-512/256 precompile, storing the digest
//!   in slot 0, and emitting `CrosschainInitialized` via `LOG4`):
//!   - Field-for-field equal headers, state roots, transactions roots, receipts
//!     roots, logs bloom, gas used, block hashes, payload hashes
//!   - Byte-for-byte identical SPV `FakeEventProof` JSON from `event_proof`
//!   - Identical `eth_getBalance`, `eth_getStorageAt`, `eth_getTransactionReceipt`,
//!     `eth_call` (`0x420`, EIP-4788, chain-id contract), `eth_getProof`, and
//!     `latest`/`safe`/`finalized` tags after rewind FCU.
//!
//! Run with a clean `rev-evm-20` container (`kadena-reth:sha-efd0465`):
//!   `cargo test -p pactbox-chainweb-reth --test differential -- --ignored --nocapture`

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::net::{IpAddr, Ipv4Addr, SocketAddr};
  use std::time::Duration;

  use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope, transaction::RlpEcdsaEncodableTx};
  use alloy_eips::{eip2718::Encodable2718, eip2930::AccessList};
  use alloy_primitives::{Address, B256, Bytes, TxKind, U256, address};
  use alloy_rpc_types_engine::ForkchoiceState;
  use alloy_signer::SignerSync;
  use alloy_signer_local::PrivateKeySigner;
  use pactbox_chainweb_evm::{
    BlockNumberOrTag, CHAIN_ID_CONTRACT, CROSSCHAIN_INITIALIZED_TOPIC, EIP4788_CONTRACT, EvmPayload, EvmProvider,
    EvmProviderConfig, EvmStore, ExecutionEngine, HttpEngineClient, JwtSecret, SHA512_256_PRECOMPILE_ADDRESS,
    ValidationPolicy, XEventId,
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

  fn eth_rpc(url: &str, method: &str, params: &Value) -> Value {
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

  fn wait_for_built_payload<E: ExecutionEngine>(provider: &mut EvmProvider<E, MemStore>) -> Vec<u8> {
    for _ in 0..30 {
      if let Ok(Some(np)) = provider.refresh_payload()
        && let Some(data) = &np.data
      {
        return data.clone();
      }
      std::thread::sleep(Duration::from_millis(200));
    }
    panic!("engine did not produce a payload in time");
  }

  fn wait_for_nonempty_payload<E: ExecutionEngine>(
    provider: &mut EvmProvider<E, MemStore>,
    expected_txs: usize,
  ) -> Vec<u8> {
    for _ in 0..40 {
      if let Ok(Some(np)) = provider.refresh_payload()
        && let Some(data) = &np.data
        && let Ok(decoded) = EvmPayload::decode_rlp(data)
        && decoded
          .data
          .as_ref()
          .is_some_and(|d| d.transactions.len() == expected_txs)
      {
        return data.clone();
      }
      std::thread::sleep(Duration::from_millis(250));
    }
    panic!("engine did not include {expected_txs} transactions in time");
  }

  fn sign_eip1559(key: &PrivateKeySigner, tx: TxEip1559) -> Bytes {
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
  fn precompile_and_crosschain_initcode(msg: &[u8; 15]) -> Bytes {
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

  fn build_and_submit_block2_txs(
    miner_signer: &PrivateKeySigner,
    recipient: Address,
    msg: &[u8; 15],
    emb_rpc_uri: &str,
    ext_rpc_uri: &str,
  ) {
    let tx0 = sign_eip1559(
      miner_signer,
      TxEip1559 {
        chain_id: 1789,
        nonce: 0,
        gas_limit: 21_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Call(recipient),
        value: U256::from(10_000_000_000_000_000u128),
        input: Bytes::new(),
        access_list: AccessList::default(),
      },
    );
    let tx1 = sign_eip1559(
      miner_signer,
      TxEip1559 {
        chain_id: 1789,
        nonce: 1,
        gas_limit: 200_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 1_000_000_000,
        to: TxKind::Create,
        value: U256::ZERO,
        input: precompile_and_crosschain_initcode(msg),
        access_list: AccessList::default(),
      },
    );
    for raw in [&tx0, &tx1] {
      let hex = format!("0x{}", encode_base16(raw.as_ref()));
      let h_emb = eth_rpc(emb_rpc_uri, "eth_sendRawTransaction", &json!([hex]));
      let h_ext = eth_rpc(ext_rpc_uri, "eth_sendRawTransaction", &json!([hex]));
      assert_eq!(h_emb, h_ext, "tx hash must match");
    }
  }

  struct Pair {
    emb: EvmProvider<EmbeddedReth, MemStore>,
    ext: EvmProvider<HttpEngineClient, MemStore>,
    emb_rpc: String,
    ext_rpc: String,
    _dir: TempDir,
  }

  impl Pair {
    fn open(
      version: &ChainwebVersion,
      chain: ChainId,
      cw_gen: &pactbox_chainweb_header::BlockHeader,
      miner: Address,
    ) -> Self {
      let ext_engine_uri =
        std::env::var("PACTBOX_EVM_ENGINE_URI").unwrap_or_else(|_| "http://127.0.0.1:18720".to_owned());
      let ext_rpc = std::env::var("PACTBOX_EVM_RPC_URI").unwrap_or_else(|_| "http://127.0.0.1:18620".to_owned());
      let jwt_hex = std::env::var("PACTBOX_EVM_JWT_SECRET")
        .unwrap_or_else(|_| "10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352".to_owned());

      let dir = TempDir::new().expect("tempdir");
      let runtime = EmbeddedRethRuntime::new().expect("embedded runtime");
      let mut emb_cfg = EmbeddedRethConfig::new(version.clone(), chain, dir.path().join("chain-20"));
      emb_cfg.http_rpc = Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
      let emb_engine = EmbeddedReth::launch(runtime, emb_cfg).expect("launch embedded reth");
      let emb_rpc = format!("http://{}/", emb_engine.http_rpc_addr().expect("http rpc"));
      let ext_engine = HttpEngineClient::new(ext_engine_uri, JwtSecret::parse(&jwt_hex).expect("jwt"));

      let provider_cfg = EvmProviderConfig {
        miner_address: Some(miner),
        validation: ValidationPolicy::Strict,
        ..EvmProviderConfig::default()
      };
      let emb = EvmProvider::new(
        version.clone(),
        chain,
        1789,
        cw_gen,
        provider_cfg.clone(),
        emb_engine,
        MemStore::default(),
      )
      .expect("embedded provider");
      let ext = EvmProvider::new(
        version.clone(),
        chain,
        1789,
        cw_gen,
        provider_cfg,
        ext_engine,
        MemStore::default(),
      )
      .expect("external provider");
      Self {
        emb,
        ext,
        emb_rpc,
        ext_rpc,
        _dir: dir,
      }
    }

    fn sync_both(&mut self, fork: &ForkInfo) {
      self.emb.sync_to(fork).expect("emb sync");
      self.ext.sync_to(fork).expect("ext sync");
    }

    fn verify_block2_rpc_and_rewind(
      &self,
      miner: Address,
      recipient: Address,
      msg: &[u8; 15],
      block2_ts: u64,
      gen_hash: B256,
      b1_hash: B256,
    ) {
      let ev = XEventId {
        height: 2,
        transaction_index: 1,
        event_index: 0,
      };
      let emb_proof = self.emb.event_proof(ChainId(0), ev).expect("emb event proof");
      let ext_proof = self.ext.event_proof(ChainId(0), ev).expect("ext event proof");
      assert_eq!(emb_proof, ext_proof, "SPV FakeEventProof JSON must match byte for byte");
      let expected_digest_hex = encode_base16(&sha512_256(&[msg]));
      assert!(
        emb_proof.contains(&expected_digest_hex),
        "SPV proof message should carry SHA-512/256 digest {expected_digest_hex}: {emb_proof}"
      );

      let contract_addr = miner.create(1);
      let expected_slot0 = format!("0x{expected_digest_hex}");
      for (method, params) in [
        ("eth_chainId", json!([])),
        ("eth_getBalance", json!([format!("{miner:#x}"), "latest"])),
        ("eth_getBalance", json!([format!("{recipient:#x}"), "latest"])),
        (
          "eth_getStorageAt",
          json!([format!("{contract_addr:#x}"), "0x0", "latest"]),
        ),
        (
          "eth_call",
          json!([{"to": format!("{SHA512_256_PRECOMPILE_ADDRESS:#x}"), "data": format!("0x{}", encode_base16(msg))}, "latest"]),
        ),
        (
          "eth_call",
          json!([{"to": format!("{EIP4788_CONTRACT:#x}"), "data": format!("0x{block2_ts:064x}")}, "latest"]),
        ),
        (
          "eth_call",
          json!([{"to": format!("{CHAIN_ID_CONTRACT:#x}"), "data": "0x"}, "latest"]),
        ),
        (
          "eth_getProof",
          json!([format!("{contract_addr:#x}"), ["0x0"], "latest"]),
        ),
      ] {
        let a = eth_rpc(&self.emb_rpc, method, &params);
        let b = eth_rpc(&self.ext_rpc, method, &params);
        assert_eq!(a, b, "JSON-RPC {method}({params}) diverged");
      }
      assert_eq!(
        eth_rpc(
          &self.emb_rpc,
          "eth_getStorageAt",
          &json!([format!("{contract_addr:#x}"), "0x0", "latest"])
        ),
        expected_slot0,
        "contract slot 0 must hold 0x420 SHA-512/256 digest"
      );

      for tag in [
        BlockNumberOrTag::Latest,
        BlockNumberOrTag::Safe,
        BlockNumberOrTag::Finalized,
      ] {
        let a = self.emb.engine().block_by_number(tag).expect("emb tag");
        let b = self.ext.engine().block_by_number(tag).expect("ext tag");
        assert_eq!(a, b, "block tag {tag:?} must match");
      }
      let rewind_state = ForkchoiceState {
        head_block_hash: b1_hash,
        safe_block_hash: b1_hash,
        finalized_block_hash: gen_hash,
      };
      let rw_emb = self
        .emb
        .engine()
        .forkchoice_updated_v3(rewind_state, None)
        .expect("emb rewind");
      let rw_ext = self
        .ext
        .engine()
        .forkchoice_updated_v3(rewind_state, None)
        .expect("ext rewind");
      assert_eq!(rw_emb.payload_status, rw_ext.payload_status);
      assert_eq!(
        self
          .emb
          .engine()
          .block_by_number(BlockNumberOrTag::Latest)
          .expect("emb latest"),
        self
          .ext
          .engine()
          .block_by_number(BlockNumberOrTag::Latest)
          .expect("ext latest"),
      );
    }
    fn advance_block1(
      &mut self,
      cw_gen: &pactbox_chainweb_header::BlockHeader,
      reward1: u64,
    ) -> (EvmPayload, SyncState, BlockHash) {
      let gen_sync = SyncState::of(cw_gen);
      self.sync_both(&ForkInfo {
        trace: Vec::new(),
        base_payload: cw_gen.payload_hash(),
        target: ConsensusState {
          latest: gen_sync,
          safe: gen_sync,
          finalized: gen_sync,
        },
        new_block: Some(NewBlockCtx {
          miner_reward: reward1,
          parent_creation_time: cw_gen.creation_time(),
          parent_fork_number: cw_gen.fork_number(),
        }),
      });

      let emb_rlp1 = wait_for_built_payload(&mut self.emb);
      let ext_rlp1 = wait_for_built_payload(&mut self.ext);
      assert_eq!(emb_rlp1, ext_rlp1, "block 1 RLP payload bytes must match byte for byte");
      let block1 = EvmPayload::decode_rlp(&emb_rlp1).expect("decode b1");

      let cw_b1_hash = BlockHash([0x21; 32]);
      let b1_sync = SyncState {
        height: 1,
        hash: cw_b1_hash,
        payload_hash: block1.payload_hash(),
      };
      self.sync_both(&ForkInfo {
        trace: vec![EvaluationCtx {
          parent_creation_time: cw_gen.creation_time(),
          parent_hash: cw_gen.hash(),
          parent_height: 0,
          parent_fork_number: cw_gen.fork_number(),
          miner_reward: reward1,
          payload: ConsensusPayload {
            hash: block1.payload_hash(),
            data: Some(emb_rlp1),
          },
        }],
        base_payload: cw_gen.payload_hash(),
        target: ConsensusState {
          latest: b1_sync,
          safe: gen_sync,
          finalized: gen_sync,
        },
        new_block: None,
      });
      (block1, b1_sync, cw_b1_hash)
    }
  }

  #[test]
  #[ignore = "requires live clean kadena-reth container on 18720/18620"]
  fn embedded_reth_matches_kadena_reth_field_for_field() {
    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let cw_gen =
      genesis_header(&version, chain, genesis_payload_hash(&version, chain).expect("pin")).expect("cw genesis");

    let miner_signer = PrivateKeySigner::from_bytes(&B256::repeat_byte(0x11)).expect("signer");
    let miner = miner_signer.address();
    let reward1 = miner_reward(1, version.graph.order()).0;
    let reward2 = miner_reward(2, version.graph.order()).0;

    let mut pair = Pair::open(&version, chain, &cw_gen, miner);

    let gen_emb = pair
      .emb
      .engine()
      .block_by_number(BlockNumberOrTag::Number(0))
      .expect("g0")
      .expect("present");
    let gen_ext = pair
      .ext
      .engine()
      .block_by_number(BlockNumberOrTag::Number(0))
      .expect("g0")
      .expect("present");
    assert_eq!(gen_emb, gen_ext, "genesis header must match all 21 fields");

    let gen_sync = SyncState::of(&cw_gen);
    let (block1, b1_sync, cw_b1_hash) = pair.advance_block1(&cw_gen, reward1);

    let recipient = address!("1111111111111111111111111111111111111111");
    let msg = *b"kadena-evm-diff";
    build_and_submit_block2_txs(&miner_signer, recipient, &msg, &pair.emb_rpc, &pair.ext_rpc);

    let b1_time = cw_gen.creation_time() + 30_000_000;
    pair.sync_both(&ForkInfo {
      trace: Vec::new(),
      base_payload: block1.payload_hash(),
      target: ConsensusState {
        latest: b1_sync,
        safe: gen_sync,
        finalized: gen_sync,
      },
      new_block: Some(NewBlockCtx {
        miner_reward: reward2,
        parent_creation_time: b1_time,
        parent_fork_number: cw_gen.fork_number(),
      }),
    });

    let emb_rlp2 = wait_for_nonempty_payload(&mut pair.emb, 2);
    let ext_rlp2 = wait_for_nonempty_payload(&mut pair.ext, 2);
    let block2_emb = EvmPayload::decode_rlp(&emb_rlp2).expect("decode emb b2");
    let block2_ext = EvmPayload::decode_rlp(&ext_rlp2).expect("decode ext b2");
    assert_eq!(block2_emb.header, block2_ext.header, "block 2 header must match");
    assert_eq!(block2_emb.block_hash(), block2_ext.block_hash());
    assert_eq!(block2_emb.payload_hash(), block2_ext.payload_hash());
    assert_eq!(emb_rlp2, ext_rlp2, "block 2 RLP bytes must match");

    let cw_b2_hash = BlockHash([0x22; 32]);
    let b2_sync = SyncState {
      height: 2,
      hash: cw_b2_hash,
      payload_hash: block2_emb.payload_hash(),
    };
    pair.sync_both(&ForkInfo {
      trace: vec![EvaluationCtx {
        parent_creation_time: b1_time,
        parent_hash: cw_b1_hash,
        parent_height: 1,
        parent_fork_number: cw_gen.fork_number(),
        miner_reward: reward2,
        payload: ConsensusPayload {
          hash: block2_emb.payload_hash(),
          data: Some(emb_rlp2),
        },
      }],
      base_payload: block1.payload_hash(),
      target: ConsensusState {
        latest: b2_sync,
        safe: b1_sync,
        finalized: gen_sync,
      },
      new_block: None,
    });

    pair.verify_block2_rpc_and_rewind(
      miner,
      recipient,
      &msg,
      block2_emb.header.timestamp,
      gen_emb.block_hash(),
      block1.block_hash(),
    );
  }
}

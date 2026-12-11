//! Differential and unit tests for `pactbox-chainweb-evm` against the recorded
//! Chainweb Revolution reference fixtures (`evm-development/`).

#[cfg(test)]
mod tests {
  use std::collections::BTreeMap;
  use std::sync::{Arc, Mutex};
  use std::time::Duration;

  use alloy_eips::eip4895::Withdrawal;
  use alloy_genesis::Genesis;
  use alloy_primitives::{Address, B256, Bytes, address};
  use alloy_rpc_types_engine::{
    BlobsBundleV1, ExecutionPayloadEnvelopeV3, ExecutionPayloadEnvelopeV4, ExecutionPayloadV3, ForkchoiceState,
    ForkchoiceUpdated, PayloadAttributes, PayloadId, PayloadStatus, PayloadStatusEnum,
  };
  use pactbox_chainweb_evm::{
    BlockNumberOrTag, CROSSCHAIN_INITIALIZED_TOPIC, EngineError, EvmError, EvmHeader, EvmPayload, EvmProvider,
    EvmProviderConfig, EvmStore, ExecutionEngine, JwtSecret, PayloadError, RpcLog, SpvEventError, ValidationPolicy,
    XEventId, beacon_block_root, chain_spec, evm_timestamp, payload_attributes, reward_withdrawal,
    sha512_256_precompile_gas,
  };
  use pactbox_chainweb_genesis::genesis_payload_hash;
  use pactbox_chainweb_header::{BlockHash, BlockHeader, genesis_header};
  use pactbox_chainweb_pact::miner_reward;
  use pactbox_chainweb_payload::PayloadHash;
  use pactbox_chainweb_provider::{
    ConsensusPayload, ConsensusState, EvaluationCtx, Fault, ForkInfo, NewBlockCtx, PayloadProvider, SyncState,
  };
  use pactbox_chainweb_version::{ChainId, ChainwebVersion};
  use pactbox_crypto::decode_base64url;
  use serde_json::Value;

  fn read_json(rel: &str) -> Value {
    serde_json::from_str(&pactbox_chainweb_fixtures::read(rel)).expect("fixture JSON")
  }

  /// Every recorded EVM genesis block in `evm-development/eth.json` hashes to
  /// its recorded EVM block hash, Merkle-roots to the version's pinned genesis
  /// `BlockPayloadHash`, and reproduces the reference's JSON and RLP bytes
  /// (`payloads.json` and `batches.json`) byte for byte.
  #[test]
  fn evm_genesis_matches_recorded_eth_payloads_and_batches() {
    let version = ChainwebVersion::evm_development();
    let eth = read_json("evm-development/eth.json");
    let payloads_doc = read_json("evm-development/payloads.json");
    let batches_doc = read_json("evm-development/batches.json");

    let chains = eth["chains"].as_object().expect("chains object");
    for cid in 20u32..=24 {
      let chain = ChainId(cid);
      let entry = &chains[&cid.to_string()];
      let block0 = &entry["blocks"][0];
      let expected_eth_hash: B256 = serde_json::from_value(block0["hash"].clone()).expect("hash");

      let header: EvmHeader = serde_json::from_value(block0.clone()).expect("EvmHeader from eth.json");
      assert_eq!(header.block_hash(), expected_eth_hash, "chain {cid} EVM block hash");

      let pinned = genesis_payload_hash(&version, chain).expect("pinned genesis payload hash");
      assert_eq!(header.payload_hash(), pinned, "chain {cid} Chainweb payload hash");

      // Round-trip through alloy_consensus::Header.
      let consensus = header.to_consensus();
      assert_eq!(EvmHeader::from_consensus(&consensus).expect("from consensus"), header);

      // Match recorded JSON and binary responses in payloads.json byte-for-byte.
      let payload = EvmPayload::header_only(header);
      let our_json = payload.to_json();
      let our_rlp = payload.encode_rlp();
      assert_eq!(EvmPayload::decode_rlp(&our_rlp).expect("rlp decode"), payload);
      assert_eq!(EvmPayload::from_json(&our_json).expect("json decode"), payload);

      let json_entry = payloads_doc["payloads"]
        .as_array()
        .expect("payloads")
        .iter()
        .find(|e| e["name"] == format!("payload {cid} 0 service application/json"))
        .expect("json entry");
      assert_eq!(
        our_json,
        json_entry["response"].as_str().expect("response"),
        "chain {cid} JSON"
      );

      let bin_entry = payloads_doc["payloads"]
        .as_array()
        .expect("payloads")
        .iter()
        .find(|e| e["name"] == format!("payload {cid} 0 service application/octet-stream"))
        .expect("bin entry");
      let expected_rlp = decode_base64url(bin_entry["responseBase64"].as_str().expect("b64").as_bytes()).expect("b64");
      assert_eq!(our_rlp, expected_rlp, "chain {cid} RLP");

      if cid == 20 {
        let batch_json = batches_doc["batches"]
          .as_array()
          .expect("batches")
          .iter()
          .find(|e| e["name"] == "batch 20 service application/json")
          .expect("batch json");
        assert_eq!(
          EvmPayload::encode_batch_json(std::slice::from_ref(&payload)),
          batch_json["response"].as_str().expect("response")
        );
        let batch_bin = batches_doc["batches"]
          .as_array()
          .expect("batches")
          .iter()
          .find(|e| e["name"] == "batch 20 service application/octet-stream")
          .expect("batch bin");
        let expected_batch_rlp =
          decode_base64url(batch_bin["responseBase64"].as_str().expect("b64").as_bytes()).expect("b64");
        let our_batch_rlp = EvmPayload::encode_batch_rlp(std::slice::from_ref(&payload));
        assert_eq!(our_batch_rlp, expected_batch_rlp);
        assert_eq!(
          EvmPayload::decode_batch_rlp(&our_batch_rlp).expect("batch decode"),
          vec![payload]
        );
      }
    }
  }

  /// Rebuilds both blocks recorded in `evm-development/reth-rewind.json` from
  /// `engine_getPayloadV4`, checks their EVM block hashes, RLP `[1, hdr, data]`
  /// round-tripping, and `to_new_payload_v4()` reconstruction.
  #[test]
  fn reth_rewind_get_payload_v4_rebuilds_exact_block_hashes() {
    let version = ChainwebVersion::evm_development();
    let doc = read_json("evm-development/reth-rewind.json");
    let built = doc["rewind"]["built"].as_array().expect("built");
    assert_eq!(built.len(), 2);

    let expected_reward = miner_reward(1, version.graph.order()).0;
    assert_eq!(expected_reward, 235_155_408);

    for (i, item) in built.iter().enumerate() {
      let env: ExecutionPayloadEnvelopeV4 =
        serde_json::from_value(item["getPayloadV4"]["result"].clone()).expect("ExecutionPayloadEnvelopeV4");
      // `record.py::reth_rewind` passed 32 zero bytes as parentBeaconBlockRoot.
      let payload = EvmPayload::from_get_payload_v4(B256::ZERO, &env).expect("rebuild from getPayloadV4");
      assert_eq!(payload.header.number, (i + 1) as u64);
      assert_eq!(
        payload.block_hash(),
        env
          .envelope_inner
          .execution_payload
          .payload_inner
          .payload_inner
          .block_hash
      );

      // RLP [1, hdr, data] and JSON round-trip.
      let rlp = payload.encode_rlp();
      assert_eq!(EvmPayload::decode_rlp(&rlp).expect("rlp round-trip"), payload);
      let json = payload.to_json();
      assert_eq!(EvmPayload::from_json(&json).expect("json round-trip"), payload);

      // to_new_payload_v4 reproduces the exact ExecutionPayloadV3.
      let (v3, hashes, beacon, reqs) = payload.to_new_payload_v4().expect("has data");
      assert_eq!(v3, env.envelope_inner.execution_payload);
      assert_eq!(hashes, Vec::<B256>::new());
      assert_eq!(beacon, B256::ZERO);
      assert_eq!(reqs, Vec::<Bytes>::new());
    }
  }

  /// Generated `evm-development` chain specs match the recorded sandbox chain
  /// specs (`revolution/chain-specs/chain-spec-2{0..4}.json`) on every config
  /// field, genesis header field, and allocation account.
  #[test]
  fn generated_chain_specs_match_recorded_specs() {
    let version = ChainwebVersion::evm_development();
    let specs_dir =
      std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../pactbox-chainweb-fixtures/revolution/chain-specs");

    for cid in 20u32..=24 {
      let expected_text = std::fs::read_to_string(specs_dir.join(format!("chain-spec-{cid}.json"))).expect("spec file");
      let expected: Genesis = serde_json::from_str(&expected_text).expect("parse recorded Genesis");
      let ours = chain_spec(&version, ChainId(cid)).expect("chain_spec");
      assert_eq!(
        ours.config.chain_id, expected.config.chain_id,
        "chain {cid} eth chainId"
      );
      assert_eq!(ours.timestamp, expected.timestamp, "chain {cid} timestamp");
      assert_eq!(ours.gas_limit, expected.gas_limit, "chain {cid} gasLimit");
      assert_eq!(ours.extra_data, expected.extra_data, "chain {cid} extraData");
      assert_eq!(ours.difficulty, expected.difficulty, "chain {cid} difficulty");
      assert_eq!(ours.mix_hash, expected.mix_hash, "chain {cid} mixHash");
      assert_eq!(ours.coinbase, expected.coinbase, "chain {cid} coinbase");
      assert_eq!(ours.nonce, expected.nonce, "chain {cid} nonce");
      assert_eq!(ours.alloc, expected.alloc, "chain {cid} allocs");
      assert_eq!(ours.config.shanghai_time, expected.config.shanghai_time);
      assert_eq!(ours.config.cancun_time, expected.config.cancun_time);
      assert_eq!(ours.config.prague_time, expected.config.prague_time);
      assert_eq!(
        ours.config.terminal_total_difficulty,
        expected.config.terminal_total_difficulty
      );
      assert_eq!(
        ours.config.terminal_total_difficulty_passed,
        expected.config.terminal_total_difficulty_passed
      );
    }

    // evm-testnet generates valid specs for chains 20..=24 as well.
    let testnet = ChainwebVersion::evm_testnet();
    for cid in 20u32..=24 {
      let spec = chain_spec(&testnet, ChainId(cid)).expect("testnet spec");
      assert_eq!(spec.config.chain_id, u64::from(5920 + cid - 20));
      assert_eq!(spec.alloc.len(), 7);
    }
    assert!(chain_spec(&version, ChainId(0)).is_none());
    assert!(chain_spec(&version, ChainId(25)).is_none());
  }

  /// HS256 JWT token matches Python's `hmac.new(secret, header.claims, sha256)`.
  #[test]
  fn jwt_mint_matches_reference() {
    let secret = JwtSecret::parse("10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352").expect("secret");
    assert_eq!(
      secret.to_hex(),
      "10b45e8907ab12dd750f688733e73cf433afadfd2f270e5b75a6b8fff22dd352"
    );
    let token = secret.mint_token(1_700_000_000);
    // Header is `{"alg":"HS256","typ":"JWT"}`, claims `{"iat":1700000000}`.
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9");
    assert_eq!(parts[1], "eyJpYXQiOjE3MDAwMDAwMDB9");
    // Signature must be 32 raw bytes base64url-encoded without padding (43 chars).
    assert_eq!(parts[2].len(), 43);
    assert_eq!(decode_base64url(parts[2].as_bytes()).expect("sig").len(), 32);
  }

  #[test]
  fn attributes_and_precompile_gas_rules() {
    // Ceiling of microseconds, strictly greater than parent EVM timestamp.
    assert_eq!(evm_timestamp(100, 100_000_000), 101);
    assert_eq!(evm_timestamp(100, 100_000_001), 101);
    assert_eq!(evm_timestamp(100, 105_000_000), 105);
    assert_eq!(evm_timestamp(100, 105_000_001), 106);

    let parent_hash = BlockHash([0xab; 32]);
    assert_eq!(beacon_block_root(parent_hash), B256::from([0xab; 32]));

    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let parent = SyncState {
      height: 0,
      hash: parent_hash,
      payload_hash: PayloadHash([0; 32]),
    };
    let next = NewBlockCtx {
      miner_reward: 235_155_408,
      parent_creation_time: 0x684c_5d2a * 1_000_000,
      parent_fork_number: 1,
    };
    let attrs = payload_attributes(&parent, 0x684c_5d2a, next, miner);
    assert_eq!(attrs.timestamp, 0x684c_5d2b);
    assert_eq!(attrs.prev_randao, B256::ZERO);
    assert_eq!(attrs.suggested_fee_recipient, miner);
    assert_eq!(attrs.parent_beacon_block_root, Some(B256::from([0xab; 32])));
    assert_eq!(attrs.withdrawals, Some(vec![reward_withdrawal(1, miner, 235_155_408)]));

    // SHA-512/256 precompile gas: 60 + 12 * ceil(len / 32).
    assert_eq!(sha512_256_precompile_gas(0), 60);
    assert_eq!(sha512_256_precompile_gas(1), 72);
    assert_eq!(sha512_256_precompile_gas(32), 72);
    assert_eq!(sha512_256_precompile_gas(33), 84);
  }

  // --------------------------------------------------------------------------
  // Mock ExecutionEngine & EvmStore for state machine, D4 validation, and SPV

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

  struct MockState {
    chain_id: u64,
    blocks: BTreeMap<u64, EvmHeader>,
    by_hash: BTreeMap<B256, EvmHeader>,
    head: B256,
    logs: BTreeMap<u64, Vec<RpcLog>>,
    new_payloads: Vec<B256>,
    fcus: Vec<(ForkchoiceState, Option<PayloadAttributes>)>,
    next_envelope: Option<ExecutionPayloadEnvelopeV4>,
    syncing_polls: usize,
    fcu_syncing: usize,
    fcu_valid_without_hash: bool,
    new_payload_syncing_once: bool,
    invalid: BTreeMap<B256, B256>,
    down: bool,
  }

  #[derive(Clone)]
  struct MockEngine(Arc<Mutex<MockState>>);

  impl MockEngine {
    fn new(chain_id: u64, genesis: EvmHeader) -> Self {
      let hash = genesis.block_hash();
      let mut blocks = BTreeMap::new();
      let mut by_hash = BTreeMap::new();
      blocks.insert(0, genesis.clone());
      by_hash.insert(hash, genesis);
      Self(Arc::new(Mutex::new(MockState {
        chain_id,
        blocks,
        by_hash,
        head: hash,
        logs: BTreeMap::new(),
        new_payloads: Vec::new(),
        fcus: Vec::new(),
        next_envelope: None,
        syncing_polls: 0,
        fcu_syncing: 0,
        fcu_valid_without_hash: false,
        new_payload_syncing_once: false,
        invalid: BTreeMap::new(),
        down: false,
      })))
    }
  }

  impl ExecutionEngine for MockEngine {
    fn chain_id(&self) -> Result<u64, EngineError> {
      Ok(self.0.lock().expect("lock").chain_id)
    }

    fn block_by_number(&self, block: BlockNumberOrTag) -> Result<Option<EvmHeader>, EngineError> {
      let s = self.0.lock().expect("lock");
      Ok(match block {
        BlockNumberOrTag::Number(n) => s.blocks.get(&n).cloned(),
        BlockNumberOrTag::Latest | BlockNumberOrTag::Safe | BlockNumberOrTag::Finalized => {
          s.by_hash.get(&s.head).cloned()
        },
      })
    }

    fn syncing(&self) -> Result<bool, EngineError> {
      let mut s = self.0.lock().expect("lock");
      if s.syncing_polls > 0 {
        s.syncing_polls -= 1;
        Ok(true)
      } else {
        Ok(false)
      }
    }

    fn logs(&self, block_number: u64) -> Result<Vec<RpcLog>, EngineError> {
      Ok(
        self
          .0
          .lock()
          .expect("lock")
          .logs
          .get(&block_number)
          .cloned()
          .unwrap_or_default(),
      )
    }

    fn forkchoice_updated_v3(
      &self,
      state: ForkchoiceState,
      attributes: Option<PayloadAttributes>,
    ) -> Result<ForkchoiceUpdated, EngineError> {
      let mut s = self.0.lock().expect("lock");
      if s.down {
        return Err(EngineError::Transport("connection refused".to_owned()));
      }
      s.fcus.push((state, attributes.clone()));
      if s.fcu_syncing > 0 {
        s.fcu_syncing -= 1;
        s.head = state.head_block_hash;
        return Ok(ForkchoiceUpdated {
          payload_status: PayloadStatus::new(PayloadStatusEnum::Syncing, None),
          payload_id: None,
        });
      }
      s.head = state.head_block_hash;
      let payload_id = attributes.map(|_| PayloadId::new([1, 2, 3, 4, 5, 6, 7, 8]));
      let latest_valid = (!s.fcu_valid_without_hash).then_some(state.head_block_hash);
      Ok(ForkchoiceUpdated {
        payload_status: PayloadStatus::new(PayloadStatusEnum::Valid, latest_valid),
        payload_id,
      })
    }

    fn new_payload_v4(
      &self,
      payload: ExecutionPayloadV3,
      _versioned_hashes: Vec<B256>,
      parent_beacon_block_root: B256,
      execution_requests: Vec<Bytes>,
    ) -> Result<PayloadStatus, EngineError> {
      let mut s = self.0.lock().expect("lock");
      if s.down {
        return Err(EngineError::Transport("connection refused".to_owned()));
      }
      if let Some(valid) = s.invalid.get(&payload.payload_inner.payload_inner.block_hash) {
        return Ok(PayloadStatus::new(
          PayloadStatusEnum::Invalid {
            validation_error: "bad block".to_owned(),
          },
          Some(*valid),
        ));
      }
      if s.new_payload_syncing_once {
        s.new_payload_syncing_once = false;
        return Ok(PayloadStatus::new(PayloadStatusEnum::Syncing, None));
      }
      let env = ExecutionPayloadEnvelopeV4 {
        envelope_inner: ExecutionPayloadEnvelopeV3 {
          execution_payload: payload.clone(),
          block_value: alloy_primitives::U256::ZERO,
          blobs_bundle: BlobsBundleV1::default(),
          should_override_builder: false,
        },
        execution_requests: execution_requests.into(),
      };
      let rebuilt = EvmPayload::from_get_payload_v4(parent_beacon_block_root, &env)
        .map_err(|e| EngineError::Decode(e.to_string()))?;
      let hash = rebuilt.block_hash();
      s.blocks.insert(rebuilt.header.number, rebuilt.header.clone());
      s.by_hash.insert(hash, rebuilt.header);
      s.new_payloads.push(hash);
      Ok(PayloadStatus::new(PayloadStatusEnum::Valid, Some(hash)))
    }

    fn get_payload_v4(&self, _id: PayloadId) -> Result<ExecutionPayloadEnvelopeV4, EngineError> {
      self
        .0
        .lock()
        .expect("lock")
        .next_envelope
        .clone()
        .ok_or_else(|| EngineError::Rpc {
          code: EngineError::UNKNOWN_PAYLOAD,
          message: "unknown payload".to_owned(),
        })
    }
  }

  fn chain20_genesis() -> (ChainwebVersion, BlockHeader, EvmHeader) {
    let version = ChainwebVersion::evm_development();
    let chain = ChainId(20);
    let cw_genesis =
      genesis_header(&version, chain, genesis_payload_hash(&version, chain).expect("pin")).expect("cw genesis");
    let eth = read_json("evm-development/eth.json");
    let evm_genesis: EvmHeader = serde_json::from_value(eth["chains"]["20"]["blocks"][0].clone()).expect("evm genesis");
    (version, cw_genesis, evm_genesis)
  }

  fn make_child_payload(
    parent_evm: &EvmHeader,
    cw_parent: &BlockHeader,
    miner: Address,
    reward: u64,
    ts_override: Option<u64>,
    beacon_override: Option<B256>,
    withdrawals_override: Option<Vec<Withdrawal>>,
  ) -> EvmPayload {
    let height = cw_parent.height() + 1;
    let withdrawals = withdrawals_override.unwrap_or_else(|| vec![reward_withdrawal(height, miner, reward)]);
    let ts = ts_override.unwrap_or_else(|| evm_timestamp(parent_evm.timestamp, cw_parent.creation_time()));
    let beacon = beacon_override.unwrap_or_else(|| beacon_block_root(cw_parent.hash()));
    let header = EvmHeader {
      parent_hash: parent_evm.block_hash(),
      ommers_hash: parent_evm.ommers_hash,
      beneficiary: miner,
      state_root: parent_evm.state_root,
      transactions_root: pactbox_chainweb_evm::EMPTY_ROOT_HASH,
      receipts_root: pactbox_chainweb_evm::EMPTY_ROOT_HASH,
      logs_bloom: parent_evm.logs_bloom,
      difficulty: parent_evm.difficulty,
      number: height,
      gas_limit: parent_evm.gas_limit,
      gas_used: 0,
      timestamp: ts,
      extra_data: Bytes::new(),
      mix_hash: B256::ZERO,
      nonce: parent_evm.nonce,
      base_fee_per_gas: parent_evm.base_fee_per_gas,
      withdrawals_root: pactbox_chainweb_evm::withdrawals_root(&withdrawals),
      blob_gas_used: 0,
      excess_blob_gas: 0,
      parent_beacon_block_root: beacon,
      requests_hash: pactbox_chainweb_evm::requests_hash(&[]),
    };
    EvmPayload {
      header,
      data: Some(pactbox_chainweb_evm::ExecutionPayloadData {
        transactions: Vec::new(),
        withdrawals,
        expected_blob_versioned_hashes: Vec::new(),
        execution_requests: Vec::new(),
      }),
    }
  }

  #[test]
  fn startup_checks_chain_id_and_genesis_hash() {
    let (version, cw_genesis, mut evm_genesis) = chain20_genesis();
    let engine = MockEngine::new(9999, evm_genesis.clone());
    let err = EvmProvider::new(
      version.clone(),
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig::default(),
      engine,
      MemStore::default(),
    )
    .err()
    .expect("must fail");
    assert!(matches!(
      err,
      EvmError::ChainIdMismatch {
        expected: 1789,
        actual: 9999
      }
    ));

    evm_genesis.timestamp += 1;
    let engine = MockEngine::new(1789, evm_genesis);
    let err = EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig::default(),
      engine,
      MemStore::default(),
    )
    .err()
    .expect("must fail");
    assert!(matches!(err, EvmError::InvalidGenesisHeader { .. }));
  }

  #[test]
  fn provider_sync_and_syncing_retries() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let reward = miner_reward(1, version.graph.order()).0;
    let fast_config = EvmProviderConfig {
      miner_address: Some(miner),
      validation: ValidationPolicy::Strict,
      fcu_sync_budget: Duration::from_secs(2),
      fcu_sync_poll: Duration::from_millis(5),
      new_payload_budget: Duration::from_secs(2),
      new_payload_poll: Duration::from_millis(5),
    };

    let engine = MockEngine::new(1789, evm_genesis.clone());
    {
      let mut s = engine.0.lock().expect("lock");
      s.new_payload_syncing_once = true;
      s.fcu_syncing = 1;
      s.syncing_polls = 1;
    }
    let mut provider = EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      fast_config,
      engine.clone(),
      MemStore::default(),
    )
    .expect("start");

    let good = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    let cw_child_hash = BlockHash([0x11; 32]);
    let fork = ForkInfo {
      trace: vec![EvaluationCtx {
        parent_creation_time: cw_genesis.creation_time(),
        parent_hash: cw_genesis.hash(),
        parent_height: 0,
        parent_fork_number: cw_genesis.fork_number(),
        miner_reward: reward,
        payload: ConsensusPayload {
          hash: good.payload_hash(),
          data: Some(good.encode_rlp()),
        },
      }],
      base_payload: cw_genesis.payload_hash(),
      target: ConsensusState {
        latest: SyncState {
          height: 1,
          hash: cw_child_hash,
          payload_hash: good.payload_hash(),
        },
        safe: SyncState::of(&cw_genesis),
        finalized: SyncState::of(&cw_genesis),
      },
      new_block: Some(NewBlockCtx {
        miner_reward: reward,
        parent_creation_time: cw_genesis.creation_time() + 30_000_000,
        parent_fork_number: cw_genesis.fork_number(),
      }),
    };
    let reached = provider.sync_to(&fork).expect("sync_to good");
    assert_eq!(reached.latest.height, 1);
    assert_eq!(engine.0.lock().expect("lock").new_payloads, vec![good.block_hash()]);
  }

  #[test]
  fn d4_validation_strict_and_compat() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let reward = miner_reward(1, version.graph.order()).0;
    let strict = EvmProvider::new(
      version.clone(),
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig::default(),
      MockEngine::new(1789, evm_genesis.clone()),
      MemStore::default(),
    )
    .expect("strict");

    let good = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    let ctx_for = |p: &EvmPayload| EvaluationCtx {
      parent_creation_time: cw_genesis.creation_time(),
      parent_hash: cw_genesis.hash(),
      parent_height: 0,
      parent_fork_number: cw_genesis.fork_number(),
      miner_reward: reward,
      payload: ConsensusPayload {
        hash: p.payload_hash(),
        data: Some(p.encode_rlp()),
      },
    };

    let bad_beacon = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, Some(B256::ZERO), None);
    assert!(matches!(
      strict.validate_against_context(&bad_beacon, &evm_genesis, &ctx_for(&bad_beacon)),
      Err(EvmError::ParentBeaconBlockRootMismatch { .. })
    ));

    let bad_ts = make_child_payload(
      &evm_genesis,
      &cw_genesis,
      miner,
      reward,
      Some(evm_genesis.timestamp + 99),
      None,
      None,
    );
    assert!(matches!(
      strict.validate_against_context(&bad_ts, &evm_genesis, &ctx_for(&bad_ts)),
      Err(EvmError::TimestampMismatch { .. })
    ));

    let bad_reward = make_child_payload(&evm_genesis, &cw_genesis, miner, reward + 1, None, None, None);
    assert!(matches!(
      strict.validate_against_context(&bad_reward, &evm_genesis, &ctx_for(&bad_reward)),
      Err(EvmError::InvalidRewardWithdrawal(_))
    ));

    let wrong_index = make_child_payload(
      &evm_genesis,
      &cw_genesis,
      miner,
      reward,
      None,
      None,
      Some(vec![Withdrawal {
        index: 99,
        validator_index: 0,
        address: miner,
        amount: reward,
      }]),
    );
    assert!(matches!(
      strict.validate_against_context(&wrong_index, &evm_genesis, &ctx_for(&wrong_index)),
      Err(EvmError::InvalidRewardWithdrawal(_))
    ));

    let compat = EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig {
        validation: ValidationPolicy::UpstreamCompat,
        ..EvmProviderConfig::default()
      },
      MockEngine::new(1789, evm_genesis.clone()),
      MemStore::default(),
    )
    .expect("compat start");
    compat
      .validate_against_context(&bad_beacon, &evm_genesis, &ctx_for(&bad_beacon))
      .expect("compat allows beacon mismatch");
    compat
      .validate_against_context(&bad_ts, &evm_genesis, &ctx_for(&bad_ts))
      .expect("compat allows ts mismatch");
    compat
      .validate_against_context(&bad_reward, &evm_genesis, &ctx_for(&bad_reward))
      .expect("compat allows reward mismatch");

    let mut wrong_hash_ctx = ctx_for(&good);
    wrong_hash_ctx.payload.hash = PayloadHash([0xff; 32]);
    assert!(matches!(
      compat.validate_against_context(&good, &evm_genesis, &wrong_hash_ctx),
      Err(EvmError::PayloadHashMismatch { .. })
    ));
  }

  fn spv_event_provider() -> EvmProvider<MockEngine, MemStore> {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let engine = MockEngine::new(1789, evm_genesis);
    let contract = address!("1122334455667788990011223344556677889900");
    let mut t1 = [0u8; 32];
    t1[28..].copy_from_slice(&21u32.to_be_bytes());
    let mut t2 = [0u8; 32];
    t2[12..].copy_from_slice(address!("aabbccddeeff00112233445566778899aabbccdd").as_slice());
    let mut t3 = [0u8; 32];
    t3[24..].copy_from_slice(&42u64.to_be_bytes());
    engine.0.lock().expect("lock").logs.insert(
      1,
      vec![
        RpcLog {
          address: contract,
          topics: vec![
            CROSSCHAIN_INITIALIZED_TOPIC,
            B256::from(t1),
            B256::from(t2),
            B256::from(t3),
          ],
          data: Bytes::from_static(&[0xde, 0xad, 0xbe, 0xef]),
          transaction_index: Some(0),
        },
        RpcLog {
          address: contract,
          topics: vec![B256::ZERO, B256::ZERO, B256::ZERO, B256::ZERO],
          data: Bytes::new(),
          transaction_index: Some(0),
        },
      ],
    );
    EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig::default(),
      engine,
      MemStore::default(),
    )
    .expect("start")
  }

  #[test]
  fn spv_event_proof_format_and_errors_match_reference() {
    let provider = spv_event_provider();

    let proof = provider
      .event_proof(
        ChainId(21),
        XEventId {
          height: 1,
          transaction_index: 0,
          event_index: 0,
        },
      )
      .expect("proof");
    assert_eq!(
      proof,
      concat!(
        r#"{"chain":21,"object":"U05BS0VPSUw","subject":{"#,
        r#""data":"0xdeadbeef","#,
        r#""operationName":42,"#,
        r#""origin":{"chainId":20,"contract":"0x0000000000000000000000001122334455667788990011223344556677889900","eventIdx":0,"height":1,"transactionIdx":0},"#,
        r#""targetChainId":21,"#,
        r#""targetContract":"0x000000000000000000000000aabbccddeeff00112233445566778899aabbccdd""#,
        r#"},"algorithm":"SHA512t_256"}"#,
      )
    );

    let service = read_json("evm-development/service.json");
    let recorded_bad_tx = service["service"]
      .as_array()
      .expect("service")
      .iter()
      .find(|e| e["name"] == "spv event bad transaction")
      .expect("bad tx entry");
    let err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 1,
          transaction_index: 7,
          event_index: 0,
        },
      )
      .expect_err("missing tx");
    assert_eq!(err.http_status(), 404);
    assert_eq!(err.to_string(), recorded_bad_tx["response"].as_str().expect("text"));

    let err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 1,
          transaction_index: 0,
          event_index: 1,
        },
      )
      .expect_err("unsupported");
    assert_eq!(err.http_status(), 422);
    assert!(matches!(err, SpvEventError::UnsupportedEventType(_)));

    let err = provider
      .event_proof(
        ChainId(0),
        XEventId {
          height: 1,
          transaction_index: 0,
          event_index: 9,
        },
      )
      .expect_err("bad event idx");
    assert_eq!(err.http_status(), 404);
    assert!(matches!(err, SpvEventError::InvalidEventIndex(_)));
  }

  fn fast_config(validation: ValidationPolicy) -> EvmProviderConfig {
    EvmProviderConfig {
      miner_address: Some(address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba")),
      validation,
      fcu_sync_budget: Duration::from_secs(2),
      fcu_sync_poll: Duration::from_millis(5),
      new_payload_budget: Duration::from_secs(2),
      new_payload_poll: Duration::from_millis(5),
    }
  }

  /// The fork bringing chain 20 from genesis to a block carrying `payload`.
  fn one_block_fork(cw_genesis: &BlockHeader, payload: &EvmPayload, reward: u64, new_block: bool) -> ForkInfo {
    ForkInfo {
      trace: vec![EvaluationCtx {
        parent_creation_time: cw_genesis.creation_time(),
        parent_hash: cw_genesis.hash(),
        parent_height: 0,
        parent_fork_number: cw_genesis.fork_number(),
        miner_reward: reward,
        payload: ConsensusPayload {
          hash: payload.payload_hash(),
          data: Some(payload.encode_rlp()),
        },
      }],
      base_payload: cw_genesis.payload_hash(),
      target: ConsensusState {
        latest: SyncState {
          height: 1,
          hash: BlockHash([0x11; 32]),
          payload_hash: payload.payload_hash(),
        },
        safe: SyncState::of(cw_genesis),
        finalized: SyncState::of(cw_genesis),
      },
      new_block: new_block.then(|| NewBlockCtx {
        miner_reward: reward,
        parent_creation_time: cw_genesis.creation_time() + 30_000_000,
        parent_fork_number: cw_genesis.fork_number(),
      }),
    }
  }

  /// An engine that answers `SYNCING` again after it caught up is asked
  /// again, within the budget, and `eth_syncing` is polled at once rather
  /// than after a sleep; a `VALID` with no latest valid hash is not taken.
  #[test]
  fn forkchoice_syncing_after_the_retry_is_waited_out() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let reward = miner_reward(1, version.graph.order()).0;
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let engine = MockEngine::new(1789, evm_genesis.clone());
    engine.0.lock().expect("lock").fcu_syncing = 3;
    let mut provider = EvmProvider::new(
      version.clone(),
      ChainId(20),
      1789,
      &cw_genesis,
      EvmProviderConfig {
        fcu_sync_poll: Duration::from_secs(60),
        ..fast_config(ValidationPolicy::Strict)
      },
      engine.clone(),
      MemStore::default(),
    )
    .expect("start");
    let good = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    let fork = one_block_fork(&cw_genesis, &good, reward, true);
    let reached = provider
      .sync_to(&fork)
      .expect("the update goes through after three SYNCING answers");
    assert_eq!(reached, fork.target);
    assert_eq!(engine.0.lock().expect("lock").fcus.len(), 4);

    let engine = MockEngine::new(1789, evm_genesis.clone());
    engine.0.lock().expect("lock").fcu_valid_without_hash = true;
    let mut provider = EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      fast_config(ValidationPolicy::Strict),
      engine,
      MemStore::default(),
    )
    .expect("start");
    let err = provider.sync_to(&fork).expect_err("VALID needs a latest valid hash");
    assert_eq!(err.fault, Fault::Provider);
    assert!(matches!(err.error, EvmError::UnexpectedEngineStatus(_)));
  }

  /// A header-only payload's reward is checked through its withdrawals
  /// root under Strict, and only logged under compat.
  #[test]
  fn strict_checks_the_reward_of_a_header_only_payload() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let reward = miner_reward(1, version.graph.order()).0;
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let provider = |validation| {
      EvmProvider::new(
        version.clone(),
        ChainId(20),
        1789,
        &cw_genesis,
        fast_config(validation),
        MockEngine::new(1789, evm_genesis.clone()),
        MemStore::default(),
      )
      .expect("start")
    };
    let (strict, compat) = (
      provider(ValidationPolicy::Strict),
      provider(ValidationPolicy::UpstreamCompat),
    );
    let header_only = |reward| {
      EvmPayload::header_only(make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None).header)
    };
    let ctx = |p: &EvmPayload| EvaluationCtx {
      parent_creation_time: cw_genesis.creation_time(),
      parent_hash: cw_genesis.hash(),
      parent_height: 0,
      parent_fork_number: cw_genesis.fork_number(),
      miner_reward: reward,
      payload: ConsensusPayload {
        hash: p.payload_hash(),
        data: None,
      },
    };
    let paid = header_only(reward);
    strict
      .validate_against_context(&paid, &evm_genesis, &ctx(&paid))
      .expect("the reward the block pays");
    let overpaid = header_only(reward + 1);
    assert!(matches!(
      strict.validate_against_context(&overpaid, &evm_genesis, &ctx(&overpaid)),
      Err(EvmError::InvalidRewardWithdrawal(_))
    ));
    compat
      .validate_against_context(&overpaid, &evm_genesis, &ctx(&overpaid))
      .expect("compat only logs the reward");
  }

  /// Upstream checks neither the EVM block number nor its parent hash, so
  /// compat accepts a block Strict refuses for either.
  #[test]
  fn compat_accepts_the_block_number_and_parent_upstream_does_not_check() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let reward = miner_reward(1, version.graph.order()).0;
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let provider = |validation| {
      EvmProvider::new(
        version.clone(),
        ChainId(20),
        1789,
        &cw_genesis,
        fast_config(validation),
        MockEngine::new(1789, evm_genesis.clone()),
        MemStore::default(),
      )
      .expect("start")
    };
    let (strict, compat) = (
      provider(ValidationPolicy::Strict),
      provider(ValidationPolicy::UpstreamCompat),
    );
    let mut orphan = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    orphan.header.parent_hash = B256::repeat_byte(0x77);
    let mut renumbered = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    renumbered.header.number = 5;
    for (payload, strict_refuses) in [(&orphan, "parent"), (&renumbered, "number")] {
      let ctx = EvaluationCtx {
        parent_creation_time: cw_genesis.creation_time(),
        parent_hash: cw_genesis.hash(),
        parent_height: 0,
        parent_fork_number: cw_genesis.fork_number(),
        miner_reward: reward,
        payload: ConsensusPayload {
          hash: payload.payload_hash(),
          data: Some(payload.encode_rlp()),
        },
      };
      let refused = strict.validate_against_context(payload, &evm_genesis, &ctx);
      match strict_refuses {
        "parent" => assert!(matches!(refused, Err(EvmError::ParentHashMismatch { .. }))),
        _ => assert!(matches!(refused, Err(EvmError::BlockNumberMismatch { .. }))),
      }
      compat
        .validate_against_context(payload, &evm_genesis, &ctx)
        .expect("compat accepts what upstream accepts");
    }
  }

  /// A body that is not the one the header commits to (altered
  /// transactions, a blob hash no transaction carries) proves nothing
  /// against the block; an engine naming the valid parent of an invalid
  /// payload does, and an engine that does not answer proves nothing.
  #[test]
  fn a_failed_sync_says_what_it_proves_about_the_block() {
    let (version, cw_genesis, evm_genesis) = chain20_genesis();
    let reward = miner_reward(1, version.graph.order()).0;
    let miner = address!("d42d71cdc2a0a78fe7fbe7236c19925f62c442ba");
    let good = make_child_payload(&evm_genesis, &cw_genesis, miner, reward, None, None, None);
    good.verify_body().expect("the body the header commits to");
    let mut altered = good.clone();
    if let Some(d) = altered.data.as_mut() {
      d.transactions.push(Bytes::from_static(&[0x02, 0xc0]));
    }
    let mut blob = good.clone();
    if let Some(d) = blob.data.as_mut() {
      d.expected_blob_versioned_hashes.push(B256::repeat_byte(0x01));
    }
    for poisoned in [&altered, &blob] {
      assert!(matches!(poisoned.verify_body(), Err(PayloadError::BodyMismatch(_))));
      let engine = MockEngine::new(1789, evm_genesis.clone());
      let mut provider = EvmProvider::new(
        version.clone(),
        ChainId(20),
        1789,
        &cw_genesis,
        fast_config(ValidationPolicy::Strict),
        engine.clone(),
        MemStore::default(),
      )
      .expect("start");
      let err = provider
        .sync_to(&one_block_fork(&cw_genesis, poisoned, reward, false))
        .expect_err("a body the header does not commit to");
      assert_eq!(err.fault, Fault::Unavailable { height: 1 });
      assert_eq!(engine.0.lock().expect("lock").new_payloads, Vec::<B256>::new());
    }

    let engine = MockEngine::new(1789, evm_genesis.clone());
    engine
      .0
      .lock()
      .expect("lock")
      .invalid
      .insert(good.block_hash(), evm_genesis.block_hash());
    let mut provider = EvmProvider::new(
      version.clone(),
      ChainId(20),
      1789,
      &cw_genesis,
      fast_config(ValidationPolicy::Strict),
      engine,
      MemStore::default(),
    )
    .expect("start");
    let fork = one_block_fork(&cw_genesis, &good, reward, false);
    let err = provider.sync_to(&fork).expect_err("the engine finds it invalid");
    assert_eq!(err.fault, Fault::Invalid { height: 1 });

    let engine = MockEngine::new(1789, evm_genesis.clone());
    let mut provider = EvmProvider::new(
      version,
      ChainId(20),
      1789,
      &cw_genesis,
      fast_config(ValidationPolicy::Strict),
      engine.clone(),
      MemStore::default(),
    )
    .expect("start");
    engine.0.lock().expect("lock").down = true;
    let err = provider.sync_to(&fork).expect_err("the engine is down");
    assert_eq!(err.fault, Fault::Provider);
    assert_eq!(provider.state().latest, SyncState::of(&cw_genesis));
    engine.0.lock().expect("lock").down = false;
    assert_eq!(provider.sync_to(&fork).expect("the engine is back"), fork.target);
  }
}

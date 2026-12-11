//! Simulated in-memory Kadena EVM chain executing Prague blocks via `evm2`'s
//! `EthBlockExecutor`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use alloy_consensus::{
  EthereumTxEnvelope, ReceiptEnvelope, SignableTransaction, Transaction as _, TxEip4844, TxLegacy, TxReceipt as _,
  transaction::{Recovered, SignerRecoverable, TxHashRef},
};
use alloy_eips::{
  eip1559::{BaseFeeParams, calc_next_block_base_fee},
  eip2718::{Decodable2718, Encodable2718},
  eip4895::Withdrawal,
};
use alloy_genesis::ChainConfig;
use alloy_primitives::{Address, B64, B256, Bloom, Bytes, Signature, TxKind, U256, keccak256};
use alloy_trie::root::ordered_trie_root_with_encoder;
use evm2::{
  BaseEvmTypes, Evm, EvmFeatures, ExecutionConfig, SpecId, Version,
  block::{
    BlockExecutor as _,
    ethereum::{EthBlockExecutionCtx, EthBlockExecutor, EthBlockRules, EthReceiptBuilder},
  },
  env::BlockEnvExt,
  ethereum::ethereum_tx_registry,
  evm::DbRef,
};
use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};

use super::state::SimState;
use crate::{
  EMPTY_OMMERS_HASH, EMPTY_ROOT_HASH, EvmHeader, EvmPayload, ExecutionPayloadData, SpvEventError, XEventId,
  beacon_block_root, chain_spec, evm_timestamp, format_fake_event_proof, kadena_precompiles, parse_crosschain_log,
  requests_hash, reward_withdrawal, transactions_root, withdrawals_root,
};

/// Result of a simulated `eth_call`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallOutcome {
  pub success: bool,
  pub gas_used: u64,
  pub output: Bytes,
  pub reason: Option<String>,
}

/// An executed transaction and its receipt stored inside a [`SimBlock`].
#[derive(Clone, Debug)]
pub struct SimTxRecord {
  pub hash: B256,
  pub raw: Bytes,
  pub envelope: EthereumTxEnvelope<TxEip4844>,
  pub sender: Address,
  pub block_number: u64,
  pub block_hash: B256,
  pub tx_index: usize,
  pub receipt: ReceiptEnvelope,
  pub gas_used: u64,
  pub effective_gas_price: u128,
  pub contract_address: Option<Address>,
}

/// A sealed EVM block with its Chainweb payload and transaction receipts.
#[derive(Clone, Debug)]
pub struct SimBlock {
  pub header: EvmHeader,
  pub payload: EvmPayload,
  pub block_hash: B256,
  pub payload_hash: PayloadHash,
  pub rlp: Vec<u8>,
  pub txs: Vec<SimTxRecord>,
}

#[derive(Clone, Debug)]
struct QueuedTx {
  raw: Bytes,
  recovered: Recovered<EthereumTxEnvelope<TxEip4844>>,
}

/// Pure-Rust, cloneable in-memory simulated Kadena EVM chain.
#[derive(Clone, Debug)]
pub struct SimEvmChain {
  version: ChainwebVersion,
  chain: ChainId,
  eth_chain_id: u64,
  /// The chain spec's fork schedule, which picks each block's rules.
  config: ChainConfig,
  miner_address: Address,
  state: SimState,
  blocks: Vec<SimBlock>,
  blocks_by_hash: BTreeMap<B256, usize>,
  payloads_by_hash: BTreeMap<PayloadHash, usize>,
  txs_by_hash: BTreeMap<B256, (usize, usize)>,
  mempool: Vec<QueuedTx>,
}

impl SimEvmChain {
  /// Initializes a simulated EVM chain from its `evm-genesis` specification.
  ///
  /// # Errors
  ///
  /// Returns an error if `chain` is not an EVM chain on `version` or has no
  /// chain spec.
  pub fn new(version: ChainwebVersion, chain: ChainId, miner_address: Address) -> Result<Self, String> {
    let Some(ProviderKind::Evm { chain_id: eth_chain_id }) = version.provider(chain) else {
      return Err(format!("chain {chain} is not an EVM chain on {}", version.name));
    };
    let spec =
      chain_spec(&version, chain).ok_or_else(|| format!("no EVM genesis spec for {} chain {chain}", version.name))?;
    let mut state = SimState::from_genesis(&spec);
    let genesis_header = EvmHeader {
      parent_hash: B256::ZERO,
      ommers_hash: EMPTY_OMMERS_HASH,
      beneficiary: Address::ZERO,
      state_root: state.state_root(),
      transactions_root: EMPTY_ROOT_HASH,
      receipts_root: EMPTY_ROOT_HASH,
      logs_bloom: Bloom::ZERO,
      difficulty: U256::ZERO,
      number: 0,
      gas_limit: spec.gas_limit,
      gas_used: 0,
      timestamp: spec.timestamp,
      extra_data: spec.extra_data,
      mix_hash: spec.mix_hash,
      nonce: B64::from(spec.nonce.to_be_bytes()),
      base_fee_per_gas: u64::try_from(spec.base_fee_per_gas.unwrap_or(1_000_000_000)).unwrap_or(1_000_000_000),
      withdrawals_root: EMPTY_ROOT_HASH,
      blob_gas_used: 0,
      excess_blob_gas: 0,
      parent_beacon_block_root: B256::ZERO,
      requests_hash: requests_hash(&[]),
    };
    let block_hash = genesis_header.block_hash();
    state.set_block_hash(0, block_hash);
    let payload = EvmPayload::header_only(genesis_header.clone());
    let payload_hash = payload.payload_hash();
    let rlp = payload.encode_rlp();
    let genesis_block = SimBlock {
      header: genesis_header,
      payload,
      block_hash,
      payload_hash,
      rlp,
      txs: Vec::new(),
    };
    let mut blocks_by_hash = BTreeMap::new();
    blocks_by_hash.insert(block_hash, 0);
    let mut payloads_by_hash = BTreeMap::new();
    payloads_by_hash.insert(payload_hash, 0);
    Ok(Self {
      config: spec.config.clone(),
      version,
      chain,
      eth_chain_id,
      miner_address,
      state,
      blocks: vec![genesis_block],
      blocks_by_hash,
      payloads_by_hash,
      txs_by_hash: BTreeMap::new(),
      mempool: Vec::new(),
    })
  }

  #[must_use]
  pub const fn chain(&self) -> ChainId {
    self.chain
  }

  #[must_use]
  pub const fn eth_chain_id(&self) -> u64 {
    self.eth_chain_id
  }

  #[must_use]
  pub const fn miner_address(&self) -> Address {
    self.miner_address
  }

  pub const fn set_miner_address(&mut self, miner_address: Address) {
    self.miner_address = miner_address;
  }

  #[must_use]
  pub fn state(&self) -> &SimState {
    &self.state
  }

  #[must_use]
  pub fn head(&self) -> &SimBlock {
    &self.blocks[self.blocks.len() - 1]
  }

  #[must_use]
  pub fn blocks(&self) -> &[SimBlock] {
    &self.blocks
  }

  #[must_use]
  pub fn block(&self, number: u64) -> Option<&SimBlock> {
    self.blocks.get(usize::try_from(number).ok()?)
  }

  #[must_use]
  pub fn block_by_hash(&self, hash: &B256) -> Option<&SimBlock> {
    self.blocks_by_hash.get(hash).and_then(|&i| self.blocks.get(i))
  }

  #[must_use]
  pub fn block_by_payload_hash(&self, hash: &PayloadHash) -> Option<&SimBlock> {
    self.payloads_by_hash.get(hash).and_then(|&i| self.blocks.get(i))
  }

  #[must_use]
  pub fn transaction_by_hash(&self, hash: &B256) -> Option<&SimTxRecord> {
    let &(bi, ti) = self.txs_by_hash.get(hash)?;
    self.blocks.get(bi)?.txs.get(ti)
  }

  #[must_use]
  pub fn pending_count(&self) -> usize {
    self.mempool.len()
  }

  /// Next expected nonce for `address` including queued mempool transactions.
  #[must_use]
  pub fn pending_nonce(&self, address: &Address) -> u64 {
    let mut nonce = self.state.account(address).map_or(0, |a| a.nonce);
    let mut advanced = true;
    while advanced {
      advanced = false;
      for q in &self.mempool {
        if q.recovered.signer() == *address && q.recovered.nonce() == nonce {
          nonce = nonce.saturating_add(1);
          advanced = true;
        }
      }
    }
    nonce
  }

  /// Next block's EIP-1559 base fee per gas.
  #[must_use]
  pub fn next_base_fee(&self) -> u64 {
    let parent = &self.head().header;
    calc_next_block_base_fee(
      parent.gas_used,
      parent.gas_limit,
      parent.base_fee_per_gas,
      BaseFeeParams::ethereum(),
    )
  }

  /// Decodes, verifies signature and chain id, and queues a signed EIP-2718
  /// transaction for inclusion in the next sealed block.
  ///
  /// # Errors
  ///
  /// Malformed RLP/EIP-2718 bytes, blob transaction, invalid signature, wrong
  /// chain id, nonce too low, or gas limit above block limit.
  pub fn send_raw_transaction(&mut self, raw: &[u8]) -> Result<B256, String> {
    let mut slice = raw;
    let envelope = EthereumTxEnvelope::<TxEip4844>::decode_2718(&mut slice)
      .map_err(|e| format!("failed to decode raw transaction: {e}"))?;
    if !slice.is_empty() {
      return Err("trailing bytes after raw transaction".to_owned());
    }
    if envelope.is_eip4844() {
      return Err("blob transactions are not supported on Kadena EVM".to_owned());
    }
    if let Some(cid) = envelope.chain_id()
      && cid != self.eth_chain_id
    {
      return Err(format!("invalid chain id: got {cid}, expected {}", self.eth_chain_id));
    }
    let signer = envelope
      .recover_signer()
      .map_err(|e| format!("invalid transaction signature: {e}"))?;
    let state_nonce = self.state.account(&signer).map_or(0, |a| a.nonce);
    if envelope.nonce() < state_nonce {
      return Err(format!(
        "nonce too low: got {}, state nonce {state_nonce}",
        envelope.nonce()
      ));
    }
    let max_gas = self.head().header.gas_limit;
    if envelope.gas_limit() > max_gas {
      return Err(format!(
        "gas limit {} exceeds block gas limit {max_gas}",
        envelope.gas_limit()
      ));
    }
    let hash = *envelope.tx_hash();
    let recovered = Recovered::new_unchecked(envelope, signer);
    if !self.mempool.iter().any(|q| *q.recovered.tx_hash() == hash) {
      self.mempool.push(QueuedTx {
        raw: Bytes::copy_from_slice(raw),
        recovered,
      });
    }
    Ok(hash)
  }

  /// Seals the next EVM block on top of `self.head()`, draining executable
  /// transactions from the mempool and crediting `miner_reward_gstu` via the
  /// Chainweb EIP-4895 withdrawal.
  ///
  /// # Errors
  ///
  /// Block execution failure.
  pub fn seal_block(
    &mut self,
    parent_cw_hash: BlockHash,
    parent_cw_creation_time: i64,
    miner_reward_gstu: u64,
  ) -> Result<&SimBlock, String> {
    let parent = self.head().header.clone();
    let number = parent.number + 1;
    let timestamp = evm_timestamp(parent.timestamp, parent_cw_creation_time);
    let beacon_root = beacon_block_root(parent_cw_hash);
    let withdrawals = vec![reward_withdrawal(number, self.miner_address, miner_reward_gstu)];
    let base_fee = self.next_base_fee();
    let queued = std::mem::take(&mut self.mempool);
    let (block, retained) = self.execute_block(
      &parent,
      self.miner_address,
      timestamp,
      base_fee,
      beacon_root,
      withdrawals,
      queued,
      true,
    )?;
    self.mempool = retained;
    self.commit_block(block);
    Ok(self.head())
  }

  /// Replays an existing [`EvmPayload`] (e.g., produced by `kadena-reth` or
  /// embedded `reth`) through the simulator's `evm2` executor and verifies that
  /// every derived field (`state_root`, `receipts_root`, `logs_bloom`,
  /// `gas_used`, `withdrawals_root`, `requests_hash`, `block_hash`,
  /// `payload_hash`) matches `payload` byte for byte.
  ///
  /// # Errors
  ///
  /// Missing payload body, invalid transaction encoding/signature, execution
  /// failure, or any field mismatch against `payload`.
  pub fn replay_payload(&mut self, payload: &EvmPayload) -> Result<&SimBlock, String> {
    let parent = self.head().header.clone();
    let data = payload
      .data
      .as_ref()
      .ok_or_else(|| "cannot replay header-only EVM payload".to_owned())?;
    let mut txs = Vec::with_capacity(data.transactions.len());
    for (idx, raw) in data.transactions.iter().enumerate() {
      let mut slice = raw.as_ref();
      let env =
        EthereumTxEnvelope::<TxEip4844>::decode_2718(&mut slice).map_err(|e| format!("tx {idx} decode failed: {e}"))?;
      let signer = env
        .recover_signer()
        .map_err(|e| format!("tx {idx} signature recovery failed: {e}"))?;
      txs.push(QueuedTx {
        raw: raw.clone(),
        recovered: Recovered::new_unchecked(env, signer),
      });
    }
    let (block, _) = self.execute_block(
      &parent,
      payload.header.beneficiary,
      payload.header.timestamp,
      payload.header.base_fee_per_gas,
      payload.header.parent_beacon_block_root,
      data.withdrawals.clone(),
      txs,
      false,
    )?;
    if block.header != payload.header {
      return Err(format!(
        "replayed header mismatch at block {}: computed {:?}, expected {:?}",
        payload.header.number, block.header, payload.header
      ));
    }
    if block.block_hash != payload.block_hash() {
      return Err(format!(
        "replayed block hash mismatch: computed {}, expected {}",
        block.block_hash,
        payload.block_hash()
      ));
    }
    if block.payload_hash != payload.payload_hash() {
      return Err(format!(
        "replayed payload hash mismatch: computed {}, expected {}",
        block.payload_hash,
        payload.payload_hash()
      ));
    }
    self.commit_block(block);
    Ok(self.head())
  }

  #[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "single sequential Prague block transition combining pre-block, tx loop, post-block, and header assembly"
  )]
  fn execute_block(
    &mut self,
    parent: &EvmHeader,
    beneficiary: Address,
    timestamp: u64,
    base_fee: u64,
    beacon_root: B256,
    withdrawals: Vec<Withdrawal>,
    candidates: Vec<QueuedTx>,
    skip_invalid: bool,
  ) -> Result<(SimBlock, Vec<QueuedTx>), String> {
    let number = parent.number + 1;
    let gas_limit = parent.gas_limit;
    let block_env = BlockEnvExt {
      number: U256::from(number),
      beneficiary,
      timestamp: U256::from(timestamp),
      gas_limit: U256::from(gas_limit),
      basefee: U256::from(base_fee),
      difficulty: U256::ZERO,
      prevrandao: U256::ZERO,
      blob_basefee: U256::ONE,
      ..BlockEnvExt::default()
    };
    let spec = spec_at(&self.config, timestamp, number);
    let mut version = Version::new(spec);
    version.chain_id = self.eth_chain_id;
    let exec_cfg = ExecutionConfig::<BaseEvmTypes>::for_spec_and_version(spec, version);
    let evm = Evm::new_with_execution_config(
      exec_cfg,
      spec,
      block_env,
      ethereum_tx_registry(spec),
      DbRef::new(&self.state),
      kadena_precompiles(spec),
    );
    let ctx = EthBlockExecutionCtx {
      tx_count_hint: Some(candidates.len()),
      parent_hash: parent.block_hash(),
      parent_beacon_block_root: Some(beacon_root),
      ommers: Cow::Borrowed(&[]),
      withdrawals: Some(Cow::Borrowed(&withdrawals)),
    };
    let mut executor = EthBlockExecutor::new(evm, ctx, EthBlockRules::default(), EthReceiptBuilder::default());
    executor
      .apply_pre_execution_changes()
      .map_err(|e| format!("pre-execution system calls failed: {e}"))?;

    let mut included = Vec::new();
    let mut retained = Vec::new();
    let mut tx_gas_used = Vec::new();
    let mut created_addrs = Vec::new();
    for q in candidates {
      let tx_sender = q.recovered.signer();
      let tx_nonce = q.recovered.nonce();
      let is_create = q.recovered.kind().is_create();
      match executor.execute_transaction(&q.recovered) {
        Ok(gas) => {
          tx_gas_used.push(gas.tx_gas_used());
          created_addrs.push(is_create.then(|| tx_sender.create(tx_nonce)));
          included.push(q);
        },
        Err(err) if skip_invalid => {
          tracing::debug!(
            chain = self.chain.0,
            tx = %q.recovered.tx_hash(),
            "skipping queued EVM tx: {err}"
          );
          if !err.to_string().contains("nonce too low") {
            retained.push(q);
          }
        },
        Err(err) => return Err(format!("tx {} execution failed: {err}", q.recovered.tx_hash())),
      }
    }

    let output = executor.finish().map_err(|e| format!("post-execution failed: {e}"))?;

    let mut next_state = self.state.clone();
    next_state.apply_bundle(&output.state);
    let state_root = next_state.state_root();
    let raw_txs: Vec<Bytes> = included.iter().map(|q| q.raw.clone()).collect();
    let receipts = output.result.receipts;
    let receipts_root = if receipts.is_empty() {
      EMPTY_ROOT_HASH
    } else {
      ordered_trie_root_with_encoder(&receipts, |r, buf| r.encode_2718(buf))
    };
    let mut logs_bloom = Bloom::ZERO;
    for r in &receipts {
      logs_bloom.accrue_bloom(&r.bloom());
    }
    let exec_requests: Vec<Bytes> = output.result.requests.iter().cloned().collect();
    let header = EvmHeader {
      parent_hash: parent.block_hash(),
      ommers_hash: EMPTY_OMMERS_HASH,
      beneficiary,
      state_root,
      transactions_root: transactions_root(&raw_txs),
      receipts_root,
      logs_bloom,
      difficulty: U256::ZERO,
      number,
      gas_limit,
      gas_used: output.result.gas_used,
      timestamp,
      extra_data: Bytes::new(),
      mix_hash: B256::ZERO,
      nonce: B64::ZERO,
      base_fee_per_gas: base_fee,
      withdrawals_root: withdrawals_root(&withdrawals),
      blob_gas_used: 0,
      excess_blob_gas: 0,
      parent_beacon_block_root: beacon_root,
      requests_hash: requests_hash(&exec_requests),
    };
    let block_hash = header.block_hash();
    next_state.set_block_hash(number, block_hash);
    self.state = next_state;

    let mut txs = Vec::with_capacity(included.len());
    for (idx, ((q, receipt), (gas_used, contract_address))) in included
      .into_iter()
      .zip(receipts)
      .zip(tx_gas_used.into_iter().zip(created_addrs))
      .enumerate()
    {
      let sender = q.recovered.signer();
      let envelope = q.recovered.into_inner();
      let hash = *envelope.tx_hash();
      let effective_gas_price = envelope.effective_gas_price(Some(base_fee));
      txs.push(SimTxRecord {
        hash,
        raw: q.raw,
        envelope,
        sender,
        block_number: number,
        block_hash,
        tx_index: idx,
        receipt,
        gas_used,
        effective_gas_price,
        contract_address,
      });
    }

    let payload = EvmPayload {
      header: header.clone(),
      data: Some(ExecutionPayloadData {
        transactions: raw_txs,
        withdrawals,
        expected_blob_versioned_hashes: Vec::new(),
        execution_requests: exec_requests,
      }),
    };
    let payload_hash = payload.payload_hash();
    let rlp = payload.encode_rlp();
    Ok((
      SimBlock {
        header,
        payload,
        block_hash,
        payload_hash,
        rlp,
        txs,
      },
      retained,
    ))
  }

  fn commit_block(&mut self, block: SimBlock) {
    let bi = self.blocks.len();
    self.blocks_by_hash.insert(block.block_hash, bi);
    self.payloads_by_hash.insert(block.payload_hash, bi);
    for (ti, tx) in block.txs.iter().enumerate() {
      self.txs_by_hash.insert(tx.hash, (bi, ti));
    }
    self.blocks.push(block);
  }

  /// Runs a read-only `eth_call` simulation against the current world state
  /// without mutating state.
  ///
  /// # Errors
  ///
  /// Execution handler error.
  pub fn call(
    &self,
    from: Address,
    to: Option<Address>,
    gas_limit: Option<u64>,
    gas_price: Option<u128>,
    value: U256,
    input: Bytes,
  ) -> Result<CallOutcome, String> {
    let head = &self.head().header;
    let limit = gas_limit.unwrap_or(head.gas_limit).min(head.gas_limit);
    let block_env = BlockEnvExt {
      number: U256::from(head.number),
      beneficiary: head.beneficiary,
      timestamp: U256::from(head.timestamp),
      gas_limit: U256::from(head.gas_limit),
      basefee: U256::from(head.base_fee_per_gas),
      difficulty: U256::ZERO,
      prevrandao: U256::ZERO,
      blob_basefee: U256::ONE,
      ..BlockEnvExt::default()
    };
    let spec = spec_at(&self.config, head.timestamp, head.number);
    let mut version = Version::new(spec);
    version.chain_id = self.eth_chain_id;
    version.features.remove(
      EvmFeatures::NONCE_CHECK
        | EvmFeatures::BALANCE_CHECK
        | EvmFeatures::BASE_FEE_CHECK
        | EvmFeatures::PRIORITY_FEE_CHECK
        | EvmFeatures::FEE_CHARGE
        | EvmFeatures::EIP3607,
    );
    let exec_cfg = ExecutionConfig::<BaseEvmTypes>::for_spec_and_version(spec, version);
    let mut evm = Evm::new_with_execution_config(
      exec_cfg,
      spec,
      block_env,
      ethereum_tx_registry(spec),
      DbRef::new(&self.state),
      kadena_precompiles(spec),
    );
    let tx = TxLegacy {
      chain_id: Some(self.eth_chain_id),
      nonce: self.state.account(&from).map_or(0, |a| a.nonce),
      gas_price: gas_price.unwrap_or(0),
      gas_limit: limit,
      to: to.map_or(TxKind::Create, TxKind::Call),
      value,
      input,
    };
    let sig = Signature::new(U256::ONE, U256::ONE, false);
    let _ = tx.signature_hash();
    let recovered = Recovered::new_unchecked(
      EthereumTxEnvelope::<TxEip4844>::Legacy(tx.into_signed(sig)).into(),
      from,
    );
    let res = evm
      .call_tx(&recovered)
      .map_err(|e| format!("call execution failed: {e}"))?;
    let success = res.is_success();
    let gas_used = res.tx_gas_used();
    let output = res.output.clone();
    let reason = (!success).then(|| format!("execution reverted: {res:?}"));
    Ok(CallOutcome {
      success,
      gas_used,
      output,
      reason,
    })
  }

  /// Estimates gas for a call via binary search over `[21_000..=gas_cap]`.
  ///
  /// # Errors
  ///
  /// Call reverts even at `gas_cap` or fails validation.
  pub fn estimate_gas(
    &self,
    from: Address,
    to: Option<Address>,
    gas_limit: Option<u64>,
    gas_price: Option<u128>,
    value: U256,
    input: &Bytes,
  ) -> Result<u64, String> {
    let cap = gas_limit
      .unwrap_or(self.head().header.gas_limit)
      .min(self.head().header.gas_limit);
    let full = self.call(from, to, Some(cap), gas_price, value, input.clone())?;
    if !full.success {
      return Err(full.reason.unwrap_or_else(|| "execution reverted".to_owned()));
    }
    if to.is_some() && input.is_empty() && full.gas_used <= 21_000 {
      return Ok(21_000);
    }
    let mut lo = full.gas_used.max(21_000);
    let mut hi = cap;
    if self
      .call(from, to, Some(lo), gas_price, value, input.clone())
      .is_ok_and(|o| o.success)
    {
      return Ok(lo);
    }
    while lo + 1 < hi {
      let mid = lo + (hi - lo) / 2;
      if self
        .call(from, to, Some(mid), gas_price, value, input.clone())
        .is_ok_and(|o| o.success)
      {
        hi = mid;
      } else {
        lo = mid;
      }
    }
    Ok(hi)
  }

  /// Decodes the `CrosschainInitialized` log at `event` and formats Chainweb's
  /// `FakeEventProof` JSON for `target_chain`.
  ///
  /// # Errors
  ///
  /// Missing block, transaction, or log index, or invalid event signature.
  pub fn event_proof(&self, target_chain: ChainId, event: XEventId) -> Result<String, SpvEventError> {
    let Some(block) = self.block(event.height) else {
      return Err(SpvEventError::InvalidTransactionIndex(event));
    };
    let tx_idx = usize::try_from(event.transaction_index).map_err(|_| SpvEventError::InvalidTransactionIndex(event))?;
    let Some(tx) = block.txs.get(tx_idx) else {
      return Err(SpvEventError::InvalidTransactionIndex(event));
    };
    let ev_idx = usize::try_from(event.event_index).map_err(|_| SpvEventError::InvalidEventIndex(event))?;
    let Some(log) = tx.receipt.logs().get(ev_idx) else {
      return Err(SpvEventError::InvalidEventIndex(event));
    };
    let decoded = parse_crosschain_log(&self.version, event, log.address, log.topics(), &log.data.data)?;
    Ok(format_fake_event_proof(target_chain, self.chain, event, &decoded))
  }

  /// Computes the keccak256 hash of a raw transaction without executing it.
  #[must_use]
  pub fn raw_tx_hash(raw: &[u8]) -> B256 {
    keccak256(raw)
  }
}

/// The rules in force for the block at `number` with `timestamp`, the
/// latest fork the chain spec activates by then, as reth picks them
/// (`spec_id_by_timestamp_and_block_number`).
fn spec_at(config: &ChainConfig, timestamp: u64, number: u64) -> SpecId {
  let by_time = |at: Option<u64>| at.is_some_and(|t| t <= timestamp);
  let by_block = |at: Option<u64>| at.is_some_and(|b| b <= number);
  if by_time(config.amsterdam_time) {
    SpecId::AMSTERDAM
  } else if by_time(config.osaka_time) {
    SpecId::OSAKA
  } else if by_time(config.prague_time) {
    SpecId::PRAGUE
  } else if by_time(config.cancun_time) {
    SpecId::CANCUN
  } else if by_time(config.shanghai_time) {
    SpecId::SHANGHAI
  } else if config.terminal_total_difficulty_passed || by_block(config.merge_netsplit_block) {
    SpecId::MERGE
  } else if by_block(config.london_block) {
    SpecId::LONDON
  } else if by_block(config.berlin_block) {
    SpecId::BERLIN
  } else if by_block(config.istanbul_block) {
    SpecId::ISTANBUL
  } else if by_block(config.petersburg_block) {
    SpecId::PETERSBURG
  } else if by_block(config.byzantium_block) {
    SpecId::BYZANTIUM
  } else if by_block(config.eip158_block) {
    SpecId::SPURIOUS_DRAGON
  } else if by_block(config.eip150_block) {
    SpecId::TANGERINE
  } else if by_block(config.homestead_block) {
    SpecId::HOMESTEAD
  } else {
    SpecId::FRONTIER
  }
}

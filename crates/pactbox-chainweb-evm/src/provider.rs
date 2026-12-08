//! The EVM payload provider state machine over [`ExecutionEngine`] and
//! [`EvmStore`]: startup checks, `sync_to` (reorgs, `newPayloadV4`,
//! `forkchoiceUpdatedV3`, `SYNCING` handling), payload production via
//! `PayloadAttributesV3` + `getPayloadV4`, SPV event proof lookup, and
//! Decision D4 validation checks.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use alloy_primitives::{Address, B256};
use alloy_rpc_types_engine::{ForkchoiceState, PayloadAttributes, PayloadId, PayloadStatusEnum};
use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_provider::{
  ConsensusState, EvaluationCtx, ForkInfo, NewBlockCtx, NewPayload, PayloadProvider, SyncState,
};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};

use crate::attributes::{beacon_block_root, evm_timestamp, payload_attributes};
use crate::engine::{BlockNumberOrTag, EngineError, ExecutionEngine};
use crate::header::{EvmHeader, requests_hash, transactions_root, withdrawals_root};
use crate::payload::{EvmPayload, PayloadError};
use crate::spv::{SpvEventError, XEventId, format_fake_event_proof, parse_crosschain_log};

/// Upstream timeouts (`Chainweb.PayloadProvider.EVM`).
const DEFAULT_FCU_BUDGET: Duration = Duration::from_secs(3);
const DEFAULT_FCU_POLL: Duration = Duration::from_millis(100);
const DEFAULT_NEW_PAYLOAD_BUDGET: Duration = Duration::from_secs(30);
const DEFAULT_NEW_PAYLOAD_POLL: Duration = Duration::from_millis(500);

/// Where an EVM chain's validated payloads are persisted, keyed by Chainweb
/// [`PayloadHash`].
pub trait EvmStore {
  type Error: fmt::Display + fmt::Debug;

  /// Looks up a previously stored EVM payload by its Chainweb payload hash.
  ///
  /// # Errors
  ///
  /// Storage failure.
  fn payload(&self, hash: &PayloadHash) -> Result<Option<EvmPayload>, Self::Error>;

  /// Stores a validated EVM payload under its Chainweb payload hash.
  ///
  /// # Errors
  ///
  /// Storage failure.
  fn insert(&mut self, payload: &EvmPayload) -> Result<(), Self::Error>;
}

/// Decision D4 validation policy for received EVM blocks.
///
/// Upstream `chainweb-node` (`EVM.hs:1609-1646`) ignores `EvaluationCtx` in
/// `validatePayload`, leaving the miner-reward withdrawal, the timestamp rule,
/// the `parentBeaconBlockRoot`, and single-fetch payload hash unchecked.
///
/// Under [`ValidationPolicy::Strict`] (the default per Decision D4), all of
/// these checks are enforced and invalid blocks are refused. Under
/// [`ValidationPolicy::UpstreamCompat`], D4-only violations are logged as
/// warnings instead of refusing, for networks shared with an unpatched
/// Haskell node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValidationPolicy {
  #[default]
  Strict,
  UpstreamCompat,
}

/// Configuration for an [`EvmProvider`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvmProviderConfig {
  /// Miner address (`suggestedFeeRecipient` and reward withdrawal recipient).
  /// `None` disables payload production.
  pub miner_address: Option<Address>,
  /// Validation policy for received EVM blocks (D4).
  pub validation: ValidationPolicy,
  /// Budget for polling `eth_syncing` after `forkchoiceUpdatedV3` returns `SYNCING`.
  pub fcu_sync_budget: Duration,
  /// Poll interval for `eth_syncing`.
  pub fcu_sync_poll: Duration,
  /// Budget for retrying `engine_newPayloadV4` while the EL returns `SYNCING`.
  pub new_payload_budget: Duration,
  /// Retry interval for `engine_newPayloadV4`.
  pub new_payload_poll: Duration,
}

impl Default for EvmProviderConfig {
  fn default() -> Self {
    Self {
      miner_address: None,
      validation: ValidationPolicy::Strict,
      fcu_sync_budget: DEFAULT_FCU_BUDGET,
      fcu_sync_poll: DEFAULT_FCU_POLL,
      new_payload_budget: DEFAULT_NEW_PAYLOAD_BUDGET,
      new_payload_poll: DEFAULT_NEW_PAYLOAD_POLL,
    }
  }
}

/// Errors raised by [`EvmProvider`].
#[derive(Debug)]
pub enum EvmError<S> {
  ChainIdMismatch {
    expected: u64,
    actual: u64,
  },
  MissingGenesisBlock,
  InvalidGenesisHeader {
    expected: PayloadHash,
    actual: PayloadHash,
  },
  MissingPayload(PayloadHash),
  Payload(PayloadError),
  Engine(EngineError),
  Store(S),
  /// D4 & consensus validation failures.
  PayloadHashMismatch {
    expected: PayloadHash,
    actual: PayloadHash,
  },
  BlockNumberMismatch {
    expected: u64,
    actual: u64,
  },
  ParentHashMismatch {
    expected: B256,
    actual: B256,
  },
  ParentBeaconBlockRootMismatch {
    expected: B256,
    actual: B256,
  },
  TimestampMismatch {
    expected: u64,
    actual: u64,
  },
  InvalidRewardWithdrawal(String),
  RootMismatch(&'static str),
  BlobsNotSupported,
  /// Engine rejected a payload or forkchoice state.
  InvalidEnginePayload(String),
  UnexpectedEngineStatus(String),
  SyncTimeout(&'static str),
  ForkchoiceSyncMismatch {
    expected: B256,
    actual: Option<B256>,
  },
  /// Corrupt trace ordering (known block after unknown block).
  KnownAfterUnknown(PayloadHash),
}

impl<S: fmt::Display> fmt::Display for EvmError<S> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::ChainIdMismatch { expected, actual } => {
        write!(f, "EVM chain id mismatch: expected {expected}, engine reports {actual}")
      },
      Self::MissingGenesisBlock => f.write_str("EVM execution engine returned no genesis block (block 0)"),
      Self::InvalidGenesisHeader { expected, actual } => {
        write!(
          f,
          "EVM genesis header payload hash mismatch: expected {expected}, got {actual}"
        )
      },
      Self::MissingPayload(h) => write!(f, "missing EVM payload {h}"),
      Self::Payload(e) => write!(f, "{e}"),
      Self::Engine(e) => write!(f, "{e}"),
      Self::Store(e) => write!(f, "{e}"),
      Self::PayloadHashMismatch { expected, actual } => {
        write!(
          f,
          "EVM payload hashes to {actual}, Chainweb header commits to {expected}"
        )
      },
      Self::BlockNumberMismatch { expected, actual } => {
        write!(f, "EVM block number {actual}, expected {expected}")
      },
      Self::ParentHashMismatch { expected, actual } => {
        write!(f, "EVM parent hash {actual}, expected {expected}")
      },
      Self::ParentBeaconBlockRootMismatch { expected, actual } => {
        write!(
          f,
          "EVM parentBeaconBlockRoot {actual}, expected Chainweb parent {expected} (pass --evm-validation compat for upstream Haskell interop)"
        )
      },
      Self::TimestampMismatch { expected, actual } => {
        write!(
          f,
          "EVM timestamp {actual}, expected {expected} (pass --evm-validation compat for upstream Haskell interop)"
        )
      },
      Self::InvalidRewardWithdrawal(msg) => {
        write!(
          f,
          "EVM miner reward withdrawal invalid: {msg} (pass --evm-validation compat for upstream Haskell interop)"
        )
      },
      Self::RootMismatch(field) => write!(f, "EVM payload data disagrees with header {field}"),
      Self::BlobsNotSupported => f.write_str("EVM block contains blob hashes, which Kadena EVM forbids"),
      Self::InvalidEnginePayload(msg) => write!(f, "EVM engine rejected payload: {msg}"),
      Self::UnexpectedEngineStatus(msg) => write!(f, "unexpected EVM engine status: {msg}"),
      Self::SyncTimeout(op) => write!(f, "EVM engine timed out syncing during {op}"),
      Self::ForkchoiceSyncMismatch { expected, actual } => {
        write!(f, "EVM engine finished syncing at {actual:?}, expected {expected}")
      },
      Self::KnownAfterUnknown(h) => write!(f, "corrupt trace: known EVM payload {h} follows unknown payload"),
    }
  }
}

impl<S: fmt::Debug + fmt::Display> std::error::Error for EvmError<S> {}

impl<S> From<EngineError> for EvmError<S> {
  fn from(e: EngineError) -> Self {
    Self::Engine(e)
  }
}

impl<S> From<PayloadError> for EvmError<S> {
  fn from(e: PayloadError) -> Self {
    Self::Payload(e)
  }
}

/// The EVM payload provider state machine.
pub struct EvmProvider<E, S> {
  version: ChainwebVersion,
  chain: ChainId,
  config: EvmProviderConfig,
  engine: E,
  store: S,
  state: ConsensusState,
  active_payload_id: Option<(PayloadId, SyncState, B256)>,
  latest_built: Option<(B256, NewPayload)>,
}

impl<E: ExecutionEngine, S: EvmStore> EvmProvider<E, S> {
  /// Starts an EVM provider on `chain`, verifying `eth_chainId` and that
  /// block 0 hashes to `genesis_header.payload_hash()`, and seeding the store
  /// with the genesis EVM header (`Payload { header, data: None }`).
  ///
  /// # Errors
  ///
  /// Chain id mismatch, missing or mismatched genesis block, engine or store failure.
  pub fn new(
    version: ChainwebVersion,
    chain: ChainId,
    expected_eth_chain_id: u64,
    genesis_header: &BlockHeader,
    config: EvmProviderConfig,
    engine: E,
    mut store: S,
  ) -> Result<Self, EvmError<S::Error>> {
    let actual_chain_id = engine.chain_id()?;
    if actual_chain_id != expected_eth_chain_id {
      return Err(EvmError::ChainIdMismatch {
        expected: expected_eth_chain_id,
        actual: actual_chain_id,
      });
    }
    let genesis_evm = engine
      .block_by_number(BlockNumberOrTag::Number(0))?
      .ok_or(EvmError::MissingGenesisBlock)?;
    let actual_payload_hash = genesis_evm.payload_hash();
    let expected_payload_hash = genesis_header.payload_hash();
    if actual_payload_hash != expected_payload_hash {
      return Err(EvmError::InvalidGenesisHeader {
        expected: expected_payload_hash,
        actual: actual_payload_hash,
      });
    }
    store
      .insert(&EvmPayload::header_only(genesis_evm))
      .map_err(EvmError::Store)?;
    let genesis_sync = SyncState::of(genesis_header);
    let state = ConsensusState {
      latest: genesis_sync,
      safe: genesis_sync,
      finalized: genesis_sync,
    };
    Ok(Self {
      version,
      chain,
      config,
      engine,
      store,
      state,
      active_payload_id: None,
      latest_built: None,
    })
  }

  /// Restores the in-memory consensus state after reopening an existing store
  /// whose branch is already above genesis.
  pub fn restore_state(&mut self, state: ConsensusState) {
    self.state = state;
  }

  #[must_use]
  pub fn engine(&self) -> &E {
    &self.engine
  }

  #[must_use]
  pub fn store(&self) -> &S {
    &self.store
  }

  #[must_use]
  pub fn state(&self) -> ConsensusState {
    self.state
  }

  /// Validates an EVM payload against its Chainweb `EvaluationCtx` and parent
  /// EVM header.
  ///
  /// # Errors
  ///
  /// Any consensus check failure (and D4 checks under [`ValidationPolicy::Strict`]).
  pub fn validate_against_context(
    &self,
    payload: &EvmPayload,
    parent_evm: &EvmHeader,
    ctx: &EvaluationCtx,
  ) -> Result<(), EvmError<S::Error>> {
    let h = &payload.header;
    let computed_hash = h.payload_hash();
    if computed_hash != ctx.payload.hash {
      return Err(EvmError::PayloadHashMismatch {
        expected: ctx.payload.hash,
        actual: computed_hash,
      });
    }
    if h.number != ctx.height() {
      return Err(EvmError::BlockNumberMismatch {
        expected: ctx.height(),
        actual: h.number,
      });
    }
    let expected_parent = parent_evm.block_hash();
    if h.parent_hash != expected_parent {
      return Err(EvmError::ParentHashMismatch {
        expected: expected_parent,
        actual: h.parent_hash,
      });
    }

    // Check internal consistency of payload data when present.
    if let Some(data) = &payload.data {
      if !data.expected_blob_versioned_hashes.is_empty() {
        return Err(EvmError::BlobsNotSupported);
      }
      if transactions_root(&data.transactions) != h.transactions_root {
        return Err(EvmError::RootMismatch("transactionsRoot"));
      }
      if withdrawals_root(&data.withdrawals) != h.withdrawals_root {
        return Err(EvmError::RootMismatch("withdrawalsRoot"));
      }
      if requests_hash(&data.execution_requests) != h.requests_hash {
        return Err(EvmError::RootMismatch("requestsHash"));
      }
    }

    self.validate_d4_checks(payload, parent_evm, ctx)
  }

  /// Decision D4 checks that upstream `chainweb-node` omits in
  /// `EVM.hs:1609-1646`: `parentBeaconBlockRoot`, timestamp rule, and miner
  /// reward withdrawal.
  fn validate_d4_checks(
    &self,
    payload: &EvmPayload,
    parent_evm: &EvmHeader,
    ctx: &EvaluationCtx,
  ) -> Result<(), EvmError<S::Error>> {
    let h = &payload.header;
    let expected_beacon = beacon_block_root(ctx.parent_hash);
    if h.parent_beacon_block_root != expected_beacon {
      match self.config.validation {
        ValidationPolicy::Strict => {
          return Err(EvmError::ParentBeaconBlockRootMismatch {
            expected: expected_beacon,
            actual: h.parent_beacon_block_root,
          });
        },
        ValidationPolicy::UpstreamCompat => {
          tracing::warn!(
            chain = self.chain.0,
            height = ctx.height(),
            expected = %expected_beacon,
            actual = %h.parent_beacon_block_root,
            "EVM parentBeaconBlockRoot differs from Chainweb parent hash (D4 compat)"
          );
        },
      }
    }

    let expected_ts = evm_timestamp(parent_evm.timestamp, ctx.parent_creation_time);
    if h.timestamp != expected_ts {
      match self.config.validation {
        ValidationPolicy::Strict => {
          return Err(EvmError::TimestampMismatch {
            expected: expected_ts,
            actual: h.timestamp,
          });
        },
        ValidationPolicy::UpstreamCompat => {
          tracing::warn!(
            chain = self.chain.0,
            height = ctx.height(),
            expected = expected_ts,
            actual = h.timestamp,
            "EVM block timestamp differs from Chainweb rule (D4 compat)"
          );
        },
      }
    }

    if let Some(data) = &payload.data {
      let withdrawal_err = match data.withdrawals.as_slice() {
        [w] => {
          if w.index != ctx.height() {
            Some(format!("index {} != height {}", w.index, ctx.height()))
          } else if w.validator_index != 0 {
            Some(format!("validatorIndex {} != 0", w.validator_index))
          } else if w.amount != ctx.miner_reward {
            Some(format!("amount {} != reward {} GStu", w.amount, ctx.miner_reward))
          } else if w.address != h.beneficiary {
            Some(format!("address {} != beneficiary {}", w.address, h.beneficiary))
          } else {
            None
          }
        },
        other => Some(format!("expected 1 reward withdrawal, got {}", other.len())),
      };
      if let Some(msg) = withdrawal_err {
        match self.config.validation {
          ValidationPolicy::Strict => return Err(EvmError::InvalidRewardWithdrawal(msg)),
          ValidationPolicy::UpstreamCompat => {
            tracing::warn!(
              chain = self.chain.0,
              height = ctx.height(),
              reason = %msg,
              "EVM miner reward withdrawal invalid (D4 compat)"
            );
          },
        }
      }
    }

    Ok(())
  }

  /// Sends `engine_newPayloadV4` if `payload` carries execution data, retrying
  /// while the engine responds `SYNCING` up to `new_payload_budget`.
  fn push_new_payload(&self, payload: &EvmPayload) -> Result<(), EvmError<S::Error>> {
    let Some((v3, versioned_hashes, beacon_root, requests)) = payload.to_new_payload_v4() else {
      // Header-only payload: rely on devp2p backfill during FCU, as upstream does.
      return Ok(());
    };
    let deadline = Instant::now() + self.config.new_payload_budget;
    loop {
      let status = self
        .engine
        .new_payload_v4(v3.clone(), versioned_hashes.clone(), beacon_root, requests.clone())?;
      match status.status {
        PayloadStatusEnum::Valid | PayloadStatusEnum::Accepted => return Ok(()),
        PayloadStatusEnum::Invalid { validation_error } => {
          return Err(EvmError::InvalidEnginePayload(validation_error));
        },
        PayloadStatusEnum::Syncing => {
          if Instant::now() >= deadline {
            return Err(EvmError::SyncTimeout("newPayloadV4"));
          }
          std::thread::sleep(self.config.new_payload_poll);
        },
      }
    }
  }

  /// Resolves an EVM header from either the freshly validated payloads or the
  /// persistent store.
  fn lookup_header(
    &self,
    hash: &PayloadHash,
    staged: &BTreeMap<PayloadHash, EvmPayload>,
  ) -> Result<EvmHeader, EvmError<S::Error>> {
    if let Some(p) = staged.get(hash) {
      return Ok(p.header.clone());
    }
    self
      .store
      .payload(hash)
      .map_err(EvmError::Store)?
      .map(|p| p.header)
      .ok_or(EvmError::MissingPayload(*hash))
  }

  /// Runs `engine_forkchoiceUpdatedV3` (with `SYNCING` polling via
  /// `eth_syncing`), persists `staged` payloads once accepted, updates
  /// `self.state`, and polls `getPayloadV4` if a payload build started.
  fn update_evm(
    &mut self,
    target: ConsensusState,
    new_block: Option<NewBlockCtx>,
    staged: &BTreeMap<PayloadHash, EvmPayload>,
  ) -> Result<(), EvmError<S::Error>> {
    let latest_hdr = self.lookup_header(&target.latest.payload_hash, staged)?;
    let safe_hdr = self.lookup_header(&target.safe.payload_hash, staged)?;
    let final_hdr = self.lookup_header(&target.finalized.payload_hash, staged)?;

    let fcu_state = ForkchoiceState {
      head_block_hash: latest_hdr.block_hash(),
      safe_block_hash: safe_hdr.block_hash(),
      finalized_block_hash: final_hdr.block_hash(),
    };
    let attrs = match (new_block, self.config.miner_address) {
      (Some(next), Some(miner)) => Some(payload_attributes(&target.latest, latest_hdr.timestamp, next, miner)),
      _ => None,
    };
    let beacon_root = attrs
      .as_ref()
      .and_then(|a| a.parent_beacon_block_root)
      .unwrap_or_else(|| beacon_block_root(target.latest.hash));

    self.active_payload_id = None;
    let payload_id = self.send_fcu(fcu_state, attrs)?;

    for payload in staged.values() {
      self.store.insert(payload).map_err(EvmError::Store)?;
    }
    self.state = target;
    if let Some(id) = payload_id {
      self.active_payload_id = Some((id, target.latest, beacon_root));
      // Try an immediate fetch so `latest_payload()` is populated as soon as
      // the engine has built a first candidate; errors are non-fatal here
      // because the builder may still be warming up.
      if let Err(e) = self.refresh_payload() {
        tracing::debug!(chain = self.chain.0, "initial getPayloadV4 deferred: {e}");
      }
    }
    Ok(())
  }

  fn send_fcu(
    &self,
    fcu_state: ForkchoiceState,
    attrs: Option<PayloadAttributes>,
  ) -> Result<Option<PayloadId>, EvmError<S::Error>> {
    let resp = match self.engine.forkchoice_updated_v3(fcu_state, attrs.clone()) {
      Ok(r) => r,
      Err(e) if e.is_invalid_payload_attributes() => {
        tracing::error!(
          chain = self.chain.0,
          "engine_forkchoiceUpdatedV3 rejected payload attributes: {e}"
        );
        return Ok(None);
      },
      Err(e) => return Err(EvmError::Engine(e)),
    };
    match resp.payload_status.status {
      PayloadStatusEnum::Valid => Ok(resp.payload_id),
      PayloadStatusEnum::Invalid { validation_error } => Err(EvmError::InvalidEnginePayload(validation_error)),
      PayloadStatusEnum::Accepted => Err(EvmError::UnexpectedEngineStatus(
        "forkchoiceUpdatedV3 returned ACCEPTED".to_owned(),
      )),
      PayloadStatusEnum::Syncing => {
        let deadline = Instant::now() + self.config.fcu_sync_budget;
        loop {
          if Instant::now() >= deadline {
            return Err(EvmError::SyncTimeout("forkchoiceUpdatedV3"));
          }
          std::thread::sleep(self.config.fcu_sync_poll);
          if !self.engine.syncing()? {
            break;
          }
        }
        let latest = self.engine.block_by_number(BlockNumberOrTag::Latest)?;
        let actual_hash = latest.as_ref().map(EvmHeader::block_hash);
        if actual_hash != Some(fcu_state.head_block_hash) {
          return Err(EvmError::ForkchoiceSyncMismatch {
            expected: fcu_state.head_block_hash,
            actual: actual_hash,
          });
        }
        if attrs.is_some() {
          let retry = self.engine.forkchoice_updated_v3(fcu_state, attrs)?;
          match retry.payload_status.status {
            PayloadStatusEnum::Valid => Ok(retry.payload_id),
            PayloadStatusEnum::Invalid { validation_error } => Err(EvmError::InvalidEnginePayload(validation_error)),
            other => Err(EvmError::UnexpectedEngineStatus(format!(
              "post-sync forkchoiceUpdatedV3 returned {other:?}"
            ))),
          }
        } else {
          Ok(None)
        }
      },
    }
  }

  /// Whether a miner address is configured for block production.
  #[must_use]
  pub fn has_miner(&self) -> bool {
    self.config.miner_address.is_some()
  }

  /// The Chainweb parent block hash of the currently building EVM payload job,
  /// if one is active.
  #[must_use]
  pub fn active_parent(&self) -> Option<BlockHash> {
    self.active_payload_id.map(|(_, parent, _)| parent.hash)
  }

  /// Polls `engine_getPayloadV4` for the active payload build job, validates
  /// the rebuilt header against the engine's `blockHash` and expected height,
  /// and publishes an updated [`NewPayload`] when the EVM block hash improves.
  ///
  /// # Errors
  ///
  /// Engine failure, blobs present, height mismatch, or block hash mismatch.
  pub fn refresh_payload(&mut self) -> Result<Option<&NewPayload>, EvmError<S::Error>> {
    let Some((id, parent, beacon_root)) = self.active_payload_id else {
      return Ok(self.latest_built.as_ref().map(|(_, p)| p));
    };
    let envelope = match self.engine.get_payload_v4(id) {
      Ok(e) => e,
      Err(e) => {
        self.active_payload_id = None;
        return Err(EvmError::Engine(e));
      },
    };
    let evm_payload = EvmPayload::from_get_payload_v4(beacon_root, &envelope)?;
    let expected_height = parent.height + 1;
    if evm_payload.header.number != expected_height {
      return Err(EvmError::BlockNumberMismatch {
        expected: expected_height,
        actual: evm_payload.header.number,
      });
    }
    let evm_hash = evm_payload.block_hash();
    if let Some((prev_hash, _)) = &self.latest_built
      && *prev_hash == evm_hash
    {
      return Ok(self.latest_built.as_ref().map(|(_, p)| p));
    }
    let revision = match &self.latest_built {
      Some((_, prev)) if prev.parent_hash == parent.hash => prev.number + 1,
      _ => 0,
    };
    let rlp = evm_payload.encode_rlp();
    let tx_count = evm_payload
      .data
      .as_ref()
      .map_or(0, |d| u64::try_from(d.transactions.len()).unwrap_or(u64::MAX));
    let new_payload = NewPayload {
      chain: self.chain,
      parent_height: parent.height,
      parent_hash: parent.hash,
      payload_hash: evm_payload.payload_hash(),
      size: u64::try_from(rlp.len()).unwrap_or(u64::MAX),
      data: Some(rlp),
      number: revision,
      tx_count,
      output_size: 0,
      fees: 0,
    };
    self.latest_built = Some((evm_hash, new_payload));
    Ok(self.latest_built.as_ref().map(|(_, p)| p))
  }

  /// Queries `eth_getLogs` for `event.height`, decodes the
  /// `CrosschainInitialized` log at `(transaction_index, event_index)`, and
  /// formats Chainweb's `FakeEventProof` JSON for `target_chain`.
  ///
  /// # Errors
  ///
  /// Missing transaction/event index, unsupported event signature, invalid log,
  /// or engine error.
  pub fn event_proof(&self, target_chain: ChainId, event: XEventId) -> Result<String, SpvEventError> {
    let logs = self
      .engine
      .logs(event.height)
      .map_err(|e| SpvEventError::Engine(e.to_string()))?;
    let tx_logs: Vec<_> = logs
      .into_iter()
      .filter(|l| l.transaction_index == Some(event.transaction_index))
      .collect();
    if tx_logs.is_empty() {
      return Err(SpvEventError::InvalidTransactionIndex(event));
    }
    let idx = usize::try_from(event.event_index).map_err(|_| SpvEventError::InvalidEventIndex(event))?;
    let entry = tx_logs.get(idx).ok_or(SpvEventError::InvalidEventIndex(event))?;
    let decoded = parse_crosschain_log(&self.version, event, entry.address, &entry.topics, &entry.data)?;
    Ok(format_fake_event_proof(target_chain, self.chain, event, &decoded))
  }

  /// Resolves an unknown block's payload from inline bytes or the store.
  fn resolve_payload(&self, ctx: &EvaluationCtx) -> Result<EvmPayload, EvmError<S::Error>> {
    if let Some(bytes) = &ctx.payload.data {
      return Ok(EvmPayload::decode_rlp(bytes)?);
    }
    self
      .store
      .payload(&ctx.payload.hash)
      .map_err(EvmError::Store)?
      .ok_or(EvmError::MissingPayload(ctx.payload.hash))
  }
}

impl<E: ExecutionEngine, S: EvmStore> PayloadProvider for EvmProvider<E, S> {
  type Error = EvmError<S::Error>;

  fn sync_to(&mut self, fork: &ForkInfo) -> Result<ConsensusState, Self::Error> {
    if fork.target == self.state {
      if fork.new_block.is_some() && self.config.miner_address.is_some() {
        let empty = BTreeMap::new();
        self.update_evm(fork.target, fork.new_block, &empty)?;
      }
      return Ok(self.state);
    }

    let Some(base_payload) = self.store.payload(&fork.base_payload).map_err(EvmError::Store)? else {
      // Unknown base: no-op returning current state per PayloadProvider contract.
      return Ok(self.state);
    };

    if fork.trace.is_empty() {
      let empty = BTreeMap::new();
      self.update_evm(fork.target, fork.new_block, &empty)?;
      return Ok(self.state);
    }

    // Split trace into already-stored prefix and unknown suffix.
    let mut known_prefix_len = 0usize;
    let mut saw_unknown = false;
    let mut last_known_header = base_payload.header;
    for (i, ctx) in fork.trace.iter().enumerate() {
      let stored = self.store.payload(&ctx.payload.hash).map_err(EvmError::Store)?;
      match (stored, saw_unknown) {
        (Some(p), false) => {
          known_prefix_len = i + 1;
          last_known_header = p.header;
        },
        (Some(_), true) => return Err(EvmError::KnownAfterUnknown(ctx.payload.hash)),
        (None, _) => saw_unknown = true,
      }
    }

    // Catch-up guard: if the EL is behind the parent of the first unknown
    // block, advance it there without attributes first.
    if known_prefix_len > 0 {
      let last_known_ctx = &fork.trace[known_prefix_len - 1];
      let last_known_height = last_known_ctx.height();
      if self.state.latest.height < last_known_height {
        let last_known_hash = fork
          .block_hashes()
          .get(known_prefix_len - 1)
          .copied()
          .unwrap_or(fork.target.latest.hash);
        let catchup = ConsensusState {
          latest: SyncState {
            height: last_known_height,
            hash: last_known_hash,
            payload_hash: last_known_ctx.payload.hash,
          },
          safe: self.state.safe,
          finalized: self.state.finalized,
        };
        let empty = BTreeMap::new();
        self.update_evm(catchup, None, &empty)?;
      }
    }

    let mut staged = BTreeMap::new();
    let mut parent_evm = last_known_header;
    for ctx in &fork.trace[known_prefix_len..] {
      let payload = self.resolve_payload(ctx)?;
      self.validate_against_context(&payload, &parent_evm, ctx)?;
      self.push_new_payload(&payload)?;
      parent_evm = payload.header.clone();
      staged.insert(payload.payload_hash(), payload);
    }

    self.update_evm(fork.target, fork.new_block, &staged)?;
    Ok(self.state)
  }

  fn latest_payload(&self) -> Option<&NewPayload> {
    self.latest_built.as_ref().map(|(_, p)| p)
  }
}

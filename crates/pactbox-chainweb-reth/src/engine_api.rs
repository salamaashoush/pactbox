//! In-process Engine API and `eth_*` adapters over stock `reth`.
//!
//! Captures `reth`'s own [`EngineApi`] value during add-on launch so every
//! Engine API version and fork check runs identically to external mode while
//! skipping HTTP and JWT transport (`--disable-auth-server`).

use std::sync::{Arc, OnceLock};

use alloy_eips::{BlockNumberOrTag as AlloyBlockTag, eip7685::Requests, eip7685::RequestsOrHash};
use alloy_primitives::{B256, Bytes};
use alloy_rpc_types_engine::{
  CancunPayloadFields, ExecutionData, ExecutionPayload, ExecutionPayloadEnvelopeV4, ExecutionPayloadSidecar,
  ExecutionPayloadV3, ForkchoiceState, ForkchoiceUpdated, PayloadAttributes, PayloadId, PayloadStatus,
  PraguePayloadFields,
};
use alloy_rpc_types_eth::{Filter, SyncStatus};
use futures_util::future::BoxFuture;
use pactbox_chainweb_evm::{BlockNumberOrTag, EngineError, EvmHeader, RpcLog};
use reth_ethereum::{
  EthPrimitives,
  chainspec::ChainSpec,
  node::{
    EthEngineTypes,
    api::{AddOnsContext, FullNodeComponents, NodeTypes},
    builder::rpc::{BasicEngineApiBuilder, EngineApiBuilder, NoopEngineApi, PayloadValidatorBuilder},
  },
};
use reth_payload_builder::PayloadBuilderHandle;
use reth_rpc_engine_api::{EngineApi, EngineApiError};
use reth_rpc_eth_api::{EthApiServer, EthFilterApiServer};

/// Type-erased async bridge to the captured in-process `EngineApi`.
pub(crate) trait InProcessEngine: Send + Sync {
  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> BoxFuture<'_, Result<ForkchoiceUpdated, EngineError>>;

  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> BoxFuture<'_, Result<PayloadStatus, EngineError>>;

  fn get_payload_v4(&self, id: PayloadId) -> BoxFuture<'_, Result<ExecutionPayloadEnvelopeV4, EngineError>>;
}

/// Type-erased async bridge to `reth`'s in-process `eth_*` RPC handlers.
pub(crate) trait InProcessEth: Send + Sync {
  fn chain_id(&self) -> u64;
  fn block_by_number(&self, block: BlockNumberOrTag) -> BoxFuture<'_, Result<Option<EvmHeader>, EngineError>>;
  fn syncing(&self) -> Result<bool, EngineError>;
  fn logs(&self, block_number: u64) -> BoxFuture<'_, Result<Vec<RpcLog>, EngineError>>;
}

fn map_engine_err(err: EngineApiError) -> EngineError {
  let obj: jsonrpsee::types::ErrorObjectOwned = err.into();
  EngineError::Rpc {
    code: i64::from(obj.code()),
    message: obj.message().to_owned(),
  }
}

fn map_rpc_err(err: &jsonrpsee::types::ErrorObjectOwned) -> EngineError {
  EngineError::Rpc {
    code: i64::from(err.code()),
    message: err.message().to_owned(),
  }
}

/// In-process Engine API wrapper that reads live payload snapshots from
/// [`PayloadBuilderHandle::best_payload`] rather than `EngineApi::get_payload_v4`:
/// stock `reth`'s `PayloadBuilderService::resolve` caches the first resolved
/// payload per `PayloadId` in `cached_payload_rx` even when
/// `KeepPayloadJobAlive::Yes` keeps the job rebuilding, which would return the
/// initial empty block forever on repeated Chainweb polls.
struct LiveEngineApi<Api> {
  api: Api,
  payloads: PayloadBuilderHandle<EthEngineTypes>,
}

impl<Provider, Pool, Validator> InProcessEngine
  for LiveEngineApi<EngineApi<Provider, EthEngineTypes, Pool, Validator, ChainSpec>>
where
  Provider: reth_ethereum::provider::BlockReader
    + reth_ethereum::provider::StateProviderFactory
    + reth_ethereum::storage::BalProvider
    + 'static,
  Pool: reth_ethereum::pool::TransactionPool + 'static,
  Validator: reth_ethereum::node::api::EngineApiValidator<EthEngineTypes> + 'static,
{
  fn forkchoice_updated_v3(
    &self,
    state: ForkchoiceState,
    attributes: Option<PayloadAttributes>,
  ) -> BoxFuture<'_, Result<ForkchoiceUpdated, EngineError>> {
    Box::pin(async move {
      self
        .api
        .fork_choice_updated_v3(state, attributes)
        .await
        .map_err(map_engine_err)
    })
  }

  fn new_payload_v4(
    &self,
    payload: ExecutionPayloadV3,
    versioned_hashes: Vec<B256>,
    parent_beacon_block_root: B256,
    execution_requests: Vec<Bytes>,
  ) -> BoxFuture<'_, Result<PayloadStatus, EngineError>> {
    Box::pin(async move {
      let sidecar = ExecutionPayloadSidecar::v4(
        CancunPayloadFields::new(parent_beacon_block_root, versioned_hashes),
        PraguePayloadFields::new(RequestsOrHash::Requests(Requests::new(execution_requests))),
      );
      let data = ExecutionData {
        payload: ExecutionPayload::V3(payload),
        sidecar,
      };
      self.api.new_payload_v4(data).await.map_err(map_engine_err)
    })
  }

  fn get_payload_v4(&self, id: PayloadId) -> BoxFuture<'_, Result<ExecutionPayloadEnvelopeV4, EngineError>> {
    Box::pin(async move {
      let Some(res) = self.payloads.best_payload(id).await else {
        return Err(map_engine_err(EngineApiError::UnknownPayload));
      };
      let built = res.map_err(|e| EngineError::Rpc {
        code: -32000,
        message: e.to_string(),
      })?;
      built
        .try_into()
        .map_err(|_| map_engine_err(EngineApiError::UnknownPayload))
    })
  }
}

/// [`EngineApiBuilder`] wrapper that builds `reth`'s standard [`EngineApi`]
/// via [`BasicEngineApiBuilder`] and stores it in `slot` for in-process calls.
/// Returns `reth`'s [`NoopEngineApi`] because `--disable-auth-server` is always
/// set for embedded mode.
pub(crate) struct CapturingEngineApiBuilder<PVB> {
  inner: BasicEngineApiBuilder<PVB>,
  slot: Arc<OnceLock<Arc<dyn InProcessEngine>>>,
}

impl<PVB: Default> CapturingEngineApiBuilder<PVB> {
  pub(crate) fn new(slot: Arc<OnceLock<Arc<dyn InProcessEngine>>>) -> Self {
    Self {
      inner: BasicEngineApiBuilder::default(),
      slot,
    }
  }
}

impl<N, PVB> EngineApiBuilder<N> for CapturingEngineApiBuilder<PVB>
where
  N: FullNodeComponents<Types: NodeTypes<Payload = EthEngineTypes, ChainSpec = ChainSpec, Primitives = EthPrimitives>>,
  PVB: PayloadValidatorBuilder<N>,
  PVB::Validator: reth_ethereum::node::api::EngineApiValidator<EthEngineTypes> + 'static,
{
  type EngineApi = NoopEngineApi;

  async fn build_engine_api(self, ctx: &AddOnsContext<'_, N>) -> eyre::Result<Self::EngineApi> {
    let api = self.inner.build_engine_api(ctx).await?;
    let payloads = ctx.node.payload_builder_handle().clone();
    let _ = self.slot.set(Arc::new(LiveEngineApi { api, payloads }));
    Ok(NoopEngineApi::default())
  }
}

/// Concrete [`InProcessEth`] backed by `reth`'s RPC registry `eth` and
/// `eth_filter` handlers.
pub(crate) struct RethEthBridge<Eth, FilterApi> {
  chain_id: u64,
  eth: Eth,
  filter: FilterApi,
}

impl<Eth, FilterApi> RethEthBridge<Eth, FilterApi> {
  pub(crate) const fn new(chain_id: u64, eth: Eth, filter: FilterApi) -> Self {
    Self { chain_id, eth, filter }
  }
}

impl<Eth, FilterApi> InProcessEth for RethEthBridge<Eth, FilterApi>
where
  Eth: EthApiServer<
      alloy_rpc_types_eth::TransactionRequest,
      alloy_rpc_types_eth::Transaction,
      alloy_rpc_types_eth::Block,
      alloy_rpc_types_eth::TransactionReceipt,
      alloy_rpc_types_eth::Header,
      reth_ethereum::TransactionSigned,
    > + Send
    + Sync
    + 'static,
  FilterApi: EthFilterApiServer<alloy_rpc_types_eth::Transaction, alloy_rpc_types_eth::Log> + Send + Sync + 'static,
{
  fn chain_id(&self) -> u64 {
    self.chain_id
  }

  fn block_by_number(&self, block: BlockNumberOrTag) -> BoxFuture<'_, Result<Option<EvmHeader>, EngineError>> {
    let tag = match block {
      BlockNumberOrTag::Number(n) => AlloyBlockTag::Number(n),
      BlockNumberOrTag::Latest => AlloyBlockTag::Latest,
      BlockNumberOrTag::Safe => AlloyBlockTag::Safe,
      BlockNumberOrTag::Finalized => AlloyBlockTag::Finalized,
    };
    Box::pin(async move {
      let maybe = self
        .eth
        .block_by_number(tag, false)
        .await
        .map_err(|e| map_rpc_err(&e))?;
      maybe
        .map(|b| EvmHeader::from_consensus(&b.header.inner).map_err(|e| EngineError::Decode(e.to_string())))
        .transpose()
    })
  }

  fn syncing(&self) -> Result<bool, EngineError> {
    let status = self.eth.syncing().map_err(|e| map_rpc_err(&e))?;
    Ok(matches!(status, SyncStatus::Info(_)))
  }

  fn logs(&self, block_number: u64) -> BoxFuture<'_, Result<Vec<RpcLog>, EngineError>> {
    Box::pin(async move {
      // Match kadena-reth (reth 1.8.1): eth_getLogs for a block beyond head
      // returns an empty list rather than an error, so chainweb-node's SPV
      // route produces the recorded 404 InvalidTransactionIndex response.
      if self
        .eth
        .block_by_number(AlloyBlockTag::Number(block_number), false)
        .await
        .map_err(|e| map_rpc_err(&e))?
        .is_none()
      {
        return Ok(Vec::new());
      }
      let filter = Filter::new().from_block(block_number).to_block(block_number);
      let entries = self.filter.logs(filter).await.map_err(|e| map_rpc_err(&e))?;
      Ok(
        entries
          .into_iter()
          .map(|log| RpcLog {
            address: log.address(),
            topics: log.topics().to_vec(),
            data: log.data().data.clone(),
            transaction_index: log.transaction_index,
          })
          .collect(),
      )
    })
  }
}

//! Persistent keep-alive payload job wrapper for Chainweb mining on stock `reth`.
//!
//! Chainweb requests payload construction on a parent header via
//! `forkchoiceUpdatedV3` and may mine that parent well past Ethereum's 12 s
//! slot deadline, polling `getPayloadV4` repeatedly as the mempool fills.
//! Stock `BasicPayloadJob` expires at its deadline and returns
//! `KeepPayloadJobAlive::No` on `resolve_kind`. Wrapping it keeps jobs alive
//! across `getPayloadV4` calls while capping concurrent jobs in a bounded FIFO
//! queue so abandoned forks are reaped cleanly without patching `reth`.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{
  Arc, Mutex,
  atomic::{AtomicBool, Ordering},
};
use std::task::{Context, Poll};
use std::time::Duration;

use reth_basic_payload_builder::{BasicPayloadJobGenerator, BasicPayloadJobGeneratorConfig};
use reth_ethereum::provider::CanonStateNotification;
use reth_ethereum::{
  EthPrimitives, TransactionSigned,
  chainspec::ChainSpec,
  evm::primitives::{ConfigureEvm, NextBlockEnvAttributes},
  node::{
    EthEngineTypes,
    api::{NodeTypes, node::FullNodeTypes},
    builder::{BuilderContext, components::PayloadServiceBuilder},
    core::cli::config::PayloadBuilderConfig,
  },
  pool::{PoolTransaction, TransactionPool},
  provider::CanonStateSubscriptions,
};
use reth_ethereum_payload_builder::{EthereumBuilderConfig, EthereumPayloadBuilder};
use reth_payload_builder::{
  BuildNewPayload, KeepPayloadJobAlive, PayloadBuilderError, PayloadBuilderHandle, PayloadBuilderService, PayloadId,
  PayloadJob, PayloadJobGenerator, PayloadKind,
};

/// Maximum concurrent payload jobs kept alive per chain before the oldest is
/// cancelled and reaped by [`PayloadBuilderService`].
const MAX_ACTIVE_PAYLOAD_JOBS: usize = 16;

/// Rebuild cadence for in-progress payload jobs.
const REBUILD_INTERVAL: Duration = Duration::from_secs(1);

/// Effectively unbounded deadline so jobs do not expire on Ethereum's 12 s slot
/// timer while Chainweb is mining a parent.
const PERSISTENT_DEADLINE: Duration = Duration::from_hours(8760);

/// Wraps a [`PayloadJob`] so `resolve_kind` always returns
/// [`KeepPayloadJobAlive::Yes`] and eviction cancels the job cleanly.
pub(crate) struct PersistentPayloadJob<J> {
  inner: J,
  cancelled: Arc<AtomicBool>,
}

impl<J> Future for PersistentPayloadJob<J>
where
  J: Future<Output = Result<(), PayloadBuilderError>> + Unpin,
{
  type Output = Result<(), PayloadBuilderError>;

  fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
    let this = self.get_mut();
    if this.cancelled.load(Ordering::Relaxed) {
      return Poll::Ready(Ok(()));
    }
    Pin::new(&mut this.inner).poll(cx)
  }
}

impl<J> PayloadJob for PersistentPayloadJob<J>
where
  J: PayloadJob + Unpin,
{
  type PayloadAttributes = J::PayloadAttributes;
  type ResolvePayloadFuture = J::ResolvePayloadFuture;
  type BuiltPayload = J::BuiltPayload;

  fn best_payload(&self) -> Result<Self::BuiltPayload, PayloadBuilderError> {
    self.inner.best_payload()
  }

  fn payload_attributes(&self) -> Result<Self::PayloadAttributes, PayloadBuilderError> {
    self.inner.payload_attributes()
  }

  fn payload_timestamp(&self) -> Result<u64, PayloadBuilderError> {
    self.inner.payload_timestamp()
  }

  fn resolve_kind(&mut self, kind: PayloadKind) -> (Self::ResolvePayloadFuture, KeepPayloadJobAlive) {
    let (fut, _) = self.inner.resolve_kind(kind);
    (fut, KeepPayloadJobAlive::Yes)
  }
}

/// Wraps a [`PayloadJobGenerator`] to produce [`PersistentPayloadJob`]s and
/// evict the oldest job once more than `max_jobs` are active.
pub(crate) struct PersistentPayloadJobGenerator<G> {
  inner: G,
  active: Mutex<VecDeque<(PayloadId, Arc<AtomicBool>)>>,
  max_jobs: usize,
}

impl<G> PersistentPayloadJobGenerator<G> {
  fn new(inner: G, max_jobs: usize) -> Self {
    Self {
      inner,
      active: Mutex::new(VecDeque::with_capacity(max_jobs)),
      max_jobs: max_jobs.max(1),
    }
  }
}

impl<G> PayloadJobGenerator for PersistentPayloadJobGenerator<G>
where
  G: PayloadJobGenerator,
  G::Job: Unpin,
{
  type Job = PersistentPayloadJob<G::Job>;

  fn new_payload_job(
    &self,
    input: BuildNewPayload<<Self::Job as PayloadJob>::PayloadAttributes>,
    id: PayloadId,
  ) -> Result<Self::Job, PayloadBuilderError> {
    let inner = self.inner.new_payload_job(input, id)?;
    let cancelled = Arc::new(AtomicBool::new(false));
    if let Ok(mut queue) = self.active.lock() {
      queue.push_back((id, Arc::clone(&cancelled)));
      while queue.len() > self.max_jobs {
        if let Some((_, old)) = queue.pop_front() {
          old.store(true, Ordering::Relaxed);
        }
      }
    }
    Ok(PersistentPayloadJob { inner, cancelled })
  }

  fn on_new_state<N: reth_ethereum::node::api::NodePrimitives>(&mut self, new_state: CanonStateNotification<N>) {
    self.inner.on_new_state(new_state);
  }
}

/// Payload service builder using stock [`EthereumPayloadBuilder`] with empty
/// `extra_data`, 30M desired gas limit, 1 s rebuild cadence, and persistent
/// keep-alive jobs.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct KadenaPayloadServiceBuilder;

impl<Node, Pool, Evm> PayloadServiceBuilder<Node, Pool, Evm> for KadenaPayloadServiceBuilder
where
  Node: FullNodeTypes<Types: NodeTypes<Payload = EthEngineTypes, ChainSpec = ChainSpec, Primitives = EthPrimitives>>,
  Pool: TransactionPool<Transaction: PoolTransaction<Consensus = TransactionSigned>> + Unpin + 'static,
  Evm: ConfigureEvm<Primitives = EthPrimitives, NextBlockEnvCtx = NextBlockEnvAttributes> + 'static,
{
  fn spawn_payload_builder_service(
    self,
    ctx: &BuilderContext<Node>,
    pool: Pool,
    evm_config: Evm,
  ) -> impl Future<Output = eyre::Result<PayloadBuilderHandle<<Node::Types as NodeTypes>::Payload>>> + Send {
    // Empty `extra_data` (do not set reth's default version string), 30M gas
    // limit from `EthereumBuilderConfig::new()`.
    let payload_builder =
      EthereumPayloadBuilder::new(ctx.provider().clone(), pool, evm_config, EthereumBuilderConfig::new());

    let conf = ctx.payload_builder_config();
    let job_config = BasicPayloadJobGeneratorConfig::default()
      .interval(REBUILD_INTERVAL)
      .deadline(PERSISTENT_DEADLINE)
      .max_payload_tasks(conf.max_payload_tasks());

    let basic = BasicPayloadJobGenerator::with_builder(
      ctx.provider().clone(),
      ctx.task_executor().clone(),
      job_config,
      payload_builder,
    );
    let generator = PersistentPayloadJobGenerator::new(basic, MAX_ACTIVE_PAYLOAD_JOBS);
    let (service, handle) = PayloadBuilderService::new(generator, ctx.provider().canonical_state_stream());
    ctx
      .task_executor()
      .spawn_critical_task("kadena payload builder service", service);
    std::future::ready(Ok(handle))
  }
}

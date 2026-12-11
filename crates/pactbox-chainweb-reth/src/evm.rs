//! Kadena EVM factory and executor builder on stock `reth` + `evm2`, with
//! the active hardfork's precompile set and Kadena's SHA-512/256 precompile
//! at `0x0000...0420` ([`kadena_precompiles`]).

use evm2::{BaseEvmTypes, SpecId};
use pactbox_chainweb_evm::kadena_precompiles;
use reth_ethereum::{
  EthPrimitives,
  chainspec::ChainSpec,
  evm::{EthEvmConfig, EvmFactory},
  node::{
    api::{FullNodeTypes, NodeTypes},
    builder::{BuilderContext, components::ExecutorBuilder},
  },
};

/// Stock Ethereum EVM factory with Kadena's `0x420` SHA-512/256 precompile.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct KadenaEvmFactory;

impl EvmFactory for KadenaEvmFactory {
  type Types = BaseEvmTypes;
  type SpecId = SpecId;

  fn spec_id(&self, spec: SpecId) -> SpecId {
    spec
  }

  fn tx_registry(&self, spec: SpecId) -> evm2::registry::TxRegistry<BaseEvmTypes, evm2::TxResult<BaseEvmTypes>> {
    evm2::ethereum::ethereum_tx_registry(spec)
  }

  fn precompiles(&self, spec: SpecId) -> evm2::Precompiles<BaseEvmTypes> {
    kadena_precompiles(spec)
  }
}

/// Builds a stock `EthEvmConfig` wired with [`KadenaEvmFactory`].
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct KadenaExecutorBuilder;

impl<Node> ExecutorBuilder<Node> for KadenaExecutorBuilder
where
  Node: FullNodeTypes<Types: NodeTypes<ChainSpec = ChainSpec, Primitives = EthPrimitives>>,
{
  type EVM = EthEvmConfig<ChainSpec, KadenaEvmFactory>;

  fn build_evm(self, ctx: &BuilderContext<Node>) -> impl std::future::Future<Output = eyre::Result<Self::EVM>> + Send {
    std::future::ready(Ok(EthEvmConfig::new_with_evm_factory(
      ctx.chain_spec(),
      KadenaEvmFactory,
    )))
  }
}

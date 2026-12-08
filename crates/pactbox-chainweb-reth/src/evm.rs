//! Kadena EVM factory and executor builder on stock `reth` + `evm2`.
//!
//! Installs the active hardfork's full base precompile set (`Precompiles::base(spec)`)
//! — preserving Prague, Osaka, and any later hardfork precompiles — and adds
//! Kadena's SHA-512/256 precompile at `0x0000...0420` backed by
//! `pactbox_crypto::sha512_256`.

use alloy_primitives::Bytes;
use evm2::{
  BaseEvmTypes, SpecId,
  evm::precompile::PrecompileOutput,
  precompiles::{Precompile, PrecompileId},
};
use pactbox_chainweb_evm::{SHA512_256_PRECOMPILE_ADDRESS, sha512_256_precompile_gas};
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
    let mut precompiles = evm2::Precompiles::base(spec);
    precompiles.as_map_mut().insert(Precompile::new(
      SHA512_256_PRECOMPILE_ADDRESS,
      PrecompileId::custom("kadena-sha512-256"),
      |evm, message, gas| {
        let input = evm.message_input(message);
        let cost = sha512_256_precompile_gas(input.len());
        gas.spend(cost)?;
        let digest = pactbox_crypto::sha512_256(&[input]);
        Ok(PrecompileOutput::new(Bytes::copy_from_slice(&digest)))
      },
    ));
    precompiles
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

//! Kadena's EVM precompiles: the hardfork's own set with the SHA-512/256
//! precompile at `0x0420`, for every engine that executes Kadena EVM
//! blocks (the simulator and embedded reth).

use alloy_primitives::Bytes;
use evm2::{
  BaseEvmTypes, SpecId,
  evm::precompile::PrecompileOutput,
  precompiles::{Precompile, PrecompileId},
};

use crate::{SHA512_256_PRECOMPILE_ADDRESS, sha512_256_precompile_gas};

/// `evm2`'s base precompile set for `spec` with Kadena's `0x0420`
/// SHA-512/256 precompile backed by `pactbox_crypto::sha512_256`.
#[must_use]
pub fn kadena_precompiles(spec: SpecId) -> evm2::Precompiles<BaseEvmTypes> {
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

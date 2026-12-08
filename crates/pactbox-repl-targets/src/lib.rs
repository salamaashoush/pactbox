//! Native multi-target REPL runtimes (`kadena`, `kadena-zk`, `midnight`,
//! `zk-circuit`) plugged into `pactbox-repl` via [`ReplTargetFactory`].
//!
//! This crate intentionally lives outside `pactbox-repl`, `pactbox-bindings`,
//! and all `wasm32` crates so browser bundles carry zero Groth16 proving or
//! Midnight simulator weight.

mod kadena_l1;
mod kadena_zk;
mod lower_util;
mod midnight;

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use moonproof_ir::MoonIr;
use moonproof_simulator::ZkirVerifier;
use pactbox_repl::{LoadAction, ReplTargetFactory, ReplTargetRuntime, TargetRuntimeError, TargetRuntimeOptions};
use pactbox_target::TargetId;
use pactbox_vm::Machine;
use pactbox_zk_kadena::Groth16Keys;

pub use kadena_l1::KadenaL1Runtime;
pub use kadena_zk::KadenaZkRuntime;
pub use midnight::MidnightRuntime;
pub use pactbox_target::emit_kadena;

/// Thread-safe compilation and proving-key cache shared across parallel
/// `pact test` worker sessions spawned by [`DefaultTargetFactory`].
#[derive(Debug, Default)]
pub struct SharedTargetCache {
  pub(crate) moon_ir: BTreeMap<[u8; 32], Arc<MoonIr>>,
  pub(crate) zkir_verifiers: BTreeMap<[u8; 32], Arc<ZkirVerifier>>,
  pub(crate) groth16_keys: BTreeMap<(String, String), Arc<Groth16Keys>>,
}

/// Default native [`ReplTargetFactory`] dispatching `kadena`, `kadena-zk`,
/// `zk-circuit`, and `midnight` sessions with shared compilation caches.
#[derive(Clone, Debug, Default)]
pub struct DefaultTargetFactory {
  cache: Arc<RwLock<SharedTargetCache>>,
}

impl DefaultTargetFactory {
  /// Creates a new factory with an empty shared compilation cache.
  #[must_use]
  pub fn new() -> Self {
    Self {
      cache: Arc::new(RwLock::new(SharedTargetCache::default())),
    }
  }
}

impl ReplTargetFactory for DefaultTargetFactory {
  fn create(&self, options: &TargetRuntimeOptions) -> Box<dyn ReplTargetRuntime> {
    match options.target.as_str() {
      TargetId::KADENA => Box::new(KadenaL1Runtime::new(options.clone())),
      TargetId::KADENA_ZK | TargetId::ZK_CIRCUIT => {
        Box::new(KadenaZkRuntime::new(options.clone(), Arc::clone(&self.cache)))
      },
      TargetId::MIDNIGHT => Box::new(MidnightRuntime::new(options.clone(), Arc::clone(&self.cache))),
      _ => Box::new(UnknownTargetRuntime {
        target: options.target.clone(),
      }),
    }
  }
}

struct UnknownTargetRuntime {
  target: TargetId,
}

impl ReplTargetRuntime for UnknownTargetRuntime {
  fn target_id(&self) -> &TargetId {
    &self.target
  }

  fn on_load_pact(&mut self, _m: &mut Machine, _path: &str, _source: &str) -> Result<LoadAction, TargetRuntimeError> {
    Err(TargetRuntimeError::unsupported(format!(
      "unknown target `{}` (expected one of: kadena, kadena-zk, midnight, zk-circuit)",
      self.target
    )))
  }
}

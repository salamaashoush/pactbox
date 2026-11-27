//! The modules a deploy's target already has, as lowering sees them: what
//! the project's and its dependencies' files are bound and checked against
//! before anything is sent. Nothing here is evaluated; hashes come from
//! the chain's own probes.

use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_api::PactRpc;
use kda_pact_ir::ModuleData;
use kda_pact_network::LocalPackage;
use kda_pact_repl::check::{Host, analyze};
use kda_pact_typecheck::ModuleInterface;
use kda_pact_value::ModuleName;

#[derive(Clone, Debug, Default)]
pub struct TargetModules {
  modules: BTreeMap<ModuleName, ModuleData>,
  /// The interfaces of modules defined from code, with their docs and
  /// inferred types.
  interfaces: BTreeMap<ModuleName, ModuleInterface>,
}

impl Host for TargetModules {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

impl TargetModules {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// What every Chainweb network has: the development genesis's modules
  /// (the fungible interfaces, `coin`, the gas payer, `ns`), then
  /// `prelude`'s, as a local network installs them and mainnet has them.
  ///
  /// # Errors
  ///
  /// A genesis request that does not build.
  pub fn development(prelude: &[LocalPackage]) -> Result<Self, String> {
    let mut out = Self::new();
    let genesis = kda_pact_network::genesis::development().map_err(|e| e.to_string())?;
    let codes = genesis.iter().filter_map(|(_, tx)| match &tx.payload.rpc {
      PactRpc::Exec(e) => Some(e.code.clone()),
      PactRpc::Continuation(_) => None,
    });
    let prelude = prelude.iter().flat_map(|p| p.files.iter().map(|f| f.code.clone()));
    for code in codes.chain(prelude) {
      out.define(&code);
    }
    Ok(out)
  }

  /// Adds the modules and interfaces `code` defines, lowered against those
  /// already here.
  pub fn define(&mut self, code: &str) {
    for m in analyze("target.pact", code, self).modules {
      self.insert(m.data);
      self.interfaces.insert(m.interface.name.clone(), m.interface);
    }
  }

  pub fn insert(&mut self, module: ModuleData) {
    self.interfaces.remove(module.name());
    self.modules.insert(module.name().clone(), module);
  }

  /// The interface of the module `name`; declared types only for a module
  /// inserted without its code.
  #[must_use]
  pub fn interface(&self, name: &ModuleName) -> Option<ModuleInterface> {
    self
      .interfaces
      .get(name)
      .cloned()
      .or_else(|| Some(ModuleInterface::new(self.modules.get(name)?, &[], None)))
  }

  #[must_use]
  pub fn contains(&self, name: &ModuleName) -> bool {
    self.modules.contains_key(name)
  }
}

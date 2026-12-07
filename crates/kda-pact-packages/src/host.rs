//! A project's packages as the checker sees them (`pact check`, the type
//! checker, the editor): every package module lowered at its home
//! namespace, and each package's directory for `(load "@name/...")`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_ir::ModuleData;
use kda_pact_network::prelude;
use kda_pact_project::TargetModules;
use kda_pact_repl::check::{BindError, Host, bind_file};
use kda_pact_value::{ModuleName, NamespaceName, Text};

use crate::project::roots;
use crate::resolve::Resolution;
use crate::units::{UnitError, binding, units};

#[derive(Clone, Debug, Default)]
pub struct PackageHost {
  packages: BTreeMap<String, String>,
  modules: TargetModules,
}

impl PackageHost {
  /// # Errors
  ///
  /// A package file, or an on-chain module's code, that does not lower.
  pub fn new(resolution: &Resolution) -> Result<Self, UnitError> {
    let modules = TargetModules::development(&prelude()).map_err(|error| UnitError::Read {
      package: "genesis".to_owned(),
      path: String::new(),
      error,
    })?;
    let mut host = Self {
      packages: roots(resolution)
        .into_iter()
        .map(|(name, dir)| (name, dir.to_string_lossy().into_owned()))
        .collect(),
      modules,
    };
    let home = binding(resolution, &BTreeMap::new());
    for r in &resolution.packages {
      let lowered: Vec<ModuleData> = if r.package.is_some() {
        let only = BTreeSet::from([r.name().to_owned()]);
        units(resolution, &only, &home, &host)?
          .into_iter()
          .flat_map(|u| u.file.modules)
          .collect()
      } else {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for m in r.modules.iter().filter(|m| seen.insert(m.name.clone())) {
          let namespace = m.name.split_once('.').map(|(ns, _)| NamespaceName(Text::from(ns)));
          let file = bind_file(&m.name, &m.code, &host, namespace.as_ref(), &home).map_err(|error: BindError| {
            UnitError::Bind {
              package: r.name().to_owned(),
              path: m.name.clone(),
              error,
            }
          })?;
          out.extend(file.modules);
        }
        out
      };
      for m in lowered {
        host.modules.insert(m);
      }
    }
    Ok(host)
  }
}

impl Host for PackageHost {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.module(name)
  }

  fn read(&self, path: &str) -> Option<Arc<str>> {
    std::fs::read_to_string(path).ok().map(Arc::from)
  }

  fn packages(&self) -> &BTreeMap<String, String> {
    &self.packages
  }
}

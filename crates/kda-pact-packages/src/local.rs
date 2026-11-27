//! What a local network installs for `[networks.local] packages`: each
//! named package and what it depends on, at their home namespaces, as the
//! network's install hook (`kda_pact_network::LocalPackage`) takes them,
//! after the prelude when it is on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kda_pact_api::{PactRpc, parse_yaml};
use kda_pact_ir::ModuleData;
use kda_pact_network::{LocalFile, LocalPackage};
use kda_pact_project::{Code, Data, DataSource, Package, When};
use kda_pact_repl::check::{Host, analyze, bind_file};
use kda_pact_value::{Field, KeySetName, ModuleName, NamespaceName, Object, PactValue, Text};

use crate::resolve::{Resolution, Resolved};
use crate::units::{binding, units};

/// The modules a fresh local network has: Chainweb's development genesis,
/// then `prelude` when it is installed.
struct Local {
  modules: BTreeMap<ModuleName, ModuleData>,
}

impl Host for Local {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.modules.get(name).cloned()
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

impl Local {
  fn new(prelude: &[LocalPackage]) -> Result<Self, String> {
    let mut local = Self {
      modules: BTreeMap::new(),
    };
    let genesis = kda_pact_network::genesis::development().map_err(|e| e.to_string())?;
    let codes = genesis.iter().filter_map(|(_, tx)| match &tx.payload.rpc {
      PactRpc::Exec(e) => Some(e.code.clone()),
      PactRpc::Continuation(_) => None,
    });
    let prelude = prelude.iter().flat_map(|p| p.files.iter().map(|f| f.code.clone()));
    for code in codes.chain(prelude) {
      local.define(&code);
    }
    Ok(local)
  }

  fn define(&mut self, code: &str) {
    for m in analyze("genesis.pact", code, self).modules {
      self.modules.insert(m.data.name().clone(), m.data);
    }
  }
}

fn ns(s: &str) -> NamespaceName {
  NamespaceName(Text::from(s))
}

/// The message data a package's files read, as a local install fills it.
fn data(package: &Package) -> Result<PactValue, String> {
  let mut fields = Vec::new();
  for (key, source) in &package.data {
    let value = match source {
      DataSource::Namespace => PactValue::String(Text::from(package.namespace.as_str())),
      DataSource::Keyset(k) => PactValue::String(Text::from(format!("{}.{k}", package.namespace))),
      DataSource::Value(j) => {
        PactValue::from_json(j).ok_or_else(|| format!("{}: `{key}` is not Pact data", package.name))?
      },
    };
    fields.push((Field(Text::from(key.as_str())), value));
  }
  Ok(PactValue::Object(Arc::new(Object::from_fields(fields))))
}

/// The package's install-time `[[package.deploy]]` steps, after its files.
fn steps(r: &Resolved, package: &Package, root: &Path, base: &PactValue) -> Result<Vec<LocalFile>, String> {
  let mut out = Vec::new();
  for step in package.deploy.iter().filter(|s| s.when != When::Upgrade) {
    let code = match &step.code {
      Code::Inline(c) => c.clone(),
      Code::File(f) => std::fs::read_to_string(root.join(f)).map_err(|e| format!("{}/{f}: {e}", r.name()))?,
    };
    let data = match &step.data {
      None => base.clone(),
      Some(Data::Inline(j)) => {
        PactValue::from_json(j).ok_or_else(|| format!("{}: step `{}` data", r.name(), step.name))?
      },
      Some(Data::File(f)) => {
        let text = std::fs::read_to_string(root.join(f)).map_err(|e| format!("{}/{f}: {e}", r.name()))?;
        let json = parse_yaml(&text).map_err(|e| format!("{}/{f}: {e}", r.name()))?;
        PactValue::from_json(&json).ok_or_else(|| format!("{}/{f}: not Pact data", r.name()))?
      },
    };
    out.push(LocalFile {
      name: format!("{} step {}", r.name(), step.name),
      code: format!("(namespace \"{}\")\n{code}", package.namespace),
      data,
    });
  }
  Ok(out)
}

/// The packages `names` and their dependencies, in resolution order: an
/// on-chain dependency from its code unless `prelude` already installs
/// that module, every other one from its files.
///
/// # Errors
///
/// A package file that does not lower over the local network's modules,
/// unreadable deploy-step files or data, or a keyset name that is not one.
pub fn local_packages(
  resolution: &Resolution,
  names: &[String],
  prelude: &[LocalPackage],
) -> Result<Vec<LocalPackage>, String> {
  let wanted = closure(resolution, names);
  let mut local = Local::new(prelude)?;
  let home = binding(resolution, &BTreeMap::new());
  let mut out = Vec::new();
  for r in resolution.packages.iter().filter(|r| wanted.contains(r.name())) {
    if let (Some(package), Some(root)) = (&r.package, &r.root) {
      let only = BTreeSet::from([r.name().to_owned()]);
      let base = data(package)?;
      let mut files = Vec::new();
      for unit in units(resolution, &only, &home, &local).map_err(|e| e.to_string())? {
        for m in &unit.file.modules {
          local.modules.insert(m.name().clone(), m.clone());
        }
        files.push(LocalFile {
          name: format!("{}/{}", unit.package, unit.path),
          code: format!("(namespace \"{}\")\n{}", package.namespace, unit.file.text),
          data: base.clone(),
        });
      }
      files.extend(steps(r, package, root, &base)?);
      let keysets = package
        .keysets
        .keys()
        .map(|k| {
          let full = format!("{}.{k}", package.namespace);
          KeySetName::parse(&full).ok_or_else(|| format!("{}: `{full}` is not a keyset name", r.name()))
        })
        .collect::<Result<_, _>>()?;
      out.push(LocalPackage {
        namespace: ns(&package.namespace),
        root_keysets: Vec::new(),
        keysets,
        files,
      });
    } else {
      let mut seen = BTreeSet::new();
      for m in r.modules.iter().filter(|m| seen.insert(m.name.clone())) {
        let Some((namespace, _)) = m.name.split_once('.') else {
          continue;
        };
        let name = ModuleName::new(m.name.split_once('.').map_or("", |(_, n)| n), Some(ns(namespace)));
        if local.modules.contains_key(&name) {
          continue;
        }
        let file = bind_file(&m.name, &m.code, &local, Some(&ns(namespace)), &home).map_err(|e| e.to_string())?;
        for module in file.modules {
          local.modules.insert(module.name().clone(), module);
        }
        out.push(LocalPackage {
          namespace: ns(namespace),
          root_keysets: Vec::new(),
          keysets: Vec::new(),
          files: vec![LocalFile {
            name: format!("{} {}", r.name(), m.name),
            code: format!("(namespace \"{namespace}\")\n{}", m.code),
            data: PactValue::Object(Arc::new(Object::default())),
          }],
        });
      }
    }
  }
  Ok(out)
}

/// `names` and everything they depend on.
fn closure(resolution: &Resolution, names: &[String]) -> BTreeSet<String> {
  let by_name: BTreeMap<&str, &Resolved> = resolution.packages.iter().map(|r| (r.name(), r)).collect();
  let mut out = BTreeSet::new();
  let mut stack: Vec<&str> = names.iter().map(String::as_str).collect();
  while let Some(n) = stack.pop() {
    if out.insert(n.to_owned())
      && let Some(r) = by_name.get(n)
    {
      stack.extend(r.locked.dependencies.iter().map(String::as_str));
    }
  }
  out
}

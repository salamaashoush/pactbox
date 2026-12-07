//! Deploy units: every contract file of the packages a network receives,
//! bound to that network's namespaces and proven by the checker's hash
//! check (`kda_pact_repl::check::bind_file`), in an order where each file
//! comes after the files defining what it uses.
//!
//! The lowering environment is the planner's: a check [`Host`] answering
//! for modules already on the target. Nothing is evaluated.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use kda_pact_api::parse_yaml;
use kda_pact_ir::ModuleData;
use kda_pact_ir::bind::Binding;
use kda_pact_project::{Code, Data, DependencyUnit, DeployStep, When, glob_matches};
use kda_pact_repl::check::{BindError, BoundFile, Host, bind_file};
use kda_pact_value::{ModuleName, NamespaceName, Text};

use crate::resolve::{Resolution, Resolved, declared};

/// One contract file as it is sent to a network.
#[derive(Clone, Debug)]
pub struct Unit {
  pub package: String,
  /// Within the package, with `/` separators.
  pub path: String,
  /// Where its home namespace is bound on the network.
  pub namespace: NamespaceName,
  pub file: BoundFile,
}

#[derive(Debug)]
pub enum UnitError {
  Read {
    package: String,
    path: String,
    error: String,
  },
  Bind {
    package: String,
    path: String,
    error: BindError,
  },
}

impl fmt::Display for UnitError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Read { package, path, error } => write!(f, "{package}/{path}: {error}"),
      Self::Bind { package, path, error } => write!(f, "{package}/{path}: {error}"),
    }
  }
}

impl std::error::Error for UnitError {}

/// The binding a network's `bind` table implies over `resolution`: each
/// package's home namespace to its target (itself when unbound), with the
/// package's declared keysets and its modules as the names literals may
/// use.
#[must_use]
pub fn binding(resolution: &Resolution, bind: &BTreeMap<String, String>) -> Binding {
  let mut names: BTreeMap<String, BTreeSet<Text>> = BTreeMap::new();
  for r in &resolution.packages {
    let Some(package) = &r.package else { continue };
    let entry = names.entry(package.namespace.clone()).or_default();
    entry.extend(package.keysets.keys().map(|k| Text::from(k.as_str())));
    if let Ok(modules) = declared(r) {
      let prefix = format!("{}.", package.namespace);
      entry.extend(modules.iter().filter_map(|m| m.strip_prefix(&prefix)).map(Text::from));
    }
  }
  let mut b = Binding::new();
  for (home, names) in names {
    let target = bind.get(&home).cloned().unwrap_or_else(|| home.clone());
    b.bind(
      NamespaceName(Text::from(home)),
      NamespaceName(Text::from(target)),
      names,
    );
  }
  b
}

/// What the units see: the target's modules, and those of the files bound
/// so far.
struct Chained<'h> {
  target: &'h dyn Host,
  bound: BTreeMap<ModuleName, ModuleData>,
}

impl Host for Chained<'_> {
  fn module(&self, name: &ModuleName) -> Option<ModuleData> {
    self.bound.get(name).cloned().or_else(|| self.target.module(name))
  }

  fn read(&self, _: &str) -> Option<Arc<str>> {
    None
  }
}

/// The units of `packages` (names of packages the network receives) in
/// resolution order, each package's files ordered by what they use.
///
/// # Errors
///
/// A file that cannot be read or does not bind: it does not lower (a module
/// it uses is on neither the target nor an earlier file), or its rewritten
/// text lowers to another module.
pub fn units(
  resolution: &Resolution,
  packages: &BTreeSet<String>,
  binding: &Binding,
  target: &dyn Host,
) -> Result<Vec<Unit>, UnitError> {
  let mut host = Chained {
    target,
    bound: BTreeMap::new(),
  };
  let mut out = Vec::new();
  for r in resolution.packages.iter().filter(|r| packages.contains(r.name())) {
    for unit in package_units(r, binding, &host)? {
      for m in &unit.file.modules {
        host.bound.insert(m.name().clone(), m.clone());
      }
      out.push(unit);
    }
  }
  Ok(out)
}

/// A package's files, each bound once every module it lacks that a sibling
/// defines has been bound; a file lacking only what no sibling defines
/// fails as it is.
fn package_units(r: &Resolved, binding: &Binding, outer: &Chained<'_>) -> Result<Vec<Unit>, UnitError> {
  let (Some(package), Some(tree), Some(root)) = (&r.package, &r.tree, &r.root) else {
    return Ok(Vec::new());
  };
  let home = NamespaceName(Text::from(package.namespace.as_str()));
  let namespace = binding.target(&home).cloned().unwrap_or(home);
  let mut pending: Vec<(String, String)> = Vec::new();
  for (path, _) in &tree.files {
    if package.contracts.iter().any(|g| glob_matches(g, path)) {
      let text = std::fs::read_to_string(root.join(path)).map_err(|e| UnitError::Read {
        package: r.name().to_owned(),
        path: path.clone(),
        error: e.to_string(),
      })?;
      pending.push((path.clone(), text));
    }
  }
  let mut host = Chained {
    target: outer,
    bound: BTreeMap::new(),
  };
  let mut out = Vec::new();
  while !pending.is_empty() {
    let mut deferred = Vec::new();
    let mut progressed = false;
    for (path, text) in pending {
      match bind_file(&path, &text, &host, Some(&namespace), binding) {
        Ok(file) => {
          for m in &file.modules {
            host.bound.insert(m.name().clone(), m.clone());
          }
          out.push(Unit {
            package: r.name().to_owned(),
            path,
            namespace: namespace.clone(),
            file,
          });
          progressed = true;
        },
        Err(e) if e.lacks_module() => deferred.push((path, text, e)),
        Err(error) => {
          return Err(UnitError::Bind {
            package: r.name().to_owned(),
            path,
            error,
          });
        },
      }
    }
    if !progressed {
      if let Some((path, _, error)) = deferred.into_iter().next() {
        return Err(UnitError::Bind {
          package: r.name().to_owned(),
          path,
          error,
        });
      }
      break;
    }
    pending = deferred.into_iter().map(|(p, t, _)| (p, t)).collect();
  }
  Ok(out)
}

/// The deploy's view of the packages a network receives, in resolution
/// order: each contract file unbound, with its package's home namespace,
/// data, keysets and declared names, for the planner to bind once it knows
/// where each namespace goes.
///
/// # Errors
///
/// A file that cannot be read.
pub fn dependency_units(
  resolution: &Resolution,
  packages: &BTreeSet<String>,
) -> Result<Vec<DependencyUnit>, UnitError> {
  let mut out = Vec::new();
  for r in resolution.packages.iter().filter(|r| packages.contains(r.name())) {
    let (Some(package), Some(tree), Some(root)) = (&r.package, &r.tree, &r.root) else {
      continue;
    };
    let read_error = |path: &str, error: String| UnitError::Read {
      package: r.name().to_owned(),
      path: path.to_owned(),
      error,
    };
    let prefix = format!("{}.", package.namespace);
    let mut names: Vec<String> = package.keysets.keys().cloned().collect();
    names.extend(
      declared(r)
        .map_err(|e| read_error("", e.to_string()))?
        .iter()
        .filter_map(|m| m.strip_prefix(&prefix).map(str::to_owned)),
    );
    let mut deploy = Vec::new();
    for step in package.deploy.iter().filter(|s| s.when != When::Upgrade) {
      let code = match &step.code {
        Code::Inline(c) => Code::Inline(c.clone()),
        Code::File(f) => {
          let text = std::fs::read_to_string(root.join(f)).map_err(|e| read_error(f, e.to_string()))?;
          Code::Inline(text)
        },
      };
      let data = match &step.data {
        None => None,
        Some(Data::Inline(j)) => Some(Data::Inline(j.clone())),
        Some(Data::File(f)) => {
          let text = std::fs::read_to_string(root.join(f)).map_err(|e| read_error(f, e.to_string()))?;
          let json = parse_yaml(&text).map_err(|e| read_error(f, e.to_string()))?;
          Some(Data::Inline(json))
        },
      };
      deploy.push(DeployStep {
        code,
        data,
        ..step.clone()
      });
    }
    let start = out.len();
    for (path, _) in &tree.files {
      if !package.contracts.iter().any(|g| glob_matches(g, path)) {
        continue;
      }
      let text = std::fs::read_to_string(root.join(path)).map_err(|e| read_error(path, e.to_string()))?;
      out.push(DependencyUnit {
        package: r.name().to_owned(),
        home: package.namespace.clone(),
        path: path.clone(),
        text,
        data: package.data.clone(),
        keysets: package.keysets.clone(),
        names: names.clone(),
        deploy: Vec::new(),
      });
    }
    if let Some(last) = out.get_mut(start..).and_then(|s| s.last_mut()) {
      last.deploy = deploy;
    }
  }
  Ok(out)
}

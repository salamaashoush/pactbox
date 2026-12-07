//! A project's packages as the tools find them: its lock beside
//! `pact.toml`, the cache it reads (its own `vendor/` once vendored, else
//! the user's), and the nodes its on-chain dependencies are read from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kda_pact_network::prelude;
use kda_pact_project::{Manifest, NetworkKind, PlanInput, TargetModules};

use crate::cache::Cache;
use crate::local::local_packages;
use crate::lock::{LOCK, Lock};
use crate::resolve::{Resolution, ResolveError, from_lock};
use crate::units::{binding, dependency_units, units};

/// The directory `pact vendor` writes, a cache in the project.
pub const VENDOR: &str = "vendor";

/// The service API of every remote network the manifest names, by network
/// id: where an on-chain dependency on that network is read from.
#[must_use]
pub fn nodes(manifest: &Manifest) -> BTreeMap<String, String> {
  manifest
    .networks
    .values()
    .filter_map(|n| match &n.kind {
      NetworkKind::Remote(r) => Some((r.network_id.clone(), r.url.clone())),
      NetworkKind::Local(_) => None,
    })
    .collect()
}

/// `vendor/` when the project has one, else the user's cache.
#[must_use]
pub fn cache_for(root: &Path) -> Option<Cache> {
  let vendor = root.join(VENDOR);
  if vendor.is_dir() {
    Some(Cache::new(vendor))
  } else {
    Cache::user()
  }
}

/// # Errors
///
/// A lock that cannot be read or parsed.
pub fn read_lock(root: &Path) -> Result<Option<Lock>, String> {
  let path = root.join(LOCK);
  match std::fs::read_to_string(&path) {
    Ok(text) => Lock::parse(&text).map(Some).map_err(|e| e.to_string()),
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
    Err(e) => Err(format!("{}: {e}", path.display())),
  }
}

/// # Errors
///
/// The lock cannot be written.
pub fn write_lock(root: &Path, lock: &Lock) -> Result<(), String> {
  let path = root.join(LOCK);
  std::fs::write(&path, lock.to_string()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The packages the project's lock pins, read without the network, or
/// nothing when it has no lock.
///
/// # Errors
///
/// As [`from_lock`], or a lock that cannot be read.
pub fn locked(root: &Path) -> Result<Option<Resolution>, String> {
  let Some(lock) = read_lock(root)? else {
    return Ok(None);
  };
  let cache = cache_for(root).ok_or("no cache directory; set PACT_HOME")?;
  from_lock(root, &lock, &cache)
    .map(Some)
    .map_err(|e: ResolveError| e.to_string())
}

/// Each package with files, by name, and the directory they are in: where
/// `(load "@name/...")` reads from.
#[must_use]
pub fn roots(resolution: &Resolution) -> BTreeMap<String, PathBuf> {
  resolution
    .packages
    .iter()
    .filter_map(|r| r.root.clone().map(|root| (r.name().to_owned(), root)))
    .collect()
}

/// What deploying the project to `network` takes from its packages: the
/// modules the network has (Chainweb's genesis, the prelude, the on-chain
/// dependencies' code, and on a local network the packages its install
/// puts there) and the files of the packages the network's `bind` moves,
/// which the deploy binds and sends.
///
/// # Errors
///
/// No such network, an unreadable lock or package file, or a local
/// install that does not lower.
pub fn plan_input(root: &Path, manifest: &Manifest, network: &str) -> Result<PlanInput, String> {
  let net = manifest
    .networks
    .get(network)
    .ok_or_else(|| format!("pact.toml has no network `{network}`"))?;
  let prelude = match &net.kind {
    NetworkKind::Local(l) if !l.prelude => Vec::new(),
    _ => prelude(),
  };
  let mut target = TargetModules::development(&prelude)?;
  let Some(resolution) = locked(root)? else {
    return Ok(PlanInput {
      target,
      dependencies: Vec::new(),
    });
  };
  for r in &resolution.packages {
    for m in &r.modules {
      target.define(&m.code);
    }
  }
  match &net.kind {
    NetworkKind::Local(l) => {
      for package in local_packages(&resolution, &l.packages, &prelude)? {
        for file in &package.files {
          target.define(&file.code);
        }
      }
    },
    NetworkKind::Remote(remote) => {
      let mut deployed_bind = BTreeMap::new();
      let mut deployed_pkgs = BTreeSet::new();
      for r in &resolution.packages {
        if let Some(package) = &r.package
          && !net.bind.contains_key(&package.namespace)
          && let Some(deployed) = package.deployed.get(&remote.network_id)
        {
          deployed_bind.insert(package.namespace.clone(), deployed.namespace.clone());
          deployed_pkgs.insert(r.name().to_owned());
        }
      }
      if !deployed_pkgs.is_empty() {
        let bind = binding(&resolution, &deployed_bind);
        for unit in units(&resolution, &deployed_pkgs, &bind, &target).map_err(|e| e.to_string())? {
          for m in unit.file.modules {
            target.insert(m);
          }
        }
      }
    },
  }
  let bound: BTreeSet<String> = resolution
    .packages
    .iter()
    .filter(|r| r.package.as_ref().is_some_and(|p| net.bind.contains_key(&p.namespace)))
    .map(|r| r.name().to_owned())
    .collect();
  let dependencies = dependency_units(&resolution, &bound).map_err(|e| e.to_string())?;
  Ok(PlanInput { target, dependencies })
}

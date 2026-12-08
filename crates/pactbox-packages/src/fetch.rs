//! The [`Fetch`] the tools use: git repositories through the [`Cache`],
//! and on-chain modules by `describe-module` over a node's `/local`
//! (`NodeApi`, paced by what the node says about its rate limit), each
//! chain of the network asked separately, the code kept in the cache.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pactbox_api::{Command, LocalOptions, ModuleDescription};
use pactbox_chainweb_sync::NodeApi;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_project::{Chains, GitPin};
use pactbox_value::{Object, PactValue};

use crate::cache::Cache;
use crate::resolve::{Checkout, Fetch, FetchedModule};

pub struct Fetcher {
  cache: Cache,
  /// The service API base URL of each network, by network id.
  nodes: BTreeMap<String, String>,
  apis: BTreeMap<String, NodeApi>,
}

impl Fetcher {
  #[must_use]
  pub fn new(cache: Cache, nodes: BTreeMap<String, String>) -> Self {
    Self {
      cache,
      nodes,
      apis: BTreeMap::new(),
    }
  }

  fn api(&mut self, network: &str) -> Result<&mut NodeApi, String> {
    let url = self
      .nodes
      .get(network)
      .ok_or_else(|| format!("no node for `{network}`: add a [networks] entry with its url and network-id"))?;
    Ok(
      self
        .apis
        .entry(network.to_owned())
        .or_insert_with(|| NodeApi::new(url, network)),
    )
  }
}

fn describe_command(network: &str, chain: ChainId, module: &str) -> Command {
  let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
  Command::local_read(
    network,
    &chain.to_string(),
    format!("(describe-module \"{module}\")"),
    PactValue::Object(Arc::new(Object::default())),
    i64::try_from(now).unwrap_or(i64::MAX),
  )
}

impl Fetch for Fetcher {
  fn git(&mut self, url: &str, pin: &GitPin) -> Result<Checkout, String> {
    self.cache.git(url, pin)
  }

  fn chain(&mut self, network: &str, modules: &[String]) -> Result<Vec<FetchedModule>, String> {
    let version = ChainwebVersion::by_name(network).ok_or_else(|| format!("unknown network `{network}`"))?;
    let chains: Vec<ChainId> = version.graph.chains().collect();
    let mut out = Vec::new();
    for module in modules {
      let mut seen: BTreeMap<(String, String), Vec<ChainId>> = BTreeMap::new();
      for &chain in &chains {
        let command = describe_command(network, chain, module);
        let options = LocalOptions {
          skip_signatures: true,
          ..LocalOptions::default()
        };
        let r = self
          .api(network)?
          .local(chain, &command, options)
          .map_err(|e| format!("{module} on chain {chain}: {e}"))?;
        if let Some(d) =
          ModuleDescription::from_result(&r.result).map_err(|e| format!("{module} on chain {chain}: {e}"))?
        {
          seen.entry((d.hash, d.code)).or_default().push(chain);
        }
      }
      if seen.is_empty() {
        return Err(format!("{module} is on no chain of {network}"));
      }
      for ((hash, code), on) in seen {
        let path = self.cache.module_path(network, module, &hash);
        if let Some(dir) = path.parent() {
          std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&path, &code).map_err(|e| format!("{}: {e}", path.display()))?;
        out.push(FetchedModule {
          name: module.clone(),
          hash,
          code,
          chains: if on.len() == chains.len() {
            Chains::All
          } else {
            Chains::Only(on)
          },
        });
      }
    }
    Ok(out)
  }
}

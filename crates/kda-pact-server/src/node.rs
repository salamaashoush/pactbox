//! `pact server --chains`: a network of chains served as a Chainweb node,
//! through Chainweb's service API (`kda-chainweb-rest`), the network its
//! backend. Blocks are mined on demand, as the mining schedule decides
//! from the transactions sent and the blocks sealed, or only when asked
//! through the mining client's `/make-blocks`.
//!
//! The network lives on the server's one thread, as the single-chain
//! server's evaluator does.

use std::sync::Arc;

use kda_chainweb_rest::with_backend;
use kda_pact_network::{
  BlockTime, ChainGraph, ChainwebVersion, ExecSettings, Fees, LocalPackage, Miner, Mining, MiningPolicy, NetworkConfig,
};
use kda_pact_vm::NamespacePolicy;
use tokio::sync::Notify;

/// When blocks are mined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningMode {
  /// As the mining schedule decides, starting with two rounds.
  OnDemand(MiningPolicy),
  /// Only when `/make-blocks` asks.
  Manual,
}

/// What `pact server --chains` serves.
#[derive(Clone, Debug)]
pub struct NodeConfig {
  pub port: u16,
  pub graph: ChainGraph,
  pub network_id: String,
  /// Start every chain with the development genesis; without it there is
  /// no `coin` to pay gas with, so commands run without fees under the
  /// simple namespace policy.
  pub genesis: bool,
  pub mining: MiningMode,
  pub miner: Miner,
  /// Installed after genesis, which they need: `prelude()` by default.
  pub packages: Vec<LocalPackage>,
}

impl NodeConfig {
  /// The network the node runs: Chainweb's settings and limits, blocks
  /// created at the system clock's time.
  #[must_use]
  pub fn network(&self) -> NetworkConfig {
    let settings = if self.genesis {
      ExecSettings::chainweb()
    } else {
      ExecSettings {
        namespace_policy: NamespacePolicy::Simple,
        fees: Fees::None,
        ..ExecSettings::chainweb()
      }
    };
    NetworkConfig {
      version: ChainwebVersion {
        name: self.network_id.clone(),
        ..ChainwebVersion::development_with(self.graph.clone())
      },
      settings,
      genesis: self.genesis,
      mining: match self.mining {
        MiningMode::OnDemand(policy) => Mining::OnDemand(policy),
        MiningMode::Manual => Mining::Manual,
      },
      block_time: BlockTime::WallClock,
      miner: self.miner.clone(),
      packages: self.packages.clone(),
      ..NetworkConfig::development()
    }
  }
}

/// Asks the network for the rounds its schedule wants, whenever it said
/// to and whenever blocks or transactions arrive (`blocks` is woken for
/// both), and wakes `/listen` after each time. A round that cannot be
/// mined ends it: the next would fail on the same heads.
pub(crate) fn produce(blocks: Arc<Notify>) {
  tokio::spawn(async move {
    loop {
      let next = match with_backend(|b| b.produce()).flatten() {
        Some(Ok(next)) => next,
        Some(Err(e)) => {
          eprintln!("pact server: mining stopped: {e}");
          return;
        },
        None => return,
      };
      blocks.notify_waiters();
      let woken = blocks.notified();
      tokio::pin!(woken);
      woken.as_mut().enable();
      match next {
        Some(wait) => {
          let _ = tokio::time::timeout(wait, woken).await;
        },
        None => woken.await,
      }
    }
  });
}

//! `pact server --chains`: a network of chains served as a Chainweb node,
//! through Chainweb's service API (`kda-chainweb-rest`), the network its
//! backend. Blocks are mined on demand, at an interval, or when asked
//! through the mining client's `/make-blocks`.
//!
//! The network lives on the server's one thread, as the single-chain
//! server's evaluator does.

use std::sync::Arc;
use std::time::Duration;

use kda_chainweb_rest::with_backend;
use kda_pact_network::{BlockTime, ChainGraph, ChainwebVersion, ExecSettings, Fees, Miner, Mining, NetworkConfig};
use kda_pact_vm::NamespacePolicy;
use tokio::sync::Notify;

/// When blocks are mined.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiningMode {
  /// A round for each `/send`, and whatever rounds a `/spv` proof needs.
  OnDemand,
  /// A round every so often.
  Interval(Duration),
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
        MiningMode::OnDemand => Mining::PerCommand,
        MiningMode::Interval(_) | MiningMode::Manual => Mining::Manual,
      },
      block_time: BlockTime::WallClock,
      miner: self.miner.clone(),
      ..NetworkConfig::development()
    }
  }
}

/// Mines a round every `period` on the server's runtime. A round that
/// cannot be mined ends it: the next would fail on the same heads.
pub(crate) fn mine_every(period: Duration, blocks: Arc<Notify>) {
  tokio::spawn(async move {
    let mut ticks = tokio::time::interval(period);
    ticks.tick().await;
    loop {
      ticks.tick().await;
      let mined = with_backend(|b| b.make_blocks(1)).flatten();
      blocks.notify_waiters();
      if let Some(Err(e)) = mined {
        eprintln!("pact server: interval mining stopped: {e}");
        return;
      }
    }
  });
}

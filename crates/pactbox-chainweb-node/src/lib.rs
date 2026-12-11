//! A Chainweb node: following the network's cut from peers, running every
//! new block of each chain on the Pact service and checking its outputs,
//! reorganising when the cut moves to another branch, keeping each
//! chain's mempool, serving Chainweb's service API over all of it, and
//! taking part in the P2P network: its P2P API, cut gossip and mempool
//! sync with peers; and shadowing a reference node, comparing the two.

mod backup;
pub mod config;
mod driver;
mod follow;
mod fork;
mod metrics;
mod mining;
mod node;
mod p2p;
mod provider;
mod rest;
mod serve;
mod shadow;
pub mod ui;
mod worker;

pub use follow::{FollowError, Follower, Round, Start};
pub use metrics::Metrics;
pub use mining::{InNode, MiningConfig};
pub use node::{Advanced, Clock, Local, Node, NodeConfig, NodeError, Proof, Submission};
pub use p2p::{Network, P2p, P2pConfig, Server};
pub use provider::{ChainProvider, Configured, EvmChainConfig, PactChainConfig, PayloadProviders, Resolved};
pub use rest::Served;
pub use serve::{Failure, IndexerService, Progress, Running, Services};
pub use shadow::{Compared, Divergence, PayloadSummary, Query, Shadow, local_api, read_queries};

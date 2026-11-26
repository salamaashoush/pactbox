//! A Chainweb node: following the network's cut from peers, running every
//! new block of each chain on the Pact service and checking its outputs,
//! reorganising when the cut moves to another branch, keeping each
//! chain's mempool, and serving Chainweb's service API over all of it.

mod follow;
mod node;
mod rest;
mod serve;

pub use follow::{FollowError, Follower, Round, Start};
pub use node::{Advanced, Clock, Local, Node, NodeError, Proof, Submission};
pub use rest::Served;
pub use serve::{Progress, Running};

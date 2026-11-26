//! A Chainweb node. For now the P2P side: following the network's cut and
//! storing its headers and payloads.

mod follow;

pub use follow::{FollowError, Follower, Round, Start};

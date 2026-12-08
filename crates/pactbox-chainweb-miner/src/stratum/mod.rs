//! The Stratum server ASIC miners connect to, as chainweb-mining-client
//! serves it (Kadena's Stratum protocol, `protocol`).

pub mod protocol;
mod server;

pub use server::{Difficulty, Stratum};

//! A chain's pending transactions, as Chainweb's mempool keeps them.
//!
//! A [`Mempool`] checks what it is offered ([`Mempool::insert_check`],
//! what `/send` asks, and [`Mempool::insert_checked`], what a peer's
//! transactions go through): its own checks of gas, price, time-to-live
//! against the node's clock, chain and network, transactions already in
//! blocks and the badlist, then the Pact service's pre-insert check on
//! the chain's latest state (`pactbox_chainweb_pact::pre_insert_check`:
//! parse, hash, signatures, times against the parent, the gas purchase
//! and completed defpacts), which the caller supplies. It fills blocks in
//! Chainweb's order ([`Mempool::get_block`]), takes back what a
//! reorganisation orphans ([`Mempool::process_fork`]), and answers the
//! P2P API's `member`, `lookup` and `getPending`. [`sync`] is the
//! exchange between peers' pools, independent of how they talk.
//!
//! No clock is read here: operations that depend on the time take the
//! node's clock as an argument.

mod api;
pub mod order;
mod pool;
pub mod sync;
mod transaction;

pub use api::{
  HighwaterMark, LookupResult, PendingTransactions, hashes_json, lookups_json, members_json, parse_hashes,
  parse_lookups, parse_members, parse_transactions, transactions_json,
};
pub use pactbox_chainweb_pact::{BlockFill, InsertError};
pub use pool::{Checked, Config, Limits, MAX_PENDING, Mempool, Rejected, badlisted_result, ttl_check};
pub use transaction::{Transaction, Unreadable};

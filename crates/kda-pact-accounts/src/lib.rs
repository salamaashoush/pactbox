//! Coin accounts on a Chainweb network: an account's details on every
//! chain at once, creating one, transferring on one chain or across two,
//! and funding one from whatever the network offers (its operator on the
//! development network, signed by the caller, testnet06's faucet, or a
//! named account).
//!
//! Every operation is a [`Flow`]: a state machine without I/O that says
//! what it [`Need`]s next (a request to a node, a signature, a wait) and
//! takes the [`Answer`]. A host drives it: the CLI with `NodeApi`
//! (`native`), the JavaScript runtime packages with `fetch`, each through
//! the same `Call` and the routes and decoding [`Need`] gives. A
//! cross-chain transfer is resumable: its [`CrossChainState`] says how far
//! it got, and a flow made from it picks up there.

mod flow;
mod fund;
#[cfg(feature = "native")]
mod native;
mod read;
mod submit;
mod xchain;

pub use flow::{AccountError, Answer, ChainAccount, Context, Flow, Need, Outcome, Step, guard_for};
pub use fund::{Fund, FundSource, fund};
#[cfg(feature = "native")]
pub use native::drive;
pub use read::{Details, details};
pub use submit::{Submission, Transfer, create_account, transfer};
pub use xchain::{ContinuationPayer, CrossChain, CrossChainState};

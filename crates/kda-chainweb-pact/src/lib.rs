//! The Pact service: how a chain runs Pact for Chainweb. A command runs
//! as Chainweb's `applyCmd` runs it (gas bought and redeemed through
//! `coin`, verifier plugins, the initial gas of its size), a block opens
//! with the miner's coinbase, genesis transactions run with Chainweb's
//! grants, and a block's payload is validated by running it on its
//! parent's state. The version's fork table decides the execution flags.
//! Every block runs on Pact 5, behind one [`Engine`] trait and one block
//! [`Executor`]; blocks before the `pact5` fork are not executed, and a
//! node starts from a snapshot of a chain's state at or after the fork.
//! When a development network produces its blocks is decided here too,
//! once for every producer ([`MiningSchedule`]).

mod apply;
mod block;
mod create;
mod engine;
mod exec;
mod flags;
mod local;
mod miner;
mod schedule;
mod state;
mod timer;
mod validate;
mod verifier;

pub use apply::{CommandSizes, GasPurchaseFailure};
pub use block::{
  BlockError, Difference, Executed, Executor, executes, first_difference, no_coinbase, set_legacy_natives,
  validate_block, with_block_metadata,
};
pub use create::{BlockFill, BlockLimits, NewBlock};
pub use engine::{CommandOutput, Engine, GenesisEnv, Pact5};
pub use exec::{
  BlockEnv, ExecSettings, Fees, Submitted, apply_coinbase, apply_command, apply_genesis, apply_local_command,
  command_sizes, public_data, try_buy_gas,
};
pub use flags::{disabled_before, fork_flags};
pub use local::{Invalid, LocalCommand, LocalRefusal, LocalResult};
pub use miner::{Miner, MinerReward, block_reward, miner_reward, rewards_between};
pub use schedule::{MiningPolicy, MiningSchedule, MiningStep};
pub use state::{Mark, PactState};
pub use timer::within;
pub use validate::{
  InsertError, MAX_PRICE_PLACES, MAX_SIGNATURES, MAX_TTL, allowed_schemes, decodable, pre_insert_check, preflight,
  sig_schemes, signatures, times, validate_parsed, validate_raw, within_ttl,
};

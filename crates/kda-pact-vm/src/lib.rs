//! Pact's evaluator: terms, natives, gas, capabilities, defpacts and module
//! installation, over a [`kda_pact_db::PactDb`], with the reference's chain
//! (CEK) semantics.
//!
//! A [`Machine`] owns a database and a [`TxEnv`]. [`Machine::exec`] runs a
//! program as one transaction and [`Machine::continue_pact`] runs a defpact
//! continuation, each returning a [`TxResult`]. A REPL drives the same
//! machine one form at a time instead: [`Machine::run_source`] and
//! [`Machine::run_item`] evaluate against the current state without any
//! transaction boundary, [`Machine::db_mut`] begins and ends transactions,
//! [`Machine::set_tx_env`] changes data, signers, chain data, flags and gas
//! between forms, and [`Machine::state_mut`] reads and resets loaded
//! modules, capabilities, events and defpact state. Host natives
//! ([`HostNatives`]) are called with the machine and can apply closures
//! through [`Machine::apply_value_at`].
//!
//! Errors carry both renderings: [`PactError::on_chain_message`] is the
//! bounded text a transaction result records, and `Display` is the REPL's.

mod caps;
mod compare;
mod compile;
pub mod coverage;
mod defpact;
pub mod env;
pub mod error;
pub mod gas;
mod guards;
pub mod host;
mod interpret;
mod machine;
mod natives;
mod repl_text;
mod sizeof;
pub mod state;
mod typecheck;
pub mod value;

pub use coverage::Coverage;
pub use env::{ChainData, CodeSizes, DEFAULT_MAX_CALL_DEPTH, Flag, Flags, GasModel, NamespacePolicy, TxEnv};
pub use error::{ErrorKind, EvalError, PACT_VERSION, PactError, UserError, Version};
pub use gas::GasLogEntry;
pub use host::{HostNatives, SpvSupport};
pub use interpret::{CompileValue, TxResult};
pub use machine::Machine;
pub use value::Value;

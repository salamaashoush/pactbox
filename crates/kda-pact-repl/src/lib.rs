//! Pact's REPL over the evaluator: `.repl` scripts and the prompt, the
//! REPL-only natives (`expect`, `begin-tx`, `env-data`, ...) as host
//! natives, test results, and a runner that executes script files in
//! parallel.

mod chains;
pub mod check;
mod coverage;
pub mod files;
mod host;
pub mod natives;
pub mod output;
mod render;
mod repl;
pub mod report;
pub mod select;
pub mod setup;
pub mod shadow;
pub mod source;
pub mod test_runner;

pub use chains::ChainsConfig;
pub use coverage::LcovReport;
pub use host::{Database, InMemory, ReplConfig, resolve as resolve_load};
pub use natives::ReplNative;
pub use output::{Capture, Channel, Console, Discard, Output};
pub use render::message;
pub use repl::{FormGas, Repl, ReplError, TestOutcome, TestResult, is_incomplete};

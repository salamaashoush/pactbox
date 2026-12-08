//! Pact's REPL over the evaluator: `.repl` scripts and the prompt, the
//! REPL-only natives (`expect`, `begin-tx`, `env-data`, ...) as host
//! natives, test results, and a runner that executes script files in
//! parallel.

mod chains;
pub mod check;
mod coverage;
pub mod docs;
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
pub mod target;
pub mod test_runner;

pub use chains::ChainsConfig;
pub use coverage::{FileCoverage, LcovReport, LineCoverage, Measure};
pub use files::Files;
pub use host::{Database, InMemory, ReplConfig};
pub use natives::ReplNative;
pub use output::{Capture, Channel, Console, Discard, Output};
pub use render::message;
pub use repl::{FormGas, Repl, ReplError, TestOutcome, TestResult, is_incomplete};
pub use target::{
  AuditPolicy, AuditSummary, CircuitStats, LoadAction, ReplTargetFactory, ReplTargetRuntime, TargetErrorKind,
  TargetRuntimeError, TargetRuntimeOptions, ZkExecMode,
};

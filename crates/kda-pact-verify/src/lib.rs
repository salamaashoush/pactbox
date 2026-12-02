//! Formal verification of Pact modules: the `@model` property language
//! (properties, `defproperty`, schema invariants) proved over an SMT
//! encoding of the code with the VM's semantics, by an external solver
//! (z3, or cvc5) over SMT-LIB2. Every counterexample is replayed in
//! `kda-pact-vm`.

mod arith;
mod check;
mod encode;
mod model;
mod prop;
mod replay;
mod report;
pub mod smt;
mod sym;

pub use check::{ModuleSource, VerifyOptions, has_models, verify_module};
pub use prop::parse::is_target_directive;
pub use report::{CheckKind, CheckOutcome, CheckSummary, Line, LineKind, Replay, Verdict, VerifyReport};
pub use smt::{SolverConfig, SolverKind};

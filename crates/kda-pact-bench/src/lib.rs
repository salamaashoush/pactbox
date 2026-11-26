//! Benchmarks of the Pact pipeline, and the same workloads driven through
//! the reference implementation for comparison.
//!
//! A [`workload::Workload`] is a list of signed commands: setup commands
//! that run once, then one batch of commands per operation. The same
//! commands run through [`node::Node`] (command decoding, signature checks
//! and [`kda_pact_vm::Machine`] over SQLite or memory, the work the
//! reference server does for a request) and through the reference binary
//! ([`reference`]): its server over HTTP, and its REPL with the commands
//! rendered as a script.

pub mod fixtures;
pub mod keys;
pub mod node;
pub mod reference;
pub mod request;
pub mod stats;
pub mod workload;

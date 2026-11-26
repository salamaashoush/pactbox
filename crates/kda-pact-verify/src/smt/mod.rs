//! The SMT layer: hash-consed terms, their SMT-LIB2 text, and solver
//! processes.

mod print;
pub(crate) use print::sort as print_sort;
pub(crate) mod sexp;
pub mod solver;
pub(crate) mod term;

pub(crate) use sexp::Sexp;
pub(crate) use solver::{Answer, Session};
pub use solver::{SolverConfig, SolverKind};
pub(crate) use term::{FunId, Sort, TermId, Terms};

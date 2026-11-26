//! An observer of evaluation for coverage reports, which the REPL installs
//! with [`Machine::set_coverage`](crate::Machine::set_coverage). The
//! machine calls it at the points the reference's REPL ticks its coverage.

use kda_pact_ir::{Module, Span};
use kda_pact_value::FullyQualifiedName;

pub trait Coverage {
  /// An expression at `span` is about to be evaluated.
  fn expr(&self, span: &Span);

  /// The `if` at `span` took its then branch (`true`) or its else branch.
  fn branch(&self, span: &Span, taken: bool);

  /// A defun, defcap or defpact step was entered; `def` is the
  /// definition's span.
  fn function(&self, fqn: &FullyQualifiedName, def: &Span);

  /// A module was lowered, its constants evaluated and its hash computed,
  /// and is about to be installed.
  fn module(&self, module: &Module);
}

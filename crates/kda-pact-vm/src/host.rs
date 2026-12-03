//! Natives a host adds on top of the core ones, such as the REPL's.

use std::rc::Rc;

use kda_pact_ir::{HostApply, HostNativeId, Span};
use kda_pact_value::{FullyQualifiedName, PactValue};

use crate::error::Result;
use crate::machine::Machine;
use crate::value::{Ctx, Value};

/// SPV proof verification, which Chainweb supplies.
pub trait SpvSupport {
  /// Verifies a proof of the given type, returning the object it proves.
  ///
  /// # Errors
  ///
  /// The verifier's message, reported as `SPV verification failure: <message>`.
  fn verify(
    &self,
    proof_type: &str,
    payload: &kda_pact_value::Object,
  ) -> std::result::Result<kda_pact_value::Object, kda_pact_value::Text>;

  /// Verifies a cross-chain continuation's proof, returning the defpact
  /// state it proves.
  ///
  /// # Errors
  ///
  /// The verifier's message, the transaction's continuation error.
  fn verify_continuation(&self, proof: &str) -> std::result::Result<kda_pact_db::DefPactExec, kda_pact_value::Text>;
}

/// The host's natives. Lowering resolves their names through the host and
/// the evaluator calls back here when one is applied to all its arguments;
/// host natives charge no flat gas.
pub trait HostNatives {
  fn lookup(&self, name: &str) -> Option<HostNativeId>;
  fn name(&self, id: HostNativeId) -> &'static str;
  fn arity(&self, id: HostNativeId) -> usize;
  /// How lowering rewrites the native applied to `argc` arguments: an
  /// overload for that count, or arguments it suspends. `None` applies it
  /// as written.
  fn host_apply(&self, _id: HostNativeId, _argc: usize) -> Option<HostApply> {
    None
  }
  /// Runs the native on all its arguments. `ctx` is the context the
  /// native was referenced in; the machine is free to apply closures among
  /// the arguments with [`Machine::apply_value_at`].
  ///
  /// # Errors
  ///
  /// Whatever the native raises.
  fn call(&self, m: &mut Machine, id: HostNativeId, args: Vec<Value>, ctx: &Rc<Ctx>, span: &Span) -> Result<Value>;

  /// Optional hook invoked after argument evaluation and type-checking in
  /// `Machine::apply_defun_with_code` when a host is installed. Returning
  /// `Some(res)` short-circuits Pact VM body execution and returns the
  /// target backend's real execution result.
  fn intercept_defun(
    &self,
    _m: &mut Machine,
    _fqn: &FullyQualifiedName,
    _args: &[PactValue],
    _span: &Span,
  ) -> Option<Result<PactValue>> {
    None
  }
}

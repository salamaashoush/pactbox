//! Transaction results as Chainweb records them in block outputs.

use kda_pact_vm::{ErrorKind, EvalError, PactError};

pub(crate) fn unhandled(message: &str) -> PactError {
  eval_error(EvalError::Unhandled(message.into()))
}

/// An error raised outside evaluation, with no stack and no location.
pub(crate) fn eval_error(e: EvalError) -> PactError {
  PactError::new(ErrorKind::Eval(e), Vec::new(), kda_pact_ir::Span::default())
}

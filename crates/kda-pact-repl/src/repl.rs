//! The REPL session callers drive: run a script, evaluate prompt input,
//! read the recorded test results.

use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{DbError, StoredModule};
use kda_pact_ir::{Locations, Span};
use kda_pact_syntax::{Entry, ErrorAt, SyntaxErrorKind, SyntaxKind, parse};
use kda_pact_target::TargetId;
use kda_pact_value::{ModuleName, Text};
use kda_pact_verify::{VerifyOptions, VerifyReport};
use kda_pact_vm::{Machine, PactError};

use crate::host::{Host, Listener, ReplConfig};
use crate::output::Output;
use crate::render;
use crate::report::Detail;
use crate::source::Source;

/// One REPL session: an evaluator over an in-memory database, plus the
/// state REPL natives keep.
pub struct Repl {
  machine: Machine,
  host: Rc<Host>,
}

impl Repl {
  #[must_use]
  pub fn new(config: ReplConfig, output: impl Output + 'static) -> Self {
    let host = Host::new(config, Box::new(output));
    let machine = host.fresh_machine();
    Self { machine, host }
  }

  /// Runs a script as `pact FILE` does: a `load` with reset, so the file
  /// starts from an empty database.
  ///
  /// # Errors
  ///
  /// The first uncaught error, or the file (or one it loads) not being
  /// readable.
  pub fn run_file(&mut self, path: &str) -> Result<(), ReplError> {
    let result = self.host.load_file(&mut self.machine, path, true, None);
    self.finish(result)
  }

  /// Runs a script as [`run_file`](Self::run_file) does, but only its
  /// top-level forms that start before the byte offset `until`.
  ///
  /// # Errors
  ///
  /// As for [`run_file`](Self::run_file).
  pub fn run_file_until(&mut self, path: &str, until: u32) -> Result<(), ReplError> {
    let result = self.host.load_file(&mut self.machine, path, true, Some(until));
    self.finish(result)
  }

  /// Runs code typed at the prompt, as the file `(interactive)`.
  ///
  /// # Errors
  ///
  /// As for [`run_file`](Self::run_file).
  pub fn eval(&mut self, code: &str) -> Result<(), ReplError> {
    let result = self
      .host
      .ensure_chains(&mut self.machine)
      .and_then(|()| self.host.interpret_interactive(&mut self.machine, code));
    self.finish(result)
  }

  fn finish(&self, result: Result<(), Box<PactError>>) -> Result<(), ReplError> {
    let Err(error) = result else { return Ok(()) };
    let current = self.host.take_error_source();
    if let Some(io) = self.host.take_io_failure() {
      return Err(ReplError::Io {
        path: io.path,
        error: io.error,
      });
    }
    if render::is_abort(&error) {
      return Err(ReplError::Abort(error.to_string()));
    }
    let source = self.host.loaded(&error.repl_span().source).unwrap_or(current);
    Err(ReplError::Pact { error, source })
  }

  /// Loads a file into the session as `(load "path")` does, keeping what
  /// is already loaded.
  ///
  /// # Errors
  ///
  /// As for [`run_file`](Self::run_file).
  pub fn load(&mut self, path: &str) -> Result<(), ReplError> {
    let result = self
      .host
      .ensure_chains(&mut self.machine)
      .and_then(|()| self.host.load_file(&mut self.machine, path, false, None));
    self.finish(result)
  }

  /// Writes a `SYS:Modules` row straight into the session's database, as
  /// a host seeds it before running a script: a row Pact 4 stored, in its
  /// JSON, or one the REPL stores. The module is read as the reference
  /// reads such a row, and is written with the REPL's locations. `None`
  /// for a row the reference cannot read.
  ///
  /// # Errors
  ///
  /// The database refusing the write.
  pub fn write_module_row(&mut self, row: &[u8]) -> Result<Option<ModuleName>, DbError> {
    let Some(stored) = StoredModule::decode(row, Locations::Span) else {
      return Ok(None);
    };
    let name = stored.module.name().clone();
    self.machine.db_mut().write_module(&name, Arc::new(stored))?;
    Ok(Some(name))
  }

  /// Every module in the session's database, by name.
  ///
  /// # Errors
  ///
  /// The database failing to list or read them.
  pub fn stored_modules(&mut self) -> Result<Vec<(ModuleName, Arc<StoredModule>)>, DbError> {
    let db = self.machine.db_mut();
    let mut out = Vec::new();
    for name in db.module_names()? {
      if let Some((module, _)) = db.read_module(&name)? {
        out.push((name, module));
      }
    }
    Ok(out)
  }

  /// The loaded modules that carry `@model` annotations.
  pub fn modules_with_models(&mut self) -> Vec<ModuleName> {
    crate::natives::verify::modules_with_models(&mut self.machine)
  }

  /// Verifies the module `name`, `None` when the session has not loaded
  /// it.
  pub fn verify(&mut self, name: &ModuleName, options: &VerifyOptions) -> Option<VerifyReport> {
    crate::natives::verify::verify_loaded(&mut self.machine, name, options)
  }

  /// The gas each top-level form of the scripts run used, in execution
  /// order; nothing is metered without a gas limit.
  #[must_use]
  pub fn gas(&self) -> Vec<FormGas> {
    self.host.gas().to_vec()
  }

  /// The milligas the session has used, across transactions.
  #[must_use]
  pub fn milligas(&self) -> u64 {
    self.machine.gas_used()
  }

  /// Every `expect`-style result recorded so far, in execution order.
  #[must_use]
  pub fn results(&self) -> Vec<TestResult> {
    self.host.results().to_vec()
  }

  /// Every file the session has loaded, in name order.
  #[must_use]
  pub fn loaded_files(&self) -> Vec<String> {
    self.host.loaded_names()
  }

  /// Sees each top-level form of the outermost script start and finish,
  /// and each result recorded; a form it refuses to start ends the run.
  pub(crate) fn set_listener(&mut self, listener: Option<Listener>) {
    self.host.set_listener(listener);
  }

  /// The coverage of the files loaded so far, when the session counts it.
  #[must_use]
  pub fn coverage(&self) -> Option<crate::LcovReport> {
    self.host.coverage()
  }

  /// The coverage counted since the last time it was taken, when the
  /// session counts it; counting starts over from here.
  #[must_use]
  pub fn take_coverage(&self) -> Option<crate::LcovReport> {
    self.host.take_coverage()
  }

  /// The active target identifier for this REPL session.
  #[must_use]
  pub fn target_id(&self) -> TargetId {
    self.host.target_id()
  }

  /// The recorded results that did not pass, in execution order.
  #[must_use]
  pub fn failures(&self) -> Vec<TestResult> {
    self.host.results().iter().filter(|r| !r.passed()).cloned().collect()
  }
}

/// Whether prompt input stops only because a form is still open, so the
/// prompt should read another line.
#[must_use]
pub fn is_incomplete(code: &str) -> bool {
  let parsed = parse(code, Entry::Repl);
  parsed.consensus_error().is_some_and(|e| {
    e.at == ErrorAt::Eof && matches!(e.kind, SyntaxErrorKind::Expected(set) if set.contains(SyntaxKind::RParen))
  })
}

#[derive(Debug)]
pub enum ReplError {
  /// A Pact error, with the source whose lines it shows: the loaded file
  /// its location names, or else the file it left.
  Pact { error: Box<PactError>, source: Rc<Source> },
  /// A script, or a file it loads, could not be read.
  Io { path: String, error: std::io::Error },
  /// The reference's process aborted with this message, which no handler
  /// sees and which carries no location.
  Abort(String),
}

impl fmt::Display for ReplError {
  /// The reference's rendering: the located block for a Pact error, which
  /// ends in a newline; `<path>: <reason>` for a file that could not be
  /// read; the bare message of an abort.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Pact { error, source } => f.write_str(&render::located(error, source)),
      Self::Io { path, error } => write!(f, "{path}: {error}"),
      Self::Abort(message) => f.write_str(message),
    }
  }
}

impl std::error::Error for ReplError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestOutcome {
  Passed,
  /// The failure text, which is also the native's return value.
  Failed(String),
}

/// The gas a top-level form used, forms it loads included.
#[derive(Clone, Debug)]
pub struct FormGas {
  pub span: Span,
  pub milligas: u64,
}

impl FormGas {
  /// Whole gas, rounded up, as `env-gas` reads it.
  #[must_use]
  pub fn gas(&self) -> u64 {
    kda_pact_vm::gas::to_gas(self.milligas)
  }
}

/// One `expect`, `expect-failure`, `expect-that` or `expect-emitted`.
#[derive(Clone, Debug)]
pub struct TestResult {
  pub name: Text,
  pub location: Span,
  pub outcome: TestOutcome,
  /// The native that recorded it.
  pub native: &'static str,
  /// For a failure, what it compared or caught.
  pub detail: Option<Detail>,
}

impl TestResult {
  #[must_use]
  pub fn passed(&self) -> bool {
    self.outcome == TestOutcome::Passed
  }
}

/// `file:sl:sc-el:ec:<failure text>`, as the reference prints a failed
/// result; a pass prints its name.
impl fmt::Display for TestResult {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.outcome {
      TestOutcome::Passed => write!(f, "{}:{}", self.location, self.name),
      TestOutcome::Failed(msg) => write!(f, "{}:{msg}", self.location),
    }
  }
}

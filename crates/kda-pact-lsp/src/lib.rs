//! A language server for Pact over `lsp-server`: diagnostics and types
//! from the check pipeline, lints, navigation, completion and refactoring
//! from a per-file model of the syntax tree, formatting from
//! `kda-pact-fmt`, and the reference's builtin documentation.

mod actions;
mod analysis;
mod completion;
mod config;
mod diagnostics;
mod docs;
mod format;
mod hierarchy;
mod hover;
mod inlay;
mod lens;
mod lines;
mod lints;
mod model;
mod navigation;
mod outline;
mod ranges;
mod rename;
mod server;
mod signature;
mod symbols;
mod syntax_diag;
mod tokens;
mod workspace;

use std::fmt;

pub use hover::{member_signature, member_type};
pub use lsp_server::Message;
use lsp_server::{Connection, ProtocolError};
pub use outline::{OutlineDef, OutlineModule, outline};
pub use server::{GAS_REPORT, OPEN_MODULE, RELOAD_WORKSPACE, RUNNABLES, SERVER_STATUS, SYNTAX_TREE, Session};
pub use workspace::{PackageRoot, Packages};

#[derive(Debug)]
pub enum LspError {
  Protocol(ProtocolError),
  Json(serde_json::Error),
  Io(std::io::Error),
  /// The diagnostics thread panicked.
  Worker,
}

impl fmt::Display for LspError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Protocol(e) => write!(f, "protocol error: {e}"),
      Self::Json(e) => write!(f, "malformed message: {e}"),
      Self::Io(e) => write!(f, "{e}"),
      Self::Worker => f.write_str("the diagnostics thread panicked"),
    }
  }
}

impl std::error::Error for LspError {}

impl From<ProtocolError> for LspError {
  fn from(e: ProtocolError) -> Self {
    Self::Protocol(e)
  }
}

impl From<serde_json::Error> for LspError {
  fn from(e: serde_json::Error) -> Self {
    Self::Json(e)
  }
}

impl From<std::io::Error> for LspError {
  fn from(e: std::io::Error) -> Self {
    Self::Io(e)
  }
}

/// The reference's documentation page of the native `name`, in markdown.
#[must_use]
pub fn builtin_doc(name: &str) -> Option<&'static str> {
  docs::markdown(name)
}

/// The reference's documentation pages as `(name, category)`, sorted by
/// name. Operators are filed under words (`add` for `+`).
pub fn builtin_pages() -> impl Iterator<Item = (&'static str, &'static str)> {
  docs::pages()
}

/// Serves the client on standard input and output until it exits.
///
/// # Errors
///
/// A protocol violation, a malformed message, or a failed read or write.
pub fn run_stdio(packages: Option<std::sync::Arc<dyn Packages>>) -> Result<(), LspError> {
  let (connection, io) = Connection::stdio();
  run(&connection, packages)?;
  drop(connection);
  io.join()?;
  Ok(())
}

/// Serves the client on `connection` until it exits.
///
/// # Errors
///
/// A protocol violation or a malformed message.
pub fn run(connection: &Connection, packages: Option<std::sync::Arc<dyn Packages>>) -> Result<(), LspError> {
  server::serve(connection, packages)
}

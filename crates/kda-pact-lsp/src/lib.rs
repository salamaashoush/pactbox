//! A language server for Pact over `lsp-server`: diagnostics from the check
//! pipeline, navigation and completion from a per-file model of the syntax
//! tree, formatting from `kda-pact-fmt`, and the reference's builtin
//! documentation.

mod completion;
mod diagnostics;
mod docs;
mod hover;
mod lines;
mod model;
mod navigation;
mod server;
mod signature;
mod symbols;
mod tokens;
mod workspace;

use std::fmt;

use lsp_server::{Connection, ProtocolError};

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

/// Serves the client on standard input and output until it exits.
///
/// # Errors
///
/// A protocol violation, a malformed message, or a failed read or write.
pub fn run_stdio() -> Result<(), LspError> {
  let (connection, io) = Connection::stdio();
  run(&connection)?;
  drop(connection);
  io.join()?;
  Ok(())
}

/// Serves the client on `connection` until it exits.
///
/// # Errors
///
/// A protocol violation or a malformed message.
pub fn run(connection: &Connection) -> Result<(), LspError> {
  server::serve(connection)
}

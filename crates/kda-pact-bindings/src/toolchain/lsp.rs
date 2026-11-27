//! The language server, driven one JSON-RPC message at a time.

use kda_pact_lsp::{Message, Session};

use crate::js::Js;
use crate::toolchain::json;

/// The language server, driven one JSON-RPC message at a time, for a
/// client talking to it in a worker or in Node.
pub struct LanguageServer {
  session: Session,
}

impl Default for LanguageServer {
  fn default() -> Self {
    Self {
      session: Session::new(),
    }
  }
}

impl LanguageServer {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// Handles one JSON-RPC message (as JSON text or an object) and returns
  /// the messages for the client. A malformed message is dropped.
  pub fn handle(&mut self, message: &Js) -> Js {
    let parsed = match message {
      Js::String(text) => serde_json::from_str::<Message>(text).ok(),
      Js::Object(_) => serde_json::from_value::<Message>(json::to_value(message)).ok(),
      _ => None,
    };
    if let Some(message) = parsed {
      self.session.handle(message);
    }
    self.drain()
  }

  /// Checks the open documents after edits pause and returns the
  /// diagnostics to publish, as [`handle`](Self::handle) returns messages.
  pub fn idle(&mut self) -> Js {
    self.session.idle();
    self.drain()
  }

  fn drain(&mut self) -> Js {
    let messages: Vec<Js> = self
      .session
      .drain()
      .into_iter()
      .filter_map(|m| serde_json::to_value(m).ok())
      .map(|v| json::from_value(&v))
      .collect();
    Js::Array(messages)
  }
}

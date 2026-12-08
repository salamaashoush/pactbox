//! A transaction as the mempool holds it: the signed command with its
//! payload decoded, and the times Chainweb derives from the payload.

use std::fmt;

use pactbox_api::{Command, Payload, SigSchemes};
use pactbox_chainweb_pact::MAX_TTL;
use pactbox_crypto::PactHash;
use pactbox_num::{Decimal, Integer};

const MICROS: i64 = 1_000_000;

/// A command whose payload decodes, Chainweb's `UnparsedTransaction`.
#[derive(Clone, Debug)]
pub struct Transaction {
  command: Command,
  payload: Payload,
  creation: i64,
  expiry: i64,
}

/// A command whose payload does not decode, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreadable(pub String);

/// `/send`'s text for it.
impl fmt::Display for Unreadable {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "reading JSON for transaction failed: {}", self.0)
  }
}

impl std::error::Error for Unreadable {}

impl Transaction {
  /// A command sent to `/send`, its payload decoded as the chain reads
  /// commands (`pactbox_chainweb_pact::sig_schemes`).
  ///
  /// # Errors
  ///
  /// A payload that does not decode.
  pub fn of_command(command: &Command, schemes: SigSchemes) -> Result<Self, Unreadable> {
    let payload = Payload::from_json_with(&command.cmd, schemes).map_err(|e| Unreadable(e.to_string()))?;
    Ok(Self::new(command.clone(), payload))
  }

  /// `command`, whose payload text decodes to `payload`.
  #[must_use]
  pub fn new(command: Command, payload: Payload) -> Self {
    let meta = &payload.meta;
    // `pact4TransactionConfig`'s `txMetadata`: the time-to-live capped at
    // two days and a second, computed on integers and narrowed to 64-bit
    // microseconds, which wraps.
    let ttl = (&meta.ttl).min(&Integer::from(MAX_TTL + 1)).clone();
    let micros = Integer::from(MICROS);
    let creation = (&meta.creation_time * &micros).wrapping_to_i64();
    let expiry = (&(&meta.creation_time + &ttl) * &micros).wrapping_to_i64();
    Self {
      command,
      payload,
      creation,
      expiry,
    }
  }

  /// Decodes a command's JSON and its payload, as the mempool's codec
  /// reads a transaction from a peer.
  ///
  /// # Errors
  ///
  /// The decoder's error for the command or its payload.
  pub fn decode(bytes: &[u8], schemes: SigSchemes) -> Result<Self, String> {
    let command = Command::from_json(bytes).map_err(|e| e.to_string())?;
    let payload = Payload::from_json_with(&command.cmd, schemes).map_err(|e| e.to_string())?;
    Ok(Self::new(command, payload))
  }

  /// The command's JSON, as the mempool's codec writes it.
  #[must_use]
  pub fn encode(&self) -> String {
    self.command.to_json()
  }

  #[must_use]
  pub fn into_parts(self) -> (Command, Payload) {
    (self.command, self.payload)
  }

  /// The request key.
  #[must_use]
  pub fn hash(&self) -> PactHash {
    self.command.hash
  }

  #[must_use]
  pub fn command(&self) -> &Command {
    &self.command
  }

  #[must_use]
  pub fn payload(&self) -> &Payload {
    &self.payload
  }

  #[must_use]
  pub fn gas_price(&self) -> &Decimal {
    &self.payload.meta.gas_price
  }

  #[must_use]
  pub fn gas_limit(&self) -> u64 {
    self.payload.meta.gas_limit
  }

  /// When the command claims to have been created, in microseconds since
  /// the POSIX epoch.
  #[must_use]
  pub fn creation_time(&self) -> i64 {
    self.creation
  }

  /// When the command expires, in microseconds since the POSIX epoch.
  #[must_use]
  pub fn expiry(&self) -> i64 {
    self.expiry
  }
}

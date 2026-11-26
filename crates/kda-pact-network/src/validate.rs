//! What Chainweb checks before a command reaches a block: the mempool's
//! insert checks behind `/send`, and the metadata checks `/local` makes
//! with `preflight=true`.

use std::fmt;

use kda_pact_api::{Command, Payload, UserSig, verify_user_sig};
use kda_pact_crypto::PactHash;
use kda_pact_num::{Decimal, Integer};

/// Chainweb's `InsertError`. `Display` is its `Show`, which `/send`
/// reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InsertError {
  Duplicate,
  TtlExpired,
  TimeInFuture,
  /// The block gas limit.
  Oversized(u64),
  /// The command's gas price and the minimum.
  Undersized(Decimal, Decimal),
  Badlisted,
  MetadataMismatch,
  BuyGas(String),
  Other(String),
  InvalidHash,
  InvalidSigs(String),
  PactParseError(String),
  WrongChain(String, String),
  /// `show` of the defpact id.
  DefPactComplete(String),
}

impl fmt::Display for InsertError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Duplicate => f.write_str("Transaction already exists on chain"),
      Self::TtlExpired => f.write_str("Transaction time-to-live is expired"),
      Self::TimeInFuture => f.write_str("Transaction creation time too far in the future"),
      // `show` of Pact 4's `ParsedInteger`, which derives its `Show`.
      Self::Oversized(limit) => write!(
        f,
        "Transaction gas limit exceeds block gas limit (ParsedInteger {limit})"
      ),
      Self::Undersized(price, min) => write!(f, "Transaction gas price ({price}) is below minimum gas price ({min})"),
      Self::Badlisted => f.write_str("Transaction is badlisted because it previously failed to validate."),
      Self::MetadataMismatch => {
        f.write_str("Transaction metadata (chain id, chainweb version) conflicts with this endpoint")
      },
      Self::BuyGas(e) => write!(f, "Attempt to buy gas failed with: {e}"),
      Self::Other(e) => write!(f, "insert error: {e}"),
      Self::InvalidHash => f.write_str("Invalid transaction hash"),
      Self::InvalidSigs(e) => write!(f, "Invalid transaction sigs: {e}"),
      Self::PactParseError(e) => write!(f, "Pact parse error: {e}"),
      Self::WrongChain(expected, actual) => write!(f, "Wrong chain, expected: {expected}, actual: {actual}"),
      Self::DefPactComplete(id) => write!(
        f,
        "This transaction is attempting to complete an already-completed defpact ID: {id}"
      ),
    }
  }
}

/// The limits a network's mempool and blocks impose.
#[derive(Clone, Debug)]
pub struct Limits {
  pub block_gas_limit: u64,
  pub min_gas_price: Decimal,
}

impl Default for Limits {
  /// Chainweb's defaults: 150,000 gas a block, at least 10^-8 a unit.
  fn default() -> Self {
    Self {
      block_gas_limit: 150_000,
      min_gas_price: Decimal::new(8, Integer::ONE),
    }
  }
}

/// The most signatures a command may carry.
const MAX_SIGS: usize = 100;
/// The most places a gas price may have.
const MAX_PRICE_PLACES: u8 = 12;
/// Seconds, two days.
const MAX_TTL: i64 = 2 * 24 * 60 * 60;
/// How far past its block's parent a command may claim to be created,
/// in seconds.
const LENIENT_SLOP: i64 = 95;
/// How far past the node's clock a command may claim to be created, in
/// seconds.
const CLOCK_GRACE: i64 = 10;
const MICROS: i64 = 1_000_000;

fn seconds(i: &Integer) -> Option<i64> {
  i.to_i64()
}

/// The mempool's first checks (`validateOne`), before it looks for the
/// request key: gas limit and price, and TTL against the node's clock
/// `now` (microseconds).
pub(crate) fn mempool(payload: &Payload, limits: &Limits, now: i64) -> Result<(), InsertError> {
  let meta = &payload.meta;
  if meta.gas_limit > limits.block_gas_limit {
    return Err(InsertError::Oversized(limits.block_gas_limit));
  }
  if meta.gas_price.places() > MAX_PRICE_PLACES {
    return Err(InsertError::Other(format!(
      "This transaction's gas price: {} is not correctly rounded. It should be rounded to at most 12 decimal places.",
      meta.gas_price
    )));
  }
  if meta.gas_price < limits.min_gas_price {
    return Err(InsertError::Undersized(
      meta.gas_price.clone(),
      limits.min_gas_price.clone(),
    ));
  }
  ttl_against_clock(payload, now)
}

/// Chainweb's `preInsertSingle`, after the request key checks: the
/// command's chain, signature count and network.
pub(crate) fn metadata(payload: &Payload, sigs: &[UserSig], chain: &str, network: &str) -> Result<(), InsertError> {
  let meta = &payload.meta;
  if meta.chain_id.parse::<u32>().is_err() {
    return Err(InsertError::Other("Unparsable ChainId".to_owned()));
  }
  if meta.chain_id != chain {
    return Err(InsertError::MetadataMismatch);
  }
  if sigs.len() > MAX_SIGS {
    return Err(InsertError::Other("Too many signatures".to_owned()));
  }
  if payload.network_id.as_deref() != Some(network) {
    return Err(InsertError::MetadataMismatch);
  }
  Ok(())
}

/// `txTTLCheck`: created before `now` plus ten seconds, and not expired.
fn ttl_against_clock(payload: &Payload, now: i64) -> Result<(), InsertError> {
  let meta = &payload.meta;
  let created = seconds(&meta.creation_time).map_or(i64::MAX, |s| s.saturating_mul(MICROS));
  let expires = created.saturating_add(seconds(&meta.ttl).map_or(i64::MAX, |s| s.saturating_mul(MICROS)));
  if created >= now.saturating_add(CLOCK_GRACE * MICROS) {
    return Err(InsertError::TimeInFuture);
  }
  if !(now < expires && created < expires) {
    return Err(InsertError::TtlExpired);
  }
  Ok(())
}

/// `validateParsedChainwebTx`'s hash and signature checks.
pub(crate) fn hash_and_sigs(command: &Command, payload: &Payload) -> Result<(), InsertError> {
  if PactHash::of(command.cmd.as_bytes()) != command.hash {
    return Err(InsertError::InvalidHash);
  }
  signatures(command, payload).map_err(InsertError::InvalidSigs)
}

/// `assertValidateSigs`, with `displayAssertValidateSigsError`'s text.
pub(crate) fn signatures(command: &Command, payload: &Payload) -> Result<(), String> {
  if command.sigs.len() != payload.signers.len() {
    return Err(format!(
      "The number of signers and signatures do not match. Number of signers: {}. Number of signatures: {}.",
      payload.signers.len(),
      command.sigs.len()
    ));
  }
  for (i, (sig, signer)) in command.sigs.iter().zip(&payload.signers).enumerate() {
    verify_user_sig(&command.hash, sig, signer)
      .map_err(|e| format!("The signature at position {i} is invalid: {e}."))?;
  }
  Ok(())
}

/// `assertTxNotInFuture` and `assertTxTimeRelativeToParent`, against the
/// parent of the block the command would join (microseconds).
pub(crate) fn times(payload: &Payload, parent_time: i64) -> Result<(), InsertError> {
  let created = seconds(&payload.meta.creation_time).unwrap_or(i64::MAX);
  if created.saturating_mul(MICROS) > parent_time.saturating_add(LENIENT_SLOP * MICROS) {
    return Err(InsertError::TimeInFuture);
  }
  if !within_ttl(payload, parent_time) {
    return Err(InsertError::TtlExpired);
  }
  Ok(())
}

fn within_ttl(payload: &Payload, parent_time: i64) -> bool {
  let (Some(ttl), Some(created)) = (seconds(&payload.meta.ttl), seconds(&payload.meta.creation_time)) else {
    return false;
  };
  ttl > 0
    && parent_time >= 0
    && created >= 0
    && created.saturating_add(ttl).saturating_mul(MICROS) > parent_time
    && ttl <= MAX_TTL
}

/// `assertPreflightMetadata`: every check that fails, in order.
pub(crate) fn preflight(
  command: &Command,
  payload: &Payload,
  limits: &Limits,
  chain: &str,
  network: &str,
  parent_time: i64,
  verify_signatures: bool,
) -> Vec<String> {
  let meta = &payload.meta;
  let checks = [
    (meta.chain_id == chain, "Chain id mismatch"),
    (
      meta.gas_limit <= limits.block_gas_limit,
      "Transaction Gas limit exceeds block gas limit",
    ),
    (
      meta.gas_price.places() <= MAX_PRICE_PLACES,
      "Gas price decimal precision too high",
    ),
    (payload.network_id.as_deref() == Some(network), "Network id mismatch"),
    (command.sigs.len() <= MAX_SIGS, "Signature list size too big"),
    (
      !verify_signatures || signatures(command, payload).is_ok(),
      "Invalid transaction signatures",
    ),
    (within_ttl(payload, parent_time), "Tx time outside of valid range"),
  ];
  checks
    .into_iter()
    .filter(|(ok, _)| !ok)
    .map(|(_, e)| e.to_owned())
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn insert_errors_read_as_chainwebs() {
    assert_eq!(
      InsertError::Oversized(150_000).to_string(),
      "Transaction gas limit exceeds block gas limit (ParsedInteger 150000)"
    );
    let d = |t: &str| Decimal::parse(t).expect("decimal");
    assert_eq!(
      InsertError::Undersized(d("0.000000001"), d("0.00000001")).to_string(),
      "Transaction gas price (0.000000001) is below minimum gas price (0.00000001)"
    );
    assert_eq!(
      InsertError::DefPactComplete("\"x\"".to_owned()).to_string(),
      "This transaction is attempting to complete an already-completed defpact ID: \"x\""
    );
  }
}

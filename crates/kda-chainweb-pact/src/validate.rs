//! What Chainweb checks of a command before it runs: the transaction
//! validation a block and the mempool's pre-insert check share
//! (`validateRawChainwebTx`), the gas purchase and defpact check the
//! pre-insert check adds on the chain's latest state, and `/local`'s
//! metadata checks (`assertPreflightMetadata`).

use std::fmt;

use kda_chainweb_version::Fork;
use kda_pact_api::{Command, PactRpc, Payload, verify_user_sig};
use kda_pact_crypto::PactHash;
use kda_pact_db::DefPactState;
use kda_pact_num::{Decimal, Integer};
use kda_pact_syntax::{Entry, parse};

use crate::exec::{BlockEnv, ExecSettings, Fees, Submitted, try_buy_gas};
use crate::miner::Miner;
use crate::state::PactState;

/// Chainweb's `InsertError`, why a transaction is refused by the mempool
/// or by a block's validation. `Display` is its `Show`, which `/send`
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
  TransactionsDisabled,
  BuyGas(String),
  CompilationFailed(String),
  Other(String),
  InvalidHash,
  InvalidSigs(String),
  TimedOut,
  PactParseError(String),
  /// The expected chain and the command's.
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
      Self::TransactionsDisabled => f.write_str("Transactions are disabled until 2019 Dec 5"),
      Self::BuyGas(e) => write!(f, "Attempt to buy gas failed with: {e}"),
      Self::CompilationFailed(e) => write!(f, "Transaction compilation failed: {e}"),
      Self::Other(e) => write!(f, "insert error: {e}"),
      Self::InvalidHash => f.write_str("Invalid transaction hash"),
      Self::InvalidSigs(e) => write!(f, "Invalid transaction sigs: {e}"),
      Self::TimedOut => f.write_str("Transaction validation timed out"),
      Self::PactParseError(e) => write!(f, "Pact parse error: {e}"),
      Self::WrongChain(expected, actual) => write!(f, "Wrong chain, expected: {expected}, actual: {actual}"),
      Self::DefPactComplete(id) => write!(
        f,
        "This transaction is attempting to complete an already-completed defpact ID: {id}"
      ),
    }
  }
}

impl std::error::Error for InsertError {}

/// The most signatures a command may carry.
pub const MAX_SIGNATURES: usize = 100;
/// The most places a gas price may have, the coin contract's precision.
pub const MAX_PRICE_PLACES: u8 = 12;
/// The longest time-to-live, in seconds: two days.
pub const MAX_TTL: i64 = 2 * 24 * 60 * 60;
/// How far past its block's parent a command may claim to be created, in
/// seconds.
const LENIENT_SLOP: i64 = 95;
const MICROS: i64 = 1_000_000;

/// `assertValidateSigs`, with `displayAssertValidateSigsError`'s text.
///
/// # Errors
///
/// A signature count that differs from the signer count, or the first
/// signature that does not verify.
pub fn signatures(command: &Command, payload: &Payload) -> Result<(), String> {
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

fn seconds(i: &Integer) -> Option<i64> {
  i.to_i64()
}

/// `assertTxTimeRelativeToParent`: a positive time-to-live of at most two
/// days that has not run out at the parent's creation time
/// (microseconds).
#[must_use]
pub fn within_ttl(payload: &Payload, parent_time: i64) -> bool {
  let (Some(ttl), Some(created)) = (seconds(&payload.meta.ttl), seconds(&payload.meta.creation_time)) else {
    return false;
  };
  ttl > 0
    && parent_time >= 0
    && created >= 0
    && created.saturating_add(ttl).saturating_mul(MICROS) > parent_time
    && ttl <= MAX_TTL
}

/// `checkTimes`: `assertTxNotInFuture` and `assertTxTimeRelativeToParent`
/// against the parent of the block the command would join
/// (microseconds).
///
/// # Errors
///
/// A command created more than 95 seconds after the parent, or whose
/// time-to-live is out of range.
pub fn times(payload: &Payload, parent_time: i64) -> Result<(), InsertError> {
  let created = seconds(&payload.meta.creation_time).unwrap_or(i64::MAX);
  if created.saturating_mul(MICROS) > parent_time.saturating_add(LENIENT_SLOP * MICROS) {
    return Err(InsertError::TimeInFuture);
  }
  if !within_ttl(payload, parent_time) {
    return Err(InsertError::TtlExpired);
  }
  Ok(())
}

/// `validateParsedChainwebTx` for a command joining `block`: its request
/// key not already in a block (`in_block`), its hash, chain, signatures and
/// times, each as the block's forks have it.
///
/// # Errors
///
/// The first check that fails.
pub fn validate_parsed(
  block: &BlockEnv<'_>,
  command: &Command,
  payload: &Payload,
  in_block: impl Fn(&PactHash) -> bool,
) -> Result<(), InsertError> {
  if in_block(&command.hash) {
    return Err(InsertError::Duplicate);
  }
  if PactHash::of(command.cmd.as_bytes()) != command.hash && block.active(Fork::CheckTxHash) {
    return Err(InsertError::InvalidHash);
  }
  let chain = block.chain.to_string();
  if payload.meta.chain_id != chain {
    return Err(InsertError::WrongChain(chain, payload.meta.chain_id.clone()));
  }
  signatures(command, payload).map_err(InsertError::InvalidSigs)?;
  if block.active(Fork::SkipTxTimingValidation) {
    times(payload, block.parent.creation_time())?;
  }
  Ok(())
}

/// `validateRawChainwebTx`: the code of an `exec` parses, then
/// [`validate_parsed`].
///
/// # Errors
///
/// Code that does not parse, or the first check that fails.
pub fn validate_raw(
  block: &BlockEnv<'_>,
  command: &Command,
  payload: &Payload,
  in_block: impl Fn(&PactHash) -> bool,
) -> Result<(), InsertError> {
  if let PactRpc::Exec(e) = &payload.rpc {
    let parsed = parse(&e.code, Entry::Program);
    if let Some(err) = parsed.consensus_error() {
      return Err(InsertError::PactParseError(err.repl_message(&e.code, &parsed.tokens)));
    }
  }
  validate_parsed(block, command, payload, in_block)
}

/// `execPreInsertCheckReq` for one command, on the state the chain's
/// latest block left (`state`, with `block` built on that block):
/// [`validate_raw`], then with fees a gas purchase that keeps nothing,
/// then a continuation must not continue a defpact that has completed.
///
/// # Errors
///
/// The first check that fails.
pub fn pre_insert_check(
  state: &mut PactState,
  block: &BlockEnv<'_>,
  settings: &ExecSettings,
  miner: &Miner,
  command: &Command,
  payload: &Payload,
  in_block: impl Fn(&PactHash) -> bool,
) -> Result<(), InsertError> {
  validate_raw(block, command, payload, in_block)?;
  if settings.fees == Fees::Coin {
    let sub = Submitted::new(command, payload.clone());
    try_buy_gas(state.machine(), block, settings, miner, &sub).map_err(|e| InsertError::BuyGas(e.to_string()))?;
  }
  if let PactRpc::Continuation(c) = &payload.rpc
    && matches!(state.db().read_defpact(&c.pact_id), Ok(Some(DefPactState::Completed)))
  {
    return Err(InsertError::DefPactComplete(kda_pact_value::show::string(&c.pact_id.0)));
  }
  Ok(())
}

/// `assertPreflightMetadata`, the checks `/local` makes with preflight:
/// every one that fails, in order. `parent_time` is the creation time of
/// the block the command runs on (microseconds).
#[must_use]
pub fn preflight(
  command: &Command,
  payload: &Payload,
  block_gas_limit: u64,
  chain: &str,
  network: &str,
  parent_time: i64,
  verify_signatures: bool,
) -> Vec<String> {
  let meta = &payload.meta;
  let checks = [
    (meta.chain_id == chain, "Chain id mismatch"),
    (
      meta.gas_limit <= block_gas_limit,
      "Transaction Gas limit exceeds block gas limit",
    ),
    (
      meta.gas_price.places() <= MAX_PRICE_PLACES,
      "Gas price decimal precision too high",
    ),
    (payload.network_id.as_deref() == Some(network), "Network id mismatch"),
    (command.sigs.len() <= MAX_SIGNATURES, "Signature list size too big"),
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
  use kda_chainweb_header::genesis_header;
  use kda_chainweb_payload::PayloadHash;
  use kda_chainweb_version::{ChainId, ChainwebVersion};
  use kda_pact_api::{ExecMsg, PublicMeta, UserSig};
  use kda_pact_value::PactValue;

  use super::*;

  const SECOND: i64 = 1_000_000;

  fn command(code: &str, chain: &str, created: i64, ttl: i64) -> (Command, Payload) {
    let payload = Payload {
      rpc: PactRpc::Exec(ExecMsg {
        code: code.to_owned(),
        data: PactValue::Unit,
      }),
      nonce: "n".to_owned(),
      meta: PublicMeta {
        chain_id: chain.to_owned(),
        sender: "sashoush".to_owned(),
        gas_limit: 1000,
        gas_price: Decimal::parse("0.00000001").expect("decimal"),
        ttl: Integer::from(ttl),
        creation_time: Integer::from(created),
      },
      signers: Vec::new(),
      verifiers: None,
      network_id: Some("development".to_owned()),
    };
    (Command::new(payload.to_json(), Vec::new()), payload)
  }

  /// The checks a command joining a block on the development genesis
  /// makes, each with Chainweb's text.
  #[test]
  fn transactions_are_validated_against_the_parent() {
    let version = ChainwebVersion::development();
    let parent = genesis_header(&version, ChainId(0), PayloadHash([0; 32])).expect("chain 0");
    let block = BlockEnv {
      version: &version,
      chain: ChainId(0),
      parent: &parent,
    };
    let at = parent.creation_time() / SECOND;
    let none = |_: &PactHash| false;
    let check = |(c, p): &(Command, Payload)| validate_raw(&block, c, p, none).map_err(|e| e.to_string());

    let ok = command("(+ 1 2)", "0", at, 600);
    assert_eq!(check(&ok), Ok(()));
    assert_eq!(
      validate_raw(&block, &ok.0, &ok.1, |k| *k == ok.0.hash),
      Err(InsertError::Duplicate)
    );
    let mut forged = ok.clone();
    forged.0.hash = PactHash::of(b"another payload");
    assert_eq!(check(&forged), Err("Invalid transaction hash".to_owned()));
    assert_eq!(
      check(&command("1", "1", at, 600)),
      Err("Wrong chain, expected: 0, actual: 1".to_owned())
    );
    let mut signed = command("1", "0", at, 600);
    signed.0.sigs.push(UserSig::Ed25519("00".to_owned()));
    assert_eq!(
      check(&signed),
      Err("Invalid transaction sigs: The number of signers and signatures do not match. Number of signers: 0. Number of signatures: 1.".to_owned())
    );
    assert_eq!(check(&command("1", "0", at + 95, 600)), Ok(()));
    assert_eq!(
      check(&command("1", "0", at + 96, 600)),
      Err("Transaction creation time too far in the future".to_owned())
    );
    assert_eq!(
      check(&command("1", "0", at - 600, 600)),
      Err("Transaction time-to-live is expired".to_owned())
    );
    assert_eq!(
      check(&command("1", "0", at, MAX_TTL + 1)),
      Err("Transaction time-to-live is expired".to_owned())
    );
    let unparsable = check(&command("(+ 1", "0", at, 600)).expect_err("does not parse");
    assert!(unparsable.starts_with("Pact parse error: "), "{unparsable}");
  }

  #[test]
  fn insert_errors_read_as_chainwebs() {
    let d = |t: &str| Decimal::parse(t).expect("decimal");
    let cases = [
      (InsertError::Duplicate, "Transaction already exists on chain"),
      (InsertError::TtlExpired, "Transaction time-to-live is expired"),
      (
        InsertError::TimeInFuture,
        "Transaction creation time too far in the future",
      ),
      (
        InsertError::Oversized(150_000),
        "Transaction gas limit exceeds block gas limit (ParsedInteger 150000)",
      ),
      (
        InsertError::Undersized(d("0.000000001"), d("0.00000001")),
        "Transaction gas price (0.000000001) is below minimum gas price (0.00000001)",
      ),
      (
        InsertError::Badlisted,
        "Transaction is badlisted because it previously failed to validate.",
      ),
      (
        InsertError::MetadataMismatch,
        "Transaction metadata (chain id, chainweb version) conflicts with this endpoint",
      ),
      (
        InsertError::TransactionsDisabled,
        "Transactions are disabled until 2019 Dec 5",
      ),
      (InsertError::BuyGas("x".to_owned()), "Attempt to buy gas failed with: x"),
      (
        InsertError::CompilationFailed("x".to_owned()),
        "Transaction compilation failed: x",
      ),
      (InsertError::Other("x".to_owned()), "insert error: x"),
      (InsertError::InvalidHash, "Invalid transaction hash"),
      (InsertError::InvalidSigs("x".to_owned()), "Invalid transaction sigs: x"),
      (InsertError::TimedOut, "Transaction validation timed out"),
      (InsertError::PactParseError("x".to_owned()), "Pact parse error: x"),
      (
        InsertError::WrongChain("0".to_owned(), "1".to_owned()),
        "Wrong chain, expected: 0, actual: 1",
      ),
      (
        InsertError::DefPactComplete("\"x\"".to_owned()),
        "This transaction is attempting to complete an already-completed defpact ID: \"x\"",
      ),
    ];
    for (error, text) in cases {
      assert_eq!(error.to_string(), text);
    }
  }
}

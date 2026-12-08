//! A block as the index stores it: what its header, payload and outputs
//! say, decoded with the one decoder of each (`pactbox-chainweb-header`,
//! `pactbox-chainweb-payload`, `pactbox-api`), and the records derived from
//! them: events, transfers, the sides of cross-chain transfers, and the
//! modules a transaction deploys.

use std::fmt;

use pactbox_api::{Command, CommandResult, PactEvent, PactResult, PactRpc, Payload};
use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_payload::PayloadWithOutputs;
use pactbox_num::Decimal;
use pactbox_syntax::ast::{Expr, Item, SourceFile};
use pactbox_syntax::{Entry, parse};
use pactbox_value::PactValue;
use pactbox_value::json::Json;

#[derive(Debug)]
pub enum DecodeError {
  Command { position: usize, message: String },
  Output { position: usize, message: String },
  Coinbase(String),
  MinerData,
}

impl fmt::Display for DecodeError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Command { position, message } => write!(f, "transaction {position}: {message}"),
      Self::Output { position, message } => write!(f, "output {position}: {message}"),
      Self::Coinbase(message) => write!(f, "coinbase: {message}"),
      Self::MinerData => f.write_str("miner data is not a miner"),
    }
  }
}

impl std::error::Error for DecodeError {}

pub(crate) struct Block {
  pub(crate) header: BlockHeader,
  pub(crate) miner: String,
  pub(crate) miner_data: Vec<u8>,
  pub(crate) coinbase: Vec<u8>,
  pub(crate) coinbase_events: Vec<Event>,
  pub(crate) transactions: Vec<Tx>,
  /// Gas used, in the coin's units: each transaction's gas times its price.
  pub(crate) gas: Decimal,
}

pub(crate) struct Tx {
  pub(crate) request_key: Vec<u8>,
  pub(crate) sender: String,
  pub(crate) success: bool,
  pub(crate) gas: u64,
  pub(crate) pact_id: Option<String>,
  pub(crate) step: Option<u32>,
  pub(crate) command: Vec<u8>,
  pub(crate) output: Vec<u8>,
  pub(crate) code: Option<String>,
  pub(crate) signers: Vec<String>,
  pub(crate) events: Vec<Event>,
  pub(crate) modules: Vec<String>,
  pub(crate) crosschain: Option<CrossChain>,
}

pub(crate) struct Event {
  pub(crate) module: String,
  pub(crate) name: String,
  pub(crate) module_hash: Vec<u8>,
  pub(crate) params: String,
  pub(crate) transfer: Option<Transfer>,
}

impl Event {
  pub(crate) fn qualified(&self) -> String {
    format!("{}.{}", self.module, self.name)
  }
}

pub(crate) struct Transfer {
  pub(crate) module: String,
  pub(crate) token: Option<String>,
  pub(crate) sender: String,
  pub(crate) receiver: String,
  pub(crate) amount: String,
}

/// A transaction's side of a cross-chain transfer, naming which of its
/// events is the transfer on that side.
pub(crate) enum CrossChain {
  /// The step that yields to `target_chain` and burns on this one.
  Source { event: usize, target_chain: u32 },
  /// The continuation that mints on this chain.
  Target { event: usize },
}

impl CrossChain {
  pub(crate) fn event(&self) -> usize {
    match self {
      Self::Source { event, .. } | Self::Target { event } => *event,
    }
  }
}

/// Decodes a block of either the Pact 5 era or legacy genesis / Pact 4 history.
///
/// # Errors
///
/// A transaction, output, coinbase, or miner data payload that cannot be decoded.
pub(crate) fn block(header: BlockHeader, payload: &PayloadWithOutputs) -> Result<Block, DecodeError> {
  let miner = decode_miner(&payload.transactions.miner_data)?;
  let coinbase_events = decode_coinbase_events(&payload.outputs.coinbase)?;
  let mut gas = Decimal::from_integer(pactbox_num::Integer::ZERO);
  let mut transactions = Vec::with_capacity(payload.transactions.transactions.len());
  for (position, (command, output)) in payload
    .transactions
    .transactions
    .iter()
    .zip(&payload.outputs.outputs)
    .enumerate()
  {
    let (tx, price) = transaction(position, command, output)?;
    gas = gas
      .add(&Decimal::from_integer(pactbox_num::Integer::from(i64::try_from(tx.gas).unwrap_or(i64::MAX))).mul(&price));
    transactions.push(tx);
  }
  Ok(Block {
    header,
    miner,
    miner_data: payload.transactions.miner_data.clone(),
    coinbase: payload.outputs.coinbase.clone(),
    coinbase_events,
    transactions,
    gas,
  })
}

fn decode_miner(raw: &[u8]) -> Result<String, DecodeError> {
  let text = std::str::from_utf8(raw).map_err(|_| DecodeError::MinerData)?;
  if text.trim() == "NO_MINER" || text.trim() == "\"NO_MINER\"" {
    return Ok("no-miner".to_owned());
  }
  let miner_json = Json::parse(text).ok_or(DecodeError::MinerData)?;
  if let Some(account) = miner_json.get("account").and_then(Json::as_str) {
    return Ok(account.to_owned());
  }
  if miner_json.as_str() == Some("no-miner") {
    return Ok("no-miner".to_owned());
  }
  Err(DecodeError::MinerData)
}

fn decode_coinbase_events(raw: &[u8]) -> Result<Vec<Event>, DecodeError> {
  let trimmed = std::str::from_utf8(raw).map_or("", str::trim);
  // Genesis blocks on Chainweb carry `"NO_COINBASE"` or an empty/minimal output.
  if trimmed.is_empty() || trimmed == "NO_COINBASE" || trimmed == "\"NO_COINBASE\"" {
    return Ok(Vec::new());
  }
  if let Ok(cb) = CommandResult::from_json(raw) {
    return Ok(cb.events.iter().map(event).collect());
  }
  // Pre-Pact 5 coinbase fallback: parse events directly from JSON if present.
  let json = Json::parse(trimmed).ok_or_else(|| DecodeError::Coinbase("coinbase is not valid JSON".to_owned()))?;
  Ok(decode_legacy_events(json.get("events")))
}

fn transaction(position: usize, command: &[u8], output: &[u8]) -> Result<(Tx, Decimal), DecodeError> {
  let bad_command = |message: String| DecodeError::Command { position, message };
  let cmd = Command::from_json(command).map_err(|e| bad_command(e.to_string()))?;
  if let (Ok(payload), Ok(result)) = (Payload::from_json(cmd.cmd.as_bytes()), CommandResult::from_json(output)) {
    let success = matches!(result.result, PactResult::Success(_));
    let events: Vec<Event> = result.events.iter().map(event).collect();
    let (code, continued) = match &payload.rpc {
      PactRpc::Exec(e) => (Some(e.code.clone()), None),
      PactRpc::Continuation(c) => (None, Some(c)),
    };
    let pact_id = result
      .continuation
      .as_ref()
      .map(|c| c.id.0.to_string())
      .or_else(|| continued.map(|c| c.pact_id.0.to_string()));
    let step = result
      .continuation
      .as_ref()
      .map(|c| c.step)
      .or_else(|| continued.and_then(|c| u32::try_from(c.step).ok()));
    let crosschain = if success {
      crosschain(&result, &events, continued.is_some_and(|c| c.proof.is_some()))
    } else {
      None
    };
    let modules = match (&code, success) {
      (Some(code), true) => deployed(code),
      _ => Vec::new(),
    };
    let tx = Tx {
      request_key: result.req_key.as_bytes().to_vec(),
      sender: payload.meta.sender.clone(),
      success,
      gas: result.gas,
      pact_id,
      step,
      command: command.to_vec(),
      output: output.to_vec(),
      code,
      signers: payload.signers.iter().map(|s| s.pub_key.clone()).collect(),
      events,
      modules,
      crosschain,
    };
    return Ok((tx, payload.meta.gas_price));
  }
  decode_legacy_transaction(position, &cmd, command, output)
}

/// Resilient decoder for historical Pact 4 / genesis transactions whose JSON
/// shape predates strict Pact 5 `CommandResult` / `Payload` schemas.
fn decode_legacy_transaction(
  position: usize,
  cmd: &Command,
  raw_command: &[u8],
  raw_output: &[u8],
) -> Result<(Tx, Decimal), DecodeError> {
  let payload_json = Json::parse(&cmd.cmd).ok_or_else(|| DecodeError::Command {
    position,
    message: "command payload is not valid JSON".to_owned(),
  })?;
  let output_str = std::str::from_utf8(raw_output).map_err(|_| DecodeError::Output {
    position,
    message: "output is not UTF-8".to_owned(),
  })?;
  let output_json = Json::parse(output_str).ok_or_else(|| DecodeError::Output {
    position,
    message: "output is not valid JSON".to_owned(),
  })?;
  let req_key = output_json
    .get("reqKey")
    .and_then(Json::as_str)
    .and_then(pactbox_crypto::PactHash::parse)
    .unwrap_or(cmd.hash);
  let meta = payload_json.get("meta");
  let sender = meta
    .and_then(|m| m.get("sender"))
    .and_then(Json::as_str)
    .unwrap_or_default()
    .to_owned();
  let gas_price = meta
    .and_then(|m| m.get("gasPrice"))
    .and_then(|v| match v {
      Json::Number(n) | Json::String(n) => Decimal::parse(n),
      _ => None,
    })
    .unwrap_or_else(|| Decimal::from_integer(pactbox_num::Integer::ZERO));
  let gas = output_json
    .get("gas")
    .and_then(|v| match v {
      Json::Number(n) => n.parse::<u64>().ok(),
      _ => None,
    })
    .unwrap_or(0);
  let success = output_json
    .get("result")
    .and_then(|r| r.get("status"))
    .and_then(Json::as_str)
    == Some("success");
  let rpc = payload_json.get("payload");
  let code = rpc
    .and_then(|p| p.get("exec"))
    .and_then(|e| e.get("code"))
    .and_then(Json::as_str)
    .map(str::to_owned);
  let cont = rpc.and_then(|p| p.get("cont"));
  let out_cont = output_json.get("continuation");
  let pact_id = out_cont
    .and_then(|c| c.get("pactId"))
    .and_then(Json::as_str)
    .or_else(|| cont.and_then(|c| c.get("pactId")).and_then(Json::as_str))
    .map(str::to_owned);
  let step = out_cont
    .and_then(|c| c.get("step"))
    .or_else(|| cont.and_then(|c| c.get("step")))
    .and_then(|v| match v {
      Json::Number(n) => n.parse::<u32>().ok(),
      _ => None,
    });
  let signers = payload_json
    .get("signers")
    .and_then(Json::as_array)
    .into_iter()
    .flatten()
    .filter_map(|s| s.get("pubKey").and_then(Json::as_str).map(str::to_owned))
    .collect();
  let events = decode_legacy_events(output_json.get("events"));
  let modules = match (&code, success) {
    (Some(c), true) => deployed(c),
    _ => Vec::new(),
  };
  let tx = Tx {
    request_key: req_key.as_bytes().to_vec(),
    sender,
    success,
    gas,
    pact_id,
    step,
    command: raw_command.to_vec(),
    output: raw_output.to_vec(),
    code,
    signers,
    events,
    modules,
    crosschain: None,
  };
  Ok((tx, gas_price))
}

fn decode_legacy_events(raw: Option<&Json>) -> Vec<Event> {
  let Some(items) = raw.and_then(Json::as_array) else {
    return Vec::new();
  };
  let mut out = Vec::with_capacity(items.len());
  for item in items {
    let Some(name) = item.get("name").and_then(Json::as_str) else {
      continue;
    };
    let module = item.get("module").map_or_else(String::new, |m| {
      let n = m.get("name").and_then(Json::as_str).unwrap_or_default();
      match m.get("namespace").and_then(Json::as_str) {
        Some(ns) if !ns.is_empty() => format!("{ns}.{n}"),
        _ => n.to_owned(),
      }
    });
    let module_hash = item
      .get("moduleHash")
      .and_then(Json::as_str)
      .and_then(pactbox_crypto::PactHash::parse)
      .map_or_else(Vec::new, |h| h.as_bytes().to_vec());
    let raw_params = item.get("params").and_then(Json::as_array);
    let pact_params: Vec<PactValue> = raw_params
      .into_iter()
      .flatten()
      .filter_map(PactValue::from_json)
      .collect();
    let params = item.get("params").map_or_else(|| "[]".to_owned(), Json::to_text);
    out.push(Event {
      transfer: transfer(&module, name, &pact_params),
      module,
      name: name.to_owned(),
      module_hash,
      params,
    });
  }
  out
}

fn event(e: &PactEvent) -> Event {
  let module = e.module.to_string();
  let mut params = String::from("[");
  for (i, p) in e.params.iter().enumerate() {
    if i > 0 {
      params.push(',');
    }
    params.push_str(&p.to_stable_json());
  }
  params.push(']');
  Event {
    transfer: transfer(&module, &e.name, &e.params),
    module,
    name: e.name.clone(),
    module_hash: e.module_hash.0.0.to_vec(),
    params,
  }
}

/// The one rule for a transfer: `TRANSFER` with a sender, a receiver and
/// an amount from any module is fungible; marmalade's ledger `RECONCILE`
/// with a token, an amount and the two sides' balances is poly-fungible.
fn transfer(module: &str, name: &str, params: &[PactValue]) -> Option<Transfer> {
  match (name, params) {
    ("TRANSFER", [PactValue::String(from), PactValue::String(to), amount]) => Some(Transfer {
      module: module.to_owned(),
      token: None,
      sender: from.to_string(),
      receiver: to.to_string(),
      amount: amount_text(amount)?,
    }),
    (
      "RECONCILE",
      [
        PactValue::String(token),
        amount,
        PactValue::Object(from),
        PactValue::Object(to),
      ],
    ) if module == "marmalade.ledger" || module == "marmalade-v2.ledger" => {
      let account = |side: &pactbox_value::Object| match side.get("account") {
        Some(PactValue::String(a)) => Some(a.to_string()),
        _ => None,
      };
      Some(Transfer {
        module: module.to_owned(),
        token: Some(token.to_string()),
        sender: account(from)?,
        receiver: account(to)?,
        amount: amount_text(amount)?,
      })
    },
    _ => None,
  }
}

fn amount_text(v: &PactValue) -> Option<String> {
  match v {
    PactValue::Decimal(d) => Some(d.to_pact_string()),
    PactValue::Integer(i) => Some(Decimal::from_integer(i.clone()).to_pact_string()),
    _ => None,
  }
}

/// A cross-chain transfer's side in a successful transaction. The source
/// step yields with a provenance and burns: its transfer has no receiver
/// and comes from the module the provenance names. The target step is a
/// continuation with a proof and mints: its transfer has no sender.
fn crosschain(result: &CommandResult, events: &[Event], proved: bool) -> Option<CrossChain> {
  if let Some(provenance) = result
    .continuation
    .as_ref()
    .and_then(|c| c.yield_.as_ref())
    .and_then(|y| y.provenance.as_ref())
  {
    let target_chain = provenance.target_chain.parse().ok()?;
    let event = events.iter().position(|e| {
      e.module_hash == provenance.module_hash.0.0[..] && e.transfer.as_ref().is_some_and(|t| t.receiver.is_empty())
    })?;
    return Some(CrossChain::Source { event, target_chain });
  }
  if proved {
    let event = events
      .iter()
      .position(|e| e.transfer.as_ref().is_some_and(|t| t.sender.is_empty()))?;
    return Some(CrossChain::Target { event });
  }
  None
}

/// The modules and interfaces `code` defines at its top level, each
/// qualified by the `(namespace ...)` form before it.
fn deployed(code: &str) -> Vec<String> {
  let parsed = parse(code, Entry::Program);
  let mut namespace: Option<String> = None;
  let mut out = Vec::new();
  for item in SourceFile::new(code, &parsed).items() {
    let name = match item {
      Item::Module(m) => m.name(),
      Item::Interface(i) => i.name(),
      Item::Expr(Expr::App(app)) => {
        if let Some(ns) = namespace_form(app) {
          namespace = Some(ns);
        }
        continue;
      },
      Item::Use(_) | Item::Defun(_) | Item::Defconst(_) | Item::Expr(_) => continue,
    };
    if let Some(name) = name {
      out.push(match &namespace {
        Some(ns) => format!("{ns}.{}", name.text()),
        None => name.text().to_owned(),
      });
    }
  }
  out
}

/// The namespace a `(namespace "ns")` or `(namespace 'ns)` form enters.
fn namespace_form(app: pactbox_syntax::ast::App<'_>) -> Option<String> {
  match app.head()? {
    Expr::Var(v) if v.syntax().text() == "namespace" => {},
    _ => return None,
  }
  match app.args().next()? {
    Expr::String(s) => s.token()?.string_value(),
    _ => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn decodes_genesis_no_coinbase_and_no_miner() {
    assert_eq!(decode_miner(b"\"NO_MINER\"").ok().as_deref(), Some("no-miner"));
    assert_eq!(decode_miner(b"NO_MINER").ok().as_deref(), Some("no-miner"));
    assert!(decode_coinbase_events(b"\"NO_COINBASE\"").is_ok_and(|e| e.is_empty()));
    assert!(decode_coinbase_events(b"NO_COINBASE").is_ok_and(|e| e.is_empty()));
  }

  #[test]
  fn decodes_legacy_pact4_transaction_with_null_events_and_transfers() {
    let cmd_str = r#"{"cmd":"{\"networkId\":\"mainnet01\",\"payload\":{\"exec\":{\"data\":{},\"code\":\"(coin.transfer \\\"a\\\" \\\"b\\\" 1.0)\"}},\"signers\":[{\"pubKey\":\"abcd\"}],\"meta\":{\"creationTime\":1,\"ttl\":600,\"gasLimit\":1000,\"chainId\":\"0\",\"gasPrice\":0.00000001,\"sender\":\"a\"},\"nonce\":\"n1\"}","hash":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","sigs":[]}"#;
    let out_str = r#"{"gas":50,"result":{"status":"success","data":"Write succeeded"},"reqKey":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","logs":null,"metaData":null,"continuation":null,"txId":1,"events":[{"name":"TRANSFER","module":{"namespace":null,"name":"coin"},"params":["a","b",1.5],"moduleHash":"BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB"}]}"#;
    let cmd = Command::from_json(cmd_str.as_bytes()).ok();
    assert!(cmd.is_some());
    let cmd = cmd.unwrap_or_else(|| unreachable!());
    let decoded = decode_legacy_transaction(0, &cmd, cmd_str.as_bytes(), out_str.as_bytes());
    assert!(decoded.is_ok(), "legacy decode failed: {:?}", decoded.err());
    if let Ok((tx, price)) = decoded {
      assert!(tx.success);
      assert_eq!(tx.sender, "a");
      assert_eq!(tx.gas, 50);
      assert_eq!(tx.signers, vec!["abcd"]);
      assert_eq!(tx.events.len(), 1);
      assert!(tx.events[0].transfer.is_some());
      assert_eq!(price.to_pact_string(), "0.00000001");
    }
  }
}

//! A block as the index stores it: what its header, payload and outputs
//! say, decoded with the one decoder of each (`kda-chainweb-header`,
//! `kda-chainweb-payload`, `kda-pact-api`), and the records derived from
//! them: events, transfers, the sides of cross-chain transfers, and the
//! modules a transaction deploys.

use std::fmt;

use kda_chainweb_header::BlockHeader;
use kda_chainweb_payload::PayloadWithOutputs;
use kda_pact_api::{Command, CommandResult, PactEvent, PactResult, PactRpc, Payload};
use kda_pact_num::Decimal;
use kda_pact_syntax::ast::{Expr, Item, SourceFile};
use kda_pact_syntax::{Entry, parse};
use kda_pact_value::PactValue;
use kda_pact_value::json::Json;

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

/// Decodes a block of the Pact 5 era.
///
/// # Errors
///
/// A transaction, output or coinbase that is not what Pact 5 writes, or
/// miner data that is not a miner.
pub(crate) fn block(header: BlockHeader, payload: &PayloadWithOutputs) -> Result<Block, DecodeError> {
  let miner_json = std::str::from_utf8(&payload.transactions.miner_data)
    .ok()
    .and_then(Json::parse)
    .ok_or(DecodeError::MinerData)?;
  let miner = miner_json
    .get("account")
    .and_then(Json::as_str)
    .ok_or(DecodeError::MinerData)?
    .to_owned();
  let coinbase =
    CommandResult::from_json(&payload.outputs.coinbase).map_err(|e| DecodeError::Coinbase(e.to_string()))?;
  let coinbase_events = coinbase.events.iter().map(event).collect();
  let mut gas = Decimal::from_integer(kda_pact_num::Integer::ZERO);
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
      .add(&Decimal::from_integer(kda_pact_num::Integer::from(i64::try_from(tx.gas).unwrap_or(i64::MAX))).mul(&price));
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

fn transaction(position: usize, command: &[u8], output: &[u8]) -> Result<(Tx, Decimal), DecodeError> {
  let bad_command = |message: String| DecodeError::Command { position, message };
  let cmd = Command::from_json(command).map_err(|e| bad_command(e.to_string()))?;
  let payload = Payload::from_json(cmd.cmd.as_bytes()).map_err(|e| bad_command(e.to_string()))?;
  let result = CommandResult::from_json(output).map_err(|e| DecodeError::Output {
    position,
    message: e.to_string(),
  })?;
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
  Ok((tx, payload.meta.gas_price))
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
      let account = |side: &kda_pact_value::Object| match side.get("account") {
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
fn namespace_form(app: kda_pact_syntax::ast::App<'_>) -> Option<String> {
  match app.head()? {
    Expr::Var(v) if v.syntax().text() == "namespace" => {},
    _ => return None,
  }
  match app.args().next()? {
    Expr::String(s) => s.token()?.string_value(),
    _ => None,
  }
}

//! Coin account flows (`pactbox-accounts`) for JavaScript: each step a
//! request the transport fetches through the same `Call` as every other,
//! a signature the host's signer gives, or a wait.

use std::cell::RefCell;
use std::rc::Rc;

use pactbox_accounts::{
  AccountError, Context, ContinuationPayer, CrossChain, CrossChainState, Flow, FundSource, Need, Outcome, Step,
  Transfer, create_account, details, fund, transfer,
};
use pactbox_api::{CommandResult, SigData};
use pactbox_chainweb_sync::Pacer;
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use pactbox_num::Decimal;
use pactbox_value::{Field, ModuleName, PactValue, PrimType, QualifiedName, Schema, Text, Type};

use super::command::{command_js, read_command};
use super::node::{Exchange, Exchanged, rest_error, result_js, wait_js};
use crate::js::{BindingError, ErrorTag, Js, Result};
use crate::values::{decimal, to_js, untyped};

/// One account operation on a node, driven like a call, with signatures
/// asked of the host.
pub struct AccountFlow {
  url: String,
  network: String,
  pacer: Rc<RefCell<Pacer>>,
  flow: Box<dyn Flow>,
  pending: Option<(Need, Exchange)>,
}

fn chain(value: &Js, path: &str) -> Result<ChainId> {
  let text = value.text(path)?;
  text
    .parse()
    .map(ChainId)
    .map_err(|_| BindingError::value(format!("{path}: {text:?} is not a chain id")))
}

fn guard(value: &Js, path: &str) -> Result<Option<PactValue>> {
  if value.is_nullish() {
    Ok(None)
  } else {
    untyped(value, path, &std::collections::BTreeMap::new()).map(Some)
  }
}

fn amount(value: &Js, path: &str) -> Result<Decimal> {
  decimal(value.text(path)?, path)
}

fn failed(e: AccountError) -> BindingError {
  match e {
    AccountError::Value(m) | AccountError::Expired(m) => BindingError::value(m),
    AccountError::Node(m) => BindingError::new(ErrorTag::NetworkError, m),
    AccountError::Timeout(m) => BindingError::new(ErrorTag::Timeout, m),
    AccountError::Signature(m) => BindingError::new(ErrorTag::SignatureError, m),
    AccountError::Failed(r) => {
      let message = AccountError::Failed(r.clone()).to_string();
      BindingError::new(ErrorTag::PactFailure, message).with("result", result_js(&r))
    },
  }
}

/// The payer of a continuation: the one given, the network's station, or
/// the development network's operator, which the host signs for.
fn continuation_payer(network: &str, given: &Js) -> Result<ContinuationPayer> {
  if !given.is_nullish() {
    return Ok(ContinuationPayer::Account {
      account: given.get("account").text("payer.account")?.to_owned(),
      public: given.get("publicKey").text("payer.publicKey")?.to_owned(),
      keys: Vec::new(),
    });
  }
  if let Some(station) = ContinuationPayer::station(network) {
    return Ok(station);
  }
  match FundSource::of(network).map_err(failed)? {
    Some(FundSource::Account { account, public, keys }) => Ok(ContinuationPayer::Account { account, public, keys }),
    _ => Err(BindingError::value(format!(
      "{network} has no cross-chain gas station; give the continuation's payer"
    ))),
  }
}

fn state_js(state: &CrossChainState) -> Js {
  let key = |k: Option<PactHash>| Js::optional_string(k.map(PactHash::to_text));
  Js::object([
    ("source", Js::String(state.source.to_string())),
    ("target", Js::String(state.target.to_string())),
    ("start", key(state.start)),
    ("pactId", Js::optional_string(state.pact_id.clone())),
    ("proof", Js::optional_string(state.proof.clone())),
    ("finish", key(state.finish)),
  ])
}

fn state_of(value: &Js) -> Result<CrossChainState> {
  let key = |k: &str| -> Result<Option<PactHash>> {
    value
      .optional_text(k, "state")?
      .map(|t| PactHash::parse(t).ok_or_else(|| BindingError::value(format!("state.{k}: not a request key"))))
      .transpose()
  };
  Ok(CrossChainState {
    source: chain(value.get("source"), "state.source")?,
    target: chain(value.get("target"), "state.target")?,
    start: key("start")?,
    pact_id: value.optional_text("pactId", "state")?.map(str::to_owned),
    proof: value.optional_text("proof", "state")?.map(str::to_owned),
    finish: key("finish")?,
  })
}

/// `coin.details`'s row, so that its balance reads as a decimal's text.
fn details_type() -> Type {
  let field = |name: &str, ty: Type| (Field(Text::from(name)), ty);
  Type::Object(Schema {
    name: QualifiedName {
      name: Text::from("details"),
      module: ModuleName::new("coin", None),
    },
    fields: [
      field("account", Type::Prim(PrimType::String)),
      field("balance", Type::Prim(PrimType::Decimal)),
      field("guard", Type::Prim(PrimType::Guard)),
    ]
    .into_iter()
    .collect(),
  })
}

fn outcome_js(outcome: &Outcome) -> Js {
  let result = |r: &CommandResult| result_js(r);
  match outcome {
    Outcome::Accounts(found) => Js::Array(
      found
        .iter()
        .map(|a| {
          Js::object([
            ("chain", Js::String(a.chain.to_string())),
            (
              "details",
              a.details.as_ref().map_or(Js::Null, |d| to_js(d, Some(&details_type()))),
            ),
          ])
        })
        .collect(),
    ),
    Outcome::Result(r) => result(r),
    Outcome::CrossChain { start, finish } => Js::object([("start", result(start)), ("finish", result(finish))]),
  }
}

/// `spec.kind = "create"`: gas paid by `spec.payer`, else the operator,
/// which the host signs for.
fn create_flow(cx: &Context, spec: &Js, now: u64) -> Result<Box<dyn Flow>> {
  let payer = spec.get("payer");
  let (account, public, keys) = if payer.is_nullish() {
    match FundSource::of(&cx.network).map_err(failed)? {
      Some(FundSource::Account { account, public, keys }) => (account, public, keys),
      _ => {
        return Err(BindingError::value(
          "spec.payer: this network has no operator to pay gas",
        ));
      },
    }
  } else {
    (
      payer.get("account").text("spec.payer.account")?.to_owned(),
      payer.get("publicKey").text("spec.payer.publicKey")?.to_owned(),
      Vec::new(),
    )
  };
  Ok(Box::new(
    create_account(
      cx,
      chain(spec.get("chain"), "spec.chain")?,
      spec.get("account").text("spec.account")?,
      guard(spec.get("guard"), "spec.guard")?,
      (&account, &public),
      keys,
      now,
    )
    .map_err(failed)?,
  ))
}

/// `spec.kind = "fund"`: from `spec.from`, else what the network offers.
fn fund_flow(cx: &Context, spec: &Js, now: u64) -> Result<Box<dyn Flow>> {
  let from = spec.get("from");
  let source = if from.is_nullish() {
    FundSource::of(&cx.network)
      .map_err(failed)?
      .ok_or_else(|| BindingError::value(format!("{} offers no funds; fund from an account", cx.network)))?
  } else {
    FundSource::Account {
      account: from.get("account").text("spec.from.account")?.to_owned(),
      public: from.get("publicKey").text("spec.from.publicKey")?.to_owned(),
      keys: Vec::new(),
    }
  };
  let raw_amount = spec.get("amount");
  let fund_amount = if raw_amount.is_nullish() {
    source.default_amount()
  } else {
    amount(raw_amount, "spec.amount")?
  };
  Ok(Box::new(
    fund(
      cx,
      chain(spec.get("chain"), "spec.chain")?,
      source,
      spec.get("account").text("spec.account")?,
      guard(spec.get("guard"), "spec.guard")?,
      fund_amount,
      now,
    )
    .map_err(failed)?,
  ))
}

impl AccountFlow {
  /// # Errors
  ///
  /// A spec that names no operation or has a field of the wrong shape.
  pub fn new(url: &Js, network_id: &Js, spec: &Js) -> Result<Self> {
    let network = network_id.text("networkId")?.to_owned();
    let cx = Context::new(&network);
    let now = spec.get("nowMs").whole("spec.nowMs")?.unwrap_or(0);
    let flow: Box<dyn Flow> = match spec.get("kind").as_str() {
      Some("details") => {
        let chains = spec
          .get("chains")
          .items("spec.chains")?
          .iter()
          .enumerate()
          .map(|(i, c)| chain(c, &format!("spec.chains.{i}")))
          .collect::<Result<Vec<_>>>()?;
        Box::new(details(&cx, spec.get("account").text("spec.account")?, &chains, now).map_err(failed)?)
      },
      Some("create") => create_flow(&cx, spec, now)?,
      Some("transfer") => {
        let source = chain(spec.get("chain"), "spec.chain")?;
        let t = Transfer {
          from: spec.get("from").text("spec.from")?,
          public: spec.get("publicKey").text("spec.publicKey")?,
          to: spec.get("to").text("spec.to")?,
          to_guard: guard(spec.get("toGuard"), "spec.toGuard")?,
          amount: amount(spec.get("amount"), "spec.amount")?,
        };
        match spec.get("toChain") {
          target if target.is_nullish() => Box::new(transfer(&cx, source, t, Vec::new(), now).map_err(failed)?),
          target => {
            let payer = continuation_payer(&network, spec.get("payer"))?;
            Box::new(
              CrossChain::start(&cx, source, chain(target, "spec.toChain")?, t, payer, Vec::new(), now)
                .map_err(failed)?,
            )
          },
        }
      },
      Some("resume") => {
        let payer = continuation_payer(&network, spec.get("payer"))?;
        Box::new(CrossChain::resume(&cx, state_of(spec.get("state"))?, payer, now).map_err(failed)?)
      },
      Some("fund") => fund_flow(&cx, spec, now)?,
      _ => {
        return Err(BindingError::value(
          "spec.kind: details, create, transfer, resume or fund",
        ));
      },
    };
    Ok(Self {
      url: url.text("url")?.to_owned(),
      network,
      pacer: Rc::new(RefCell::new(Pacer::new())),
      flow,
      pending: None,
    })
  }

  /// # Errors
  ///
  /// The operation failing: `PactFailure` with the command's result,
  /// `Timeout`, `SignatureError`, or a request's error.
  pub fn next(&mut self, now_ms: &Js) -> Result<Js> {
    let now = now_ms.whole("nowMs")?.unwrap_or(0);
    loop {
      if let Some((need, exchange)) = &mut self.pending {
        match exchange.next(now) {
          Exchanged::Step(step) => return Ok(step),
          Exchanged::Done(Ok(body)) => {
            let answer = need.read(&body).map_err(|e| e.to_string());
            self.pending = None;
            self.flow.answer(answer);
          },
          Exchanged::Done(Err(e)) => {
            let refusable = matches!(need, Need::Send { .. });
            let error = rest_error(e, refusable);
            self.pending = None;
            if refusable {
              return Err(error);
            }
            self.flow.answer(Err(error.message));
          },
        }
        continue;
      }
      match self.flow.next(now).map_err(failed)? {
        Step::Done(outcome) => {
          return Ok(Js::object([
            ("kind", Js::string("done")),
            ("value", outcome_js(&outcome)),
          ]));
        },
        Step::Need(Need::Wait(ms)) => return Ok(wait_js(ms)),
        Step::Need(Need::Sign(data)) => {
          return Ok(Js::object([
            ("kind", Js::string("sign")),
            ("command", command_js(&data)),
          ]));
        },
        Step::Need(need) => {
          let (method, route, body) = need
            .request()
            .ok_or_else(|| BindingError::value("a need no node answers"))?;
          let exchange = Exchange::new(self.pacer.clone(), method, route.url(&self.url, &self.network), body);
          self.pending = Some((need, exchange));
        },
      }
    }
  }

  /// # Errors
  ///
  /// Arguments of the wrong shape, or nothing asked of a node.
  pub fn answer(&mut self, now_ms: &Js, unix_s: &Js, status: &Js, headers: &Js, body: &Js) -> Result<Js> {
    let (_, exchange) = self
      .pending
      .as_mut()
      .ok_or_else(|| BindingError::value("nothing was asked of a node"))?;
    exchange.answer(now_ms, unix_s, status, headers, body)
  }

  /// # Errors
  ///
  /// A message that is not a string, or nothing asked of a node.
  pub fn fail(&mut self, message: &Js) -> Result<Js> {
    let (_, exchange) = self
      .pending
      .as_mut()
      .ok_or_else(|| BindingError::value("nothing was asked of a node"))?;
    exchange.fail(message)
  }

  /// # Errors
  ///
  /// A command whose signatures do not verify.
  pub fn signed(&mut self, command: &Js) -> Result<Js> {
    let data: SigData = read_command(command, "command")?;
    self.flow.answer(Ok(pactbox_accounts::Answer::Signed(data)));
    Ok(Js::Undefined)
  }

  /// # Errors
  ///
  /// A flow that is not a cross-chain transfer, which has no state.
  pub fn state(&mut self) -> Result<Js> {
    self
      .flow
      .cross_chain_state()
      .map(|s| state_js(&s))
      .ok_or_else(|| BindingError::value("only a cross-chain transfer has a state"))
  }
}

//! What every flow shares: what it needs from its host, what the host
//! answers, how a command is written, and the outcome.

use std::fmt;
use std::sync::Arc;

use pactbox_api::{
  Command, CommandResult, LocalOptions, PactResult, PactRpc, Payload, PollRequest, PollResponse, PublicMeta,
  RequestKeys, Scheme, SigCapability, SigData, Signer, SpvRequest, SubmitBatch, fresh_nonce,
};
use pactbox_chainweb_sync::{Method, PollSchedule, Route};
use pactbox_chainweb_version::{ChainId, InitialGasModel};
use pactbox_crypto::PactHash;
use pactbox_num::{Decimal, Integer};
use pactbox_value::json::Json;
use pactbox_value::{Field, Guard, KeySet, KeySetPredicate, Object, PactValue, QualifiedName, Text};

/// The network a flow runs on and how its commands pay for gas.
#[derive(Clone, Debug)]
pub struct Context {
  pub network: String,
  pub gas_price: Decimal,
  pub gas_limit: u64,
  /// Seconds a command stays valid; also how long a flow waits for it.
  pub ttl: u64,
}

impl Context {
  /// Chainweb's defaults: gas price 0.00000001, 2500 gas, 15 minutes.
  #[must_use]
  pub fn new(network: &str) -> Self {
    Self {
      network: network.to_owned(),
      gas_price: Decimal::new(8, Integer::from(1_i64)),
      gas_limit: 2_500,
      ttl: 900,
    }
  }

  pub(crate) fn schedule(&self) -> PollSchedule {
    if self.network == "development" {
      PollSchedule::LOCAL
    } else {
      PollSchedule::PUBLIC
    }
  }
}

/// What a flow needs from its host next.
#[derive(Clone, Debug)]
pub enum Need {
  /// Run a command through `/local`, keeping nothing.
  Local {
    chain: ChainId,
    command: Command,
  },
  Send {
    chain: ChainId,
    command: Command,
  },
  Poll {
    chain: ChainId,
    key: PactHash,
  },
  /// The SPV proof of the command `key` on `chain`, for `target`.
  Spv {
    chain: ChainId,
    key: PactHash,
    target: ChainId,
  },
  /// Signatures for the command's missing signers, from keys only the
  /// host holds.
  Sign(SigData),
  /// Wait this many milliseconds, then ask again; it takes no answer.
  Wait(u64),
}

/// The host's answer to a [`Need`].
#[derive(Clone, Debug)]
pub enum Answer {
  Local(Box<CommandResult>),
  Sent(PactHash),
  /// The command's result, or nothing yet.
  Polled(Option<Box<CommandResult>>),
  Spv(String),
  Signed(SigData),
}

impl Need {
  /// The request a node answers for this need, as a `Call` or `NodeApi`
  /// sends it; `None` for a signature or a wait, which the host gives.
  #[must_use]
  pub fn request(&self) -> Option<(Method, Route, Option<String>)> {
    Some(match self {
      Self::Local { chain, command } => (
        Method::Post,
        Route::Local(
          *chain,
          LocalOptions {
            preflight: false,
            skip_signatures: true,
            rewind_depth: 0,
          },
        ),
        Some(command.to_json()),
      ),
      Self::Send { chain, command } => (
        Method::Post,
        Route::Send(*chain),
        Some(
          SubmitBatch {
            cmds: vec![command.clone()],
          }
          .to_json(),
        ),
      ),
      Self::Poll { chain, key } => (
        Method::Post,
        Route::Poll(*chain),
        Some(
          PollRequest {
            request_keys: vec![*key],
          }
          .to_json(),
        ),
      ),
      Self::Spv { chain, key, target } => (
        Method::Post,
        Route::Spv(*chain),
        Some(
          SpvRequest {
            request_key: key.to_text(),
            target_chain_id: target.to_string(),
          }
          .to_json(),
        ),
      ),
      Self::Sign(_) | Self::Wait(_) => return None,
    })
  }

  /// The node's answer to [`Self::request`], read.
  ///
  /// # Errors
  ///
  /// A body that is not what the route answers.
  pub fn read(&self, body: &str) -> Result<Answer, AccountError> {
    let bad = |e: &dyn fmt::Display| AccountError::Node(format!("not the node's answer: {e}"));
    Ok(match self {
      Self::Local { .. } => Answer::Local(Box::new(CommandResult::from_json(body).map_err(|e| bad(&e))?)),
      Self::Send { .. } => {
        let keys = RequestKeys::from_json(body).map_err(|e| bad(&e))?;
        Answer::Sent(*keys.request_keys.first().ok_or_else(|| bad(&"no request key"))?)
      },
      Self::Poll { key, .. } => {
        let polled = PollResponse::from_json(body).map_err(|e| bad(&e))?;
        Answer::Polled(polled.results.into_iter().find(|r| r.req_key == *key).map(Box::new))
      },
      Self::Spv { .. } => match &Json::parse(body) {
        Some(Json::String(proof)) => Answer::Spv(proof.clone()),
        _ => return Err(bad(&"an SPV proof is a JSON string")),
      },
      Self::Sign(_) | Self::Wait(_) => return Err(bad(&"nothing was asked of a node")),
    })
  }
}

/// An account on one chain: `coin.details` (`account`, `balance`, `guard`)
/// where it exists.
#[derive(Clone, Debug)]
pub struct ChainAccount {
  pub chain: ChainId,
  pub details: Option<PactValue>,
}

#[derive(Clone, Debug)]
pub enum Outcome {
  Accounts(Vec<ChainAccount>),
  Result(Box<CommandResult>),
  CrossChain {
    start: Box<CommandResult>,
    finish: Box<CommandResult>,
  },
}

#[derive(Debug)]
pub enum Step {
  Need(Need),
  Done(Outcome),
}

#[derive(Clone, Debug)]
pub enum AccountError {
  /// An argument that is not what the operation takes.
  Value(String),
  /// The node refused or failed a request.
  Node(String),
  /// A command ran and failed.
  Failed(Box<CommandResult>),
  /// No result before the command's TTL ran out.
  Timeout(String),
  /// A signature the host gave does not verify, or was not given.
  Signature(String),
  /// A cross-chain transfer past its SPV proof window: it can no longer
  /// be finished, and what it moved is burnt.
  Expired(String),
}

impl fmt::Display for AccountError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Value(m) | Self::Node(m) | Self::Timeout(m) | Self::Signature(m) | Self::Expired(m) => f.write_str(m),
      Self::Failed(r) => match &r.result {
        PactResult::Failure(e) => write!(f, "{}: {}", e.error_type, e.message),
        PactResult::Success(_) => write!(f, "the command {} failed", r.req_key.to_text()),
      },
    }
  }
}

impl std::error::Error for AccountError {}

/// A state machine a host drives: ask [`Flow::next`] what it needs, give
/// it with [`Flow::answer`], until it is done.
pub trait Flow {
  /// The next step at `now_ms` (milliseconds since the epoch).
  ///
  /// # Errors
  ///
  /// The operation failing: an on-chain failure, a refusal, a timeout.
  fn next(&mut self, now_ms: u64) -> Result<Step, AccountError>;

  /// The host's answer to the last need, or why it could not give one.
  fn answer(&mut self, answer: Result<Answer, String>);

  /// How far a cross-chain transfer got, for resuming it; `None` for any
  /// other flow.
  fn cross_chain_state(&self) -> Option<crate::CrossChainState> {
    None
  }
}

/// The guard an account takes when none is given: a `k:` or `q:`
/// account's own key under `keys-all`.
///
/// # Errors
///
/// No guard for an account that is neither.
pub fn guard_for(account: &str, guard: Option<PactValue>) -> Result<PactValue, AccountError> {
  if let Some(g) = guard {
    return Ok(g);
  }
  let key = match (account.strip_prefix("k:"), account.strip_prefix("q:")) {
    (Some(key), _) => Text::from(key),
    (_, Some(hex)) => Text::from(format!("q{hex}")),
    _ => {
      return Err(AccountError::Value(format!(
        "{account} is not a k: or q: account; give its guard"
      )));
    },
  };
  Ok(PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
    keys: std::iter::once(key).collect(),
    predicate: KeySetPredicate::KeysAll,
  }))))
}

pub(crate) fn text(s: &str) -> PactValue {
  PactValue::String(Text::from(s))
}

pub(crate) fn data(fields: &[(&str, PactValue)]) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(
    fields.iter().map(|(k, v)| (Field(Text::from(*k)), v.clone())),
  )))
}

pub(crate) fn cap(name: &str, args: Vec<PactValue>) -> SigCapability {
  SigCapability {
    name: QualifiedName::parse(name).unwrap_or_else(|| unreachable!("{name} is a qualified name")),
    args,
  }
}

/// The signer of `public`, a key as a keyset holds it (`q` and hex for
/// SLH-DSA).
pub(crate) fn signer(public: &str, caps: Vec<SigCapability>) -> Signer {
  Signer::for_keyset_key(public, caps)
}

/// A command for `chain`, in the client encoding, unsigned.
pub(crate) struct Draft<'a> {
  pub(crate) cx: &'a Context,
  pub(crate) chain: ChainId,
  pub(crate) sender: &'a str,
  pub(crate) gas_limit: u64,
  pub(crate) signers: Vec<Signer>,
  pub(crate) rpc: PactRpc,
}

impl Draft<'_> {
  pub(crate) fn build(self, now_ms: u64) -> Result<SigData, AccountError> {
    let creation = now_ms / 1000;
    let integer = |n: u64| {
      i64::try_from(n)
        .map(Integer::from)
        .map_err(|e| AccountError::Value(e.to_string()))
    };
    let payload = Payload {
      rpc: self.rpc,
      nonce: fresh_nonce(creation).map_err(AccountError::Value)?,
      meta: PublicMeta {
        chain_id: self.chain.to_string(),
        sender: self.sender.to_owned(),
        gas_limit: self.gas_limit.saturating_add(slh_dsa_gas(&self.signers)),
        gas_price: self.cx.gas_price.clone(),
        ttl: integer(self.cx.ttl)?,
        creation_time: integer(creation)?,
      },
      signers: self.signers,
      verifiers: None,
      network_id: Some(self.cx.network.clone()),
    };
    let cmd = payload
      .to_client_json()
      .map_err(|e| AccountError::Value(e.to_string()))?;
    SigData::unsigned(cmd).map_err(AccountError::Value)
  }
}

/// Extra gas added by non-Ed25519 signers on a `Chainweb33` network, which a
/// limit sized for Ed25519 signers leaves out: each signature's price and a
/// hundredth of a gas for each byte of its text.
fn slh_dsa_gas(signers: &[Signer]) -> u64 {
  signers
    .iter()
    .filter_map(|s| match s.scheme {
      Some(Scheme::Ed448) => Some(InitialGasModel::Post33.signature_cost("ED448").saturating_add(3)),
      Some(Scheme::SlhDsa(params)) => Some(
        InitialGasModel::Post33
          .signature_cost(params.name())
          .saturating_add(params.signature_text_len().div_ceil(100) as u64),
      ),
      _ => None,
    })
    .fold(0, u64::saturating_add)
}

/// A command whose signatures are all in place, for sending.
pub(crate) fn signed(data: &SigData) -> Result<Command, AccountError> {
  data.command().map_err(AccountError::Signature)
}

/// A command for `/local`, with whatever signatures it has.
pub(crate) fn unsigned(data: &SigData) -> Command {
  Command {
    cmd: data.cmd.clone().unwrap_or_default(),
    hash: data.hash,
    sigs: Vec::new(),
  }
}

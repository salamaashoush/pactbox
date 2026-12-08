//! One command sent and waited for: signed by the host where it holds the
//! keys and by the flow where they are published, sent, then polled by the
//! network's schedule until it has a result or its TTL runs out.

use pactbox_api::{CommandResult, ExecMsg, PactResult, PactRpc, SigData, SigningKey};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use pactbox_num::Decimal;
use pactbox_value::PactValue;

use crate::flow::{
  AccountError, Answer, Context, Draft, Flow, Need, Outcome, Step, cap, data, guard_for, signed, signer, text,
};

#[derive(Clone, Debug)]
enum Phase {
  Sign,
  Signing,
  Send,
  Sending,
  Poll,
  Polling,
  Waiting,
  Done(Box<CommandResult>),
  Failed(AccountError),
}

/// One command sent and polled for; done with its result, an error if it
/// failed on chain.
#[derive(Clone, Debug)]
pub struct Submission {
  pub(crate) chain: ChainId,
  data: SigData,
  /// Keys the flow signs with itself (published development keys, a
  /// faucet's one-off key); the host signs for the rest.
  keys: Vec<SigningKey>,
  key: Option<PactHash>,
  phase: Phase,
  attempt: u32,
  deadline_ms: u64,
  schedule: pactbox_chainweb_sync::PollSchedule,
}

impl Submission {
  pub(crate) fn new(cx: &Context, chain: ChainId, data: SigData, keys: Vec<SigningKey>, now_ms: u64) -> Self {
    Self {
      chain,
      data,
      keys,
      key: None,
      phase: Phase::Sign,
      attempt: 0,
      deadline_ms: now_ms.saturating_add(cx.ttl.saturating_mul(1000)),
      schedule: cx.schedule(),
    }
  }

  /// A command already sent, polled for from here.
  pub(crate) fn sent(cx: &Context, chain: ChainId, key: PactHash, now_ms: u64) -> Self {
    Self {
      chain,
      data: SigData {
        hash: key,
        sigs: Vec::new(),
        cmd: None,
      },
      keys: Vec::new(),
      key: Some(key),
      phase: Phase::Poll,
      attempt: 0,
      deadline_ms: now_ms.saturating_add(cx.ttl.saturating_mul(1000)),
      schedule: cx.schedule(),
    }
  }

  /// The request key, once the command has been sent.
  #[must_use]
  pub fn request_key(&self) -> Option<PactHash> {
    self.key
  }
}

impl Flow for Submission {
  fn next(&mut self, now_ms: u64) -> Result<Step, AccountError> {
    loop {
      match &self.phase {
        Phase::Sign => {
          for key in &self.keys {
            self.data.add_sig(key);
          }
          if self.data.is_signed() {
            self.phase = Phase::Send;
          } else {
            self.phase = Phase::Signing;
            return Ok(Step::Need(Need::Sign(self.data.clone())));
          }
        },
        Phase::Send => {
          self.phase = Phase::Sending;
          return Ok(Step::Need(Need::Send {
            chain: self.chain,
            command: signed(&self.data)?,
          }));
        },
        Phase::Poll => {
          self.phase = Phase::Polling;
          let key = self
            .key
            .ok_or_else(|| AccountError::Node("nothing was sent".to_owned()))?;
          return Ok(Step::Need(Need::Poll { chain: self.chain, key }));
        },
        Phase::Waiting => {
          self.attempt += 1;
          let Some(ms) = self.schedule.wait(self.attempt, now_ms, Some(self.deadline_ms)) else {
            return Err(AccountError::Timeout(format!(
              "no result for {} before its TTL ran out",
              self.key.map(PactHash::to_text).unwrap_or_default()
            )));
          };
          self.phase = Phase::Poll;
          return Ok(Step::Need(Need::Wait(ms)));
        },
        Phase::Done(result) => return Ok(Step::Done(Outcome::Result(result.clone()))),
        Phase::Failed(e) => return Err(e.clone()),
        Phase::Signing | Phase::Sending | Phase::Polling => {
          return Err(AccountError::Value("the last need was not answered".to_owned()));
        },
      }
    }
  }

  fn answer(&mut self, answer: Result<Answer, String>) {
    let phase = std::mem::replace(&mut self.phase, Phase::Poll);
    self.phase = match (phase, answer) {
      (Phase::Signing, Ok(Answer::Signed(given))) => self.take_signatures(&given),
      (Phase::Sending, Ok(Answer::Sent(key))) => {
        self.key = Some(key);
        Phase::Poll
      },
      (Phase::Polling, Ok(Answer::Polled(Some(result)))) => match result.result {
        PactResult::Success(_) => Phase::Done(result),
        PactResult::Failure(_) => Phase::Failed(AccountError::Failed(result)),
      },
      (Phase::Polling, Ok(Answer::Polled(None))) => Phase::Waiting,
      (_, Err(e)) => Phase::Failed(AccountError::Node(e)),
      (_, Ok(_)) => Phase::Failed(AccountError::Value("an answer the flow did not ask for".to_owned())),
    };
  }
}

impl Submission {
  /// The host's signatures, each verified, for the command asked for.
  fn take_signatures(&mut self, given: &SigData) -> Phase {
    if given.cmd.is_some() && given.cmd != self.data.cmd {
      return Phase::Failed(AccountError::Signature(
        "the signed command is not the one asked for".to_owned(),
      ));
    }
    for (key, sig) in &given.sigs {
      if let Some(sig) = sig
        && let Err(e) = self.data.add_signature(key, sig)
      {
        return Phase::Failed(AccountError::Signature(e));
      }
    }
    if self.data.is_signed() {
      Phase::Send
    } else {
      Phase::Failed(AccountError::Signature("a signer has not signed".to_owned()))
    }
  }
}

/// Creating `account` on `chain` with `guard`, gas paid by `payer`, whose
/// key `public` the host signs with (or the flow, when `keys` holds it).
///
/// # Errors
///
/// A command that does not encode.
pub fn create_account(
  cx: &Context,
  chain: ChainId,
  account: &str,
  guard: Option<PactValue>,
  payer: (&str, &str),
  keys: Vec<SigningKey>,
  now_ms: u64,
) -> Result<Submission, AccountError> {
  let guard = guard_for(account, guard)?;
  let draft = Draft {
    cx,
    chain,
    sender: payer.0,
    gas_limit: cx.gas_limit,
    signers: vec![signer(payer.1, vec![cap("coin.GAS", Vec::new())])],
    rpc: PactRpc::Exec(ExecMsg {
      code: "(coin.create-account (read-msg \"account\") (read-msg \"guard\"))".to_owned(),
      data: data(&[("account", text(account)), ("guard", guard)]),
    }),
  };
  Ok(Submission::new(cx, chain, draft.build(now_ms)?, keys, now_ms))
}

/// A transfer of `amount` from `from`, whose key `public` signs, to `to`;
/// with `to_guard`, the receiver is created where it does not exist.
#[derive(Clone, Debug)]
pub struct Transfer<'a> {
  pub from: &'a str,
  pub public: &'a str,
  pub to: &'a str,
  pub to_guard: Option<PactValue>,
  pub amount: Decimal,
}

/// `t` on `chain`, signed by the host, or by the flow when `keys` holds
/// the key.
///
/// # Errors
///
/// A command that does not encode.
pub fn transfer(
  cx: &Context,
  chain: ChainId,
  t: Transfer<'_>,
  keys: Vec<SigningKey>,
  now_ms: u64,
) -> Result<Submission, AccountError> {
  let amount = PactValue::Decimal(t.amount);
  let (code, values) = match t.to_guard {
    Some(guard) => (
      "(coin.transfer-create (read-msg \"from\") (read-msg \"to\") (read-msg \"guard\") (read-msg \"amount\"))",
      data(&[
        ("from", text(t.from)),
        ("to", text(t.to)),
        ("guard", guard),
        ("amount", amount.clone()),
      ]),
    ),
    None => (
      "(coin.transfer (read-msg \"from\") (read-msg \"to\") (read-msg \"amount\"))",
      data(&[("from", text(t.from)), ("to", text(t.to)), ("amount", amount.clone())]),
    ),
  };
  let draft = Draft {
    cx,
    chain,
    sender: t.from,
    gas_limit: cx.gas_limit,
    signers: vec![signer(
      t.public,
      vec![
        cap("coin.TRANSFER", vec![text(t.from), text(t.to), amount]),
        cap("coin.GAS", Vec::new()),
      ],
    )],
    rpc: PactRpc::Exec(ExecMsg {
      code: code.to_owned(),
      data: values,
    }),
  };
  Ok(Submission::new(cx, chain, draft.build(now_ms)?, keys, now_ms))
}

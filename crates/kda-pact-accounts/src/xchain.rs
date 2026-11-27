//! A cross-chain transfer: `coin.transfer-crosschain` on the source chain,
//! its SPV proof once the target chain can see it, and the continuation on
//! the target, its gas paid by the network's cross-chain gas station
//! where it has one. Each stage leaves its trace in [`CrossChainState`],
//! from which a flow resumes after the host stops.

use kda_chainweb_version::{ChainId, XCHAIN_GAS_LIMIT, xchain_gas_station};
use kda_pact_api::{CommandResult, ContMsg, ExecMsg, KeyFile, PactRpc};
use kda_pact_crypto::{PactHash, decode_base64url};
use kda_pact_value::json::{Json, string};
use kda_pact_value::{DefPactId, PactValue, Text};

use crate::flow::{
  AccountError, Answer, Context, Draft, Flow, Need, Outcome, Step, cap, data, guard_for, signer, text,
};
use crate::submit::{Submission, Transfer};

/// Who pays gas for the continuation on the target chain.
#[derive(Clone, Debug)]
pub enum ContinuationPayer {
  /// The network's cross-chain gas station, which needs no signature.
  Station(&'static str),
  /// An account on the target chain, its key `public` signing for gas (by
  /// the flow when `keys` holds it, by the host otherwise).
  Account {
    account: String,
    public: String,
    keys: Vec<KeyFile>,
  },
}

impl ContinuationPayer {
  /// The network's station, where it has one.
  #[must_use]
  pub fn station(network: &str) -> Option<Self> {
    xchain_gas_station(network).map(Self::Station)
  }
}

/// How far a cross-chain transfer got: what a host keeps to resume it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossChainState {
  pub source: ChainId,
  pub target: ChainId,
  /// The first step's request key, once it was sent.
  pub start: Option<PactHash>,
  pub pact_id: Option<String>,
  pub proof: Option<String>,
  /// The continuation's request key, once it was sent.
  pub finish: Option<PactHash>,
}

impl CrossChainState {
  #[must_use]
  pub fn to_json(&self) -> String {
    let field = |out: &mut String, name: &str, value: Option<&str>| {
      out.push(',');
      string(out, name);
      out.push(':');
      match value {
        Some(v) => string(out, v),
        None => out.push_str("null"),
      }
    };
    let mut out = format!("{{\"source\":\"{}\",\"target\":\"{}\"", self.source, self.target);
    field(&mut out, "start", self.start.map(PactHash::to_text).as_deref());
    field(&mut out, "pactId", self.pact_id.as_deref());
    field(&mut out, "proof", self.proof.as_deref());
    field(&mut out, "finish", self.finish.map(PactHash::to_text).as_deref());
    out.push('}');
    out
  }

  /// # Errors
  ///
  /// Text [`Self::to_json`] did not write.
  pub fn from_json(text: &str) -> Result<Self, AccountError> {
    let bad = || AccountError::Value("not a cross-chain transfer's state".to_owned());
    let json = Json::parse(text).ok_or_else(bad)?;
    let chain = |k: &str| -> Result<ChainId, AccountError> {
      json
        .get(k)
        .and_then(Json::as_str)
        .and_then(|c| c.parse().ok())
        .map(ChainId)
        .ok_or_else(bad)
    };
    let optional = |k: &str| json.get_opt(k).and_then(Json::as_str).map(str::to_owned);
    let key = |k: &str| -> Result<Option<PactHash>, AccountError> {
      optional(k)
        .map(|t| {
          decode_base64url(t.as_bytes())
            .ok()
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
            .map(PactHash::from_bytes)
            .ok_or_else(bad)
        })
        .transpose()
    };
    Ok(Self {
      source: chain("source")?,
      target: chain("target")?,
      start: key("start")?,
      pact_id: optional("pactId"),
      proof: optional("proof"),
      finish: key("finish")?,
    })
  }
}

#[derive(Clone, Copy, Debug)]
enum Proving {
  Ready,
  Asked,
  /// The target cannot see the first step yet: wait, then ask again.
  Retry,
}

#[derive(Clone, Debug)]
enum Phase {
  Start(Submission),
  Prove { proving: Proving, attempt: u32 },
  Finish(Submission),
  Failed(AccountError),
}

/// A cross-chain transfer as a flow, done with both steps' results.
#[derive(Clone, Debug)]
pub struct CrossChain {
  cx: Context,
  state: CrossChainState,
  payer: ContinuationPayer,
  phase: Phase,
  started: Option<Box<CommandResult>>,
  deadline_ms: u64,
}

impl CrossChain {
  /// Starts `t` from `source` to `target`; the host signs the first step
  /// unless `keys` holds its key. The receiver is created on the target
  /// with `t.to_guard`, or its `k:` key.
  ///
  /// # Errors
  ///
  /// A receiver with no guard, or a command that does not encode.
  pub fn start(
    cx: &Context,
    source: ChainId,
    target: ChainId,
    t: Transfer<'_>,
    payer: ContinuationPayer,
    keys: Vec<KeyFile>,
    now_ms: u64,
  ) -> Result<Self, AccountError> {
    let amount = PactValue::Decimal(t.amount);
    let target_text = text(&target.to_string());
    let draft = Draft {
      cx,
      chain: source,
      sender: t.from,
      gas_limit: cx.gas_limit,
      signers: vec![signer(
        t.public,
        vec![
          cap(
            "coin.TRANSFER_XCHAIN",
            vec![text(t.from), text(t.to), amount.clone(), target_text.clone()],
          ),
          cap("coin.GAS", Vec::new()),
        ],
      )],
      rpc: PactRpc::Exec(ExecMsg {
        code: "(coin.transfer-crosschain (read-msg \"from\") (read-msg \"to\") (read-msg \"guard\") (read-msg \"target\") (read-msg \"amount\"))"
          .to_owned(),
        data: data(&[
          ("from", text(t.from)),
          ("to", text(t.to)),
          ("guard", guard_for(t.to, t.to_guard)?),
          ("target", target_text),
          ("amount", amount),
        ]),
      }),
    };
    let start = Submission::new(cx, source, draft.build(now_ms)?, keys, now_ms);
    Ok(Self {
      cx: cx.clone(),
      state: CrossChainState {
        source,
        target,
        start: None,
        pact_id: None,
        proof: None,
        finish: None,
      },
      payer,
      phase: Phase::Start(start),
      started: None,
      deadline_ms: deadline(cx, now_ms),
    })
  }

  /// The transfer `state` describes, from where it got to.
  ///
  /// # Errors
  ///
  /// A state whose first step was never sent, which has nothing to resume.
  pub fn resume(
    cx: &Context,
    state: CrossChainState,
    payer: ContinuationPayer,
    now_ms: u64,
  ) -> Result<Self, AccountError> {
    // The first step is polled again even when the transfer got further,
    // for its result and the defpact it started.
    let Some(start) = state.start else {
      return Err(AccountError::Value(
        "the transfer was never sent; start it again".to_owned(),
      ));
    };
    let phase = Phase::Start(Submission::sent(cx, state.source, start, now_ms));
    Ok(Self {
      cx: cx.clone(),
      state,
      payer,
      phase,
      started: None,
      deadline_ms: deadline(cx, now_ms),
    })
  }

  /// How far the transfer got.
  #[must_use]
  pub fn state(&self) -> CrossChainState {
    let mut state = self.state.clone();
    match &self.phase {
      Phase::Start(s) => state.start = state.start.or(s.request_key()),
      Phase::Finish(s) => state.finish = state.finish.or(s.request_key()),
      Phase::Prove { .. } | Phase::Failed(_) => {},
    }
    state
  }

  fn finish(&mut self, now_ms: u64) -> Result<Submission, AccountError> {
    let (Some(pact_id), Some(proof)) = (self.state.pact_id.clone(), self.state.proof.clone()) else {
      return Err(AccountError::Value("no proof to continue with".to_owned()));
    };
    let (sender, gas_limit, signers, keys) = match &self.payer {
      ContinuationPayer::Station(station) => ((*station).to_owned(), XCHAIN_GAS_LIMIT, Vec::new(), Vec::new()),
      ContinuationPayer::Account { account, public, keys } => (
        account.clone(),
        self.cx.gas_limit,
        vec![signer(public, vec![cap("coin.GAS", Vec::new())])],
        keys.clone(),
      ),
    };
    let draft = Draft {
      cx: &self.cx,
      chain: self.state.target,
      sender: &sender,
      gas_limit,
      signers,
      rpc: PactRpc::Continuation(ContMsg {
        pact_id: DefPactId(Text::from(pact_id.as_str())),
        step: 1,
        rollback: false,
        data: data(&[]),
        proof: Some(proof),
      }),
    };
    Ok(Submission::new(
      &self.cx,
      self.state.target,
      draft.build(now_ms)?,
      keys,
      now_ms,
    ))
  }
}

fn deadline(cx: &Context, now_ms: u64) -> u64 {
  now_ms.saturating_add(cx.ttl.saturating_mul(1000))
}

impl Flow for CrossChain {
  fn next(&mut self, now_ms: u64) -> Result<Step, AccountError> {
    loop {
      match &mut self.phase {
        Phase::Failed(e) => return Err(e.clone()),
        Phase::Start(s) => match s.next(now_ms)? {
          Step::Need(n) => return Ok(Step::Need(n)),
          Step::Done(Outcome::Result(r)) => {
            self.state.start = s.request_key().or(self.state.start);
            let pact_id = r
              .continuation
              .as_ref()
              .map(|c| c.id.0.to_string())
              .ok_or_else(|| AccountError::Node("the first step started no defpact".to_owned()))?;
            self.state.pact_id = Some(pact_id);
            self.started = Some(r);
            self.phase = match self.state.finish {
              Some(finish) => Phase::Finish(Submission::sent(&self.cx, self.state.target, finish, now_ms)),
              None => Phase::Prove {
                proving: Proving::Ready,
                attempt: 0,
              },
            };
          },
          Step::Done(_) => return Err(AccountError::Value("an outcome the flow did not expect".to_owned())),
        },
        Phase::Prove { proving, attempt } => {
          if self.state.proof.is_some() {
            self.phase = Phase::Finish(self.finish(now_ms)?);
            continue;
          }
          let Some(key) = self.state.start else {
            return Err(AccountError::Value("no first step to prove".to_owned()));
          };
          match *proving {
            Proving::Ready => {
              *proving = Proving::Asked;
              return Ok(Step::Need(Need::Spv {
                chain: self.state.source,
                key,
                target: self.state.target,
              }));
            },
            Proving::Asked => return Err(AccountError::Value("the last need was not answered".to_owned())),
            Proving::Retry => {
              *attempt += 1;
              let Some(ms) = self.cx.schedule().wait(*attempt, now_ms, Some(self.deadline_ms)) else {
                return Err(AccountError::Timeout(
                  "no SPV proof of the first step before the TTL ran out".to_owned(),
                ));
              };
              *proving = Proving::Ready;
              return Ok(Step::Need(Need::Wait(ms)));
            },
          }
        },
        Phase::Finish(s) => match s.next(now_ms)? {
          Step::Need(n) => return Ok(Step::Need(n)),
          Step::Done(Outcome::Result(finish)) => {
            self.state.finish = s.request_key().or(self.state.finish);
            let start = self
              .started
              .clone()
              .ok_or_else(|| AccountError::Value("the first step's result is missing".to_owned()))?;
            return Ok(Step::Done(Outcome::CrossChain { start, finish }));
          },
          Step::Done(_) => return Err(AccountError::Value("an outcome the flow did not expect".to_owned())),
        },
      }
    }
  }

  fn cross_chain_state(&self) -> Option<CrossChainState> {
    Some(self.state())
  }

  fn answer(&mut self, answer: Result<Answer, String>) {
    match &mut self.phase {
      Phase::Start(s) | Phase::Finish(s) => s.answer(answer),
      Phase::Prove { proving, .. } => match answer {
        Ok(Answer::Spv(proof)) => {
          self.state.proof = Some(proof);
          *proving = Proving::Ready;
        },
        Err(_) => *proving = Proving::Retry,
        Ok(_) => {
          self.phase = Phase::Failed(AccountError::Value("an answer the flow did not ask for".to_owned()));
        },
      },
      Phase::Failed(_) => {},
    }
  }
}

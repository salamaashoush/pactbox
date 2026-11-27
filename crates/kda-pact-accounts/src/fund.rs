//! Funding an account for testing from what the network offers
//! (`kda_chainweb_version::funding`): the development network's operator,
//! which signs with its published key; testnet06's faucet, whose gas
//! station pays and whose request a one-off key signs; or any account the
//! host names and signs for.

use kda_chainweb_version::{ChainId, Funding, funding};
use kda_pact_api::{ExecMsg, KeyFile, PactRpc};
use kda_pact_crypto::{decode_base16, ed25519_public_key, encode_base16, generate_ed25519_keypair};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::PactValue;

use crate::flow::{AccountError, Answer, Context, Draft, Flow, Outcome, Step, cap, data, guard_for, signer, text};
use crate::read::{Details, details};
use crate::submit::{Submission, Transfer, transfer};

/// Where the funds come from.
#[derive(Clone, Debug)]
pub enum FundSource {
  /// An account the flow signs for itself: the operator's published key.
  Operator { account: String, key: KeyFile },
  /// A faucet module paying from its own account, at most `max` a request.
  Faucet {
    module: String,
    account: String,
    max: Decimal,
  },
  /// An account the host signs for.
  Account { account: String, public: String },
}

impl FundSource {
  /// The network's own source, where it has one.
  ///
  /// # Errors
  ///
  /// A published key or amount that does not read, which would be a
  /// mistake in the network's definition.
  pub fn of(network: &str) -> Result<Option<Self>, AccountError> {
    let bad = |what: &str| AccountError::Value(format!("{network}'s funding: {what}"));
    Ok(match funding(network) {
      None => None,
      Some(Funding::Operator {
        account,
        public,
        secret,
      }) => {
        let secret: [u8; 32] = decode_base16(secret.as_bytes())
          .ok()
          .and_then(|b| b.try_into().ok())
          .ok_or_else(|| bad("its secret"))?;
        if encode_base16(&ed25519_public_key(&secret)) != public {
          return Err(bad("its secret is not its key's"));
        }
        Some(Self::Operator {
          account: account.to_owned(),
          key: KeyFile {
            public: ed25519_public_key(&secret),
            secret,
          },
        })
      },
      Some(Funding::Faucet { module, account, max }) => Some(Self::Faucet {
        module: module.to_owned(),
        account: account.to_owned(),
        max: Decimal::read_haskell(max).ok_or_else(|| bad("its maximum"))?,
      }),
    })
  }
}

#[derive(Clone, Debug)]
enum Phase {
  /// Whether the account exists, which decides a faucet's request.
  Check(Details),
  Submit(Submission),
}

/// Funding one account on one chain; done with the command's result.
#[derive(Clone, Debug)]
pub struct Fund {
  cx: Context,
  chain: ChainId,
  source: FundSource,
  account: String,
  guard: PactValue,
  amount: Decimal,
  phase: Phase,
}

/// Funds `account` on `chain` with `amount` from `source`, creating it with
/// `guard` (or its `k:` key) where it does not exist.
///
/// # Errors
///
/// No guard for a new account, an amount over a faucet's maximum, or a
/// command that does not encode.
pub fn fund(
  cx: &Context,
  chain: ChainId,
  source: FundSource,
  account: &str,
  guard: Option<PactValue>,
  amount: Decimal,
  now_ms: u64,
) -> Result<Fund, AccountError> {
  let guard = guard_for(account, guard)?;
  let phase = match &source {
    FundSource::Faucet { max, .. } if amount > *max => {
      return Err(AccountError::Value(format!(
        "the faucet gives at most {} a request",
        max.to_pact_string()
      )));
    },
    FundSource::Faucet { .. } => Phase::Check(details(cx, account, &[chain], now_ms)?),
    FundSource::Operator { account: from, key } => {
      let t = Transfer {
        from,
        public: &key.public_hex(),
        to: account,
        to_guard: Some(guard.clone()),
        amount: amount.clone(),
      };
      Phase::Submit(transfer(cx, chain, t, vec![key.clone()], now_ms)?)
    },
    FundSource::Account { account: from, public } => {
      let t = Transfer {
        from,
        public,
        to: account,
        to_guard: Some(guard.clone()),
        amount: amount.clone(),
      };
      Phase::Submit(transfer(cx, chain, t, Vec::new(), now_ms)?)
    },
  };
  Ok(Fund {
    cx: cx.clone(),
    chain,
    source,
    account: account.to_owned(),
    guard,
    amount,
    phase,
  })
}

impl Fund {
  /// The faucet's request: `create-and-request-coin` for a new account,
  /// `request-coin` for one that exists, signed by a key made for it.
  fn faucet(&self, exists: bool, now_ms: u64) -> Result<Submission, AccountError> {
    let FundSource::Faucet {
      module,
      account: faucet,
      ..
    } = &self.source
    else {
      return Err(AccountError::Value("not a faucet".to_owned()));
    };
    let pair = generate_ed25519_keypair().map_err(|e| AccountError::Value(e.to_string()))?;
    let key = KeyFile {
      public: pair.public,
      secret: pair.secret,
    };
    let amount = PactValue::Decimal(self.amount.clone());
    let (code, values) = if exists {
      (
        format!("({module}.request-coin (read-msg \"account\") (read-msg \"amount\"))"),
        data(&[("account", text(&self.account)), ("amount", amount.clone())]),
      )
    } else {
      (
        format!("({module}.create-and-request-coin (read-msg \"account\") (read-msg \"guard\") (read-msg \"amount\"))"),
        data(&[
          ("account", text(&self.account)),
          ("guard", self.guard.clone()),
          ("amount", amount.clone()),
        ]),
      )
    };
    let draft = Draft {
      cx: &self.cx,
      chain: self.chain,
      sender: faucet,
      gas_limit: self.cx.gas_limit,
      signers: vec![signer(
        &key.public_hex(),
        vec![
          cap(
            &format!("{module}.GAS_PAYER"),
            vec![
              text(&self.account),
              PactValue::Integer(Integer::from(1_i64)),
              PactValue::Decimal(Decimal::from_integer(Integer::from(1_i64))),
            ],
          ),
          cap("coin.TRANSFER", vec![text(faucet), text(&self.account), amount]),
        ],
      )],
      rpc: PactRpc::Exec(ExecMsg { code, data: values }),
    };
    Ok(Submission::new(
      &self.cx,
      self.chain,
      draft.build(now_ms)?,
      vec![key],
      now_ms,
    ))
  }
}

impl Flow for Fund {
  fn next(&mut self, now_ms: u64) -> Result<Step, AccountError> {
    loop {
      match &mut self.phase {
        Phase::Submit(s) => return s.next(now_ms),
        Phase::Check(d) => match d.next(now_ms)? {
          Step::Need(n) => return Ok(Step::Need(n)),
          Step::Done(Outcome::Accounts(found)) => {
            let exists = found.iter().any(|a| a.details.is_some());
            self.phase = Phase::Submit(self.faucet(exists, now_ms)?);
          },
          Step::Done(_) => return Err(AccountError::Value("an outcome the flow did not expect".to_owned())),
        },
      }
    }
  }

  fn answer(&mut self, answer: Result<Answer, String>) {
    match &mut self.phase {
      Phase::Check(d) => d.answer(answer),
      Phase::Submit(s) => s.answer(answer),
    }
  }
}

//! An account's details on each of several chains, read through `/local`.

use pactbox_api::{ExecMsg, PactResult, PactRpc, SigData};
use pactbox_chainweb_version::ChainId;

use crate::flow::{
  AccountError, Answer, ChainAccount, Context, Draft, Flow, Need, Outcome, Step, data, text, unsigned,
};

/// `coin.details` of one account on each chain in turn.
#[derive(Clone, Debug)]
pub struct Details {
  commands: Vec<(ChainId, SigData)>,
  found: Vec<ChainAccount>,
  asked: bool,
  failed: Option<AccountError>,
}

/// The account's details on every one of `chains`, absent where it does
/// not exist.
///
/// # Errors
///
/// A command that does not encode.
pub fn details(cx: &Context, account: &str, chains: &[ChainId], now_ms: u64) -> Result<Details, AccountError> {
  let commands = chains
    .iter()
    .map(|chain| {
      let draft = Draft {
        cx,
        chain: *chain,
        sender: "",
        gas_limit: cx.gas_limit,
        signers: Vec::new(),
        rpc: PactRpc::Exec(ExecMsg {
          code: "(coin.details (read-msg \"account\"))".to_owned(),
          data: data(&[("account", text(account))]),
        }),
      };
      Ok((*chain, draft.build(now_ms)?))
    })
    .collect::<Result<_, AccountError>>()?;
  Ok(Details {
    commands,
    found: Vec::new(),
    asked: false,
    failed: None,
  })
}

impl Flow for Details {
  fn next(&mut self, _now_ms: u64) -> Result<Step, AccountError> {
    if let Some(e) = &self.failed {
      return Err(e.clone());
    }
    match self.commands.get(self.found.len()) {
      Some((chain, command)) => {
        self.asked = true;
        Ok(Step::Need(Need::Local {
          chain: *chain,
          command: unsigned(command),
        }))
      },
      None => Ok(Step::Done(Outcome::Accounts(self.found.clone()))),
    }
  }

  fn answer(&mut self, answer: Result<Answer, String>) {
    let Some((chain, _)) = self.commands.get(self.found.len()).filter(|_| self.asked) else {
      return;
    };
    self.asked = false;
    match answer {
      Ok(Answer::Local(result)) => {
        let details = match result.result {
          PactResult::Success(v) => Some(v),
          // `coin.details` fails when the account has no row.
          PactResult::Failure(e) if e.message.contains("No value found") || e.message.contains("row not found") => None,
          PactResult::Failure(_) => {
            self.failed = Some(AccountError::Failed(result));
            return;
          },
        };
        self.found.push(ChainAccount { chain: *chain, details });
      },
      Ok(_) => {
        self.failed = Some(AccountError::Value("an answer the flow did not ask for".to_owned()));
      },
      Err(e) => self.failed = Some(AccountError::Node(e)),
    }
  }
}

//! Reading an account's balance and guard from chain state, the one read
//! both references make: `(<module>.details "<account>")`, or for a
//! poly-fungible token its ledger's `(details "<token>" "<account>")`.
//! The writer caches what it reads; a query reads an entry the writer has
//! not refreshed yet the same way.

use std::sync::Arc;

use pactbox_api::{Command, PactResult};
use pactbox_chainweb_version::ChainId;
use pactbox_num::Decimal;
use pactbox_value::names::Field;
use pactbox_value::{Guard, Object, PactValue};

/// The command reading an account; the names are passed as data rather
/// than spliced into code.
#[must_use]
pub fn details_command(network: &str, chain: ChainId, module: &str, account: &str, token: &str, now: i64) -> Command {
  let string = |s: &str| PactValue::String(s.into());
  let field = |s: &str| Field(s.into());
  let (code, data) = if token.is_empty() {
    (
      format!("({module}.details (read-string \"account\"))"),
      Object::from_fields([(field("account"), string(account))]),
    )
  } else {
    (
      format!("({module}.details (read-string \"token\") (read-string \"account\"))"),
      Object::from_fields([(field("account"), string(account)), (field("token"), string(token))]),
    )
  };
  Command::local_read(
    network,
    &chain.to_string(),
    code,
    PactValue::Object(Arc::new(data)),
    now,
  )
}

/// What a `details` read found.
#[derive(Clone, Debug, Default)]
pub struct Details {
  /// Pact decimal text.
  pub balance: Option<String>,
  pub guard: Option<PactValue>,
  /// The keys of a keyset guard.
  pub keys: Vec<String>,
}

impl Details {
  /// The balance and guard in a `details` result; nothing for a failure,
  /// which is what reading an account the chain does not have gives.
  #[must_use]
  pub fn of(result: &PactResult) -> Self {
    let PactResult::Success(PactValue::Object(o)) = result else {
      return Self::default();
    };
    let balance = match o.get("balance") {
      Some(PactValue::Decimal(d)) => Some(d.to_pact_string()),
      Some(PactValue::Integer(i)) => Some(Decimal::from_integer(i.clone()).to_pact_string()),
      _ => None,
    };
    let guard = o.get("guard").filter(|g| matches!(g, PactValue::Guard(_))).cloned();
    let keys = match &guard {
      Some(PactValue::Guard(g)) => match &**g {
        Guard::KeySet(ks) => ks.keys.iter().map(ToString::to_string).collect(),
        _ => Vec::new(),
      },
      _ => Vec::new(),
    };
    Self { balance, guard, keys }
  }
}

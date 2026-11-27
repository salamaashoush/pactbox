//! Accounts: an account's chains are those the index saw it on in a
//! transfer, its balances and guards those the writer cached, and an
//! entry the writer has not refreshed is read the same way through the
//! host or the node.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_graphql::{Context, ID, Interface, Object};
use kda_chainweb_version::ChainId;
use kda_pact_api::PactResult;
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::PactValue;
use kda_pact_value::json::Json;

use super::connection::{Total, connection, window};
use super::scalars;
use super::transaction::Transaction;
use super::transfer::Transfer;
use super::{Api, ids, paged, paged_from};
use crate::account::{Details, details_command};
use crate::query::{self, AccountRow, TransferFilter, TxFilter};
use crate::source::read_options;

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// What a balance read found: the balance as Pact decimal text and the
/// guard as Pact JSON.
#[derive(Clone, Debug, Default)]
pub(crate) struct Held {
  pub(crate) balance: Option<String>,
  pub(crate) guard: Option<String>,
}

/// An account's balance and guard on a chain: cached when fresh, read
/// through chain state otherwise.
pub(crate) async fn held(
  api: &Api,
  row: Option<&AccountRow>,
  module: &str,
  account: &str,
  chain: ChainId,
  token: &str,
) -> Held {
  if let Some(r) = row
    && !r.stale
  {
    return Held {
      balance: r.balance.clone(),
      guard: r.guard.clone(),
    };
  }
  let command = details_command(api.network_id(), chain, module, account, token, now());
  match api.local(chain, command, read_options()).await {
    Some(Ok(result)) => {
      let d = Details::of(&result.result);
      Held {
        balance: d.balance,
        guard: d.guard.map(|g| g.to_stable_json()),
      }
    },
    _ => Held {
      balance: row.and_then(|r| r.balance.clone()),
      guard: row.and_then(|r| r.guard.clone()),
    },
  }
}

/// A guard, as the reference types it: one with a function is a user
/// guard, one with keys a keyset, and any other only its JSON.
#[derive(Interface)]
#[graphql(
  name = "IGuard",
  field(name = "keys", ty = "Vec<String>", deprecation = "deprecated, use KeysetGuard.keys"),
  field(
    name = "predicate",
    ty = "&str",
    deprecation = "deprecated, use KeysetGuard.predicate"
  ),
  field(name = "raw", ty = "String")
)]
pub(crate) enum IGuard {
  Keyset(KeysetGuard),
  User(UserGuard),
  Raw(RawGuard),
}

pub(crate) struct KeysetGuard {
  keys: Vec<String>,
  predicate: String,
  raw: String,
}

#[Object(name = "KeysetGuard")]
impl KeysetGuard {
  #[graphql(complexity = "5 + child_complexity")]
  async fn keys(&self) -> Vec<String> {
    self.keys.clone()
  }

  #[graphql(complexity = "child_complexity")]
  async fn predicate(&self) -> &str {
    &self.predicate
  }

  #[graphql(complexity = "child_complexity")]
  async fn raw(&self) -> &str {
    &self.raw
  }
}

pub(crate) struct UserGuard {
  fun: String,
  args: Vec<String>,
  raw: String,
}

#[Object(name = "UserGuard")]
impl UserGuard {
  #[graphql(complexity = "5 + child_complexity")]
  async fn args(&self) -> Vec<String> {
    self.args.clone()
  }

  #[graphql(complexity = "child_complexity")]
  async fn fun(&self) -> String {
    self.fun.clone()
  }

  #[graphql(complexity = "child_complexity", deprecation = "deprecated, use KeysetGuard.keys")]
  async fn keys(&self) -> Vec<String> {
    Vec::new()
  }

  #[graphql(
    complexity = "child_complexity",
    deprecation = "deprecated, use KeysetGuard.predicate"
  )]
  async fn predicate(&self) -> &str {
    ""
  }

  #[graphql(complexity = "child_complexity")]
  async fn raw(&self) -> &str {
    &self.raw
  }
}

pub(crate) struct RawGuard {
  raw: String,
}

#[Object(name = "RawGuard")]
impl RawGuard {
  #[graphql(complexity = "child_complexity", deprecation = "deprecated, use KeysetGuard.keys")]
  async fn keys(&self) -> Vec<String> {
    Vec::new()
  }

  #[graphql(
    complexity = "child_complexity",
    deprecation = "deprecated, use KeysetGuard.predicate"
  )]
  async fn predicate(&self) -> &str {
    ""
  }

  #[graphql(complexity = "child_complexity")]
  async fn raw(&self) -> &str {
    &self.raw
  }
}

impl IGuard {
  /// The guard whose Pact JSON is `json`; `null` for none.
  pub(crate) fn of(json: Option<&str>) -> Self {
    let Some(text) = json else {
      return Self::Raw(RawGuard { raw: "null".to_owned() });
    };
    let parsed = Json::parse(text);
    let strings = |j: Option<&Json>| -> Vec<String> {
      j.and_then(Json::as_array)
        .map(|items| items.iter().filter_map(Json::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
    };
    if let Some(j) = &parsed {
      if let Some(fun) = j.get("fun").and_then(Json::as_str) {
        let args = j
          .get("args")
          .and_then(Json::as_array)
          .map(|a| a.iter().map(Json::to_text).collect())
          .unwrap_or_default();
        return Self::User(UserGuard {
          fun: fun.to_owned(),
          args,
          raw: text.to_owned(),
        });
      }
      let keys = strings(j.get("keys"));
      if !keys.is_empty() {
        return Self::Keyset(KeysetGuard {
          keys,
          predicate: j.get("pred").and_then(Json::as_str).unwrap_or_default().to_owned(),
          raw: text.to_owned(),
        });
      }
    }
    Self::Raw(RawGuard { raw: text.to_owned() })
  }
}

connection!(
  FungibleChainAccountTransactionsConnection = "FungibleChainAccountTransactionsConnection",
  FungibleChainAccountTransactionsConnectionEdge = "FungibleChainAccountTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  FungibleChainAccountTransfersConnection = "FungibleChainAccountTransfersConnection",
  FungibleChainAccountTransfersConnectionEdge = "FungibleChainAccountTransfersConnectionEdge",
  Transfer,
  edges: required,
  total: yes
);
connection!(
  FungibleAccountTransactionsConnection = "FungibleAccountTransactionsConnection",
  FungibleAccountTransactionsConnectionEdge = "FungibleAccountTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  FungibleAccountTransfersConnection = "FungibleAccountTransfersConnection",
  FungibleAccountTransfersConnectionEdge = "FungibleAccountTransfersConnectionEdge",
  Transfer,
  edges: required,
  total: yes
);
connection!(
  NonFungibleAccountTransactionsConnection = "NonFungibleAccountTransactionsConnection",
  NonFungibleAccountTransactionsConnectionEdge = "NonFungibleAccountTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  NonFungibleAccountTransfersConnection = "NonFungibleAccountTransfersConnection",
  NonFungibleAccountTransfersConnectionEdge = "NonFungibleAccountTransfersConnectionEdge",
  Transfer,
  edges: required,
  total: yes
);
connection!(
  NonFungibleChainAccountTransactionsConnection = "NonFungibleChainAccountTransactionsConnection",
  NonFungibleChainAccountTransactionsConnectionEdge = "NonFungibleChainAccountTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  NonFungibleChainAccountTransfersConnection = "NonFungibleChainAccountTransfersConnection",
  NonFungibleChainAccountTransfersConnectionEdge = "NonFungibleChainAccountTransfersConnectionEdge",
  Transfer,
  edges: required,
  total: yes
);

/// Transactions sent by an account, paged.
async fn sent(
  ctx: &Context<'_>,
  filter: TxFilter,
  w: crate::read::Window,
) -> async_graphql::Result<(crate::read::Page<query::TxRow>, Total)> {
  let api = ctx.data_unchecked::<Arc<Api>>();
  let f = filter.clone();
  let page = api.read(move |c| query::transactions(c, &f, &w)).await?;
  Ok((page, Total::count(move |c| query::count_transactions(c, &filter))))
}

async fn moved(
  ctx: &Context<'_>,
  filter: TransferFilter,
  w: crate::read::Window,
) -> async_graphql::Result<(crate::read::Page<query::TransferRow>, Total)> {
  let api = ctx.data_unchecked::<Arc<Api>>();
  let f = filter.clone();
  let page = api.read(move |c| query::transfers(c, &f, &w)).await?;
  Ok((page, Total::count(move |c| query::count_transfers(c, &filter))))
}

/// A fungible account on one chain. Its balance and guard are read when
/// a query selects them, once.
#[derive(Clone)]
pub(crate) struct FungibleChainAccount {
  pub(crate) module: String,
  pub(crate) account: String,
  pub(crate) chain: ChainId,
  row: Option<AccountRow>,
  held: Arc<tokio::sync::OnceCell<Held>>,
}

impl FungibleChainAccount {
  pub(crate) fn new(module: &str, account: &str, chain: ChainId, row: Option<AccountRow>) -> Self {
    Self {
      module: module.to_owned(),
      account: account.to_owned(),
      chain,
      row,
      held: Arc::new(tokio::sync::OnceCell::new()),
    }
  }

  /// The account's entry on `chain`; one the index has not seen is read
  /// through chain state, and `None` when that has none either.
  pub(crate) async fn read(
    api: &Api,
    module: &str,
    account: &str,
    chain: ChainId,
  ) -> async_graphql::Result<Option<Self>> {
    let (m, a) = (module.to_owned(), account.to_owned());
    let rows = api.read(move |c| query::fungible_account(c, &m, &a)).await?;
    let found = Self::new(module, account, chain, rows.into_iter().find(|r| r.chain == chain));
    if found.row.is_none() && found.holding(api).await.balance.is_none() {
      return Ok(None);
    }
    Ok(Some(found))
  }

  /// Every chain the index saw the account on, in chain order.
  pub(crate) async fn all(api: &Api, module: &str, account: &str) -> async_graphql::Result<Vec<Self>> {
    let (m, a) = (module.to_owned(), account.to_owned());
    let rows = api.read(move |c| query::fungible_account(c, &m, &a)).await?;
    Ok(
      rows
        .into_iter()
        .map(|r| Self::new(module, account, r.chain, Some(r)))
        .collect(),
    )
  }

  pub(crate) async fn holding(&self, api: &Api) -> &Held {
    self
      .held
      .get_or_init(|| held(api, self.row.as_ref(), &self.module, &self.account, self.chain, ""))
      .await
  }

  async fn balance_text(&self, api: &Api) -> String {
    self
      .holding(api)
      .await
      .balance
      .clone()
      .unwrap_or_else(|| "0.0".to_owned())
  }
}

#[Object(name = "FungibleChainAccount")]
impl FungibleChainAccount {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id(
      "FungibleChainAccount",
      &ids::list(&[&self.chain.to_string(), &self.module, &self.account]),
    )
  }

  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "child_complexity")]
  async fn balance(&self, ctx: &Context<'_>) -> f64 {
    self
      .balance_text(ctx.data_unchecked::<Arc<Api>>())
      .await
      .parse()
      .unwrap_or_default()
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn fungible_name(&self) -> &String {
    &self.module
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn guard(&self, ctx: &Context<'_>) -> IGuard {
    IGuard::of(self.holding(ctx.data_unchecked::<Arc<Api>>()).await.guard.as_deref())
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<FungibleChainAccountTransactionsConnection> {
    let filter = TxFilter {
      sender: Some(self.account.clone()),
      module: Some(self.module.clone()),
      chain: Some(self.chain),
      ..TxFilter::default()
    };
    let (page, total) = sent(ctx, filter, window(first, last, after, before)?).await?;
    Ok(FungibleChainAccountTransactionsConnection::of(
      page,
      Transaction::of,
      total,
    ))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<FungibleChainAccountTransfersConnection> {
    let filter = TransferFilter {
      account: Some(self.account.clone()),
      module: Some(self.module.clone()),
      chain: Some(self.chain),
      ..TransferFilter::default()
    };
    let (page, total) = moved(ctx, filter, window(first, last, after, before)?).await?;
    Ok(FungibleChainAccountTransfersConnection::of(page, Transfer::of, total))
  }
}

/// A fungible account across chains.
pub(crate) struct FungibleAccount {
  pub(crate) module: String,
  pub(crate) account: String,
  pub(crate) chains: Vec<FungibleChainAccount>,
}

impl FungibleAccount {
  /// The account, `None` when the index never saw it.
  pub(crate) async fn read(api: &Api, module: &str, account: &str) -> async_graphql::Result<Option<Self>> {
    let chains = FungibleChainAccount::all(api, module, account).await?;
    if chains.is_empty() {
      return Ok(None);
    }
    Ok(Some(Self {
      module: module.to_owned(),
      account: account.to_owned(),
      chains,
    }))
  }
}

fn sum(texts: impl IntoIterator<Item = String>) -> String {
  texts
    .into_iter()
    .filter_map(|t| Decimal::parse(&t))
    .fold(Decimal::from_integer(Integer::ZERO), |a, b| a.add(&b))
    .to_pact_string()
}

#[Object(name = "FungibleAccount")]
impl FungibleAccount {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id("FungibleAccount", &ids::list(&[&self.module, &self.account]))
  }

  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn chain_accounts(&self) -> &Vec<FungibleChainAccount> {
    &self.chains
  }

  #[graphql(complexity = "child_complexity")]
  async fn fungible_name(&self) -> &String {
    &self.module
  }

  #[graphql(complexity = "child_complexity")]
  async fn total_balance(&self, ctx: &Context<'_>) -> scalars::Decimal {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let mut balances = Vec::with_capacity(self.chains.len());
    for c in &self.chains {
      balances.push(c.balance_text(api).await);
    }
    scalars::Decimal::nearest(&sum(balances))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<FungibleAccountTransactionsConnection> {
    let filter = TxFilter {
      sender: Some(self.account.clone()),
      module: Some(self.module.clone()),
      ..TxFilter::default()
    };
    let (page, total) = sent(ctx, filter, window(first, last, after, before)?).await?;
    Ok(FungibleAccountTransactionsConnection::of(page, Transaction::of, total))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<FungibleAccountTransfersConnection> {
    let filter = TransferFilter {
      account: Some(self.account.clone()),
      module: Some(self.module.clone()),
      ..TransferFilter::default()
    };
    let (page, total) = moved(ctx, filter, window(first, last, after, before)?).await?;
    Ok(FungibleAccountTransfersConnection::of(page, Transfer::of, total))
  }
}

/// What marmalade says of a token.
#[derive(Clone, Debug, Default)]
pub(crate) struct NonFungibleToken {
  precision: i32,
  supply: i32,
  uri: String,
}

#[Object(name = "NonFungibleToken")]
impl NonFungibleToken {
  #[graphql(complexity = "child_complexity")]
  async fn precision(&self) -> i32 {
    self.precision
  }

  #[graphql(complexity = "child_complexity")]
  async fn supply(&self) -> i32 {
    self.supply
  }

  #[graphql(complexity = "child_complexity")]
  async fn uri(&self) -> &String {
    &self.uri
  }
}

fn whole(v: Option<&PactValue>) -> i32 {
  let int = match v {
    Some(PactValue::Integer(i)) => Some(i.clone()),
    Some(PactValue::Decimal(d)) => Some(d.round_to(0).mantissa().clone()),
    Some(PactValue::Object(o)) => match o.get("int") {
      Some(PactValue::Integer(i)) => Some(i.clone()),
      _ => None,
    },
    _ => None,
  };
  int.and_then(|i| i32::try_from(i.wrapping_to_i64()).ok()).unwrap_or(0)
}

/// A token an account holds on a chain.
#[derive(Clone)]
pub(crate) struct NonFungibleTokenBalance {
  account: String,
  chain: ChainId,
  module: String,
  token: String,
  held: Held,
}

impl NonFungibleTokenBalance {
  fn ledger(&self) -> &'static str {
    if self.module == "marmalade-v2.ledger" {
      "v2"
    } else {
      "v1"
    }
  }

  async fn of(api: &Api, row: &AccountRow) -> Self {
    Self {
      account: row.account.clone(),
      chain: row.chain,
      module: row.module.clone(),
      token: row.token.clone(),
      held: held(api, Some(row), &row.module, &row.account, row.chain, &row.token).await,
    }
  }
}

#[Object(name = "NonFungibleTokenBalance")]
impl NonFungibleTokenBalance {
  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "child_complexity")]
  async fn balance(&self) -> i32 {
    whole(
      self
        .held
        .balance
        .as_deref()
        .and_then(Decimal::parse)
        .map(PactValue::Decimal)
        .as_ref(),
    )
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn guard(&self) -> IGuard {
    IGuard::of(self.held.guard.as_deref())
  }

  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id(
      "NonFungibleTokenBalance",
      &ids::list(&[&self.token, &self.account, &self.chain.to_string()]),
    )
  }

  /// marmalade v2's `get-token-info`, or v1's `get-policy-info`.
  #[graphql(complexity = "child_complexity")]
  async fn info(&self, ctx: &Context<'_>) -> Option<NonFungibleToken> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let call = if self.ledger() == "v2" {
      "get-token-info"
    } else {
      "get-policy-info"
    };
    let token = PactValue::Object(Arc::new(kda_pact_value::Object::from_fields([(
      kda_pact_value::names::Field("token".into()),
      PactValue::String(self.token.as_str().into()),
    )])));
    let command = kda_pact_api::Command::local_read(
      api.network_id(),
      &self.chain.to_string(),
      format!("({}.{call} (read-string \"token\"))", self.module),
      token,
      now(),
    );
    let Some(Ok(result)) = api.local(self.chain, command, read_options()).await else {
      return None;
    };
    let PactResult::Success(PactValue::Object(o)) = &result.result else {
      return None;
    };
    let info = if self.ledger() == "v1" {
      match o.get("token") {
        Some(PactValue::Object(t)) => Arc::clone(t),
        _ => Arc::clone(o),
      }
    } else {
      Arc::clone(o)
    };
    let uri = match info.get("uri") {
      Some(PactValue::String(u)) => u.to_string(),
      _ => match info.get("manifest") {
        Some(PactValue::Object(m)) => match m.get("uri") {
          Some(PactValue::Object(u)) => match (u.get("scheme"), u.get("data")) {
            (Some(PactValue::String(s)), Some(PactValue::String(d))) => format!("data:{s},{d}"),
            _ => "unknown".to_owned(),
          },
          _ => "unknown".to_owned(),
        },
        _ => "unknown".to_owned(),
      },
    };
    Some(NonFungibleToken {
      precision: whole(info.get("precision")),
      supply: whole(info.get("supply")),
      uri,
    })
  }

  #[graphql(complexity = "child_complexity")]
  async fn token_id(&self) -> &String {
    &self.token
  }

  #[graphql(complexity = "child_complexity")]
  async fn version(&self) -> &'static str {
    self.ledger()
  }
}

/// A non-fungible account on one chain.
#[derive(Clone)]
pub(crate) struct NonFungibleChainAccount {
  account: String,
  chain: ChainId,
  balances: Vec<NonFungibleTokenBalance>,
}

#[Object(name = "NonFungibleChainAccount")]
impl NonFungibleChainAccount {
  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id(
      "NonFungibleChainAccount",
      &ids::list(&[&self.chain.to_string(), &self.account]),
    )
  }

  #[graphql(complexity = "5 + child_complexity")]
  async fn non_fungible_token_balances(&self) -> &Vec<NonFungibleTokenBalance> {
    &self.balances
  }

  #[graphql(complexity = "paged_from(10, child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<NonFungibleChainAccountTransactionsConnection> {
    let filter = TxFilter {
      nft_account: Some(self.account.clone()),
      chain: Some(self.chain),
      ..TxFilter::default()
    };
    let (page, total) = sent(ctx, filter, window(first, last, after, before)?).await?;
    Ok(NonFungibleChainAccountTransactionsConnection::of(
      page,
      Transaction::of,
      total,
    ))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<NonFungibleChainAccountTransfersConnection> {
    let filter = TransferFilter {
      account: Some(self.account.clone()),
      nft: Some(true),
      chain: Some(self.chain),
      ..TransferFilter::default()
    };
    let (page, total) = moved(ctx, filter, window(first, last, after, before)?).await?;
    Ok(NonFungibleChainAccountTransfersConnection::of(
      page,
      Transfer::of,
      total,
    ))
  }
}

/// A non-fungible account across chains.
pub(crate) struct NonFungibleAccount {
  account: String,
  balances: Vec<NonFungibleTokenBalance>,
}

impl NonFungibleAccount {
  /// The account's poly-fungible tokens, `None` when it holds none.
  pub(crate) async fn read(api: &Api, account: &str) -> async_graphql::Result<Option<Self>> {
    let a = account.to_owned();
    let rows = api.read(move |c| query::token_balances(c, &a)).await?;
    if rows.is_empty() {
      return Ok(None);
    }
    let mut balances = Vec::with_capacity(rows.len());
    for r in &rows {
      balances.push(NonFungibleTokenBalance::of(api, r).await);
    }
    Ok(Some(Self {
      account: account.to_owned(),
      balances,
    }))
  }

  pub(crate) fn on(&self, chain: ChainId) -> Option<NonFungibleChainAccount> {
    let balances: Vec<NonFungibleTokenBalance> = self.balances.iter().filter(|b| b.chain == chain).cloned().collect();
    (!balances.is_empty()).then(|| NonFungibleChainAccount {
      account: self.account.clone(),
      chain,
      balances,
    })
  }

  pub(crate) fn token(&self, token: &str, chain: ChainId) -> Option<NonFungibleTokenBalance> {
    self
      .balances
      .iter()
      .find(|b| b.token == token && b.chain == chain)
      .cloned()
  }
}

#[Object(name = "NonFungibleAccount")]
impl NonFungibleAccount {
  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn chain_accounts(&self) -> Vec<NonFungibleChainAccount> {
    let mut chains: Vec<ChainId> = self.balances.iter().map(|b| b.chain).collect();
    chains.dedup();
    chains.into_iter().filter_map(|c| self.on(c)).collect()
  }

  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id("NonFungibleAccount", &self.account)
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn non_fungible_token_balances(&self) -> &Vec<NonFungibleTokenBalance> {
    &self.balances
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<NonFungibleAccountTransactionsConnection> {
    let filter = TxFilter {
      nft_account: Some(self.account.clone()),
      ..TxFilter::default()
    };
    let (page, total) = sent(ctx, filter, window(first, last, after, before)?).await?;
    Ok(NonFungibleAccountTransactionsConnection::of(
      page,
      Transaction::of,
      total,
    ))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<NonFungibleAccountTransfersConnection> {
    let filter = TransferFilter {
      account: Some(self.account.clone()),
      nft: Some(true),
      ..TransferFilter::default()
    };
    let (page, total) = moved(ctx, filter, window(first, last, after, before)?).await?;
    Ok(NonFungibleAccountTransfersConnection::of(page, Transfer::of, total))
  }
}

/// `balance`'s row: an account's balance of a module on a chain.
pub(crate) struct BalanceNode {
  pub(crate) account: String,
  pub(crate) module: String,
  pub(crate) chain: ChainId,
  pub(crate) balance: String,
}

#[Object(name = "BalanceNode")]
impl BalanceNode {
  #[graphql(complexity = "child_complexity")]
  async fn account_name(&self) -> &String {
    &self.account
  }

  #[graphql(complexity = "child_complexity")]
  async fn module(&self) -> &String {
    &self.module
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn balance(&self) -> &String {
    &self.balance
  }
}

impl BalanceNode {
  pub(crate) async fn of(api: &Api, row: &AccountRow) -> Self {
    let held = held(api, Some(row), &row.module, &row.account, row.chain, "").await;
    Self {
      account: row.account.clone(),
      module: row.module.clone(),
      chain: row.chain,
      balance: scalars::plain(&held.balance.unwrap_or_else(|| "0".to_owned())),
    }
  }
}

/// A fungible the index has seen on a chain.
pub(crate) struct Token {
  pub(crate) module: String,
  pub(crate) chain: ChainId,
}

#[Object(name = "Token")]
impl Token {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id("Token", &format!("[{},{}]", self.module, self.chain))
  }

  #[graphql(complexity = "child_complexity")]
  async fn name(&self) -> &String {
    &self.module
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn address(&self) -> Option<String> {
    None
  }
}

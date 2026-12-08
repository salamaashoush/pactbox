//! The root query.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_graphql::{Context, ID, InputObject, Interface, Object};
use pactbox_api::{Command, LocalOptions, PactResult};
use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::decode_base64url;
use pactbox_value::json::Json;
use pactbox_value::names::Field;
use pactbox_value::{Object as PactObject, PactValue};

use super::account::{
  BalanceNode, FungibleAccount, FungibleChainAccount, NonFungibleAccount, NonFungibleChainAccount,
  NonFungibleTokenBalance, Token,
};
use super::block::Block;
use super::connection::{Total, connection, window};
use super::event::Event;
use super::network::{GraphConfiguration, NetworkInfo};
use super::scalars::BigInt;
use super::transaction::{Signer, Transaction, TransactionSummary};
use super::transfer::Transfer;
use super::{Api, bad_input, ids, internal, paged};
use crate::filter::ParamsFilter;
use crate::query::{self, EventFilter, TransferFilter, TxFilter};
use crate::read::{Page, Window};
use crate::source::read_options;

/// Every type a node id names.
#[derive(Interface)]
#[graphql(name = "Node", field(name = "id", ty = "ID"))]
pub(crate) enum Node {
  Block(Block),
  Event(Event),
  FungibleAccount(FungibleAccount),
  FungibleChainAccount(FungibleChainAccount),
  NonFungibleAccount(NonFungibleAccount),
  NonFungibleChainAccount(NonFungibleChainAccount),
  NonFungibleTokenBalance(NonFungibleTokenBalance),
  Signer(Signer),
  Transaction(Transaction),
  Transfer(Transfer),
}

connection!(
  QueryBalanceConnection = "QueryBalanceConnection",
  QueryBalanceConnectionEdge = "QueryBalanceConnectionEdge",
  BalanceNode,
  edges: required,
  total: no
);
connection!(
  QueryBlocksFromDepthConnection = "QueryBlocksFromDepthConnection",
  QueryBlocksFromDepthConnectionEdge = "QueryBlocksFromDepthConnectionEdge",
  Block,
  edges: required,
  total: yes
);
connection!(
  QueryBlocksFromHeightConnection = "QueryBlocksFromHeightConnection",
  QueryBlocksFromHeightConnectionEdge = "QueryBlocksFromHeightConnectionEdge",
  Block,
  edges: required,
  total: yes
);
connection!(
  QueryCompletedBlockHeightsConnection = "QueryCompletedBlockHeightsConnection",
  QueryCompletedBlockHeightsConnectionEdge = "QueryCompletedBlockHeightsConnectionEdge",
  Block,
  edges: nullable,
  total: no
);
connection!(
  QueryEventsConnection = "QueryEventsConnection",
  QueryEventsConnectionEdge = "QueryEventsConnectionEdge",
  Event,
  edges: required,
  total: yes
);
connection!(
  QueryTransactionsConnection = "QueryTransactionsConnection",
  QueryTransactionsConnectionEdge = "QueryTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  QueryTransactionsByPublicKeyConnection = "QueryTransactionsByPublicKeyConnection",
  QueryTransactionsByPublicKeyConnectionEdge = "QueryTransactionsByPublicKeyConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);
connection!(
  QueryTransactionsByPactCodeConnection = "QueryTransactionsByPactCodeConnection",
  QueryTransactionsByPactCodeConnectionEdge = "QueryTransactionsByPactCodeConnectionEdge",
  TransactionSummary,
  edges: required,
  total: no
);
connection!(
  QueryTransfersConnection = "QueryTransfersConnection",
  QueryTransfersConnectionEdge = "QueryTransfersConnectionEdge",
  Transfer,
  edges: required,
  total: yes
);
connection!(
  QueryTokensConnection = "QueryTokensConnection",
  QueryTokensEdge = "QueryTokensEdge",
  Token,
  edges: required,
  total: no
);

#[derive(InputObject)]
#[graphql(name = "PactQuery")]
pub(crate) struct PactQuery {
  chain_id: String,
  code: String,
  data: Option<Vec<PactQueryData>>,
}

#[derive(InputObject)]
#[graphql(name = "PactQueryData")]
pub(crate) struct PactQueryData {
  key: String,
  value: String,
}

/// What a `pactQuery` item answered.
pub(crate) struct PactQueryResponse {
  chain: String,
  code: String,
  error: Option<String>,
  result: Option<String>,
  status: String,
}

#[Object(name = "PactQueryResponse")]
impl PactQueryResponse {
  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> &String {
    &self.chain
  }

  #[graphql(complexity = "child_complexity")]
  async fn code(&self) -> &String {
    &self.code
  }

  #[graphql(complexity = "child_complexity")]
  async fn error(&self) -> Option<&String> {
    self.error.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn result(&self) -> Option<&String> {
    self.result.as_ref()
  }

  #[graphql(complexity = "child_complexity")]
  async fn status(&self) -> &String {
    &self.status
  }
}

pub(crate) struct GasLimitEstimation {
  amount: i32,
  input_type: String,
  transaction: String,
  used_preflight: bool,
  used_signature_verification: bool,
}

#[Object(name = "GasLimitEstimation")]
impl GasLimitEstimation {
  #[graphql(complexity = "child_complexity")]
  async fn amount(&self) -> i32 {
    self.amount
  }

  #[graphql(complexity = "child_complexity")]
  async fn input_type(&self) -> &String {
    &self.input_type
  }

  #[graphql(complexity = "child_complexity")]
  async fn transaction(&self) -> &String {
    &self.transaction
  }

  #[graphql(complexity = "child_complexity")]
  async fn used_preflight(&self) -> bool {
    self.used_preflight
  }

  #[graphql(complexity = "child_complexity")]
  async fn used_signature_verification(&self) -> bool {
    self.used_signature_verification
  }
}

pub(crate) fn chain(text: &str) -> async_graphql::Result<ChainId> {
  text
    .parse()
    .map(ChainId)
    .map_err(|_| bad_input(format!("Invalid chain id: {text}")))
}

fn chains(texts: Option<Vec<String>>) -> async_graphql::Result<Option<Vec<ChainId>>> {
  texts.map(|t| t.iter().map(|c| chain(c)).collect()).transpose()
}

fn block_hash(text: &str) -> async_graphql::Result<BlockHash> {
  BlockHash::parse(text).ok_or_else(|| bad_input(format!("Invalid block hash: {text}")))
}

fn request_key(text: &str) -> async_graphql::Result<Vec<u8>> {
  decode_base64url(text.as_bytes()).map_err(|_| bad_input(format!("Invalid request key: {text}")))
}

fn height(n: Option<i32>, what: &str) -> async_graphql::Result<Option<u64>> {
  n.map(|n| u64::try_from(n).map_err(|_| bad_input(format!("{what} cannot be less than 0"))))
    .transpose()
}

/// A page listed lowest first, as `blocksFromHeight` lists: the window
/// read from the other end, the rows and page directions turned round.
fn ascending(w: Window) -> Window {
  Window {
    first: w.last,
    last: w.first.or(if w.last.is_none() {
      Some(crate::read::DEFAULT_PAGE)
    } else {
      None
    }),
    after: w.before,
    before: w.after,
    skip: 0,
  }
}

fn turned<T>(page: Page<T>) -> Page<T> {
  let mut rows = page.rows;
  rows.reverse();
  Page {
    rows,
    has_next: page.has_previous,
    has_previous: page.has_next,
  }
}

fn now() -> i64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

pub struct Query;

#[Object(name = "Query")]
#[expect(
  clippy::too_many_arguments,
  reason = "a resolver takes its field's arguments, which the reference schema fixes"
)]
impl Query {
  /// Cached balances of an account, or of every holder of a module, on
  /// the given chains.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn balance(
    &self,
    ctx: &Context<'_>,
    account_name: Option<String>,
    chain_ids: Option<Vec<String>>,
    module: Option<String>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<QueryBalanceConnection> {
    if account_name.is_none() && module.is_none() {
      return Err(bad_input("Either accountName or module must be provided."));
    }
    let w = window(first, last, after, before)?;
    let chains = chains(chain_ids)?;
    let api = ctx.data_unchecked::<Arc<Api>>();
    let page = api
      .read(move |c| query::balances(c, account_name.as_deref(), module.as_deref(), chains.as_deref(), &w))
      .await?;
    let mut nodes = Vec::with_capacity(page.rows.len());
    for (_, r) in &page.rows {
      nodes.push(BalanceNode::of(api, r).await);
    }
    let mut nodes = nodes.into_iter();
    Ok(QueryBalanceConnection::of(page, |_| {
      nodes.next().unwrap_or_else(|| BalanceNode {
        account: String::new(),
        module: String::new(),
        chain: ChainId(0),
        balance: String::new(),
      })
    }))
  }

  /// Retrieve a block by hash.
  #[graphql(complexity = "1 + child_complexity")]
  async fn block(&self, ctx: &Context<'_>, hash: String) -> async_graphql::Result<Option<Block>> {
    let h = block_hash(&hash)?;
    Ok(
      ctx
        .data_unchecked::<Arc<Api>>()
        .read(move |c| query::block(c, &h))
        .await?
        .map(Block::of),
    )
  }

  /// Blocks at least `minimumDepth` below their chain's head.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn blocks_from_depth(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    chain_ids: Option<Vec<String>>,
    first: Option<i32>,
    last: Option<i32>,
    minimum_depth: i32,
  ) -> async_graphql::Result<Option<QueryBlocksFromDepthConnection>> {
    let w = window(first, last, after, before)?;
    let chains = chains(chain_ids)?;
    let depth = height(Some(minimum_depth), "minimumDepth")?.unwrap_or(0);
    let (page, n) = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::blocks_from_depth(c, chains.as_deref(), depth, &w))
      .await?;
    Ok(Some(QueryBlocksFromDepthConnection::of(
      page,
      Block::of,
      Total::Known(n),
    )))
  }

  /// Blocks from `startHeight`, lowest first.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn blocks_from_height(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    #[graphql(desc = "Default: all chains")] chain_ids: Option<Vec<String>>,
    end_height: Option<i32>,
    first: Option<i32>,
    last: Option<i32>,
    start_height: i32,
  ) -> async_graphql::Result<QueryBlocksFromHeightConnection> {
    let w = ascending(window(first, last, after, before)?);
    let start = height(Some(start_height), "startHeight")?.unwrap_or(0);
    let end = height(end_height, "endHeight")?;
    if end.is_some_and(|e| e < start) {
      return Err(bad_input("Start height cannot be greater than end height"));
    }
    let chains = chains(chain_ids)?;
    let counted = chains.clone();
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::blocks_between(c, chains.as_deref(), start, end, &w))
      .await?;
    Ok(QueryBlocksFromHeightConnection::of(
      turned(page),
      Block::of,
      Total::count(move |c| query::count_blocks_between(c, counted.as_deref(), start, end)),
    ))
  }

  /// The blocks of the `heightCount` highest heights every chain has a
  /// block at (`completedHeights`), or any has, highest first.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn completed_block_heights(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    #[graphql(desc = "Default: all chains")] chain_ids: Option<Vec<String>>,
    #[graphql(
      default_with = "Some(true)",
      desc = "Retrieve blocks from completed heights only. Default: true"
    )]
    completed_heights: Option<bool>,
    first: Option<i32>,
    #[graphql(default_with = "Some(3)")] height_count: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<QueryCompletedBlockHeightsConnection> {
    let w = window(first, last, after, before)?;
    let api = ctx.data_unchecked::<Arc<Api>>();
    let chains = chains(chain_ids)?.unwrap_or_else(|| api.chains());
    let count = height(height_count, "heightCount")?.unwrap_or(3);
    let completed = completed_heights.unwrap_or(true);
    let page = api
      .read(move |c| query::completed_heights(c, &chains, completed, count, &w))
      .await?;
    Ok(QueryCompletedBlockHeightsConnection::of(page, Block::of))
  }

  /// Events by qualified name (`coin.TRANSFER`) or module, newest first.
  /// `parametersFilter` is a Prisma JSON filter over the parameters.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn events(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
    qualified_event_name: Option<String>,
    module_name: Option<String>,
    block_hash: Option<String>,
    request_key: Option<String>,
    chain_id: Option<String>,
    max_height: Option<i32>,
    min_height: Option<i32>,
    minimum_depth: Option<i32>,
    order_index: Option<i32>,
    parameters_filter: Option<String>,
  ) -> async_graphql::Result<QueryEventsConnection> {
    if qualified_event_name.is_some() && module_name.is_some() {
      return Err(bad_input("qualifiedEventName and moduleName cannot be used together."));
    }
    if let Some(p) = &parameters_filter {
      ParamsFilter::parse(p).map_err(|e| bad_input(e.to_string()))?;
    }
    let w = window(first, last, after, before)?;
    let filter = EventFilter {
      qualified: qualified_event_name,
      module: module_name,
      block: block_hash.as_deref().map(self::block_hash).transpose()?,
      request_key: request_key.as_deref().map(self::request_key).transpose()?,
      chain: chain_id.as_deref().map(chain).transpose()?,
      min_height: height(min_height, "minHeight")?,
      max_height: height(max_height, "maxHeight")?,
      min_depth: height(minimum_depth, "minimumDepth")?,
      position: height(order_index, "orderIndex")?,
      params: parameters_filter,
      ..EventFilter::default()
    };
    let f = filter.clone();
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::events(c, &f, &w))
      .await?;
    Ok(QueryEventsConnection::of(
      page,
      Event::of,
      Total::count(move |c| query::count_events(c, &filter)),
    ))
  }

  /// An account of a fungible, such as `coin`, on every chain the index
  /// has seen it on.
  #[graphql(complexity = "1 + child_complexity")]
  async fn fungible_account(
    &self,
    ctx: &Context<'_>,
    account_name: String,
    #[graphql(default_with = "Some(\"coin\".to_owned())")] fungible_name: Option<String>,
  ) -> async_graphql::Result<Option<FungibleAccount>> {
    let module = fungible_name.unwrap_or_else(|| "coin".to_owned());
    FungibleAccount::read(ctx.data_unchecked::<Arc<Api>>(), &module, &account_name).await
  }

  /// The accounts whose keyset guard holds the key.
  #[graphql(complexity = "1 + child_complexity")]
  async fn fungible_accounts_by_public_key(
    &self,
    ctx: &Context<'_>,
    #[graphql(default_with = "Some(\"coin\".to_owned())")] fungible_name: Option<String>,
    public_key: String,
  ) -> async_graphql::Result<Vec<FungibleAccount>> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let module = fungible_name.unwrap_or_else(|| "coin".to_owned());
    let (m, k) = (module.clone(), public_key.clone());
    let rows = api.read(move |c| query::accounts_by_key(c, &m, &k, None)).await?;
    let mut names: Vec<String> = rows.into_iter().map(|r| r.account).collect();
    names.push(format!("k:{public_key}"));
    names.sort();
    names.dedup();
    let mut out = Vec::new();
    for name in names {
      if let Some(a) = FungibleAccount::read(api, &module, &name).await? {
        out.push(a);
      }
    }
    Ok(out)
  }

  /// An account of a fungible on one chain.
  #[graphql(complexity = "1 + child_complexity")]
  async fn fungible_chain_account(
    &self,
    ctx: &Context<'_>,
    account_name: String,
    chain_id: String,
    #[graphql(default_with = "Some(\"coin\".to_owned())")] fungible_name: Option<String>,
  ) -> async_graphql::Result<Option<FungibleChainAccount>> {
    let module = fungible_name.unwrap_or_else(|| "coin".to_owned());
    FungibleChainAccount::read(
      ctx.data_unchecked::<Arc<Api>>(),
      &module,
      &account_name,
      chain(&chain_id)?,
    )
    .await
  }

  /// An account of a fungible on the given chains.
  #[graphql(complexity = "1 + child_complexity")]
  async fn fungible_chain_accounts(
    &self,
    ctx: &Context<'_>,
    account_name: String,
    chain_ids: Option<Vec<String>>,
    #[graphql(default_with = "Some(\"coin\".to_owned())")] fungible_name: Option<String>,
  ) -> async_graphql::Result<Option<Vec<FungibleChainAccount>>> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let module = fungible_name.unwrap_or_else(|| "coin".to_owned());
    let wanted = chains(chain_ids)?;
    let all = FungibleChainAccount::all(api, &module, &account_name).await?;
    Ok(Some(
      all
        .into_iter()
        .filter(|a| wanted.as_ref().is_none_or(|w| w.contains(&a.chain)))
        .collect(),
    ))
  }

  /// The chain accounts whose keyset guard holds the key.
  #[graphql(complexity = "1 + child_complexity")]
  async fn fungible_chain_accounts_by_public_key(
    &self,
    ctx: &Context<'_>,
    chain_id: String,
    #[graphql(default_with = "Some(\"coin\".to_owned())")] fungible_name: Option<String>,
    public_key: String,
  ) -> async_graphql::Result<Vec<FungibleChainAccount>> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let module = fungible_name.unwrap_or_else(|| "coin".to_owned());
    let c = chain(&chain_id)?;
    let (m, k) = (module.clone(), public_key.clone());
    let rows = api
      .read(move |conn| query::accounts_by_key(conn, &m, &k, Some(c)))
      .await?;
    let mut out = Vec::new();
    for r in rows {
      if let Some(a) = FungibleChainAccount::read(api, &module, &r.account, c).await? {
        out.push(a);
      }
    }
    Ok(out)
  }

  /// Estimate the gas of transactions given as JSON: a full transaction
  /// (`cmd`, `hash`, `sigs`), a stringified command (`cmd`), or code
  /// (`code`, `chainId`).
  #[graphql(complexity = "1 + child_complexity")]
  async fn gas_limit_estimate(
    &self,
    ctx: &Context<'_>,
    input: Vec<String>,
  ) -> async_graphql::Result<Vec<GasLimitEstimation>> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let mut out = Vec::with_capacity(input.len());
    for text in input {
      out.push(estimate(api, &text).await?);
    }
    Ok(out)
  }

  /// Get the configuration of the graph.
  #[graphql(complexity = "1 + child_complexity")]
  async fn graph_configuration(&self, ctx: &Context<'_>) -> async_graphql::Result<GraphConfiguration> {
    let lowest = ctx.data_unchecked::<Arc<Api>>().read(query::lowest_height).await?;
    Ok(GraphConfiguration { lowest })
  }

  /// The highest indexed height.
  #[graphql(complexity = "1 + child_complexity")]
  async fn last_block_height(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<BigInt>> {
    let h = ctx.data_unchecked::<Arc<Api>>().read(query::last_height).await?;
    Ok(Some(BigInt::number(h.unwrap_or(0))))
  }

  /// Get information about the network.
  #[graphql(complexity = "1 + child_complexity")]
  async fn network_info(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<NetworkInfo>> {
    Ok(Some(NetworkInfo::read(ctx.data_unchecked::<Arc<Api>>()).await?))
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn node(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Option<Node>> {
    node(ctx.data_unchecked::<Arc<Api>>(), &id).await
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn nodes(&self, ctx: &Context<'_>, ids: Vec<ID>) -> async_graphql::Result<Vec<Option<Node>>> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
      out.push(node(api, &id).await?);
    }
    Ok(out)
  }

  /// An account's poly-fungible tokens on every chain.
  #[graphql(complexity = "1 + child_complexity")]
  async fn non_fungible_account(
    &self,
    ctx: &Context<'_>,
    account_name: String,
  ) -> async_graphql::Result<Option<NonFungibleAccount>> {
    NonFungibleAccount::read(ctx.data_unchecked::<Arc<Api>>(), &account_name).await
  }

  /// An account's poly-fungible tokens on one chain.
  #[graphql(complexity = "1 + child_complexity")]
  async fn non_fungible_chain_account(
    &self,
    ctx: &Context<'_>,
    account_name: String,
    chain_id: String,
  ) -> async_graphql::Result<Option<NonFungibleChainAccount>> {
    let c = chain(&chain_id)?;
    Ok(
      NonFungibleAccount::read(ctx.data_unchecked::<Arc<Api>>(), &account_name)
        .await?
        .and_then(|a| a.on(c)),
    )
  }

  /// Run Pact code through `/local`, without gas or signatures.
  #[graphql(complexity = "1 + child_complexity")]
  async fn pact_query(&self, ctx: &Context<'_>, pact_query: Vec<PactQuery>) -> Vec<PactQueryResponse> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let mut out = Vec::with_capacity(pact_query.len());
    for q in pact_query {
      out.push(pact(api, q).await);
    }
    out
  }

  /// One transaction by request key.
  #[graphql(complexity = "1 + child_complexity")]
  async fn transaction(
    &self,
    ctx: &Context<'_>,
    block_hash: Option<String>,
    minimum_depth: Option<i32>,
    request_key: String,
  ) -> async_graphql::Result<Option<Transaction>> {
    if let Some(d) = minimum_depth {
      if d < 1 {
        return Err(bad_input("Minimum depth must not be lower than 1."));
      }
      if d > 100 {
        return Err(bad_input("Minimum depth must not be higher than 100."));
      }
    }
    let filter = TxFilter {
      request_key: Some(self::request_key(&request_key)?),
      block: block_hash.as_deref().map(self::block_hash).transpose()?,
      min_depth: height(minimum_depth, "minimumDepth")?,
      ..TxFilter::default()
    };
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::transactions(c, &filter, &Window::first(1)))
      .await?;
    Ok(page.rows.into_iter().next().map(|(_, t)| Transaction::of(t)))
  }

  /// Transactions, newest first.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    account_name: Option<String>,
    after: Option<String>,
    before: Option<String>,
    block_hash: Option<String>,
    chain_id: Option<String>,
    first: Option<i32>,
    fungible_name: Option<String>,
    last: Option<i32>,
    max_height: Option<i32>,
    min_height: Option<i32>,
    minimum_depth: Option<i32>,
    request_key: Option<String>,
    is_coinbase: Option<bool>,
  ) -> async_graphql::Result<QueryTransactionsConnection> {
    // Coinbases are block outputs here rather than transactions, so
    // including them changes nothing.
    let _ = is_coinbase;
    let w = window(first, last, after, before)?;
    let filter = TxFilter {
      sender: account_name,
      module: fungible_name,
      block: block_hash.as_deref().map(self::block_hash).transpose()?,
      chain: chain_id.as_deref().map(chain).transpose()?,
      request_key: request_key.as_deref().map(self::request_key).transpose()?,
      min_height: height(min_height, "minHeight")?,
      max_height: height(max_height, "maxHeight")?,
      min_depth: height(minimum_depth, "minimumDepth")?,
      ..TxFilter::default()
    };
    transactions(ctx, filter, w)
      .await
      .map(|(p, t)| QueryTransactionsConnection::of(p, Transaction::of, t))
  }

  /// Transactions a key signed.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions_by_public_key(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
    public_key: String,
  ) -> async_graphql::Result<QueryTransactionsByPublicKeyConnection> {
    let w = window(first, last, after, before)?;
    let filter = TxFilter {
      signer: Some(public_key),
      ..TxFilter::default()
    };
    transactions(ctx, filter, w)
      .await
      .map(|(p, t)| QueryTransactionsByPublicKeyConnection::of(p, Transaction::of, t))
  }

  /// Transactions whose code holds the text.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions_by_pact_code(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
    pact_code: String,
  ) -> async_graphql::Result<QueryTransactionsByPactCodeConnection> {
    let w = window(first, last, after, before)?;
    let filter = TxFilter {
      code: Some(pact_code),
      ..TxFilter::default()
    };
    let (page, _) = transactions(ctx, filter, w).await?;
    Ok(QueryTransactionsByPactCodeConnection::of(page, |t| {
      TransactionSummary(Transaction::of(t))
    }))
  }

  /// Transfers, newest first.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transfers(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
    block_hash: Option<String>,
    request_key: Option<String>,
    account_name: Option<String>,
    chain_id: Option<String>,
    fungible_name: Option<String>,
    #[graphql(name = "isNFT")] is_nft: Option<bool>,
  ) -> async_graphql::Result<QueryTransfersConnection> {
    if is_nft == Some(true) && fungible_name.is_some() {
      return Err(bad_input("isNFT and fungibleName cannot be used together"));
    }
    let w = window(first, last, after, before)?;
    let filter = TransferFilter {
      account: account_name,
      nft: if fungible_name.is_some() {
        None
      } else {
        Some(is_nft.unwrap_or(false))
      },
      module: fungible_name,
      chain: chain_id.as_deref().map(chain).transpose()?,
      block: block_hash.as_deref().map(self::block_hash).transpose()?,
      request_key: request_key.as_deref().map(self::request_key).transpose()?,
      ..TransferFilter::default()
    };
    let f = filter.clone();
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::transfers(c, &f, &w))
      .await?;
    Ok(QueryTransfersConnection::of(
      page,
      Transfer::of,
      Total::count(move |c| query::count_transfers(c, &filter)),
    ))
  }

  /// The fungibles the index has seen, by chain.
  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn tokens(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<QueryTokensConnection> {
    let w = window(first, last, after, before)?;
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::tokens(c, &w))
      .await?;
    Ok(QueryTokensConnection::of(page, |(module, chain)| Token {
      module,
      chain,
    }))
  }
}

async fn transactions(
  ctx: &Context<'_>,
  filter: TxFilter,
  w: Window,
) -> async_graphql::Result<(Page<query::TxRow>, Total)> {
  let f = filter.clone();
  let page = ctx
    .data_unchecked::<Arc<Api>>()
    .read(move |c| query::transactions(c, &f, &w))
    .await?;
  Ok((page, Total::count(move |c| query::count_transactions(c, &filter))))
}

/// The node an id names; `None` for one the index does not hold.
async fn node(api: &Api, id: &ID) -> async_graphql::Result<Option<Node>> {
  let Some((kind, parts)) = ids::parse(id) else {
    return Ok(None);
  };
  let part = |i: usize| parts.get(i).cloned().unwrap_or_default();
  Ok(match kind.as_str() {
    "Block" => {
      let Some(h) = BlockHash::parse(&part(0)) else {
        return Ok(None);
      };
      api
        .read(move |c| query::block(c, &h))
        .await?
        .map(|b| Node::Block(Block::of(b)))
    },
    "Transaction" => {
      let filter = TxFilter {
        block: BlockHash::parse(&part(0)),
        request_key: decode_base64url(part(1).as_bytes()).ok(),
        ..TxFilter::default()
      };
      if filter.block.is_none() || filter.request_key.is_none() {
        return Ok(None);
      }
      api
        .read(move |c| query::transactions(c, &filter, &Window::first(1)))
        .await?
        .rows
        .into_iter()
        .next()
        .map(|(_, t)| Node::Transaction(Transaction::of(t)))
    },
    "Event" => event_node(api, &part(0), &part(1), &part(2)).await?,
    "Transfer" => transfer_node(api, &part(0), &part(2), &part(4)).await?,
    "FungibleAccount" => FungibleAccount::read(api, &part(0), &part(1))
      .await?
      .map(Node::FungibleAccount),
    "FungibleChainAccount" => {
      let Ok(c) = chain(&part(0)) else {
        return Ok(None);
      };
      FungibleChainAccount::read(api, &part(1), &part(2), c)
        .await?
        .map(Node::FungibleChainAccount)
    },
    "NonFungibleAccount" => NonFungibleAccount::read(api, &part(0))
      .await?
      .map(Node::NonFungibleAccount),
    "NonFungibleChainAccount" => {
      let Ok(c) = chain(&part(0)) else {
        return Ok(None);
      };
      NonFungibleAccount::read(api, &part(1))
        .await?
        .and_then(|a| a.on(c))
        .map(Node::NonFungibleChainAccount)
    },
    "NonFungibleTokenBalance" => {
      let Ok(c) = chain(&part(2)) else {
        return Ok(None);
      };
      NonFungibleAccount::read(api, &part(1))
        .await?
        .and_then(|a| a.token(&part(0), c))
        .map(Node::NonFungibleTokenBalance)
    },
    "Signer" => signer_node(api, &part(0), &part(1)).await?,
    _ => None,
  })
}

async fn event_node(api: &Api, block: &str, position: &str, key: &str) -> async_graphql::Result<Option<Node>> {
  let Some(block) = BlockHash::parse(block) else {
    return Ok(None);
  };
  let Some((request_key, coinbase, position)) = located(block, key, position.parse().ok(), api).await? else {
    return Ok(None);
  };
  let filter = EventFilter {
    block: Some(block),
    request_key,
    coinbase,
    position,
    ..EventFilter::default()
  };
  Ok(
    api
      .read(move |c| query::events(c, &filter, &Window::first(1)))
      .await?
      .rows
      .into_iter()
      .next()
      .map(|(_, e)| Node::Event(Event::of(e))),
  )
}

async fn transfer_node(api: &Api, block: &str, position: &str, key: &str) -> async_graphql::Result<Option<Node>> {
  let Some(block) = BlockHash::parse(block) else {
    return Ok(None);
  };
  let Some((request_key, coinbase, position)) = located(block, key, position.parse().ok(), api).await? else {
    return Ok(None);
  };
  let filter = TransferFilter {
    block: Some(block),
    request_key,
    coinbase,
    position,
    ..TransferFilter::default()
  };
  Ok(
    api
      .read(move |c| query::transfers(c, &filter, &Window::first(1)))
      .await?
      .rows
      .into_iter()
      .next()
      .map(|(_, t)| Node::Transfer(Transfer::of(t))),
  )
}

async fn signer_node(api: &Api, key: &str, position: &str) -> async_graphql::Result<Option<Node>> {
  let (Ok(request_key), Ok(position)) = (decode_base64url(key.as_bytes()), position.parse::<usize>()) else {
    return Ok(None);
  };
  let filter = TxFilter {
    request_key: Some(request_key),
    ..TxFilter::default()
  };
  let found = api
    .read(move |c| query::transactions(c, &filter, &Window::first(1)))
    .await?
    .rows
    .into_iter()
    .next();
  Ok(found.and_then(|(_, t)| Signer::of(&Transaction::of(t), position).map(Node::Signer)))
}

/// Where a row named by block, request key and position is: the request
/// key of a transaction, or the block's coinbase.
async fn located(
  block: BlockHash,
  key: &str,
  position: Option<u64>,
  api: &Api,
) -> async_graphql::Result<Option<(Option<Vec<u8>>, bool, Option<u64>)>> {
  let Ok(bytes) = decode_base64url(key.as_bytes()) else {
    return Ok(None);
  };
  let row = api.read(move |c| query::block(c, &block)).await?;
  let Some(row) = row else {
    return Ok(None);
  };
  let coinbase = bytes == row.header.parent().to_string().into_bytes();
  Ok(Some((if coinbase { None } else { Some(bytes) }, coinbase, position)))
}

async fn pact(api: &Api, q: PactQuery) -> PactQueryResponse {
  let respond = |status: &str, result: Option<String>, error: Option<String>| PactQueryResponse {
    chain: q.chain_id.clone(),
    code: q.code.clone(),
    error,
    result,
    status: status.to_owned(),
  };
  let Ok(c) = chain(&q.chain_id) else {
    return respond("error", None, Some(format!("Invalid chain id: {}", q.chain_id)));
  };
  let data = PactObject::from_fields(
    q.data
      .iter()
      .flatten()
      .map(|d| (Field(d.key.as_str().into()), PactValue::String(d.value.as_str().into()))),
  );
  let command = Command::local_read(
    api.network_id(),
    &c.to_string(),
    q.code.clone(),
    PactValue::Object(Arc::new(data)),
    now(),
  );
  match api.local(c, command, read_options()).await {
    None => respond("error", None, Some("no chain state to run Pact against".to_owned())),
    Some(Err(e)) => respond("error", None, Some(e)),
    Some(Ok(r)) => match r.result {
      PactResult::Success(v) => respond("success", Some(v.to_stable_json()), None),
      PactResult::Failure(e) => respond("error", None, Some(e.message)),
    },
  }
}

async fn estimate(api: &Api, text: &str) -> async_graphql::Result<GasLimitEstimation> {
  let unparsed = || bad_input("Unable to parse input as JSON. Please check the input and try again.");
  let json = Json::parse(text).ok_or_else(unparsed)?;
  let (input_type, command, chain_text, signatures) = if json.get("cmd").is_some() && json.get("hash").is_some() {
    let command = Command::from_json(text.as_bytes()).map_err(|e| bad_input(e.to_string()))?;
    ("full-transaction", command, None, true)
  } else if let Some(cmd) = json.get("cmd").and_then(Json::as_str) {
    (
      "stringified-command",
      Command::new(cmd.to_owned(), Vec::new()),
      None,
      false,
    )
  } else if let (Some(code), Some(chain_id)) = (
    json.get("code").and_then(Json::as_str),
    json.get("chainId").and_then(Json::as_str),
  ) {
    let network = json.get("networkId").and_then(Json::as_str).unwrap_or(api.network_id());
    let command = Command::local_read(
      network,
      chain_id,
      code.to_owned(),
      PactValue::Object(Arc::new(PactObject::default())),
      now(),
    );
    ("code", command, Some(chain_id.to_owned()), false)
  } else {
    return Err(bad_input(
      "Unknown input type. Please see the documentation for the supported input types.",
    ));
  };
  let chain_text = match chain_text {
    Some(c) => c,
    None => {
      pactbox_api::Payload::from_json(command.cmd.as_bytes())
        .map_err(|e| bad_input(e.to_string()))?
        .meta
        .chain_id
    },
  };
  let c = chain(&chain_text)?;
  let options = LocalOptions {
    preflight: true,
    skip_signatures: !signatures,
    rewind_depth: 0,
  };
  let transaction = command.to_json();
  let result = api
    .local(c, command, options)
    .await
    .ok_or_else(|| internal("no chain state to estimate against"))?
    .map_err(|_| internal("Chainweb Node was unable to estimate the gas limit"))?;
  Ok(GasLimitEstimation {
    amount: i32::try_from(result.gas).unwrap_or(i32::MAX),
    input_type: input_type.to_owned(),
    transaction,
    used_preflight: true,
    used_signature_verification: signatures,
  })
}

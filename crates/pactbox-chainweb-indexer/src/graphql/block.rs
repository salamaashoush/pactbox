//! Blocks: every field but the counts is decoded from the stored header
//! with `pactbox-chainweb-header`.

use std::sync::Arc;

use async_graphql::{Context, ID, Object};
use pactbox_chainweb_header::difficulty::difficulty;
use pactbox_crypto::{encode_base16, encode_base64url};
use pactbox_num::Integer;

use super::account::FungibleChainAccount;
use super::connection::{Total, connection, window};
use super::event::Event;
use super::scalars::{self, BigInt, DateTime};
use super::transaction::Transaction;
use super::{Api, ids, paged};
use crate::query::{self, BlockRow, TxFilter};

/// A little-endian 256-bit number as decimal text.
pub(crate) fn decimal(word: &[u8; 32]) -> String {
  let base = Integer::from(256);
  word
    .iter()
    .rev()
    .fold(Integer::ZERO, |acc, &b| &(&acc * &base) + &Integer::from(i64::from(b)))
    .to_string()
}

#[derive(Clone)]
pub(crate) struct Block(pub(crate) Arc<BlockRow>);

impl Block {
  pub(crate) fn of(row: BlockRow) -> Self {
    Self(Arc::new(row))
  }
}

pub(crate) struct BlockNeighbor {
  chain: String,
  hash: String,
}

#[Object(name = "BlockNeighbor")]
impl BlockNeighbor {
  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> &String {
    &self.chain
  }

  #[graphql(complexity = "child_complexity")]
  async fn hash(&self) -> &String {
    &self.hash
  }
}

connection!(
  BlockEventsConnection = "BlockEventsConnection",
  BlockEventsConnectionEdge = "BlockEventsConnectionEdge",
  Event,
  edges: required,
  total: yes
);
connection!(
  BlockTransactionsConnection = "BlockTransactionsConnection",
  BlockTransactionsConnectionEdge = "BlockTransactionsConnectionEdge",
  Transaction,
  edges: required,
  total: yes
);

#[Object(name = "Block")]
impl Block {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    ids::id("Block", &self.0.hash.to_string())
  }

  #[graphql(complexity = "child_complexity")]
  async fn hash(&self) -> String {
    self.0.hash.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> BigInt {
    BigInt::number(self.0.header.chain().0)
  }

  #[graphql(complexity = "child_complexity")]
  async fn creation_time(&self) -> DateTime {
    DateTime::micros(self.0.header.creation_time())
  }

  /// The difficulty of the block.
  #[graphql(complexity = "child_complexity")]
  async fn difficulty(&self) -> BigInt {
    let text = difficulty(self.0.header.target()).map_or_else(|_| "0".to_owned(), |d| decimal(&d));
    match text.parse::<i128>() {
      Ok(n) => BigInt::number(n),
      Err(_) => BigInt(scalars::nearest(&text)),
    }
  }

  /// The moment the difficulty is adjusted to maintain a block validation
  /// time of 30 seconds.
  #[graphql(complexity = "child_complexity")]
  async fn epoch(&self) -> DateTime {
    DateTime::micros(self.0.header.epoch_start())
  }

  #[graphql(complexity = "child_complexity")]
  async fn flags(&self) -> scalars::Decimal {
    scalars::Decimal::text(self.0.header.fields().fork_state.to_string())
  }

  #[graphql(complexity = "child_complexity")]
  async fn height(&self) -> BigInt {
    BigInt::number(self.0.header.height())
  }

  #[graphql(complexity = "child_complexity")]
  async fn nonce(&self) -> scalars::Decimal {
    scalars::Decimal::text(self.0.header.fields().nonce.to_string())
  }

  #[graphql(complexity = "child_complexity")]
  async fn payload_hash(&self) -> String {
    self.0.header.payload_hash().to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn weight(&self) -> String {
    encode_base64url(self.0.header.weight())
  }

  #[graphql(complexity = "child_complexity")]
  async fn target(&self) -> String {
    encode_base64url(self.0.header.target())
  }

  /// The coinbase's output, as the payload holds it.
  #[graphql(complexity = "child_complexity")]
  async fn coinbase(&self) -> String {
    String::from_utf8_lossy(&self.0.coinbase).into_owned()
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn neighbors(&self) -> Vec<BlockNeighbor> {
    self
      .0
      .header
      .fields()
      .adjacents
      .iter()
      .map(|(c, h)| BlockNeighbor {
        chain: c.to_string(),
        hash: h.to_string(),
      })
      .collect()
  }

  /// The proof of work hash, as lower-case hex of its big-endian bytes.
  #[graphql(complexity = "child_complexity")]
  async fn pow_hash(&self, ctx: &Context<'_>) -> String {
    let mut h = self.0.header.pow_hash(ctx.data_unchecked::<Arc<Api>>().version());
    h.reverse();
    encode_base16(&h)
  }

  /// Orphans are not indexed.
  #[graphql(complexity = "child_complexity")]
  async fn canonical(&self) -> bool {
    true
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn parent(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Block>> {
    let parent = self.0.header.parent();
    Ok(
      ctx
        .data_unchecked::<Arc<Api>>()
        .read(move |c| query::block(c, &parent))
        .await?
        .map(Block::of),
    )
  }

  #[graphql(complexity = "child_complexity")]
  async fn total_gas_used_in_kda(&self) -> scalars::Decimal {
    scalars::Decimal::text(scalars::fixed(&self.0.gas, 10))
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn events(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<BlockEventsConnection> {
    let w = window(first, last, after, before)?;
    let id = self.0.id;
    let (page, n) = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::block_events(c, id, &w))
      .await?;
    Ok(BlockEventsConnection::of(page, Event::of, Total::Known(n)))
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn miner_account(&self, ctx: &Context<'_>) -> async_graphql::Result<FungibleChainAccount> {
    let api = ctx.data_unchecked::<Arc<Api>>();
    let chain = self.0.header.chain();
    Ok(
      FungibleChainAccount::read(api, "coin", &self.0.miner, chain)
        .await?
        .unwrap_or_else(|| FungibleChainAccount::new("coin", &self.0.miner, chain, None)),
    )
  }

  #[graphql(complexity = "paged(child_complexity, first, last)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    after: Option<String>,
    before: Option<String>,
    first: Option<i32>,
    last: Option<i32>,
  ) -> async_graphql::Result<BlockTransactionsConnection> {
    let w = window(first, last, after, before)?;
    let filter = TxFilter {
      block: Some(self.0.hash),
      ..TxFilter::default()
    };
    let f = filter.clone();
    let page = ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::transactions(c, &f, &w))
      .await?;
    Ok(BlockTransactionsConnection::of(
      page,
      Transaction::of,
      Total::Known(self.0.transactions),
    ))
  }
}

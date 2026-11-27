//! Transfers, with the other side of a cross-chain transfer as the index
//! paired it when the two steps were indexed.

use std::sync::Arc;

use async_graphql::{Context, ID, Object};
use kda_pact_api::{Command, Payload};
use kda_pact_crypto::encode_base64url;

use super::block::Block;
use super::event::request_key;
use super::scalars::{self, BigInt, DateTime};
use super::transaction::Transaction;
use super::{Api, ids, internal};
use crate::query::{self, TransferRow};

#[derive(Clone)]
pub(crate) struct Transfer(Arc<TransferRow>);

impl Transfer {
  pub(crate) fn of(row: TransferRow) -> Self {
    Self(Arc::new(row))
  }
}

#[Object(name = "Transfer")]
impl Transfer {
  #[graphql(complexity = "child_complexity")]
  async fn amount(&self) -> scalars::Decimal {
    scalars::Decimal::text(scalars::plain(&self.0.amount))
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn block(&self, ctx: &Context<'_>) -> async_graphql::Result<Block> {
    let id = self.0.block;
    ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::block_by_id(c, id))
      .await?
      .map(Block::of)
      .ok_or_else(|| internal("the transfer's block is not indexed"))
  }

  #[graphql(complexity = "child_complexity", deprecation = "Use `block.hash` field instead.")]
  async fn block_hash(&self) -> String {
    self.0.block_hash.to_string()
  }

  #[graphql(complexity = "child_complexity", deprecation = "Use `block.chainId` field instead.")]
  async fn chain_id(&self) -> BigInt {
    BigInt::number(self.0.chain.0)
  }

  /// The transaction's creation time, or the block's for a coinbase, in
  /// whole seconds as the reference has it.
  #[graphql(complexity = "child_complexity")]
  async fn creation_time(&self) -> DateTime {
    let sent = self
      .0
      .command
      .as_deref()
      .and_then(|c| Command::from_json(c).ok())
      .and_then(|c| Payload::from_json(c.cmd.as_bytes()).ok())
      .map(|p| p.meta.creation_time.wrapping_to_i64());
    DateTime::seconds(sent.unwrap_or(self.0.block_time.div_euclid(1_000_000)))
  }

  /// The other side of a cross-chain transfer.
  #[graphql(complexity = "1 + child_complexity")]
  async fn cross_chain_transfer(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Transfer>> {
    let Some(id) = self.0.counterpart else {
      return Ok(None);
    };
    Ok(
      ctx
        .data_unchecked::<Arc<Api>>()
        .read(move |c| query::transfer_by_id(c, id))
        .await?
        .map(Transfer::of),
    )
  }

  #[graphql(complexity = "child_complexity", deprecation = "Use `block.height` field instead.")]
  async fn height(&self) -> BigInt {
    BigInt::number(self.0.height)
  }

  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    let t = &self.0;
    ids::id(
      "Transfer",
      &ids::list(&[
        &t.block_hash.to_string(),
        &t.chain.to_string(),
        &t.position.to_string(),
        &encode_base64url(&t.module_hash),
        &request_key(t.request_key.as_deref(), &t.parent),
      ]),
    )
  }

  #[graphql(complexity = "child_complexity")]
  async fn module_hash(&self) -> String {
    encode_base64url(&self.0.module_hash)
  }

  #[graphql(complexity = "child_complexity")]
  async fn module_name(&self) -> &String {
    &self.0.module
  }

  /// The transfer's event's order among its transaction's events.
  #[graphql(complexity = "child_complexity")]
  async fn order_index(&self) -> BigInt {
    BigInt::number(self.0.position)
  }

  #[graphql(complexity = "child_complexity")]
  async fn receiver_account(&self) -> &String {
    &self.0.receiver
  }

  #[graphql(complexity = "child_complexity")]
  async fn request_key(&self) -> String {
    request_key(self.0.request_key.as_deref(), &self.0.parent)
  }

  #[graphql(complexity = "child_complexity")]
  async fn sender_account(&self) -> &String {
    &self.0.sender
  }

  /// The token id of a poly-fungible transfer.
  #[graphql(complexity = "child_complexity")]
  async fn token_id(&self) -> Option<&String> {
    self.0.token.as_ref()
  }

  /// The transaction that made the transfer; none for a coinbase.
  #[graphql(complexity = "1 + child_complexity")]
  async fn transaction(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Transaction>> {
    let Some(id) = self.0.tx else {
      return Ok(None);
    };
    Ok(
      ctx
        .data_unchecked::<Arc<Api>>()
        .read(move |c| query::transaction_by_id(c, id))
        .await?
        .map(Transaction::of),
    )
  }
}

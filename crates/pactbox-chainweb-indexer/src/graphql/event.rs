//! Events. A coinbase event has no transaction; its request key is the
//! coinbase's, the text of the parent block's hash taken as bytes.

use std::sync::Arc;

use async_graphql::{Context, ID, Object};
use pactbox_crypto::encode_base64url;

use super::block::Block;
use super::scalars::BigInt;
use super::transaction::Transaction;
use super::{Api, ids, internal};
use crate::query::{self, EventRow};

#[derive(Clone)]
pub(crate) struct Event(Arc<EventRow>);

impl Event {
  pub(crate) fn of(row: EventRow) -> Self {
    Self(Arc::new(row))
  }
}

/// The request key of a row's transaction, or of its block's coinbase.
pub(crate) fn request_key(key: Option<&[u8]>, parent: &pactbox_chainweb_header::BlockHash) -> String {
  match key {
    Some(k) => encode_base64url(k),
    None => encode_base64url(parent.to_string().as_bytes()),
  }
}

#[Object(name = "Event")]
impl Event {
  #[graphql(complexity = "child_complexity")]
  pub(crate) async fn id(&self) -> ID {
    let e = &self.0;
    ids::id(
      "Event",
      &ids::list(&[
        &e.block_hash.to_string(),
        &e.position.to_string(),
        &request_key(e.request_key.as_deref(), &e.parent),
      ]),
    )
  }

  #[graphql(complexity = "child_complexity")]
  async fn name(&self) -> &String {
    &self.0.name
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn block(&self, ctx: &Context<'_>) -> async_graphql::Result<Block> {
    let id = self.0.block;
    ctx
      .data_unchecked::<Arc<Api>>()
      .read(move |c| query::block_by_id(c, id))
      .await?
      .map(Block::of)
      .ok_or_else(|| internal("the event's block is not indexed"))
  }

  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> BigInt {
    BigInt::number(self.0.chain.0)
  }

  /// The height of the block where the event was emitted.
  #[graphql(complexity = "child_complexity")]
  async fn height(&self) -> BigInt {
    BigInt::number(self.0.height)
  }

  #[graphql(complexity = "child_complexity")]
  async fn module_name(&self) -> &String {
    &self.0.module
  }

  /// The order of the event among its transaction's.
  #[graphql(complexity = "child_complexity")]
  async fn order_index(&self) -> BigInt {
    BigInt::number(self.0.position)
  }

  #[graphql(complexity = "child_complexity")]
  async fn request_key(&self) -> String {
    request_key(self.0.request_key.as_deref(), &self.0.parent)
  }

  #[graphql(complexity = "child_complexity")]
  async fn parameters(&self) -> Option<&String> {
    Some(&self.0.params)
  }

  #[graphql(complexity = "child_complexity")]
  async fn parameter_text(&self) -> &String {
    &self.0.params
  }

  /// The full event name, containing module and event name, e.g.
  /// `coin.TRANSFER`.
  #[graphql(complexity = "child_complexity")]
  async fn qualified_name(&self) -> &String {
    &self.0.qualified
  }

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

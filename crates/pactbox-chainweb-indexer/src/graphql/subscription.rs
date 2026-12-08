//! Subscriptions, driven by the writer's commits rather than by polling:
//! each emits what a commit made visible to it, once.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_graphql::{Context, Subscription as SubscriptionObject};
use futures_util::stream::{self, BoxStream};
use futures_util::{Stream, StreamExt};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::PactHash;
use tokio::sync::broadcast;

use super::block::Block;
use super::event::Event;
use super::root::chain;
use super::transaction::Transaction;
use super::{Api, bad_input, by_quantity};
use crate::filter::ParamsFilter;
use crate::ingest::Indexed;
use crate::query::{self, EventFilter, TxFilter};
use crate::read::Window;

fn check(quantity: Option<i32>) -> async_graphql::Result<usize> {
  let quantity = quantity.unwrap_or(20);
  if quantity > 100 {
    return Err(bad_input("Quantity must be less than 100."));
  }
  Ok(usize::try_from(quantity).unwrap_or(0))
}

/// The next commit, skipping over any the receiver fell behind on; `None`
/// once the writer is gone.
async fn next(commits: &mut broadcast::Receiver<Indexed>) -> Option<Indexed> {
  loop {
    match commits.recv().await {
      Ok(i) => return Some(i),
      Err(broadcast::error::RecvError::Lagged(_)) => {},
      Err(broadcast::error::RecvError::Closed) => return None,
    }
  }
}

/// Each chain's indexed head.
async fn heads(api: &Api) -> async_graphql::Result<BTreeMap<ChainId, u64>> {
  let chains = api.read(query::chains).await?;
  Ok(chains.into_iter().filter_map(|c| Some((c.chain, c.head?))).collect())
}

pub struct Subscription;

#[SubscriptionObject(name = "Subscription")]
impl Subscription {
  /// The latest blocks at once, as the reference's first poll answers,
  /// then the blocks of each commit, newest first.
  #[graphql(complexity = "by_quantity(child_complexity, quantity)")]
  async fn new_blocks(
    &self,
    ctx: &Context<'_>,
    chain_ids: Option<Vec<String>>,
    #[graphql(default_with = "Some(20)")] quantity: Option<i32>,
  ) -> async_graphql::Result<impl Stream<Item = Option<Vec<Block>>>> {
    let n = check(quantity)?;
    let wanted: Option<Vec<ChainId>> = chain_ids.map(|c| c.iter().map(|c| chain(c)).collect()).transpose()?;
    let api = Arc::clone(ctx.data_unchecked::<Arc<Api>>());
    let commits = api.commits();
    let on = wanted.clone();
    let latest = api
      .read(move |c| query::blocks_between(c, on.as_deref(), 0, None, &Window::first(n)))
      .await?;
    let latest: Vec<Block> = latest.rows.into_iter().map(|(_, b)| Block::of(b)).collect();
    let first = (!latest.is_empty()).then_some(Some(latest));
    Ok(
      stream::iter(first).chain(stream::unfold((api, commits), move |(api, mut commits)| {
        let wanted = wanted.clone();
        async move {
          loop {
            let commit = next(&mut commits).await?;
            if wanted.as_ref().is_some_and(|w| !w.contains(&commit.chain)) {
              continue;
            }
            let chains = [commit.chain];
            let page = api
              .read(move |c| query::blocks_between(c, Some(&chains), commit.from, Some(commit.to), &Window::first(n)))
              .await
              .ok()?;
            let blocks: Vec<Block> = page.rows.into_iter().map(|(_, b)| Block::of(b)).collect();
            if !blocks.is_empty() {
              return Some((Some(blocks), (api, commits)));
            }
          }
        }
      })),
    )
  }

  /// A transaction by request key: at once if it is indexed; otherwise
  /// from the mempool, if the host has one and holds it, and then once it
  /// is indexed.
  #[graphql(complexity = "1 + child_complexity")]
  async fn transaction(
    &self,
    ctx: &Context<'_>,
    chain_id: Option<String>,
    request_key: String,
  ) -> async_graphql::Result<BoxStream<'static, Option<Transaction>>> {
    let on = chain_id.as_deref().map(chain).transpose()?;
    let key = pactbox_crypto::decode_base64url(request_key.as_bytes())
      .map_err(|_| bad_input(format!("Invalid request key: {request_key}")))?;
    let api = Arc::clone(ctx.data_unchecked::<Arc<Api>>());
    let commits = api.commits();
    let filter = TxFilter {
      request_key: Some(key.clone()),
      chain: on,
      ..TxFilter::default()
    };
    let pending = match (on, <[u8; 32]>::try_from(key.as_slice())) {
      (Some(c), Ok(h)) => Some((c, PactHash::from_bytes(h))),
      _ => None,
    };
    let f = filter.clone();
    let found = api
      .read(move |c| query::transactions(c, &f, &Window::first(1)))
      .await?
      .rows
      .into_iter()
      .next()
      .map(|(_, t)| Transaction::of(t));
    if let Some(t) = found {
      return Ok(stream::iter(vec![Some(t)]).boxed());
    }
    let queued = match pending {
      Some((c, h)) => api.pending(c, h).await.map(Transaction::pending),
      None => None,
    };
    let waiting = stream::unfold((api, commits, filter), |(api, mut commits, filter)| async move {
      loop {
        next(&mut commits).await?;
        let f = filter.clone();
        let found = api
          .read(move |c| query::transactions(c, &f, &Window::first(1)))
          .await
          .ok()?
          .rows
          .into_iter()
          .next();
        if let Some((_, t)) = found {
          return Some((Some(Transaction::of(t)), (api, commits, filter)));
        }
      }
    })
    .take(1);
    Ok(stream::iter(queued.map(Some)).chain(waiting).boxed())
  }

  /// The latest transactions at once, then those of each commit, newest
  /// first.
  #[graphql(complexity = "by_quantity(child_complexity, quantity)")]
  async fn transactions(
    &self,
    ctx: &Context<'_>,
    #[graphql(default_with = "Some(20)")] quantity: Option<i32>,
  ) -> async_graphql::Result<impl Stream<Item = Option<Vec<Transaction>>>> {
    let n = check(quantity)?;
    let api = Arc::clone(ctx.data_unchecked::<Arc<Api>>());
    let commits = api.commits();
    let latest = api
      .read(move |c| query::transactions(c, &TxFilter::default(), &Window::first(n)))
      .await?;
    let latest: Vec<Transaction> = latest.rows.into_iter().map(|(_, t)| Transaction::of(t)).collect();
    let first = (!latest.is_empty()).then_some(Some(latest));
    Ok(
      stream::iter(first).chain(stream::unfold((api, commits), move |(api, mut commits)| async move {
        loop {
          let commit = next(&mut commits).await?;
          let filter = TxFilter {
            chain: Some(commit.chain),
            min_height: Some(commit.from),
            max_height: Some(commit.to),
            ..TxFilter::default()
          };
          let page = api
            .read(move |c| query::transactions(c, &filter, &Window::first(n)))
            .await
            .ok()?;
          let txs: Vec<Transaction> = page.rows.into_iter().map(|(_, t)| Transaction::of(t)).collect();
          if !txs.is_empty() {
            return Some((Some(txs), (api, commits)));
          }
        }
      })),
    )
  }

  /// Events by qualified name, each once it is `minimumDepth` deep.
  #[graphql(complexity = "by_quantity(child_complexity, quantity)")]
  async fn events(
    &self,
    ctx: &Context<'_>,
    chain_id: Option<String>,
    minimum_depth: Option<i32>,
    parameters_filter: Option<String>,
    qualified_event_name: String,
    #[graphql(default_with = "Some(20)")] quantity: Option<i32>,
  ) -> async_graphql::Result<impl Stream<Item = Option<Vec<Event>>>> {
    let n = check(quantity)?;
    if let Some(p) = &parameters_filter {
      ParamsFilter::parse(p).map_err(|e| bad_input(e.to_string()))?;
    }
    let on = chain_id.as_deref().map(chain).transpose()?;
    let depth = u64::try_from(minimum_depth.unwrap_or(0)).unwrap_or(0);
    let api = Arc::clone(ctx.data_unchecked::<Arc<Api>>());
    let commits = api.commits();
    let seen: BTreeMap<ChainId, u64> = heads(&api)
      .await?
      .into_iter()
      .map(|(c, h)| (c, h.saturating_sub(depth)))
      .collect();
    let base = EventFilter {
      qualified: Some(qualified_event_name),
      params: parameters_filter,
      ..EventFilter::default()
    };
    Ok(stream::unfold(
      (api, commits, seen),
      move |(api, mut commits, mut seen)| {
        let base = base.clone();
        async move {
          loop {
            let commit = next(&mut commits).await?;
            if on.is_some_and(|c| c != commit.chain) {
              continue;
            }
            let Some(deep) = commit.to.checked_sub(depth) else {
              continue;
            };
            let from = seen.get(&commit.chain).map_or(0, |h| h + 1);
            if deep < from {
              continue;
            }
            seen.insert(commit.chain, deep);
            let filter = EventFilter {
              chain: Some(commit.chain),
              min_height: Some(from),
              max_height: Some(deep),
              ..base.clone()
            };
            let page = api
              .read(move |c| query::events(c, &filter, &Window::first(n)))
              .await
              .ok()?;
            let events: Vec<Event> = page.rows.into_iter().map(|(_, e)| Event::of(e)).collect();
            if !events.is_empty() {
              return Some((Some(events), (api, commits, seen)));
            }
          }
        }
      },
    ))
  }

  /// Blocks as they reach `minimumDepth`, newest first.
  #[graphql(complexity = "by_quantity(child_complexity, quantity)")]
  async fn new_blocks_from_depth(
    &self,
    ctx: &Context<'_>,
    chain_ids: Option<Vec<String>>,
    minimum_depth: i32,
    #[graphql(default_with = "Some(20)")] quantity: Option<i32>,
  ) -> async_graphql::Result<impl Stream<Item = Option<Vec<Block>>>> {
    let n = check(quantity)?;
    let wanted: Option<Vec<ChainId>> = chain_ids.map(|c| c.iter().map(|c| chain(c)).collect()).transpose()?;
    let depth = u64::try_from(minimum_depth).unwrap_or(0);
    let api = Arc::clone(ctx.data_unchecked::<Arc<Api>>());
    let commits = api.commits();
    let seen: BTreeMap<ChainId, u64> = heads(&api)
      .await?
      .into_iter()
      .map(|(c, h)| (c, h.saturating_sub(depth)))
      .collect();
    Ok(stream::unfold(
      (api, commits, seen),
      move |(api, mut commits, mut seen)| {
        let wanted = wanted.clone();
        async move {
          loop {
            let commit = next(&mut commits).await?;
            if wanted.as_ref().is_some_and(|w| !w.contains(&commit.chain)) {
              continue;
            }
            let Some(deep) = commit.to.checked_sub(depth) else {
              continue;
            };
            let from = seen.get(&commit.chain).map_or(0, |h| h + 1);
            if deep < from {
              continue;
            }
            seen.insert(commit.chain, deep);
            let chains = [commit.chain];
            let page = api
              .read(move |c| query::blocks_between(c, Some(&chains), from, Some(deep), &Window::first(n)))
              .await
              .ok()?;
            let blocks: Vec<Block> = page.rows.into_iter().map(|(_, b)| Block::of(b)).collect();
            if !blocks.is_empty() {
              return Some((Some(blocks), (api, commits, seen)));
            }
          }
        }
      },
    ))
  }
}

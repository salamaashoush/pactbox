//! `networkInfo` and `graphConfiguration`: the version's definitions, the
//! per-chain counters the writer keeps, and statistics of the latest
//! headers. Difficulties and the supply are summed exactly; only the
//! `Float` fields round to a double, when they are written.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_graphql::{Context, Object};
use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_header::difficulty::difficulty;
use pactbox_chainweb_version::ChainId;
use pactbox_num::{Decimal, Integer};

use super::Api;
use super::block::decimal;
use super::scalars::{self, BigInt, DateTime};
use crate::query::{self, ChainSummary};

pub(crate) struct CountersOfEachChain(ChainSummary);

#[Object(name = "CountersOfEachChain")]
impl CountersOfEachChain {
  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.0.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn blocks_count(&self) -> i32 {
    i32::try_from(self.0.blocks).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "child_complexity")]
  async fn transaction_count(&self) -> i32 {
    i32::try_from(self.0.transactions).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "child_complexity")]
  async fn total_gas_used_in_kda(&self) -> String {
    scalars::fixed(&self.0.gas, 10)
  }
}

pub(crate) struct GenesisHeight {
  chain: ChainId,
  height: u64,
}

#[Object(name = "GenesisHeight")]
impl GenesisHeight {
  #[graphql(complexity = "child_complexity")]
  async fn chain_id(&self) -> String {
    self.chain.to_string()
  }

  #[graphql(complexity = "child_complexity")]
  async fn height(&self) -> i32 {
    i32::try_from(self.height).unwrap_or(i32::MAX)
  }
}

/// What `networkInfo` reads, once per query.
pub(crate) struct NetworkInfo {
  chains: Vec<ChainSummary>,
  recent: Vec<BlockHeader>,
  supply: Decimal,
}

fn word(header: &BlockHeader) -> Integer {
  difficulty(header.target()).map_or(Integer::ZERO, |d| Integer::parse(&decimal(&d)).unwrap_or(Integer::ZERO))
}

impl NetworkInfo {
  pub(crate) async fn read(api: &Api) -> async_graphql::Result<Self> {
    let version = api.version().clone();
    let (chains, recent, supply) = api
      .read(move |c| {
        let chains = query::chains(c)?;
        let top = query::last_height(c)?.unwrap_or(0);
        let recent = query::recent_headers(c, top, 5)?;
        let supply = crate::supply::circulating(c, &version)?;
        Ok((chains, recent, supply))
      })
      .await?;
    Ok(Self { chains, recent, supply })
  }

  fn top(&self) -> u64 {
    self.recent.iter().map(BlockHeader::height).max().unwrap_or(0)
  }
}

#[Object(name = "NetworkInfo")]
impl NetworkInfo {
  /// The version of the API.
  #[graphql(complexity = "child_complexity")]
  async fn api_version(&self) -> &'static str {
    "0.0"
  }

  /// The circulating supply ([`crate::supply`]).
  #[graphql(complexity = "child_complexity")]
  async fn coins_in_circulation(&self) -> f64 {
    self.supply.to_string().parse().unwrap_or_default()
  }

  /// The difficulty of the blocks of the latest five heights over the
  /// seconds since the earliest of them.
  #[graphql(complexity = "child_complexity")]
  async fn network_hash_rate(&self) -> f64 {
    let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX));
    let earliest = self.recent.iter().map(BlockHeader::creation_time).min().unwrap_or(now);
    let seconds = (now - earliest).div_euclid(1_000_000);
    if seconds < 1 {
      return 0.0;
    }
    let sum = self.recent.iter().fold(Integer::ZERO, |t, h| &t + &word(h));
    sum
      .div_floor(&Integer::from(seconds))
      .map_or(0.0, |r| r.to_string().parse().unwrap_or_default())
  }

  #[graphql(complexity = "child_complexity")]
  async fn network_host(&self, ctx: &Context<'_>) -> String {
    ctx.data_unchecked::<Arc<Api>>().host().to_owned()
  }

  #[graphql(complexity = "child_complexity")]
  async fn network_id(&self, ctx: &Context<'_>) -> String {
    ctx.data_unchecked::<Arc<Api>>().version().name.clone()
  }

  /// The summed difficulty of the latest height every chain has a block
  /// at, among the latest four; failing that, of the latest height.
  #[graphql(complexity = "child_complexity")]
  async fn total_difficulty(&self, ctx: &Context<'_>) -> f64 {
    let version = ctx.data_unchecked::<Arc<Api>>().version();
    let top = self.top();
    let at = |h: u64| -> Vec<&BlockHeader> { self.recent.iter().filter(|b| b.height() == h).collect() };
    let complete = (top.saturating_sub(3)..=top).rev().map(at).find(|blocks| {
      blocks
        .first()
        .is_some_and(|b| blocks.len() == version.graph_at(b.height()).order() as usize)
    });
    complete
      .unwrap_or_else(|| at(top))
      .iter()
      .fold(Integer::ZERO, |t, b| &t + &word(b))
      .to_string()
      .parse()
      .unwrap_or_default()
  }

  #[graphql(complexity = "child_complexity")]
  async fn transaction_count(&self) -> i32 {
    i32::try_from(self.chains.iter().map(|c| c.transactions).sum::<u64>()).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "child_complexity")]
  async fn node_block_delay(&self, ctx: &Context<'_>) -> i32 {
    i32::try_from(ctx.data_unchecked::<Arc<Api>>().version().block_delay).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "5 + child_complexity")]
  async fn node_chains(&self, ctx: &Context<'_>) -> Vec<String> {
    ctx
      .data_unchecked::<Arc<Api>>()
      .chains()
      .iter()
      .map(ToString::to_string)
      .collect()
  }

  #[graphql(complexity = "child_complexity")]
  async fn number_of_chains(&self, ctx: &Context<'_>) -> i32 {
    i32::try_from(ctx.data_unchecked::<Arc<Api>>().chains().len()).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "5 + child_complexity")]
  async fn genesis_heights(&self, ctx: &Context<'_>) -> Vec<GenesisHeight> {
    let version = ctx.data_unchecked::<Arc<Api>>().version();
    version
      .graph
      .chains()
      .filter_map(|chain| {
        Some(GenesisHeight {
          chain,
          height: version.genesis_height(chain)?,
        })
      })
      .collect()
  }

  #[graphql(complexity = "child_complexity")]
  async fn node_package_version(&self) -> &'static str {
    env!("CARGO_PKG_VERSION")
  }

  #[graphql(complexity = "child_complexity")]
  async fn node_service_date(&self) -> Option<DateTime> {
    None
  }

  #[graphql(complexity = "child_complexity")]
  async fn node_latest_behavior_height(&self, ctx: &Context<'_>) -> i32 {
    i32::try_from(ctx.data_unchecked::<Arc<Api>>().version().latest_behavior_height()).unwrap_or(i32::MAX)
  }

  #[graphql(complexity = "1 + child_complexity")]
  async fn counters_of_each_chain(&self) -> Vec<CountersOfEachChain> {
    self.chains.iter().cloned().map(CountersOfEachChain).collect()
  }
}

/// General information about the graph.
pub(crate) struct GraphConfiguration {
  pub(crate) lowest: Option<u64>,
}

#[Object(name = "GraphConfiguration")]
impl GraphConfiguration {
  /// The lowest block height indexed.
  #[graphql(complexity = "child_complexity")]
  async fn minimum_block_height(&self) -> Option<BigInt> {
    Some(BigInt::number(self.lowest.unwrap_or(0)))
  }

  /// The version of the API.
  #[graphql(complexity = "child_complexity")]
  async fn version(&self) -> &'static str {
    "0.1.0"
  }
}

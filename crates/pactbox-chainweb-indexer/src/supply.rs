//! The circulating supply both APIs report: every chain's miner rewards
//! from its genesis to its indexed head, each height paid as the graph in
//! force there divides it, and the genesis allocations released by the
//! latest block (for a network without a release schedule, those its
//! indexed genesis blocks mint). Summed exactly.

use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_num::{Decimal, Integer};
use rusqlite::Connection;

use crate::index::IndexError;
use crate::query::{self, ChainSummary};

fn zero() -> Decimal {
  Decimal::from_integer(Integer::ZERO)
}

/// The coins in circulation at the index's heads.
///
/// # Errors
///
/// SQLite failing.
pub fn circulating(conn: &Connection, version: &ChainwebVersion) -> Result<Decimal, IndexError> {
  let chains = query::chains(conn)?;
  let top = query::last_height(conn)?.unwrap_or(0);
  let latest = query::recent_headers(conn, top, 1)?
    .iter()
    .map(BlockHeader::creation_time)
    .max()
    .unwrap_or(0);
  let allocated = if let Some(releases) = pactbox_chainweb_genesis::releases(version) {
    releases
      .iter()
      .take_while(|r| r.at <= latest)
      .fold(zero(), |t, r| t.add(&r.amount))
  } else {
    let genesis: Vec<(ChainId, u64)> = version
      .graph
      .chains()
      .filter_map(|c| Some((c, version.genesis_height(c)?)))
      .collect();
    query::genesis_mints(conn, &genesis)?
      .iter()
      .filter_map(|m| Decimal::parse(m))
      .fold(zero(), |t, m| t.add(&m))
  };
  Ok(rewards(&chains, version).add(&allocated))
}

fn rewards(chains: &[ChainSummary], version: &ChainwebVersion) -> Decimal {
  let mut total = zero();
  for c in chains {
    let (Some(head), Some(genesis)) = (c.head, version.genesis_height(c.chain)) else {
      continue;
    };
    let mut from = genesis + 1;
    let mut boundaries: Vec<u64> = version.earlier_graphs.iter().map(|(_, until)| *until).collect();
    boundaries.push(u64::MAX);
    for until in boundaries {
      if from > head {
        break;
      }
      let to = head.min(until.saturating_sub(1));
      if from <= to {
        total = total.add(&pactbox_chainweb_pact::rewards_between(
          from,
          to,
          version.graph_at(from).order(),
        ));
      }
      from = from.max(until);
    }
  }
  total
}

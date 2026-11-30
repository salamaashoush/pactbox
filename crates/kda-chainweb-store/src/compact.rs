//! Pruning a store, as chainweb-node's `compact` tool and its
//! `--prune-chain-database` startup pruning define what may go.
//!
//! Compaction (`Chainweb.Pact.Backend.Compaction`) picks a target height
//! a safe depth below the lowest head: 1,000 blocks on mainnet01 and
//! testnet04 and none elsewhere, here never less than the node's reorg
//! limit, since a running node must still rewind that far. Each chain's
//! Pact state then keeps, of the rows written before the target block's
//! ending transaction id, only the latest of each key, so the state at the
//! target and every block after it reads as before, and no block below
//! the target has state any more. The block history (the `compact` tool's
//! `RocksDB` part, off by default) drops the payloads of blocks more than
//! 2,000 blocks below the target and, where the version bounds how far
//! back SPV proofs reach, the headers below that window. The transaction
//! index keeps everything unless asked, as `/poll` reads it.
//!
//! Fork pruning (`Chainweb.Chainweb.PruneChainDatabase`) takes the headers
//! of stale forks: per chain, the headers three graph diameters below the
//! highest (one more for `headers`) are pivots, and a header below them
//! that is neither on the branch nor an ancestor of a pivot goes;
//! `headers-checked` then checks every header kept and its payload, and
//! `full` also drops the payloads no header names.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use kda_chainweb_header::{BlockHash, BlockHeader, Versions, validate_intrinsic};
use kda_chainweb_payload::PayloadWithOutputs;
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_db_sqlite::compact_connection;
use rusqlite::{Connection, params};

use crate::{Store, StoreError, chain_file, decode_header, int, uint};

/// What compaction keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
  /// How far below the lowest head the target is.
  pub depth: u64,
  /// Whether Pact state is compacted (`--no-compact-pact` turns it off).
  pub pact: bool,
  /// Whether old payloads and headers go (`--compact-rocksdb`).
  pub blocks: bool,
  /// Blocks below the target whose payloads stay: the `compact` tool's
  /// `blockHeightKeepDepth`, 2,000.
  pub keep: u64,
  /// Whether the transaction index goes below the payloads kept
  /// (`--compact-transaction-index`).
  pub transaction_index: bool,
}

impl Retention {
  /// The `compact` tool's defaults for `version`, never within
  /// `reorg_limit` blocks of the heads.
  #[must_use]
  pub fn chainweb(version: &ChainwebVersion, reorg_limit: u64) -> Self {
    let safe = if matches!(version.name.as_str(), "mainnet01" | "testnet04") {
      1_000
    } else {
      0
    };
    Self {
      depth: reorg_limit.max(safe),
      pact: true,
      blocks: false,
      keep: 2_000,
      transaction_index: false,
    }
  }
}

/// What compaction took.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compacted {
  /// The height whose state and later states remain.
  pub target: u64,
  /// Pact rows dropped, over all chains.
  pub rows: u64,
  pub payloads: u64,
  pub headers: u64,
  pub transactions: u64,
}

/// `--prune-chain-database`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForkPruning {
  #[default]
  None,
  Headers,
  HeadersChecked,
  Full,
}

impl FromStr for ForkPruning {
  type Err = String;

  /// Chainweb's text, case-insensitive.
  fn from_str(s: &str) -> Result<Self, String> {
    match s.to_lowercase().as_str() {
      "none" => Ok(Self::None),
      "headers" => Ok(Self::Headers),
      "headers-checked" => Ok(Self::HeadersChecked),
      "full" => Ok(Self::Full),
      _ => Err(format!("unknown value for database pruning configuration: \"{s}\"")),
    }
  }
}

impl fmt::Display for ForkPruning {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::None => "none",
      Self::Headers => "headers",
      Self::HeadersChecked => "headers-checked",
      Self::Full => "full",
    })
  }
}

impl Store {
  /// The height compaction keeps state from: `depth` below the lowest
  /// head of the chains with state, if that is above the highest first
  /// block with state among them; otherwise there is nothing to compact.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn compaction_target(&self, depth: u64) -> Result<Option<u64>, StoreError> {
    let mut latest: Option<u64> = None;
    let mut earliest: Option<u64> = None;
    for chain in self.version.graph.chains() {
      let (Some((head, _)), Some(first)) = (self.head(chain)?, self.first_executed(chain)?) else {
        continue;
      };
      latest = Some(latest.map_or(head.height(), |l| l.min(head.height())));
      earliest = Some(earliest.map_or(first, |e| e.max(first)));
    }
    let (Some(latest), Some(earliest)) = (latest, earliest) else {
      return Ok(None);
    };
    Ok(latest.checked_sub(depth).filter(|t| *t > earliest))
  }

  /// Marks blocks below `target` on `chain` as no longer holding Pact state,
  /// returning the target block's `end_tx_id` for compaction.
  ///
  /// # Errors
  ///
  /// No executed block at `target`, or SQLite failing.
  pub fn clear_executed_below(&self, chain: ChainId, target: u64) -> Result<kda_pact_db::TxId, StoreError> {
    let (_, end) = self
      .executed(chain, target)?
      .ok_or(StoreError::NotExecuted { chain, height: target })?;
    self.db.write(|conn| {
      conn.execute(
        "UPDATE branch SET end_tx_id = NULL WHERE chain = ? AND height < ?",
        params![chain.0, int(target)],
      )?;
      Ok(())
    })?;
    Ok(end)
  }

  /// Compacts `chain`'s Pact state to `target` offline (with `VACUUM`): of
  /// the rows written before the target block's ending transaction id, only
  /// each key's latest stays, and the blocks below the target lose their
  /// state. For live compaction on an open chain, call
  /// [`Store::clear_executed_below`] and compact through the chain's open
  /// database connection. The rows dropped.
  ///
  /// # Errors
  ///
  /// A store held in memory, no state at `target`, or SQLite failing.
  pub fn compact_chain(&self, chain: ChainId, target: u64) -> Result<u64, StoreError> {
    let Some(dir) = &self.dir else {
      return Err(StoreError::Corrupt(
        "a store held in memory keeps its Pact state open".to_owned(),
      ));
    };
    let end = self.clear_executed_below(chain, target)?;
    let db = Connection::open(dir.join(chain_file(chain)))?;
    db.execute_batch("PRAGMA busy_timeout = 10000;")?;
    Ok(compact_connection(&db, end, true)?)
  }

  /// Drops the block history compaction at `target` lets go, as
  /// `retention` says: with `blocks`, payloads of blocks more than `keep`
  /// below it and headers and their branch entries below that by the
  /// version's SPV window where it has one; with `transaction_index`, the
  /// index below the payloads kept. What went: payloads, headers and
  /// indexed transactions.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn compact_blocks(&self, target: u64, retention: &Retention) -> Result<(u64, u64, u64), StoreError> {
    let keep = target.saturating_sub(retention.keep);
    let top = self.cut()?.into_values().max_by_key(BlockHeader::height);
    let window = top.and_then(|h| *self.version.spv_proof_root_valid_window.at(h.height(), h.fork_number()));
    self.db.atomically(|conn| {
      if !retention.blocks {
        let transactions = if retention.transaction_index {
          conn.execute("DELETE FROM transactions WHERE height < ?", [int(keep)])? as u64
        } else {
          0
        };
        return Ok((0, 0, transactions));
      }
      let payloads = conn.execute(
        "DELETE FROM payloads WHERE hash IN (SELECT payload FROM headers WHERE height < ?1) \
         AND hash NOT IN (SELECT payload FROM headers WHERE height >= ?1 AND payload IS NOT NULL)",
        [int(keep)],
      )? as u64;
      let mut headers = 0;
      let mut transactions = 0;
      if let Some(window) = window {
        let below = int(keep.saturating_sub(window));
        transactions += conn.execute("DELETE FROM transactions WHERE height < ?", [below])? as u64;
        conn.execute("DELETE FROM branch WHERE height < ?", [below])?;
        headers = conn.execute(
          "DELETE FROM headers WHERE height < ? AND hash NOT IN (SELECT hash FROM cut)",
          [below],
        )? as u64;
      }
      if retention.transaction_index {
        transactions += conn.execute("DELETE FROM transactions WHERE height < ?", [int(keep)])? as u64;
      }
      Ok((payloads, headers, transactions))
    })
  }

  /// Prunes stale forks as `mode` says; the headers dropped.
  ///
  /// # Errors
  ///
  /// A kept header or payload that fails its check, or SQLite failing.
  pub fn prune_forks(&self, mode: ForkPruning, now: i64) -> Result<u64, StoreError> {
    let depth = 3 * self.version.graph.diameter() as u64;
    let depth = match mode {
      ForkPruning::None => return Ok(0),
      ForkPruning::Headers | ForkPruning::HeadersChecked => depth + 1,
      ForkPruning::Full => depth,
    };
    let mut dropped = 0;
    for chain in self.version.graph.chains() {
      dropped += self.prune_chain_forks(chain, depth)?;
    }
    if mode == ForkPruning::HeadersChecked {
      self.check_headers(now)?;
    }
    if mode == ForkPruning::Full {
      self.db.write(|conn| {
        conn.execute(
          "DELETE FROM payloads WHERE hash NOT IN (SELECT payload FROM headers WHERE payload IS NOT NULL)",
          [],
        )?;
        Ok(())
      })?;
    }
    Ok(dropped)
  }

  fn prune_chain_forks(&self, chain: ChainId, depth: u64) -> Result<u64, StoreError> {
    let max: Option<i64> = self.db.read(|conn| {
      Ok(
        conn.query_row("SELECT max(height) FROM headers WHERE chain = ?", [chain.0], |r| {
          r.get(0)
        })?,
      )
    })?;
    let Some(pivot) = max.map(uint).and_then(|m| m.checked_sub(depth)) else {
      return Ok(0);
    };
    let pivots = self.headers_at(chain, pivot)?;
    let mut kept: BTreeSet<BlockHash> = BTreeSet::new();
    for mut h in pivots {
      while !self.on_branch_hash(&h.hash())? && kept.insert(h.hash()) {
        match self.header(&h.parent())? {
          Some(p) => h = p,
          None => break,
        }
      }
    }
    self.db.atomically(|conn| {
      conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS kept (hash BLOB PRIMARY KEY); DELETE FROM temp.kept;")?;
      for hash in &kept {
        conn.execute("INSERT INTO temp.kept (hash) VALUES (?)", [&hash.0[..]])?;
      }
      let n = conn.execute(
        "DELETE FROM headers WHERE chain = ?1 AND height < ?2 \
         AND hash NOT IN (SELECT hash FROM branch WHERE chain = ?1) \
         AND hash NOT IN (SELECT hash FROM temp.kept) AND hash NOT IN (SELECT hash FROM cut)",
        params![chain.0, int(pivot)],
      )?;
      conn.execute_batch("DELETE FROM temp.kept")?;
      Ok(n as u64)
    })
  }

  fn headers_at(&self, chain: ChainId, height: u64) -> Result<Vec<BlockHeader>, StoreError> {
    self.db.read(|conn| {
      let mut stmt = conn.prepare("SELECT header FROM headers WHERE chain = ? AND height = ?")?;
      stmt
        .query_map(params![chain.0, int(height)], |r| r.get::<_, Vec<u8>>(0))?
        .map(|b| decode_header(&b?))
        .collect()
    })
  }

  fn on_branch_hash(&self, hash: &BlockHash) -> Result<bool, StoreError> {
    self.db.read(|conn| {
      Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM branch WHERE hash = ?)",
        [&hash.0[..]],
        |r| r.get(0),
      )?)
    })
  }

  /// `headers-checked`: every header is valid on its own and its payload
  /// is stored and hashes to what the header commits to, except a header
  /// on the branch without state (history below an imported block, or
  /// compacted), which may have no payload.
  fn check_headers(&self, now: i64) -> Result<(), StoreError> {
    let versions = Versions::new(vec![self.version.clone()]);
    self.db.read(|conn| {
      let mut stmt = conn.prepare(
        "SELECT h.header, p.payload, b.hash IS NOT NULL AND b.end_tx_id IS NULL FROM headers h \
           LEFT JOIN payloads p ON p.hash = h.payload LEFT JOIN branch b ON b.hash = h.hash",
      )?;
      let rows = stmt.query_map([], |r| {
        Ok((
          r.get::<_, Vec<u8>>(0)?,
          r.get::<_, Option<String>>(1)?,
          r.get::<_, bool>(2)?,
        ))
      })?;
      for row in rows {
        let (bytes, payload, history) = row?;
        let header = decode_header(&bytes)?;
        validate_intrinsic(&versions, now, &header, header.hash())
          .map_err(|e| StoreError::Corrupt(format!("header {}: {e}", header.hash())))?;
        if history && payload.is_none() {
          continue;
        }
        let payload =
          payload.ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?;
        let payload = PayloadWithOutputs::parse(&payload)
          .map_err(|e| StoreError::Corrupt(format!("the payload of {}: {e}", header.hash())))?;
        if payload.payload.hash != header.payload_hash() {
          return Err(StoreError::Corrupt(format!(
            "the payload of {} hashes to {}",
            header.hash(),
            payload.payload.hash
          )));
        }
      }
      Ok(())
    })
  }
}

//! The index's write side: one connection, owned by the writer. A page of
//! blocks goes in with the chain's head row in one transaction, and a
//! reorganisation deletes everything above the fork point, with the head
//! and counters, in one transaction, so a reader sees the old branch or
//! the new one.

use std::fmt;
use std::path::Path;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_num::{Decimal, Integer};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::decode::{self, CrossChain};
use crate::schema;

#[derive(Debug)]
pub enum IndexError {
  Sqlite(rusqlite::Error),
  Schema(String),
  /// The file indexes another network.
  Network {
    stored: String,
    opened: String,
  },
  Decode {
    chain: ChainId,
    height: u64,
    error: decode::DecodeError,
  },
  Source(String),
  /// A stored row that does not read back.
  Corrupt(String),
}

impl fmt::Display for IndexError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Sqlite(e) => write!(f, "{e}"),
      Self::Schema(e) | Self::Source(e) => f.write_str(e),
      Self::Network { stored, opened } => write!(f, "the index is of {stored}, not {opened}"),
      Self::Decode { chain, height, error } => write!(f, "chain {chain} at {height}: {error}"),
      Self::Corrupt(e) => write!(f, "the index is corrupt: {e}"),
    }
  }
}

impl std::error::Error for IndexError {}

impl From<rusqlite::Error> for IndexError {
  fn from(e: rusqlite::Error) -> Self {
    Self::Sqlite(e)
  }
}

pub(crate) fn int(n: u64) -> i64 {
  i64::try_from(n).unwrap_or(i64::MAX)
}

pub(crate) fn uint(n: i64) -> u64 {
  u64::try_from(n).unwrap_or(0)
}

fn zero() -> Decimal {
  Decimal::from_integer(Integer::ZERO)
}

fn decimal(text: &str) -> Result<Decimal, IndexError> {
  Decimal::parse(text).ok_or_else(|| IndexError::Corrupt(format!("{text} is not a decimal")))
}

/// Opens the index at `path` for `version`, creating and migrating it.
///
/// # Errors
///
/// SQLite failing, a schema this build does not know, or a file of
/// another network.
pub(crate) fn open(path: &Path, version: &ChainwebVersion) -> Result<Connection, IndexError> {
  if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
    std::fs::create_dir_all(dir).map_err(|e| IndexError::Schema(format!("{}: {e}", dir.display())))?;
  }
  let mut conn = Connection::open(path)?;
  schema::configure(&conn)?;
  schema::migrate(&mut conn).map_err(IndexError::Schema)?;
  conn.execute(
    "INSERT OR IGNORE INTO meta (key, value) VALUES ('network', ?)",
    [&version.name],
  )?;
  let stored: String = conn.query_row("SELECT value FROM meta WHERE key = 'network'", [], |r| r.get(0))?;
  if stored != version.name {
    return Err(IndexError::Network {
      stored,
      opened: version.name.clone(),
    });
  }
  Ok(conn)
}

/// A chain's row: its floor and the indexed head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChainRow {
  pub floor: u64,
  pub head: Option<(u64, BlockHash)>,
}

pub(crate) struct Index {
  conn: Connection,
}

impl Index {
  pub(crate) fn new(conn: Connection) -> Self {
    Self { conn }
  }

  pub(crate) fn chain(&self, chain: ChainId) -> Result<Option<ChainRow>, IndexError> {
    let row: Option<(i64, Option<i64>, Option<Vec<u8>>)> = self
      .conn
      .query_row(
        "SELECT floor, head_height, head_hash FROM chains WHERE chain = ?",
        [chain.0],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
      )
      .optional()?;
    let Some((floor, height, hash)) = row else {
      return Ok(None);
    };
    let head = match (height, hash) {
      (Some(h), Some(hash)) => Some((uint(h), block_hash(&hash)?)),
      _ => None,
    };
    Ok(Some(ChainRow {
      floor: uint(floor),
      head,
    }))
  }

  pub(crate) fn add_chain(&self, chain: ChainId, floor: u64) -> Result<(), IndexError> {
    self.conn.execute(
      "INSERT INTO chains (chain, floor, blocks, transactions, gas) VALUES (?, ?, 0, 0, '0.0')
       ON CONFLICT (chain) DO UPDATE SET floor = excluded.floor WHERE head_height IS NULL",
      params![chain.0, int(floor)],
    )?;
    Ok(())
  }

  pub(crate) fn header_at(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, IndexError> {
    let bytes: Option<Vec<u8>> = self
      .conn
      .query_row(
        "SELECT header FROM blocks WHERE chain = ? AND height = ?",
        params![chain.0, int(height)],
        |r| r.get(0),
      )
      .optional()?;
    bytes
      .map(|b| {
        BlockHeader::decode_without_hash(&b)
          .ok_or_else(|| IndexError::Corrupt(format!("header of {chain} at {height}")))
      })
      .transpose()
  }

  pub(crate) fn hash_at(&self, chain: ChainId, height: u64) -> Result<Option<BlockHash>, IndexError> {
    let hash: Option<Vec<u8>> = self
      .conn
      .query_row(
        "SELECT hash FROM blocks WHERE chain = ? AND height = ?",
        params![chain.0, int(height)],
        |r| r.get(0),
      )
      .optional()?;
    hash.map(|h| block_hash(&h)).transpose()
  }

  /// Appends `blocks`, each the child of the one before and the first the
  /// child of the indexed head (or the chain's first), and moves the head.
  pub(crate) fn append(&mut self, chain: ChainId, blocks: &[decode::Block]) -> Result<(), IndexError> {
    let Some(last) = blocks.last() else {
      return Ok(());
    };
    let tx = self.conn.transaction()?;
    let mut gas = zero();
    let mut transactions = 0u64;
    for b in blocks {
      append_block(&tx, chain, b)?;
      gas = gas.add(&b.gas);
      transactions += b.transactions.len() as u64;
    }
    let stored: String = tx.query_row("SELECT gas FROM chains WHERE chain = ?", [chain.0], |r| r.get(0))?;
    tx.execute(
      "UPDATE chains SET head_height = ?, head_hash = ?, blocks = blocks + ?, transactions = transactions + ?, gas = ?
       WHERE chain = ?",
      params![
        int(last.header.height()),
        &last.header.hash().0[..],
        int(blocks.len() as u64),
        int(transactions),
        decimal(&stored)?.add(&gas).to_pact_string(),
        chain.0
      ],
    )?;
    tx.commit()?;
    Ok(())
  }

  /// Deletes `chain`'s blocks above `fork` (all of them for `None`), with
  /// every row derived from them, and moves the head to `fork`.
  pub(crate) fn rewind(&mut self, chain: ChainId, fork: Option<u64>) -> Result<(), IndexError> {
    let above = fork.map_or(-1, int);
    let tx = self.conn.transaction()?;
    let named: Vec<(String, String, String)> = {
      let mut q = tx.prepare(
        "SELECT module, sender, coalesce(token, '') FROM transfers WHERE chain = ?1 AND height > ?2 AND sender != ''
         UNION SELECT module, receiver, coalesce(token, '') FROM transfers WHERE chain = ?1 AND height > ?2 AND receiver != ''",
      )?;
      q.query_map(params![chain.0, above], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?
    };
    let (blocks, transactions): (i64, i64) = tx.query_row(
      "SELECT count(*), coalesce(sum(transactions), 0) FROM blocks WHERE chain = ? AND height > ?",
      params![chain.0, above],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut gas = zero();
    {
      let mut q = tx.prepare("SELECT gas FROM blocks WHERE chain = ? AND height > ?")?;
      let mut rows = q.query(params![chain.0, above])?;
      while let Some(r) = rows.next()? {
        gas = gas.add(&decimal(&r.get::<_, String>(0)?)?);
      }
    }
    tx.execute(
      "DELETE FROM transaction_code WHERE rowid IN (SELECT id FROM transactions WHERE chain = ? AND height > ?)",
      params![chain.0, above],
    )?;
    tx.execute(
      "DELETE FROM blocks WHERE chain = ? AND height > ?",
      params![chain.0, above],
    )?;
    tx.execute("DELETE FROM crosschain WHERE source IS NULL AND target IS NULL", [])?;
    for (module, account, token) in named {
      let still: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM transfers WHERE sender = ?1 AND module = ?2 AND chain = ?3 AND coalesce(token, '') = ?4)
         OR EXISTS (SELECT 1 FROM transfers WHERE receiver = ?1 AND module = ?2 AND chain = ?3 AND coalesce(token, '') = ?4)",
        params![account, module, chain.0, token],
        |r| r.get(0),
      )?;
      if still {
        tx.execute(
          "UPDATE accounts SET stale = 1 WHERE module = ? AND account = ? AND chain = ? AND token = ?",
          params![module, account, chain.0, token],
        )?;
      } else {
        tx.execute(
          "DELETE FROM accounts WHERE module = ? AND account = ? AND chain = ? AND token = ?",
          params![module, account, chain.0, token],
        )?;
        if token.is_empty() {
          tx.execute(
            "DELETE FROM account_keys WHERE module = ? AND account = ? AND chain = ?",
            params![module, account, chain.0],
          )?;
        }
      }
    }
    let head: Option<Vec<u8>> = match fork {
      Some(h) => tx
        .query_row(
          "SELECT hash FROM blocks WHERE chain = ? AND height = ?",
          params![chain.0, int(h)],
          |r| r.get(0),
        )
        .optional()?,
      None => None,
    };
    let stored: String = tx.query_row("SELECT gas FROM chains WHERE chain = ?", [chain.0], |r| r.get(0))?;
    tx.execute(
      "UPDATE chains SET head_height = ?, head_hash = ?, blocks = blocks - ?, transactions = transactions - ?, gas = ?
       WHERE chain = ?",
      params![
        head.as_ref().and(fork).map(int),
        head,
        blocks,
        transactions,
        decimal(&stored)?.sub(&gas).to_pact_string(),
        chain.0
      ],
    )?;
    tx.commit()?;
    Ok(())
  }

  /// Up to `limit` accounts whose cached balance is stale, in key order.
  pub(crate) fn stale(&self, limit: usize) -> Result<Vec<(ChainId, String, String, String)>, IndexError> {
    let mut q = self.conn.prepare(
      "SELECT chain, module, account, token FROM accounts WHERE stale = 1 ORDER BY chain, module, account, token LIMIT ?",
    )?;
    let rows = q.query_map([int(limit as u64)], |r| {
      Ok((ChainId(r.get(0)?), r.get(1)?, r.get(2)?, r.get(3)?))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
  }

  /// Caches an account's balance and guard as read at `read_at`, with the
  /// keys of a keyset guard.
  pub(crate) fn refreshed(&mut self, account: &Account<'_>, read: &Read) -> Result<(), IndexError> {
    let tx = self.conn.transaction()?;
    tx.execute(
      "UPDATE accounts SET balance = ?, guard = ?, read_at = ?, stale = 0
       WHERE module = ? AND account = ? AND chain = ? AND token = ?",
      params![
        read.balance,
        read.guard,
        int(read.at),
        account.module,
        account.name,
        account.chain.0,
        account.token
      ],
    )?;
    if account.token.is_empty() {
      tx.execute(
        "DELETE FROM account_keys WHERE module = ? AND account = ? AND chain = ?",
        params![account.module, account.name, account.chain.0],
      )?;
      for key in &read.keys {
        tx.execute(
          "INSERT OR IGNORE INTO account_keys (pubkey, module, account, chain) VALUES (?, ?, ?, ?)",
          params![key, account.module, account.name, account.chain.0],
        )?;
      }
    }
    tx.commit()?;
    Ok(())
  }
}

/// An account's key in the index.
pub(crate) struct Account<'a> {
  pub(crate) chain: ChainId,
  pub(crate) module: &'a str,
  pub(crate) name: &'a str,
  pub(crate) token: &'a str,
}

/// What reading an account through the source found.
pub(crate) struct Read {
  pub(crate) balance: Option<String>,
  pub(crate) guard: Option<String>,
  pub(crate) keys: Vec<String>,
  pub(crate) at: u64,
}

fn block_hash(bytes: &[u8]) -> Result<BlockHash, IndexError> {
  <[u8; 32]>::try_from(bytes)
    .map(BlockHash)
    .map_err(|_| IndexError::Corrupt("a block hash that is not 32 bytes".to_owned()))
}

struct Place {
  block: i64,
  chain: u32,
  height: i64,
  time: i64,
}

fn append_block(tx: &Transaction<'_>, chain: ChainId, b: &decode::Block) -> Result<(), IndexError> {
  let h = &b.header;
  tx.execute(
    "INSERT INTO blocks (chain, height, hash, creation_time, header, miner, miner_data, coinbase, transactions, gas)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    params![
      chain.0,
      int(h.height()),
      &h.hash().0[..],
      h.creation_time(),
      h.encode_without_hash(),
      b.miner,
      b.miner_data,
      b.coinbase,
      int(b.transactions.len() as u64),
      b.gas.to_pact_string()
    ],
  )?;
  let place = Place {
    block: tx.last_insert_rowid(),
    chain: chain.0,
    height: int(h.height()),
    time: h.creation_time(),
  };
  for (i, e) in b.coinbase_events.iter().enumerate() {
    insert_event(tx, &place, None, i, e)?;
  }
  for (position, t) in b.transactions.iter().enumerate() {
    tx.execute(
      "INSERT INTO transactions (block, chain, height, block_time, position, request_key, sender, success, gas,
         pact_id, step, command, output)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      params![
        place.block,
        place.chain,
        place.height,
        place.time,
        int(position as u64),
        t.request_key,
        t.sender,
        t.success,
        int(t.gas),
        t.pact_id,
        t.step,
        t.command,
        t.output
      ],
    )?;
    let id = tx.last_insert_rowid();
    if let Some(code) = &t.code {
      tx.execute(
        "INSERT INTO transaction_code (rowid, code) VALUES (?, ?)",
        params![id, code],
      )?;
    }
    for (i, key) in t.signers.iter().enumerate() {
      tx.execute(
        "INSERT INTO signers (tx, position, pubkey) VALUES (?, ?, ?)",
        params![id, int(i as u64), key],
      )?;
    }
    let mut transfers = Vec::with_capacity(t.events.len());
    for (i, e) in t.events.iter().enumerate() {
      transfers.push(insert_event(tx, &place, Some(id), i, e)?);
    }
    for name in &t.modules {
      tx.execute(
        "INSERT OR IGNORE INTO modules (chain, name, tx, height) VALUES (?, ?, ?, ?)",
        params![place.chain, name, id, place.height],
      )?;
    }
    if let (Some(side), Some(pact_id)) = (&t.crosschain, &t.pact_id)
      && let Some(Some(transfer)) = transfers.get(side.event())
    {
      match side {
        CrossChain::Source { target_chain, .. } => tx.execute(
          "INSERT INTO crosschain (pact_id, source, target_chain) VALUES (?, ?, ?)
           ON CONFLICT (pact_id) DO UPDATE SET source = excluded.source, target_chain = excluded.target_chain",
          params![pact_id, transfer, target_chain],
        )?,
        CrossChain::Target { .. } => tx.execute(
          "INSERT INTO crosschain (pact_id, target, target_chain) VALUES (?, ?, ?)
           ON CONFLICT (pact_id) DO UPDATE SET target = excluded.target",
          params![pact_id, transfer, place.chain],
        )?,
      };
    }
  }
  Ok(())
}

/// Inserts an event and its transfer, registering the accounts the
/// transfer names; the transfer's row id.
fn insert_event(
  tx: &Transaction<'_>,
  place: &Place,
  transaction: Option<i64>,
  position: usize,
  e: &decode::Event,
) -> Result<Option<i64>, IndexError> {
  tx.execute(
    "INSERT INTO events (block, tx, chain, height, block_time, position, module, name, qualified, module_hash, params)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    params![
      place.block,
      transaction,
      place.chain,
      place.height,
      place.time,
      int(position as u64),
      e.module,
      e.name,
      e.qualified(),
      e.module_hash,
      e.params
    ],
  )?;
  let Some(t) = &e.transfer else {
    return Ok(None);
  };
  let event = tx.last_insert_rowid();
  tx.execute(
    "INSERT INTO transfers (event, block, tx, chain, height, block_time, module, token, sender, receiver, amount)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    params![
      event,
      place.block,
      transaction,
      place.chain,
      place.height,
      place.time,
      t.module,
      t.token,
      t.sender,
      t.receiver,
      t.amount
    ],
  )?;
  let id = tx.last_insert_rowid();
  for account in [&t.sender, &t.receiver] {
    if account.is_empty() {
      continue;
    }
    tx.execute(
      "INSERT INTO accounts (module, account, chain, token, stale) VALUES (?, ?, ?, ?, 1)
       ON CONFLICT (module, account, chain, token) DO UPDATE SET stale = 1",
      params![t.module, account, place.chain, t.token.as_deref().unwrap_or("")],
    )?;
  }
  Ok(Some(id))
}

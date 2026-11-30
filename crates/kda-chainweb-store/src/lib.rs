//! A node's storage: the header store, the payload store, the cut the
//! node follows, and each chain's branch (the headers it executed, with
//! the transaction id each block's Pact state ended at), in one SQLite
//! file; and each chain's Pact state in its own SQLite database
//! (`kda-pact-db-sqlite`), which keeps every row under the transaction
//! that wrote it, so the state as of any block on the branch is a scope
//! away.
//!
//! A branch starts at the chain's genesis block ([`Store::init_genesis`])
//! or at a block whose state came from elsewhere
//! ([`Store::import_snapshot`]); either way through
//! [`Store::start_branch`]. Headers below such a start can join the branch
//! for SPV with no state of their own.
//!
//! [`Store::replay`] fills a chain from a [`BlockSource`]: each block is
//! checked against its predecessor, run by the Pact service on the
//! chain's state with SPV bounded to the chain's own history, and added to
//! the branch only once its outputs match.

mod backup;
mod compact;
mod db;
mod oracle;
mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kda_chainweb_header::{BlockHash, BlockHeader, Cut, Versions, genesis_header};
use kda_chainweb_pact::{BlockError, Executor, PactState};
use kda_chainweb_payload::{PayloadData, PayloadHash, PayloadWithOutputs};
use kda_chainweb_sync::{BlockSource, BlockStream, StreamError};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::Command;
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, TxId};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use rusqlite::{Connection, OptionalExtension, params};

use db::BlocksDb;

pub use compact::{Compacted, ForkPruning, Retention};
pub use kda_pact_db_sqlite::{SnapshotPool, SqliteSnapshot};
pub use oracle::StoreOracle;
pub use snapshot::{ImportError, Imported, Rows, Snapshot};

#[derive(Debug)]
pub enum StoreError {
  Sqlite(rusqlite::Error),
  Db(DbError),
  /// The store was created for another version.
  Version {
    stored: u32,
    opened: u32,
  },
  UnknownChain(ChainId),
  /// A header that does not extend the chain's branch.
  NotTheHead {
    chain: ChainId,
    height: u64,
  },
  /// A stored header or payload that no longer decodes.
  Corrupt(String),
  /// The chain's branch has already started.
  Initialised(ChainId),
  /// No block whose Pact state the store holds at this height.
  NotExecuted {
    chain: ChainId,
    height: u64,
  },
  /// Headers that do not chain up to the block a branch starts at.
  NotAHistory {
    chain: ChainId,
    height: u64,
  },
}

impl fmt::Display for StoreError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Sqlite(e) => write!(f, "{e}"),
      Self::Db(e) => write!(f, "{e:?}"),
      Self::Version { stored, opened } => {
        write!(f, "the store holds version {stored:#010x}, not {opened:#010x}")
      },
      Self::UnknownChain(c) => write!(f, "no chain {c}"),
      Self::NotTheHead { chain, height } => write!(f, "block {height} does not extend chain {chain}'s head"),
      Self::Corrupt(what) => write!(f, "corrupt store: {what}"),
      Self::Initialised(c) => write!(f, "chain {c}'s branch has already started"),
      Self::NotExecuted { chain, height } => {
        write!(f, "chain {chain} has no block with Pact state at height {height}")
      },
      Self::NotAHistory { chain, height } => {
        write!(
          f,
          "the header at height {height} is not an ancestor of chain {chain}'s first block"
        )
      },
    }
  }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
  fn from(e: rusqlite::Error) -> Self {
    Self::Sqlite(e)
  }
}

impl From<DbError> for StoreError {
  fn from(e: DbError) -> Self {
    Self::Db(e)
  }
}

/// Why a replay stopped.
#[derive(Debug)]
pub enum ReplayError<E> {
  Stream(StreamError<E>),
  Block { height: u64, error: BlockError },
  Store(StoreError),
}

impl<E: fmt::Display> fmt::Display for ReplayError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Stream(e) => write!(f, "{e}"),
      Self::Block { height, error } => write!(f, "block {height}: {error}"),
      Self::Store(e) => write!(f, "{e}"),
    }
  }
}

impl<E: std::error::Error + 'static> std::error::Error for ReplayError<E> {}

impl<E> From<StoreError> for ReplayError<E> {
  fn from(e: StoreError) -> Self {
    Self::Store(e)
  }
}

/// Heights and transaction ids in SQLite's signed integers.
fn int(n: u64) -> i64 {
  n.cast_signed()
}

fn uint(n: i64) -> u64 {
  n.cast_unsigned()
}

#[derive(Clone)]
pub struct Store {
  db: BlocksDb,
  dir: Option<PathBuf>,
  version: ChainwebVersion,
}

/// One chain's Pact state, as the store's head for the chain left it.
pub struct ChainState {
  pub chain: ChainId,
  pub state: PactState,
}

impl Store {
  /// Opens or creates the store in `dir`: `blocks.sqlite` and a
  /// `chain-<id>.sqlite` per chain.
  ///
  /// # Errors
  ///
  /// SQLite failing, or a store created for another version.
  pub fn open(dir: &Path, version: ChainwebVersion) -> Result<Self, StoreError> {
    std::fs::create_dir_all(dir).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    Self::init(Connection::open(dir.join(BLOCKS))?, Some(dir.to_owned()), version)
  }

  /// A store held in memory, chains' Pact state included.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn in_memory(version: ChainwebVersion) -> Result<Self, StoreError> {
    Self::init(Connection::open_in_memory()?, None, version)
  }

  fn init(conn: Connection, dir: Option<PathBuf>, version: ChainwebVersion) -> Result<Self, StoreError> {
    conn.execute_batch(
      "PRAGMA journal_mode = WAL;
       PRAGMA synchronous = NORMAL;
       PRAGMA busy_timeout = 10000;
       CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);
       CREATE TABLE IF NOT EXISTS headers (hash BLOB PRIMARY KEY, chain INTEGER NOT NULL, height INTEGER NOT NULL, header BLOB NOT NULL, payload BLOB);
       CREATE TABLE IF NOT EXISTS payloads (hash BLOB PRIMARY KEY, payload TEXT NOT NULL);
       CREATE TABLE IF NOT EXISTS payload_data (hash BLOB PRIMARY KEY, data TEXT NOT NULL);
       CREATE TABLE IF NOT EXISTS branch (chain INTEGER NOT NULL, height INTEGER NOT NULL, hash BLOB NOT NULL, end_tx_id INTEGER, PRIMARY KEY (chain, height));
       CREATE INDEX IF NOT EXISTS branch_by_hash ON branch (hash);
       CREATE TABLE IF NOT EXISTS cut (chain INTEGER PRIMARY KEY, hash BLOB NOT NULL);
       CREATE TABLE IF NOT EXISTS transactions (chain INTEGER NOT NULL, request_key BLOB NOT NULL, height INTEGER NOT NULL, position INTEGER NOT NULL, PRIMARY KEY (chain, request_key));
       CREATE INDEX IF NOT EXISTS transactions_by_height ON transactions (chain, height);
       CREATE TABLE IF NOT EXISTS refused (hash BLOB PRIMARY KEY);",
    )?;
    conn.execute(
      "INSERT OR IGNORE INTO meta (key, value) VALUES ('version', ?)",
      [i64::from(version.code)],
    )?;
    let stored: i64 = conn.query_row("SELECT value FROM meta WHERE key = 'version'", [], |r| r.get(0))?;
    let stored = u32::try_from(stored).unwrap_or(u32::MAX);
    if stored != version.code {
      return Err(StoreError::Version {
        stored,
        opened: version.code,
      });
    }
    index_header_payloads(&conn)?;
    let db = match &dir {
      Some(d) => BlocksDb::file(d.join(BLOCKS), conn),
      None => BlocksDb::memory(conn),
    };
    Ok(Self { db, dir, version })
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  /// Whether this store is backed by files on disk (supporting concurrent
  /// read-only WAL snapshots for `/local` and non-blocking backups).
  #[must_use]
  pub fn is_file_backed(&self) -> bool {
    self.dir.is_some()
  }

  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_header(&self, header: &BlockHeader) -> Result<(), StoreError> {
    self.db.write(|conn| insert_header_on(conn, header))
  }

  /// # Errors
  ///
  /// SQLite failing, or a stored header that no longer decodes.
  pub fn header(&self, hash: &BlockHash) -> Result<Option<BlockHeader>, StoreError> {
    self.db.read(|conn| {
      let bytes: Option<Vec<u8>> = conn
        .query_row("SELECT header FROM headers WHERE hash = ?", [&hash.0[..]], |r| r.get(0))
        .optional()?;
      bytes.map(|b| decode_header(&b)).transpose()
    })
  }

  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_payload(&self, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    self.db.write(|conn| insert_payload_on(conn, payload))
  }

  /// Stores a payload without its outputs, as a pushed cut carries one,
  /// until running its block gives them ([`Store::insert_payload`]).
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_payload_data(&self, data: &PayloadData) -> Result<(), StoreError> {
    if self.payload(&data.payload.hash)?.is_some() {
      return Ok(());
    }
    self.db.write(|conn| {
      conn.execute(
        "INSERT OR IGNORE INTO payload_data (hash, data) VALUES (?, ?)",
        params![&data.payload.hash.0[..], data.to_json()],
      )?;
      Ok(())
    })
  }

  /// A payload stored without its outputs.
  ///
  /// # Errors
  ///
  /// SQLite failing, or stored data that no longer decodes.
  pub fn payload_data(&self, hash: &PayloadHash) -> Result<Option<PayloadData>, StoreError> {
    self.db.read(|conn| {
      let text: Option<String> = conn
        .query_row("SELECT data FROM payload_data WHERE hash = ?", [&hash.0[..]], |r| {
          r.get(0)
        })
        .optional()?;
      text
        .map(|t| PayloadData::parse(&t).map_err(|e| StoreError::Corrupt(e.to_string())))
        .transpose()
    })
  }

  /// Stores a header with its payload, both or neither.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_block(&self, header: &BlockHeader, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    self.db.atomically(|conn| {
      insert_payload_on(conn, payload)?;
      insert_header_on(conn, header)
    })
  }

  /// # Errors
  ///
  /// SQLite failing, or a stored payload that no longer decodes.
  pub fn payload(&self, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, StoreError> {
    self.db.read(|conn| payload_on(conn, hash))
  }

  /// The chain's head and the transaction id its Pact state ended at.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn head(&self, chain: ChainId) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
    self.db.read(|conn| head_on(conn, chain))
  }

  /// The height of the chain's lowest block whose Pact state the store
  /// holds: its genesis block or the block it was imported at.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn first_executed(&self, chain: ChainId) -> Result<Option<u64>, StoreError> {
    self.db.read(|conn| {
      let height: Option<i64> = conn.query_row(
        "SELECT min(height) FROM branch WHERE chain = ? AND end_tx_id IS NOT NULL",
        [chain.0],
        |r| r.get(0),
      )?;
      Ok(height.map(uint))
    })
  }

  /// The block at `height` on the chain's branch and the transaction id
  /// its Pact state ended at, if the store holds its state.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn executed(&self, chain: ChainId, height: u64) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
    self.db.read(|conn| {
      let row: Option<(Vec<u8>, i64)> = conn
        .query_row(
          "SELECT h.header, b.end_tx_id FROM branch b JOIN headers h ON h.hash = b.hash \
           WHERE b.chain = ? AND b.height = ? AND b.end_tx_id IS NOT NULL",
          params![chain.0, int(height)],
          |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
      row
        .map(|(bytes, end)| Ok((decode_header(&bytes)?, TxId(uint(end)))))
        .transpose()
    })
  }

  /// The header at `height` on the chain's branch.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, StoreError> {
    self.db.read(|conn| {
      let bytes: Option<Vec<u8>> = conn
        .query_row(
          "SELECT h.header FROM branch b JOIN headers h ON h.hash = b.hash WHERE b.chain = ? AND b.height = ?",
          params![chain.0, int(height)],
          |r| r.get(0),
        )
        .optional()?;
      bytes.map(|b| decode_header(&b)).transpose()
    })
  }

  /// The cut of the branches: every chain's head, the last block Pact ran
  /// there.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn cut(&self) -> Result<BTreeMap<ChainId, BlockHeader>, StoreError> {
    self.db.read(|conn| {
      let mut cut = BTreeMap::new();
      for chain in self.version.graph.chains() {
        if let Some((h, _)) = head_on(conn, chain)? {
          cut.insert(chain, h);
        }
      }
      Ok(cut)
    })
  }

  /// Adds `header`, already stored, to its chain's branch, its Pact state
  /// ending at `end_tx_id`. It must be the head's child.
  ///
  /// # Errors
  ///
  /// A header that does not extend the branch, or SQLite failing.
  pub fn extend(&self, header: &BlockHeader, end_tx_id: TxId) -> Result<(), StoreError> {
    let chain = header.chain();
    self.db.atomically(|conn| {
      let extends = head_on(conn, chain)?
        .is_some_and(|(head, _)| header.parent() == head.hash() && header.height() == head.height() + 1);
      if !extends {
        return Err(StoreError::NotTheHead {
          chain,
          height: header.height(),
        });
      }
      let payload = payload_on(conn, &header.payload_hash())?
        .ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?;
      add_to_branch_on(conn, header, Some(end_tx_id))?;
      index_transactions_on(conn, header, &payload)
    })
  }

  /// Takes the chain's branch back to the block at `height`, which must
  /// be one whose Pact state the store holds: the blocks above it leave
  /// the branch, and their transactions the index. Reopen the chain
  /// ([`Store::open_chain`]) for its state as of the new head. The headers
  /// that left, lowest first.
  ///
  /// # Errors
  ///
  /// No block with Pact state at `height` on the branch, or SQLite
  /// failing.
  pub fn rewind(&self, chain: ChainId, height: u64) -> Result<Vec<BlockHeader>, StoreError> {
    self.db.atomically(|conn| rewind_on(conn, chain, height))
  }

  /// Replaces `chain`'s canonical branch above `fork_height` with
  /// `blocks` atomically, returning the orphaned headers lowest first.
  /// Any `Some(payload)` is inserted into the payload store before the
  /// block's transactions are indexed.
  ///
  /// # Errors
  ///
  /// No block with Pact state at `fork_height`, a missing payload, or
  /// SQLite failing.
  pub fn replace_branch(
    &self,
    chain: ChainId,
    fork_height: u64,
    blocks: &[(BlockHeader, TxId, Option<PayloadWithOutputs>)],
  ) -> Result<Vec<BlockHeader>, StoreError> {
    self.db.atomically(|conn| {
      let left = rewind_on(conn, chain, fork_height)?;
      for (header, end_tx_id, new_payload) in blocks {
        let payload = if let Some(p) = new_payload {
          insert_payload_on(conn, p)?;
          p.clone()
        } else {
          payload_on(conn, &header.payload_hash())?
            .ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?
        };
        add_to_branch_on(conn, header, Some(*end_tx_id))?;
        index_transactions_on(conn, header, &payload)?;
      }
      Ok(left)
    })
  }

  /// Records a block hash Pact refused so it stays refused across restarts.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn mark_refused(&self, hash: &BlockHash) -> Result<(), StoreError> {
    self.db.write(|conn| {
      conn.execute("INSERT OR IGNORE INTO refused (hash) VALUES (?)", [&hash.0[..]])?;
      Ok(())
    })
  }

  /// Every block hash persisted as refused.
  ///
  /// # Errors
  ///
  /// SQLite failing or a stored hash with the wrong length.
  pub fn refused(&self) -> Result<BTreeSet<BlockHash>, StoreError> {
    self.db.read(|conn| {
      let mut stmt = conn.prepare("SELECT hash FROM refused")?;
      stmt
        .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        .map(|b| {
          let bytes = b?;
          let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| StoreError::Corrupt("a refused block hash".to_owned()))?;
          Ok(BlockHash(arr))
        })
        .collect()
    })
  }

  /// Where the command `request_key` is on the chain's branch: its
  /// block's header and its position in the block.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn locate(&self, chain: ChainId, request_key: &PactHash) -> Result<Option<(BlockHeader, usize)>, StoreError> {
    self.locate_up_to(chain, request_key, u64::MAX)
  }

  /// As [`Store::locate`], ignoring blocks above `max_height` (used when
  /// validating a candidate fork before replacing the branch above it).
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn locate_up_to(
    &self,
    chain: ChainId,
    request_key: &PactHash,
    max_height: u64,
  ) -> Result<Option<(BlockHeader, usize)>, StoreError> {
    let cap = max_height.min(i64::MAX.cast_unsigned());
    self.db.read(|conn| {
      let row: Option<(Vec<u8>, i64)> = conn
        .query_row(
          "SELECT h.header, t.position FROM transactions t \
           JOIN branch b ON b.chain = t.chain AND b.height = t.height \
           JOIN headers h ON h.hash = b.hash \
           WHERE t.chain = ? AND t.request_key = ? AND t.height <= ?",
          params![chain.0, &request_key.as_bytes()[..], int(cap)],
          |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
      row
        .map(|(bytes, position)| {
          let position =
            usize::try_from(position).map_err(|_| StoreError::Corrupt("a transaction position".to_owned()))?;
          Ok((decode_header(&bytes)?, position))
        })
        .transpose()
    })
  }

  /// Up to `limit` of the chain's stored headers, on its branch or not,
  /// ascending by height and then hash from `from`, none above `max`.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, StoreError> {
    let (height, hash, op) = match from {
      Bound::Unbounded => (0, BlockHash([0; 32]), ">="),
      Bound::Included((h, hash)) => (h, hash, ">="),
      Bound::Excluded((h, hash)) => (h, hash, ">"),
    };
    self.db.read(|conn| {
      let mut stmt = conn.prepare(&format!(
        "SELECT header FROM headers WHERE chain = ? AND (height, hash) {op} (?, ?) AND height <= ? \
         ORDER BY height, hash LIMIT ?"
      ))?;
      stmt
        .query_map(
          params![
            chain.0,
            int(height),
            &hash.0[..],
            int(max.unwrap_or(i64::MAX.cast_unsigned())),
            i64::try_from(limit).unwrap_or(i64::MAX)
          ],
          |r| r.get::<_, Vec<u8>>(0),
        )?
        .map(|b| decode_header(&b?))
        .collect()
    })
  }

  /// Starts a chain's branch at `first`, its Pact state ending at
  /// `end_tx_id`: the chain's genesis header, or a later block whose state
  /// the chain's database already holds. `history`, the headers below
  /// `first` in ascending order up to its parent, joins the branch too, as
  /// headers whose Pact state the store does not hold: SPV proofs may lead
  /// to them. The headers are stored with it.
  ///
  /// # Errors
  ///
  /// A chain whose branch has started, a history that does not lead to
  /// `first`, or SQLite failing.
  pub fn start_branch(&self, history: &[BlockHeader], first: &BlockHeader, end_tx_id: TxId) -> Result<(), StoreError> {
    self
      .db
      .atomically(|conn| self.start_branch_on(conn, history, first, end_tx_id))
  }

  pub(crate) fn start_branch_on(
    &self,
    conn: &Connection,
    history: &[BlockHeader],
    first: &BlockHeader,
    end_tx_id: TxId,
  ) -> Result<(), StoreError> {
    let chain = first.chain();
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let started: bool = conn.query_row("SELECT EXISTS (SELECT 1 FROM branch WHERE chain = ?)", [chain.0], |r| {
      r.get(0)
    })?;
    if started {
      return Err(StoreError::Initialised(chain));
    }
    for (h, next) in history.iter().zip(history.iter().skip(1).chain([first])) {
      if h.chain() != chain || next.parent() != h.hash() || next.height() != h.height() + 1 {
        return Err(StoreError::NotAHistory {
          chain,
          height: h.height(),
        });
      }
    }
    for h in history {
      insert_header_on(conn, h)?;
      add_to_branch_on(conn, h, None)?;
    }
    insert_header_on(conn, first)?;
    add_to_branch_on(conn, first, Some(end_tx_id))
  }

  /// Records `cut` as the cut the node follows, its headers already
  /// stored. It is apart from the branches' [`Store::cut`]: a node follows
  /// headers ahead of what Pact has run.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn set_cut(&self, cut: &Cut) -> Result<(), StoreError> {
    self.db.atomically(|conn| {
      conn.execute("DELETE FROM cut", [])?;
      for (chain, h) in cut.headers() {
        conn.execute(
          "INSERT INTO cut (chain, hash) VALUES (?, ?)",
          params![chain.0, &h.hash().0[..]],
        )?;
      }
      Ok(())
    })
  }

  /// The cut last recorded by [`Store::set_cut`], if any.
  ///
  /// # Errors
  ///
  /// SQLite failing, or a recorded cut whose headers are missing or no
  /// longer form a cut.
  pub fn stored_cut(&self) -> Result<Option<Cut>, StoreError> {
    self.db.read(|conn| {
      let mut stmt = conn.prepare("SELECT c.chain, h.header FROM cut c LEFT JOIN headers h ON h.hash = c.hash")?;
      let rows = stmt
        .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
      if rows.is_empty() {
        return Ok(None);
      }
      let mut headers = BTreeMap::new();
      for (chain, bytes) in rows {
        let bytes =
          bytes.ok_or_else(|| StoreError::Corrupt(format!("the cut's header on chain {chain} is missing")))?;
        headers.insert(ChainId(chain), decode_header(&bytes)?);
      }
      Cut::new(&Versions::new(vec![self.version.clone()]), headers)
        .map(Some)
        .map_err(|e| StoreError::Corrupt(format!("the stored cut: {e}")))
    })
  }

  /// The chain's Pact state as its head left it. A block interrupted
  /// before it joined the branch is undone. File-backed chains open in WAL
  /// mode so concurrent read-only snapshots (`/local`, backups) run without
  /// blocking the chain writer.
  ///
  /// # Errors
  ///
  /// A chain the version does not have, or the database failing.
  pub fn open_chain(&self, chain: ChainId) -> Result<ChainState, StoreError> {
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let mut db = match &self.dir {
      Some(dir) => SqliteDb::open(dir.join(chain_file(chain)), Pragmas::Wal, Locations::Line)?,
      None => SqliteDb::open_in_memory(Locations::Line)?,
    };
    let end = self.head(chain)?.map_or(TxId(0), |(_, end)| end);
    db.reset_to(end)?;
    Ok(ChainState {
      chain,
      state: PactState::new(Box::new(db)),
    })
  }

  /// Creates a pool of read-only WAL snapshots for `chain`'s Pact database
  /// for lock-free concurrent `/local` evaluations; `None` for an in-memory
  /// store.
  ///
  /// # Errors
  ///
  /// A chain the version does not have.
  pub fn snapshot_pool(&self, chain: ChainId, max_idle: usize) -> Result<Option<SnapshotPool>, StoreError> {
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    Ok(
      self
        .dir
        .as_ref()
        .map(|dir| SnapshotPool::new(dir.join(chain_file(chain)), Locations::Line, max_idle)),
    )
  }

  /// Starts `chain` from its genesis payload: runs it on the chain's empty
  /// state, checks its outputs, and makes its genesis header the head.
  ///
  /// # Errors
  ///
  /// A chain that already has a genesis block, a genesis payload whose
  /// outputs differ, or storage failing.
  pub fn init_genesis(
    &self,
    chain: &mut ChainState,
    executor: &mut Executor,
    payload: &PayloadWithOutputs,
  ) -> Result<BlockHeader, ReplayError<std::convert::Infallible>> {
    let id = chain.chain;
    if self.head(id)?.is_some() {
      return Err(StoreError::Initialised(id).into());
    }
    let header = genesis_header(&self.version, id, payload.payload.hash).ok_or(StoreError::UnknownChain(id))?;
    executor
      .genesis(&mut chain.state, &self.version, id, payload)
      .map_err(|error| ReplayError::Block {
        height: header.height(),
        error,
      })?;
    self.insert_payload(payload)?;
    self.start_branch(&[], &header, chain.state.db().tx_id())?;
    Ok(header)
  }

  /// SPV verification for a block whose parent is `parent`: proofs lead to
  /// a header on the chain's branch from the version's proof window up to
  /// the parent.
  #[must_use]
  pub fn oracle(&self, parent: &BlockHeader) -> StoreOracle {
    StoreOracle::new(self.db.clone(), &self.version, parent)
  }

  /// SPV verification for a block on a candidate fork whose parent is
  /// `parent`: headers on `branch` above `fork_height` are ignored and
  /// `overlay` supplies the candidate fork's headers up to `parent`.
  #[must_use]
  pub fn oracle_on_fork(
    &self,
    parent: &BlockHeader,
    fork_height: u64,
    overlay: BTreeMap<BlockHash, u64>,
  ) -> StoreOracle {
    StoreOracle::on_fork(self.db.clone(), &self.version, parent, fork_height, overlay)
  }

  /// Replays `chain` from its head: each block `source` delivers is
  /// stored, run on the chain's state and, once its outputs match, made
  /// the head. Stops when the source has nothing more or after `limit`
  /// blocks; the number replayed. After an error, reopen the chain
  /// ([`Store::open_chain`]) to undo the block that failed.
  ///
  /// # Errors
  ///
  /// A chain with no head, a source failing or handing out blocks that do
  /// not chain, a block whose outputs differ, or storage failing.
  pub fn replay<S: BlockSource>(
    &self,
    chain: &mut ChainState,
    executor: &mut Executor,
    source: &mut S,
    page: usize,
    limit: Option<u64>,
  ) -> Result<u64, ReplayError<S::Error>> {
    let (mut parent, _) = self.head(chain.chain)?.ok_or(StoreError::UnknownChain(chain.chain))?;
    let mut replayed = 0;
    for block in BlockStream::new(source, parent.clone(), page) {
      if limit.is_some_and(|l| replayed >= l) {
        break;
      }
      let (header, payload) = block.map_err(ReplayError::Stream)?;
      self.insert_block(&header, &payload)?;
      chain.state.set_spv(Rc::new(self.oracle(&parent)));
      let db_error = std::cell::RefCell::new(None);
      let validated = executor.validate(
        &mut chain.state,
        &self.version,
        &parent,
        &header,
        &payload,
        |key| match self.locate(chain.chain, key) {
          Ok(found) => found.is_some(),
          Err(e) => {
            *db_error.borrow_mut() = Some(e);
            true
          },
        },
      );
      if let Some(e) = db_error.into_inner() {
        return Err(ReplayError::Store(e));
      }
      validated.map_err(|error| ReplayError::Block {
        height: header.height(),
        error,
      })?;
      self.extend(&header, chain.state.db().tx_id())?;
      parent = header;
      replayed += 1;
    }
    Ok(replayed)
  }
}

/// Gives the headers of a store made before headers recorded their
/// payload hash that column, filled from the headers themselves, and the
/// indexes pruning reads by.
fn index_header_payloads(conn: &Connection) -> Result<(), StoreError> {
  let has_column: bool = conn.query_row(
    "SELECT EXISTS (SELECT 1 FROM pragma_table_info('headers') WHERE name = 'payload')",
    [],
    |r| r.get(0),
  )?;
  if !has_column {
    conn.execute_batch("ALTER TABLE headers ADD COLUMN payload BLOB")?;
  }
  let unfilled = {
    let mut stmt = conn.prepare("SELECT header FROM headers WHERE payload IS NULL")?;
    stmt
      .query_map([], |r| r.get::<_, Vec<u8>>(0))?
      .map(|b| decode_header(&b?))
      .collect::<Result<Vec<_>, _>>()?
  };
  if !unfilled.is_empty() {
    conn.execute_batch("SAVEPOINT payloads")?;
    for h in &unfilled {
      conn.execute(
        "UPDATE headers SET payload = ? WHERE hash = ?",
        params![&h.payload_hash().0[..], &h.hash().0[..]],
      )?;
    }
    conn.execute_batch("RELEASE payloads")?;
  }
  conn.execute_batch(
    "CREATE INDEX IF NOT EXISTS headers_by_payload ON headers (payload);
     CREATE INDEX IF NOT EXISTS headers_by_height ON headers (chain, height);",
  )?;
  Ok(())
}

/// The block store's file in a store's directory.
const BLOCKS: &str = "blocks.sqlite";

/// A chain's Pact database's file in a store's directory.
fn chain_file(chain: ChainId) -> String {
  format!("chain-{chain}.sqlite")
}

fn decode_header(bytes: &[u8]) -> Result<BlockHeader, StoreError> {
  match BlockHeader::decode(bytes) {
    Some((header, carried)) if header.hash() == carried => Ok(header),
    _ => Err(StoreError::Corrupt("a stored header does not decode".to_owned())),
  }
}

fn insert_header_on(conn: &Connection, header: &BlockHeader) -> Result<(), StoreError> {
  conn.execute(
    "INSERT OR IGNORE INTO headers (hash, chain, height, header, payload) VALUES (?, ?, ?, ?, ?)",
    params![
      &header.hash().0[..],
      header.chain().0,
      int(header.height()),
      header.encode(),
      &header.payload_hash().0[..]
    ],
  )?;
  Ok(())
}

pub(crate) fn insert_payload_on(conn: &Connection, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
  conn.execute(
    "INSERT OR IGNORE INTO payloads (hash, payload) VALUES (?, ?)",
    params![&payload.payload.hash.0[..], payload.to_json()],
  )?;
  conn.execute("DELETE FROM payload_data WHERE hash = ?", [&payload.payload.hash.0[..]])?;
  Ok(())
}

fn payload_on(conn: &Connection, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, StoreError> {
  let text: Option<String> = conn
    .query_row("SELECT payload FROM payloads WHERE hash = ?", [&hash.0[..]], |r| {
      r.get(0)
    })
    .optional()?;
  text
    .map(|t| PayloadWithOutputs::parse(&t).map_err(|e| StoreError::Corrupt(e.to_string())))
    .transpose()
}

fn head_on(conn: &Connection, chain: ChainId) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
  let row: Option<(Vec<u8>, Option<i64>)> = conn
    .query_row(
      "SELECT h.header, b.end_tx_id FROM branch b JOIN headers h ON h.hash = b.hash \
       WHERE b.chain = ? ORDER BY b.height DESC LIMIT 1",
      [chain.0],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?;
  row
    .map(|(bytes, end)| {
      let end = end.ok_or_else(|| StoreError::Corrupt(format!("chain {chain}'s head has no Pact state")))?;
      Ok((decode_header(&bytes)?, TxId(uint(end))))
    })
    .transpose()
}

fn add_to_branch_on(conn: &Connection, header: &BlockHeader, end_tx_id: Option<TxId>) -> Result<(), StoreError> {
  conn.execute(
    "INSERT INTO branch (chain, height, hash, end_tx_id) VALUES (?, ?, ?, ?)",
    params![
      header.chain().0,
      int(header.height()),
      &header.hash().0[..],
      end_tx_id.map(|t| int(t.0))
    ],
  )?;
  Ok(())
}

pub(crate) fn index_transactions_on(
  conn: &Connection,
  header: &BlockHeader,
  payload: &PayloadWithOutputs,
) -> Result<(), StoreError> {
  for (position, tx) in payload.transactions.transactions.iter().enumerate() {
    let key = Command::from_json(tx)
      .map_err(|e| StoreError::Corrupt(format!("a transaction of {}: {e}", header.hash())))?
      .hash;
    conn.execute(
      "INSERT OR REPLACE INTO transactions (chain, request_key, height, position) VALUES (?, ?, ?, ?)",
      params![
        header.chain().0,
        &key.as_bytes()[..],
        int(header.height()),
        i64::try_from(position).unwrap_or(i64::MAX)
      ],
    )?;
  }
  Ok(())
}

fn rewind_on(conn: &Connection, chain: ChainId, height: u64) -> Result<Vec<BlockHeader>, StoreError> {
  let executed: bool = conn.query_row(
    "SELECT EXISTS (SELECT 1 FROM branch WHERE chain = ? AND height = ? AND end_tx_id IS NOT NULL)",
    params![chain.0, int(height)],
    |r| r.get(0),
  )?;
  if !executed {
    return Err(StoreError::NotExecuted { chain, height });
  }
  let mut stmt = conn.prepare(
    "SELECT h.header FROM branch b JOIN headers h ON h.hash = b.hash \
     WHERE b.chain = ? AND b.height > ? ORDER BY b.height",
  )?;
  let left = stmt
    .query_map(params![chain.0, int(height)], |r| r.get::<_, Vec<u8>>(0))?
    .map(|b| decode_header(&b?))
    .collect::<Result<Vec<_>, _>>()?;
  conn.execute(
    "DELETE FROM branch WHERE chain = ? AND height > ?",
    params![chain.0, int(height)],
  )?;
  conn.execute(
    "DELETE FROM transactions WHERE chain = ? AND height > ?",
    params![chain.0, int(height)],
  )?;
  Ok(left)
}

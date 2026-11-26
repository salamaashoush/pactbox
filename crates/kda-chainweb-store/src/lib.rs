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

mod oracle;
mod snapshot;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use kda_chainweb_header::{BlockHash, BlockHeader, Cut, Versions, genesis_header};
use kda_chainweb_pact::{BlockError, Executor, PactState};
use kda_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use kda_chainweb_sync::{BlockSource, BlockStream, StreamError};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_db::{DbError, TxId};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use rusqlite::{Connection, OptionalExtension, params};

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

pub struct Store {
  conn: Rc<Connection>,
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
    Self::init(
      Connection::open(dir.join("blocks.sqlite"))?,
      Some(dir.to_owned()),
      version,
    )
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
       CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL);
       CREATE TABLE IF NOT EXISTS headers (hash BLOB PRIMARY KEY, chain INTEGER NOT NULL, height INTEGER NOT NULL, header BLOB NOT NULL);
       CREATE TABLE IF NOT EXISTS payloads (hash BLOB PRIMARY KEY, payload TEXT NOT NULL);
       CREATE TABLE IF NOT EXISTS branch (chain INTEGER NOT NULL, height INTEGER NOT NULL, hash BLOB NOT NULL, end_tx_id INTEGER, PRIMARY KEY (chain, height));
       CREATE INDEX IF NOT EXISTS branch_by_hash ON branch (hash);
       CREATE TABLE IF NOT EXISTS cut (chain INTEGER PRIMARY KEY, hash BLOB NOT NULL);",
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
    Ok(Self {
      conn: Rc::new(conn),
      dir,
      version,
    })
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_header(&self, header: &BlockHeader) -> Result<(), StoreError> {
    self.conn.execute(
      "INSERT OR IGNORE INTO headers (hash, chain, height, header) VALUES (?, ?, ?, ?)",
      params![
        &header.hash().0[..],
        header.chain().0,
        int(header.height()),
        header.encode()
      ],
    )?;
    Ok(())
  }

  /// # Errors
  ///
  /// SQLite failing, or a stored header that no longer decodes.
  pub fn header(&self, hash: &BlockHash) -> Result<Option<BlockHeader>, StoreError> {
    let bytes: Option<Vec<u8>> = self
      .conn
      .query_row("SELECT header FROM headers WHERE hash = ?", [&hash.0[..]], |r| r.get(0))
      .optional()?;
    bytes.map(|b| decode_header(&b)).transpose()
  }

  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_payload(&self, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    self.conn.execute(
      "INSERT OR IGNORE INTO payloads (hash, payload) VALUES (?, ?)",
      params![&payload.payload.hash.0[..], payload.to_json()],
    )?;
    Ok(())
  }

  /// Stores a header with its payload, both or neither.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn insert_block(&self, header: &BlockHeader, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    self.atomically(|| {
      self.insert_payload(payload)?;
      self.insert_header(header)
    })
  }

  /// # Errors
  ///
  /// SQLite failing, or a stored payload that no longer decodes.
  pub fn payload(&self, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, StoreError> {
    let text: Option<String> = self
      .conn
      .query_row("SELECT payload FROM payloads WHERE hash = ?", [&hash.0[..]], |r| {
        r.get(0)
      })
      .optional()?;
    text
      .map(|t| PayloadWithOutputs::parse(&t).map_err(|e| StoreError::Corrupt(e.to_string())))
      .transpose()
  }

  /// The chain's head and the transaction id its Pact state ended at.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn head(&self, chain: ChainId) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
    let row: Option<(Vec<u8>, Option<i64>)> = self
      .conn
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

  /// The header at `height` on the chain's branch.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, StoreError> {
    let bytes: Option<Vec<u8>> = self
      .conn
      .query_row(
        "SELECT h.header FROM branch b JOIN headers h ON h.hash = b.hash WHERE b.chain = ? AND b.height = ?",
        params![chain.0, int(height)],
        |r| r.get(0),
      )
      .optional()?;
    bytes.map(|b| decode_header(&b)).transpose()
  }

  /// The cut of the branches: every chain's head, the last block Pact ran
  /// there.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn cut(&self) -> Result<BTreeMap<ChainId, BlockHeader>, StoreError> {
    let mut cut = BTreeMap::new();
    for chain in self.version.graph.chains() {
      if let Some((h, _)) = self.head(chain)? {
        cut.insert(chain, h);
      }
    }
    Ok(cut)
  }

  /// Adds `header`, already stored, to its chain's branch, its Pact state
  /// ending at `end_tx_id`. It must be the head's child.
  ///
  /// # Errors
  ///
  /// A header that does not extend the branch, or SQLite failing.
  pub fn extend(&self, header: &BlockHeader, end_tx_id: TxId) -> Result<(), StoreError> {
    let chain = header.chain();
    let extends = self
      .head(chain)?
      .is_some_and(|(head, _)| header.parent() == head.hash() && header.height() == head.height() + 1);
    if !extends {
      return Err(StoreError::NotTheHead {
        chain,
        height: header.height(),
      });
    }
    self.add_to_branch(header, Some(end_tx_id))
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
    let chain = first.chain();
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let started: bool =
      self
        .conn
        .query_row("SELECT EXISTS (SELECT 1 FROM branch WHERE chain = ?)", [chain.0], |r| {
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
    self.atomically(|| {
      for h in history {
        self.insert_header(h)?;
        self.add_to_branch(h, None)?;
      }
      self.insert_header(first)?;
      self.add_to_branch(first, Some(end_tx_id))
    })
  }

  /// Runs `f` in a savepoint: all its writes or none. Savepoints nest,
  /// so an atomic step can be part of a larger one.
  fn atomically<T>(&self, f: impl FnOnce() -> Result<T, StoreError>) -> Result<T, StoreError> {
    self.conn.execute_batch("SAVEPOINT store")?;
    match f() {
      Ok(t) => {
        self.conn.execute_batch("RELEASE store")?;
        Ok(t)
      },
      Err(e) => {
        self.conn.execute_batch("ROLLBACK TO store; RELEASE store")?;
        Err(e)
      },
    }
  }

  fn add_to_branch(&self, header: &BlockHeader, end_tx_id: Option<TxId>) -> Result<(), StoreError> {
    self.conn.execute(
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

  /// Records `cut` as the cut the node follows, its headers already
  /// stored. It is apart from the branches' [`Store::cut`]: a node follows
  /// headers ahead of what Pact has run.
  ///
  /// # Errors
  ///
  /// SQLite failing.
  pub fn set_cut(&self, cut: &Cut) -> Result<(), StoreError> {
    self.atomically(|| {
      self.conn.execute("DELETE FROM cut", [])?;
      for (chain, h) in cut.headers() {
        self.conn.execute(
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
    let mut stmt = self
      .conn
      .prepare("SELECT c.chain, h.header FROM cut c LEFT JOIN headers h ON h.hash = c.hash")?;
    let rows = stmt
      .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, Option<Vec<u8>>>(1)?)))?
      .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() {
      return Ok(None);
    }
    let mut headers = BTreeMap::new();
    for (chain, bytes) in rows {
      let bytes = bytes.ok_or_else(|| StoreError::Corrupt(format!("the cut's header on chain {chain} is missing")))?;
      headers.insert(ChainId(chain), decode_header(&bytes)?);
    }
    Cut::new(&Versions::new(vec![self.version.clone()]), headers)
      .map(Some)
      .map_err(|e| StoreError::Corrupt(format!("the stored cut: {e}")))
  }

  /// The chain's Pact state as its head left it. A block interrupted
  /// before it joined the branch is undone.
  ///
  /// # Errors
  ///
  /// A chain the version does not have, or the database failing.
  pub fn open_chain(&self, chain: ChainId) -> Result<ChainState, StoreError> {
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let mut db = match &self.dir {
      Some(dir) => SqliteDb::open(
        dir.join(format!("chain-{chain}.sqlite")),
        Pragmas::Fast,
        Locations::Line,
      )?,
      None => SqliteDb::open_in_memory(Locations::Line)?,
    };
    let end = self.head(chain)?.map_or(TxId(0), |(_, end)| end);
    db.reset_to(end)?;
    Ok(ChainState {
      chain,
      state: PactState::new(Box::new(db)),
    })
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
    StoreOracle::new(Rc::clone(&self.conn), &self.version, parent)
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
      executor
        .validate(&mut chain.state, &self.version, &parent, &header, &payload)
        .map_err(|error| ReplayError::Block {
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

fn decode_header(bytes: &[u8]) -> Result<BlockHeader, StoreError> {
  match BlockHeader::decode(bytes) {
    Some((header, carried)) if header.hash() == carried => Ok(header),
    _ => Err(StoreError::Corrupt("a stored header does not decode".to_owned())),
  }
}

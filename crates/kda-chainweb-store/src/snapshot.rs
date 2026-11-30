//! Starting a chain from a chainweb-node's Pact database at a block after
//! the `pact5` fork, rather than from its genesis.
//!
//! chainweb-node keeps each chain's Pact state in
//! `<database>/0/sqlite/pact-v1-chain-<id>.sqlite`, in the layout this
//! store's chain databases share: a table per domain and per user table,
//! each row kept under the transaction id that wrote it, whether Pact 4 or
//! Pact 5 wrote it. Next to them are its checkpointer's tables:
//! `BlockHistory` (each block's height, hash and ending transaction id),
//! `VersionedTableCreation` (each user table's creating height),
//! `VersionedTableMutation` and `TransactionIndex`.
//!
//! The import copies the database as a whole (`VACUUM INTO`, one read
//! transaction, so the node may be running), so every row keeps its bytes
//! and Pact 5 reads what Pact 4 stored through the legacy decoding it
//! always uses. In the copy it drops the checkpointer's tables and the
//! user tables created after the block, then deletes every row written
//! after the block's ending transaction id ([`SqliteDb::reset_to`], the
//! rewind a store uses itself). The block's header and the headers below
//! it come from a [`BlockSource`] and start the chain's branch, checked
//! against the hash the node recorded for the height.
//!
//! The copy is checked against the node's database: every table's rows
//! and distinct keys as of the block, and every module, decoded as Pact 5
//! reads it; a module Pact 5 stored is hashed again and must give its own
//! hash.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_pact::executes;
use kda_chainweb_sync::{BlockSource, BlockStream, SourcedBlock, StreamError};
use kda_chainweb_version::ChainId;
use kda_pact_db::{StoredModule, TxId};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use kda_pact_ir::cbor::decode_module_data;
use kda_pact_ir::hash::rehash;
use kda_pact_value::ModuleHash;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::{Store, StoreError, int, uint};

/// The checkpointer's own tables, which hold no Pact state.
const CHECKPOINTER: [&str; 4] = [
  "BlockHistory",
  "VersionedTableCreation",
  "VersionedTableMutation",
  "TransactionIndex",
];

/// The table this store's chain databases record user table creation in.
const TABLE_CREATION: &str = "UserTableCreation";

/// A chain's Pact state in a chainweb-node's database, at a block.
#[derive(Clone, Copy, Debug)]
pub struct Snapshot<'a> {
  /// The node's `pact-v1-chain-<id>.sqlite`.
  pub database: &'a Path,
  pub chain: ChainId,
  pub height: u64,
  pub hash: BlockHash,
  /// How many headers below the block join the branch with it, for SPV
  /// proofs that lead to them.
  pub history: u64,
}

/// Rows and distinct keys in a table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rows {
  pub rows: u64,
  pub keys: u64,
}

/// What an import brought in, checked.
#[derive(Debug)]
pub struct Imported {
  pub header: BlockHeader,
  pub end_tx_id: TxId,
  /// The headers below the block that joined the branch.
  pub history: u64,
  /// Every table of the chain's state as of the block, as in the node's
  /// database and in the copy.
  pub tables: BTreeMap<String, Rows>,
  /// User tables created after the block, dropped.
  pub dropped: Vec<String>,
  /// Modules and interfaces Pact 5 stored, hashed again to their hashes.
  pub rehashed: usize,
  /// Modules and interfaces Pact 4 stored, which decode as Pact 5 reads
  /// them. Their hashes are Pact 4's, of their source, which they no
  /// longer carry.
  pub legacy: usize,
}

#[derive(Debug)]
pub enum ImportError<E> {
  Store(StoreError),
  Source(StreamError<E>),
  /// A store held in memory keeps no chain database to import into.
  InMemory,
  /// A block whose state Pact 4 wrote, or a chain's genesis block, which
  /// [`Store::init_genesis`] runs instead.
  NotExecuted {
    height: u64,
  },
  /// A database without chainweb-node's checkpointer tables.
  NotChainweb(String),
  /// The node's database has no block at the height.
  NotInHistory {
    height: u64,
  },
  /// The node's database, or the source, has another block at the height.
  OtherBlock {
    height: u64,
    found: BlockHash,
  },
  /// The source did not serve the block at this height.
  Unserved {
    height: u64,
  },
  /// A table whose copy differs from the node's.
  Rows {
    table: String,
    expected: Rows,
    found: Rows,
  },
  /// A stored module that does not decode.
  Undecodable(String),
  /// A module Pact 5 stored that hashes to another hash.
  ModuleHash {
    module: String,
    stored: ModuleHash,
    computed: ModuleHash,
  },
}

impl<E: fmt::Display> fmt::Display for ImportError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Store(e) => write!(f, "{e}"),
      Self::Source(e) => write!(f, "{e}"),
      Self::InMemory => write!(f, "a store in memory has no chain databases to import into"),
      Self::NotExecuted { height } => {
        write!(
          f,
          "block {height} is not run by Pact 5 after a genesis block; import a later one"
        )
      },
      Self::NotChainweb(what) => write!(f, "not a chainweb-node Pact database: {what}"),
      Self::NotInHistory { height } => write!(f, "the database has no block at height {height}"),
      Self::OtherBlock { height, found } => write!(f, "the block at height {height} is {found}"),
      Self::Unserved { height } => write!(f, "the source has no block at height {height}"),
      Self::Rows { table, expected, found } => write!(
        f,
        "table {table}: {} rows and {} keys copied, {} rows and {} keys expected",
        found.rows, found.keys, expected.rows, expected.keys
      ),
      Self::Undecodable(m) => write!(f, "module {m} does not decode"),
      Self::ModuleHash {
        module,
        stored,
        computed,
      } => write!(f, "module {module} hashes to {computed:?}, stored as {stored:?}"),
    }
  }
}

impl<E: std::error::Error + 'static> std::error::Error for ImportError<E> {}

impl<E> From<StoreError> for ImportError<E> {
  fn from(e: StoreError) -> Self {
    Self::Store(e)
  }
}

impl<E> From<rusqlite::Error> for ImportError<E> {
  fn from(e: rusqlite::Error) -> Self {
    Self::Store(StoreError::Sqlite(e))
  }
}

impl<E> From<kda_pact_db::DbError> for ImportError<E> {
  fn from(e: kda_pact_db::DbError) -> Self {
    Self::Store(StoreError::Db(e))
  }
}

fn quoted(table: &str) -> String {
  format!("\"{}\"", table.replace('"', "\"\""))
}

fn io<E>(e: &std::io::Error) -> ImportError<E> {
  ImportError::Store(StoreError::Corrupt(e.to_string()))
}

/// The node's database, as copied, at the block: its ending transaction
/// id, the user tables created after it, and the rows of every other
/// table up to it.
struct Source {
  end: TxId,
  dropped: Vec<String>,
  tables: BTreeMap<String, Rows>,
}

fn read_source<E>(db: &Connection, s: &Snapshot<'_>) -> Result<Source, ImportError<E>> {
  let names: Vec<String> = db
    .prepare(r"SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'")?
    .query_map([], |r| r.get(0))?
    .collect::<Result<_, _>>()?;
  for t in CHECKPOINTER {
    if !names.iter().any(|n| n.eq_ignore_ascii_case(t)) {
      return Err(ImportError::NotChainweb(format!("no {t} table")));
    }
  }
  let block: Option<(Vec<u8>, i64)> = db
    .query_row(
      "SELECT hash, endingtxid FROM BlockHistory WHERE blockheight = ?",
      [int(s.height)],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?;
  let (hash, end) = block.ok_or(ImportError::NotInHistory { height: s.height })?;
  if hash[..] != s.hash.0[..] {
    let found = BlockHash(
      hash
        .as_slice()
        .try_into()
        .map_err(|_| ImportError::NotChainweb("a block hash that is not 32 bytes".to_owned()))?,
    );
    return Err(ImportError::OtherBlock {
      height: s.height,
      found,
    });
  }
  let dropped: Vec<String> = db
    .prepare("SELECT tablename FROM VersionedTableCreation WHERE createBlockheight > ? ORDER BY tablename")?
    .query_map([int(s.height)], |r| r.get(0))?
    .collect::<Result<_, _>>()?;
  let mut tables = BTreeMap::new();
  for name in names {
    let skip = |n: &str| n.eq_ignore_ascii_case(&name);
    if CHECKPOINTER.iter().any(|t| skip(t)) || dropped.iter().any(|t| skip(t)) {
      continue;
    }
    let rows = db.query_row(
      &format!(
        "SELECT count(*), count(DISTINCT rowkey) FROM {} WHERE txid < ?",
        quoted(&name)
      ),
      [end],
      |r| {
        Ok(Rows {
          rows: uint(r.get(0)?),
          keys: uint(r.get(1)?),
        })
      },
    )?;
    tables.insert(name, rows);
  }
  Ok(Source {
    end: TxId(uint(end)),
    dropped,
    tables,
  })
}

/// The block at the snapshot's height and the `history` below it, from
/// the source, each the parent of the next and with its own payload.
fn fetch<S: BlockSource>(
  source: &mut S,
  s: &Snapshot<'_>,
  lowest: u64,
  page: usize,
) -> Result<Vec<SourcedBlock>, ImportError<S::Error>> {
  let first = source
    .blocks(s.chain, lowest - 1, 1)
    .map_err(|e| ImportError::Source(StreamError::Source(e)))?
    .into_iter()
    .next()
    .filter(|(h, _)| h.height() == lowest && h.chain() == s.chain)
    .ok_or(ImportError::Unserved { height: lowest })?;
  if first.0.payload_hash() != first.1.payload.hash {
    return Err(ImportError::Source(StreamError::PayloadMismatch { height: lowest }));
  }
  let mut blocks = vec![first];
  let mut stream = BlockStream::new(source, blocks[0].0.clone(), page);
  while let Some(last) = blocks.last().map(|(h, _)| h.height())
    && last < s.height
  {
    let block = stream
      .next()
      .ok_or(ImportError::Unserved { height: last + 1 })?
      .map_err(ImportError::Source)?;
    blocks.push(block);
  }
  let top = &blocks[blocks.len() - 1].0;
  if top.hash() != s.hash {
    return Err(ImportError::OtherBlock {
      height: s.height,
      found: top.hash(),
    });
  }
  Ok(blocks)
}

/// Every table's rows and keys in the copy, which must be the node's as
/// of the block; a table only the copy has must be empty.
fn check_rows<E>(copy: &Connection, expected: &BTreeMap<String, Rows>) -> Result<(), ImportError<E>> {
  let names: Vec<String> = copy
    .prepare(r"SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'")?
    .query_map([], |r| r.get(0))?
    .collect::<Result<_, _>>()?;
  for name in names.iter().filter(|n| *n != TABLE_CREATION) {
    let found = copy.query_row(
      &format!("SELECT count(*), count(DISTINCT rowkey) FROM {}", quoted(name)),
      [],
      |r| {
        Ok(Rows {
          rows: uint(r.get(0)?),
          keys: uint(r.get(1)?),
        })
      },
    )?;
    let wanted = expected.get(name).copied().unwrap_or_default();
    if found != wanted {
      return Err(ImportError::Rows {
        table: name.clone(),
        expected: wanted,
        found,
      });
    }
  }
  for name in expected.keys() {
    if !names.contains(name) {
      return Err(ImportError::Rows {
        table: name.clone(),
        expected: expected[name],
        found: Rows::default(),
      });
    }
  }
  Ok(())
}

/// Decodes the latest row of every module; the modules rehashed and the
/// legacy ones.
fn check_modules<E>(copy: &Connection) -> Result<(usize, usize), ImportError<E>> {
  let mut stmt = copy.prepare(
    "SELECT m.rowkey, m.rowdata FROM \"SYS:Modules\" m \
     WHERE m.txid = (SELECT max(txid) FROM \"SYS:Modules\" WHERE rowkey = m.rowkey) ORDER BY m.rowkey",
  )?;
  let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?)))?;
  let (mut rehashed, mut legacy) = (0, 0);
  for row in rows {
    let (name, bytes) = row?;
    if let Some((data, _)) = decode_module_data(&bytes, Locations::Line) {
      let computed = rehash(&data);
      if &computed != data.hash() {
        return Err(ImportError::ModuleHash {
          module: name,
          stored: data.hash().clone(),
          computed,
        });
      }
      rehashed += 1;
    } else if StoredModule::decode(&bytes, Locations::Line).is_some() {
      legacy += 1;
    } else {
      return Err(ImportError::Undecodable(name));
    }
  }
  Ok((rehashed, legacy))
}

impl Store {
  /// Starts `snapshot.chain` from a chainweb-node's Pact database at
  /// `snapshot`'s block: the chain's database becomes a checked copy of
  /// the node's as of the block, and the block, with `snapshot.history`
  /// headers below it, starts the chain's branch, taken with their
  /// payloads from `source` (paged by `page`). The block must be one Pact
  /// 5 ran, after the chain's genesis; replay then continues from it.
  ///
  /// # Errors
  ///
  /// A store in memory, a chain whose branch has started, a block before
  /// the `pact5` fork or at genesis, a database that is not a
  /// chainweb-node's or has another block at the height, a source that
  /// does not serve the blocks, a copy that does not check, or storage
  /// failing.
  pub fn import_snapshot<S: BlockSource>(
    &self,
    snapshot: &Snapshot<'_>,
    source: &mut S,
    page: usize,
  ) -> Result<Imported, ImportError<S::Error>> {
    let chain = snapshot.chain;
    let dir = self.dir.as_ref().ok_or(ImportError::InMemory)?;
    let genesis = self
      .version
      .genesis_height(chain)
      .ok_or(StoreError::UnknownChain(chain))?;
    if self.head(chain)?.is_some() {
      return Err(StoreError::Initialised(chain).into());
    }
    if snapshot.height <= genesis || !executes(&self.version, chain, snapshot.height) {
      return Err(ImportError::NotExecuted {
        height: snapshot.height,
      });
    }
    let staged = dir.join(format!("chain-{chain}.sqlite.import"));
    match std::fs::remove_file(&staged) {
      Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(&e)),
      _ => {},
    }
    let staged_name = staged
      .to_str()
      .ok_or_else(|| StoreError::Corrupt(format!("{} is not UTF-8", staged.display())))?;
    Connection::open_with_flags(
      snapshot.database,
      OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?
    .execute("VACUUM INTO ?", [staged_name])?;
    let copy = Connection::open(&staged)?;
    let from = read_source(&copy, snapshot)?;
    let lowest = snapshot.height.saturating_sub(snapshot.history).max(genesis + 1);
    let blocks = fetch(source, snapshot, lowest, page)?;
    let drop_tables = CHECKPOINTER
      .iter()
      .map(|t| (*t).to_owned())
      .chain(from.dropped.iter().cloned())
      .map(|t| format!("DROP TABLE IF EXISTS {};", quoted(&t)))
      .collect::<Vec<_>>()
      .join(" ");
    copy.execute_batch(&format!("BEGIN; {drop_tables} COMMIT;"))?;
    drop(copy);
    SqliteDb::open(&staged, Pragmas::Fast, Locations::Line)?.reset_to(from.end)?;
    let copy = Connection::open(&staged)?;
    check_rows(&copy, &from.tables)?;
    let (rehashed, legacy) = check_modules(&copy)?;
    drop(copy);
    std::fs::rename(&staged, dir.join(format!("chain-{chain}.sqlite"))).map_err(|e| io(&e))?;

    let (first, history) = blocks.split_last().ok_or(ImportError::Unserved {
      height: snapshot.height,
    })?;
    let headers: Vec<BlockHeader> = history.iter().map(|(h, _)| h.clone()).collect();
    self.db.atomically(|conn| {
      for (_, payload) in &blocks {
        crate::insert_payload_on(conn, payload)?;
      }
      self.start_branch_on(conn, &headers, &first.0, from.end)?;
      for (header, payload) in &blocks {
        crate::index_transactions_on(conn, header, payload)?;
      }
      Ok(())
    })?;
    Ok(Imported {
      header: first.0.clone(),
      end_tx_id: from.end,
      history: headers.len() as u64,
      tables: from.tables,
      dropped: from.dropped,
      rehashed,
      legacy,
    })
  }
}

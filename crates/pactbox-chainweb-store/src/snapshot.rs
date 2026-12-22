//! Starting a chain from a Haskell chainweb-node's SQLite Pact database at
//! a block after the `pact5` fork, rather than from its genesis.
//!
//! chainweb-node keeps each chain's Pact state in
//! `<database>/0/sqlite/pact-v1-chain-<id>.sqlite`: a table per domain and
//! per user table, each row kept under the transaction id that wrote it,
//! whether Pact 4 or Pact 5 wrote it. Next to them are its checkpointer's
//! tables: `BlockHistory`, `VersionedTableCreation`,
//! `VersionedTableMutation` and `TransactionIndex`. The Chainweb
//! Revolution branch migrates `BlockHistory` into `BlockHistory2`, which
//! adds each block's payload hash (and, from a later revision of the
//! branch, the context the block ran in), beside a `ConsensusState` of
//! the node's safe and final blocks; until the migration finishes the old
//! table is still the node's, and the import reads whichever is.
//!
//! The import opens the SQLite snapshot read-only in a single read
//! transaction (so the source node may still be running) and streams every
//! kept table's rows with `txid < endingtxid` directly into the chain's
//! `RocksDB` database in batches, preserving exact raw row bytes so Pact 5
//! decodes Pact 4 legacy rows identically. The resulting `RocksDB` database is
//! then verified against the source's row and distinct-key counts per table,
//! and every latest module is decoded and (for Pact 5 modules) rehashed.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use pactbox_chainweb_header::{BlockHash, BlockHeader};
use pactbox_chainweb_pact::executes;
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_sync::{BlockSource, BlockStream, SourcedBlock, StreamError};
use pactbox_chainweb_version::ChainId;
use pactbox_crypto::blake2b_256;
use pactbox_db::codec::decode_module_source;
use pactbox_db::{StoredModule, TxId};
use pactbox_ir::Locations;
use pactbox_ir::cbor::decode_module_data;
use pactbox_ir::env::ModuleData;
use pactbox_ir::hash::rehash;
use pactbox_value::ModuleHash;
use pactbox_value::json::Json;
use rocksdb::WriteBatch;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::pact::ChainDb;
use crate::{BranchState, Store, StoreError, chain_dir, int, uint};

/// The checkpointer's own tables, which hold no Pact state, besides
/// its block history.
const CHECKPOINTER: [&str; 3] = ["VersionedTableCreation", "VersionedTableMutation", "TransactionIndex"];

/// The block history tables of 3.2.1 and of the Revolution branch.
const HISTORY: [&str; 3] = ["BlockHistory", "BlockHistory2", "ConsensusState"];

/// Which block history a database keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum History {
  /// 3.2.1's `BlockHistory`, also while the branch's migration of it is
  /// unfinished.
  Legacy,
  /// The branch's `BlockHistory2`, its `ctxData` column with it or not.
  Migrated { context: bool },
}

/// `ctxData`: the fork number and creation time of the parent a block ran
/// on, little endian.
const CONTEXT_LEN: usize = 12;

/// A chain's Pact state in a chainweb-node's database, at a block.
#[derive(Clone, Copy, Debug)]
pub struct Snapshot<'a> {
  /// The node's `pact-v1-chain-<id>.sqlite`.
  pub database: &'a Path,
  pub chain: ChainId,
  pub height: u64,
  pub hash: BlockHash,
  /// How many blocks below it join the branch with it, from the source.
  pub history: u64,
  /// The node's block database ([`crate::headers_beside`]), which gives the
  /// rest of the headers SPV proofs may lead to.
  pub headers: Option<&'a Path>,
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
  /// Modules Pact 4 stored that Pact 5 cannot read, as chainweb-node cannot:
  /// they call natives Pact 5 dropped (`txlog`), and a transaction using
  /// one fails on both.
  pub unreadable: Vec<String>,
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
  /// `BlockHistory2` records another payload hash for the block than its
  /// header carries.
  OtherPayload {
    height: u64,
    recorded: PayloadHash,
  },
  /// `BlockHistory2` records another context for the block than its
  /// parent header gives.
  OtherContext {
    height: u64,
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
      Self::OtherPayload { height, recorded } => {
        write!(
          f,
          "the database records payload {recorded} for the block at height {height}"
        )
      },
      Self::OtherContext { height } => write!(
        f,
        "the database records another parent fork number or creation time for the block at height {height}"
      ),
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

impl<E> From<pactbox_db::DbError> for ImportError<E> {
  fn from(e: pactbox_db::DbError) -> Self {
    Self::Store(StoreError::Db(e))
  }
}

fn quoted(table: &str) -> String {
  format!("\"{}\"", table.replace('"', "\"\""))
}

fn io<E>(e: &std::io::Error) -> ImportError<E> {
  ImportError::Store(StoreError::Corrupt(e.to_string()))
}

struct Source {
  end: TxId,
  dropped: Vec<String>,
  tables: BTreeMap<String, Rows>,
  /// What `BlockHistory2` records of the block besides its hash: its
  /// payload hash and, from the later revision, its context.
  recorded: Option<(PayloadHash, Option<Vec<u8>>)>,
}

fn table_names(db: &Connection) -> rusqlite::Result<Vec<String>> {
  db.prepare(r"SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'")?
    .query_map([], |r| r.get(0))?
    .collect()
}

fn history<E>(db: &Connection, names: &[String]) -> Result<History, ImportError<E>> {
  let has = |t: &str| names.iter().any(|n| n.eq_ignore_ascii_case(t));
  if has("BlockHistory") {
    return Ok(History::Legacy);
  }
  if !(has("BlockHistory2") && has("ConsensusState")) {
    return Err(ImportError::NotChainweb(
      "no BlockHistory or BlockHistory2 table".to_owned(),
    ));
  }
  let context: i64 = db.query_row(
    "SELECT count(*) FROM pragma_table_info('BlockHistory2') WHERE name = 'ctxData'",
    [],
    |r| r.get(0),
  )?;
  Ok(History::Migrated { context: context > 0 })
}

fn digest<E>(bytes: &[u8], what: &str) -> Result<[u8; 32], ImportError<E>> {
  bytes
    .try_into()
    .map_err(|_| ImportError::NotChainweb(format!("a {what} that is not 32 bytes")))
}

/// The block a Revolution node's database calls final: the height its
/// consensus is settled to, which its Pact state may run ahead of. `None`
/// for a 3.2.1 database, and for one whose migration is unfinished.
///
/// # Errors
///
/// A database that cannot be read or is not a chainweb-node's, or a
/// malformed final block.
pub fn consensus_final(database: &Path) -> Result<Option<(u64, BlockHash)>, ImportError<std::convert::Infallible>> {
  let db = Connection::open_with_flags(
    database,
    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
  )?;
  let names = table_names(&db)?;
  if history(&db, &names)? == History::Legacy {
    return Ok(None);
  }
  let row: Option<(i64, Vec<u8>)> = db
    .query_row(
      "SELECT blockheight, hash FROM ConsensusState WHERE safety = 'final'",
      [],
      |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?;
  row
    .map(|(height, hash)| Ok((uint(height), BlockHash(digest(&hash, "block hash")?))))
    .transpose()
}

/// A `BlockHistory2` row: hash, ending transaction id, payload hash and,
/// from the later revision, context.
type HistoryRow = (Vec<u8>, i64, Vec<u8>, Option<Vec<u8>>);

fn read_source<E>(db: &Connection, s: &Snapshot<'_>) -> Result<Source, ImportError<E>> {
  let names = table_names(db)?;
  for t in CHECKPOINTER {
    if !names.iter().any(|n| n.eq_ignore_ascii_case(t)) {
      return Err(ImportError::NotChainweb(format!("no {t} table")));
    }
  }
  let (hash, end, recorded) = match history(db, &names)? {
    History::Legacy => {
      let block: Option<(Vec<u8>, i64)> = db
        .query_row(
          "SELECT hash, endingtxid FROM BlockHistory WHERE blockheight = ?",
          [int(s.height)],
          |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
      let (hash, end) = block.ok_or(ImportError::NotInHistory { height: s.height })?;
      (hash, end, None)
    },
    History::Migrated { context } => {
      let query = if context {
        "SELECT hash, endingtxid, payloadhash, ctxData FROM BlockHistory2 WHERE blockheight = ?"
      } else {
        "SELECT hash, endingtxid, payloadhash, NULL FROM BlockHistory2 WHERE blockheight = ?"
      };
      let block: Option<HistoryRow> = db
        .query_row(query, [int(s.height)], |r| {
          Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?;
      let (hash, end, payload, context) = block.ok_or(ImportError::NotInHistory { height: s.height })?;
      (
        hash,
        end,
        Some((PayloadHash(digest(&payload, "payload hash")?), context)),
      )
    },
  };
  if hash[..] != s.hash.0[..] {
    return Err(ImportError::OtherBlock {
      height: s.height,
      found: BlockHash(digest(&hash, "block hash")?),
    });
  }
  let dropped: Vec<String> = db
    .prepare("SELECT tablename FROM VersionedTableCreation WHERE createBlockheight > ? ORDER BY tablename")?
    .query_map([int(s.height)], |r| r.get(0))?
    .collect::<Result<_, _>>()?;
  // Grouping streams through the tables' (rowkey, txid) index;
  // `count(DISTINCT rowkey)` probes a temporary tree at random for every
  // row, hours on mainnet's chain 0.
  let mut tables = BTreeMap::new();
  for name in names {
    let skip = |n: &str| n.eq_ignore_ascii_case(&name);
    if CHECKPOINTER.iter().chain(&HISTORY).any(|t| skip(t)) || dropped.iter().any(|t| skip(t)) {
      continue;
    }
    let rows = db.query_row(
      &format!(
        "SELECT coalesce(sum(n), 0), count(*) FROM (SELECT count(*) AS n FROM {} WHERE txid < ? GROUP BY rowkey)",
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
    recorded,
  })
}

/// What `BlockHistory2` records of the block, against its header (the
/// last of `blocks`) and its parent's (the one before it, when fetched).
fn check_recorded<E>(
  recorded: Option<&(PayloadHash, Option<Vec<u8>>)>,
  blocks: &[SourcedBlock],
) -> Result<(), ImportError<E>> {
  let (Some((payload, context)), [.., block]) = (recorded, blocks) else {
    return Ok(());
  };
  let header = &block.0;
  if header.payload_hash() != *payload {
    return Err(ImportError::OtherPayload {
      height: header.height(),
      recorded: *payload,
    });
  }
  if let (Some(context), [.., parent, _]) = (context, blocks) {
    let mut expected = Vec::with_capacity(CONTEXT_LEN);
    expected.extend_from_slice(&parent.0.fork_number().to_le_bytes());
    expected.extend_from_slice(&parent.0.creation_time().to_le_bytes());
    if *context != expected {
      return Err(ImportError::OtherContext {
        height: header.height(),
      });
    }
  }
  Ok(())
}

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

fn stream_into_rocks<E>(
  sqlite: &Connection,
  dest: &ChainDb,
  tables: &BTreeMap<String, Rows>,
  end: TxId,
) -> Result<(), ImportError<E>> {
  let cutoff = int(end.0);
  let mut batch = WriteBatch::default();
  let mut batch_len = 0usize;
  for name in tables.keys() {
    dest.stage_import_table(&mut batch, name)?;
    // In file order: the index on txid would fetch each row at random.
    let mut stmt = sqlite.prepare(&format!(
      "SELECT rowkey, txid, rowdata FROM {} NOT INDEXED WHERE txid < ?",
      quoted(name)
    ))?;
    let mut rows = stmt.query([cutoff])?;
    while let Some(row) = rows.next()? {
      let rowkey: String = row.get(0)?;
      let txid = TxId(uint(row.get(1)?));
      let rowdata: Vec<u8> = row.get(2)?;
      dest.stage_import_row(&mut batch, name, &rowkey, txid, &rowdata)?;
      batch_len += 1;
      if batch_len >= 10_000 {
        dest.commit_import_batch(std::mem::take(&mut batch))?;
        batch_len = 0;
      }
    }
  }
  if !batch.is_empty() {
    dest.commit_import_batch(batch)?;
  }
  Ok(())
}

fn check_rows<E>(dest: &ChainDb, expected: &BTreeMap<String, Rows>) -> Result<(), ImportError<E>> {
  let actual = dest.table_stats()?;
  for (name, &found) in &actual {
    let wanted = expected.get(name).copied().unwrap_or_default();
    if found != wanted {
      return Err(ImportError::Rows {
        table: name.clone(),
        expected: wanted,
        found,
      });
    }
  }
  for (name, &wanted) in expected {
    if !actual.contains_key(name) {
      return Err(ImportError::Rows {
        table: name.clone(),
        expected: wanted,
        found: Rows::default(),
      });
    }
  }
  Ok(())
}

#[derive(Default)]
struct Modules {
  rehashed: usize,
  legacy: usize,
  unreadable: Vec<String>,
}

fn check_modules<E>(dest: &ChainDb) -> Result<Modules, ImportError<E>> {
  let mut found = Modules::default();
  for (name, bytes) in dest.latest_modules()? {
    if let Some((data, _)) = decode_module_data(&bytes, Locations::Line) {
      let computed = rehash(&data);
      if &computed == data.hash() {
        found.rehashed += 1;
      } else if is_migrated_pact4_cbor(dest, &name, &data)? {
        // Pact 4 modules re-encoded into Pact 5 CBOR on mainnet (such as
        // `coin` v6) carry an empty `tx_hash` and preserve their Pact 4
        // Blake2b-256 source hash so existing references remain valid.
        found.legacy += 1;
      } else {
        return Err(ImportError::ModuleHash {
          module: name,
          stored: data.hash().clone(),
          computed,
        });
      }
    } else if StoredModule::decode(&bytes, Locations::Line).is_some() {
      found.legacy += 1;
    } else if std::str::from_utf8(&bytes).is_ok_and(|text| Json::parse(text).is_some()) {
      found.unreadable.push(name);
    } else {
      return Err(ImportError::Undecodable(name));
    }
  }
  Ok(found)
}

fn is_migrated_pact4_cbor<E>(dest: &ChainDb, name: &str, data: &ModuleData) -> Result<bool, ImportError<E>> {
  let tx_hash_empty = match data {
    ModuleData::Module(m) => m.tx_hash.0.is_empty(),
    ModuleData::Interface(i) => i.tx_hash.0.is_empty(),
  };
  if !tx_hash_empty {
    return Ok(false);
  }
  let key = format!("{name}{{{}}}", data.hash());
  let Some(raw) = dest.latest_module_source(&key)? else {
    return Ok(false);
  };
  let Some(source) = decode_module_source(&raw) else {
    return Ok(false);
  };
  Ok(blake2b_256(source.as_bytes()).as_slice() == data.hash().0.0.as_ref())
}

impl Store {
  /// Starts `snapshot.chain` from a chainweb-node's SQLite Pact database at
  /// `snapshot`'s block: streams every kept table into the chain's `RocksDB`
  /// database, checks row/key counts and module hashes, and starts the
  /// chain's branch with `snapshot.history` headers below it from `source`.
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

    let sqlite = Connection::open_with_flags(
      snapshot.database,
      OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    sqlite.execute_batch("PRAGMA busy_timeout = 10000; BEGIN;")?;
    let from = read_source(&sqlite, snapshot)?;
    let lowest = snapshot.height.saturating_sub(snapshot.history).max(genesis + 1);
    let blocks = fetch(source, snapshot, lowest, page)?;
    check_recorded(from.recorded.as_ref(), &blocks)?;

    let staged = dir.join(format!("{}.import", chain_dir(chain)));
    if staged.exists() {
      std::fs::remove_dir_all(&staged).map_err(|e| io(&e))?;
    }
    let dest = ChainDb::open(&staged, self.db.budget())?;
    stream_into_rocks(&sqlite, &dest, &from.tables, from.end)?;
    let _ = sqlite.execute_batch("ROLLBACK;");
    drop(sqlite);

    check_rows(&dest, &from.tables)?;
    let modules = check_modules(&dest)?;
    drop(dest);

    let final_dir = dir.join(chain_dir(chain));
    if final_dir.exists() {
      std::fs::remove_dir_all(&final_dir).map_err(|e| io(&e))?;
    }
    std::fs::rename(&staged, &final_dir).map_err(|e| io(&e))?;

    let (first, history) = blocks.split_last().ok_or(ImportError::Unserved {
      height: snapshot.height,
    })?;
    let below = blocks.first().map_or(&first.0, |(h, _)| h);
    let mut headers = match snapshot.headers {
      Some(db) => crate::headers::ancestors(db, below, self.needed_from(&first.0))?,
      None => Vec::new(),
    };
    headers.extend(history.iter().map(|(h, _)| h.clone()));
    let _guard = self.db.lock_chain(chain)?;
    let mut batch = WriteBatch::default();
    for (_, payload) in &blocks {
      crate::stage_payload(&self.db, &mut batch, payload)?;
    }
    self.stage_start_branch(&mut batch, &headers, &first.0, BranchState::Pact(from.end))?;
    for (header, payload) in &blocks {
      crate::stage_transactions(&self.db, &mut batch, header, payload)?;
    }
    self.db.write_batch(batch)?;
    Ok(Imported {
      header: first.0.clone(),
      end_tx_id: from.end,
      history: headers.len() as u64,
      tables: from.tables,
      dropped: from.dropped,
      rehashed: modules.rehashed,
      legacy: modules.legacy,
      unreadable: modules.unreadable,
    })
  }
}

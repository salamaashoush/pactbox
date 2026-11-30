//! Starting a chain from a Haskell chainweb-node's SQLite Pact database at
//! a block after the `pact5` fork, rather than from its genesis.
//!
//! chainweb-node keeps each chain's Pact state in
//! `<database>/0/sqlite/pact-v1-chain-<id>.sqlite`: a table per domain and
//! per user table, each row kept under the transaction id that wrote it,
//! whether Pact 4 or Pact 5 wrote it. Next to them are its checkpointer's
//! tables: `BlockHistory`, `VersionedTableCreation`,
//! `VersionedTableMutation` and `TransactionIndex`.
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

use kda_chainweb_header::{BlockHash, BlockHeader};
use kda_chainweb_pact::executes;
use kda_chainweb_sync::{BlockSource, BlockStream, SourcedBlock, StreamError};
use kda_chainweb_version::ChainId;
use kda_pact_crypto::blake2b_256;
use kda_pact_db::codec::decode_module_source;
use kda_pact_db::{StoredModule, TxId};
use kda_pact_ir::Locations;
use kda_pact_ir::cbor::decode_module_data;
use kda_pact_ir::env::ModuleData;
use kda_pact_ir::hash::rehash;
use kda_pact_value::ModuleHash;
use rocksdb::WriteBatch;
use rusqlite::{Connection, OpenFlags, OptionalExtension};

use crate::pact::ChainDb;
use crate::{Store, StoreError, chain_dir, int, uint};

/// The checkpointer's own tables, which hold no Pact state.
const CHECKPOINTER: [&str; 4] = [
  "BlockHistory",
  "VersionedTableCreation",
  "VersionedTableMutation",
  "TransactionIndex",
];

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
    let mut stmt = sqlite.prepare(&format!(
      "SELECT rowkey, txid, rowdata FROM {} WHERE txid < ?",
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

fn check_modules<E>(dest: &ChainDb) -> Result<(usize, usize), ImportError<E>> {
  let (mut rehashed, mut legacy) = (0, 0);
  for (name, bytes) in dest.latest_modules()? {
    if let Some((data, _)) = decode_module_data(&bytes, Locations::Line) {
      let computed = rehash(&data);
      if &computed == data.hash() {
        rehashed += 1;
      } else if is_migrated_pact4_cbor(dest, &name, &data)? {
        // Pact 4 modules re-encoded into Pact 5 CBOR on mainnet (such as
        // `coin` v6) carry an empty `tx_hash` and preserve their Pact 4
        // Blake2b-256 source hash so existing references remain valid.
        legacy += 1;
      } else {
        return Err(ImportError::ModuleHash {
          module: name,
          stored: data.hash().clone(),
          computed,
        });
      }
    } else if StoredModule::decode(&bytes, Locations::Line).is_some() {
      legacy += 1;
    } else {
      return Err(ImportError::Undecodable(name));
    }
  }
  Ok((rehashed, legacy))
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

    let staged = dir.join(format!("{}.import", chain_dir(chain)));
    if staged.exists() {
      std::fs::remove_dir_all(&staged).map_err(|e| io(&e))?;
    }
    let dest = ChainDb::open(&staged, self.db.budget())?;
    stream_into_rocks(&sqlite, &dest, &from.tables, from.end)?;
    let _ = sqlite.execute_batch("ROLLBACK;");
    drop(sqlite);

    check_rows(&dest, &from.tables)?;
    let (rehashed, legacy) = check_modules(&dest)?;
    drop(dest);

    let final_dir = dir.join(chain_dir(chain));
    if final_dir.exists() {
      std::fs::remove_dir_all(&final_dir).map_err(|e| io(&e))?;
    }
    std::fs::rename(&staged, &final_dir).map_err(|e| io(&e))?;

    let (first, history) = blocks.split_last().ok_or(ImportError::Unserved {
      height: snapshot.height,
    })?;
    let headers: Vec<BlockHeader> = history.iter().map(|(h, _)| h.clone()).collect();
    let _guard = self.db.lock_chain(chain)?;
    let mut batch = WriteBatch::default();
    for (_, payload) in &blocks {
      crate::stage_payload(&self.db, &mut batch, payload)?;
    }
    self.stage_start_branch(&mut batch, &headers, &first.0, from.end)?;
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
      rehashed,
      legacy,
    })
  }
}

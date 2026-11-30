//! Pact's SQLite backend, with the reference's schema, encodings and
//! semantics (`Pact.Core.Persistence.SQLite`), so it reads databases the
//! reference wrote and writes databases the reference reads.
//!
//! Every table keeps a row per key and transaction id; a read takes the
//! row with the highest id. A system table is
//! `(rowkey TEXT, txid UNSIGNED BIGINT NOT NULL, rowdata BLOB NOT NULL)`
//! with an index on `txid`, a user table `ns.module_table` is
//! `(txid UNSIGNED BIG INT, rowkey TEXT, rowdata BLOB)`; both are unique on
//! `(txid, rowkey)`. A user table we create also has an index on
//! `(rowkey, txid)`, which the reference's lacks: without it a read by key
//! walks the table from its newest row back. The reference reads such a
//! database unchanged.
//!
//! A user table we create is also recorded, with the id of the
//! transaction that created it, in `UserTableCreation`, a table the
//! reference neither reads nor needs. A scope opened as of an earlier
//! transaction ([`PactDb::begin_scope_at`]) drops the tables created since
//! and deletes the rows written since inside a savepoint that discarding
//! the scope rolls back, so every read in it is the usual one.

mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use kda_pact_crypto::encode_base64url;
use kda_pact_db::codec::{
  decode_defpact, decode_module_source, decode_namespace, encode_defpact, encode_module_source, encode_namespace,
  encode_user_table,
};
use kda_pact_db::{
  DbError, DefPactState, ExecutionMode, LegacyNatives, Namespace, PactDb, RowData, StoredModule, TxId, TxLog,
  WriteType, future_tx_id, render_table_name,
};
use kda_pact_ir::Locations;
use kda_pact_value::cbor::decode::{decode_row, decode_stored_keyset};
use kda_pact_value::cbor::{encode_row, encode_stored_keyset};
use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OptionalExtension, params};

pub use snapshot::{SnapshotPool, SqliteSnapshot};

pub(crate) const KEYSETS: &str = "SYS:KeySets";
pub(crate) const MODULES: &str = "SYS:Modules";
pub(crate) const DEFPACTS: &str = "SYS:Pacts";
pub(crate) const NAMESPACES: &str = "SYS:Namespaces";
pub(crate) const MODULE_SOURCES: &str = "SYS:ModuleSources";
pub(crate) const USER_TABLES: &str = "SYS:usertables";
pub(crate) const TABLE_CREATION: &str = "UserTableCreation";

/// Connection settings applied at open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pragmas {
  /// `withSqlitePactDb`'s: no sync, an in-memory journal, an exclusive
  /// lock, in-memory temporary storage, and 1 KiB pages for a new file.
  Fast,
  /// Write-ahead logging for a running Chainweb node: one chain writer
  /// with concurrent read-only snapshots (`/local`, `VACUUM INTO` backups)
  /// and crash-safe commits (`synchronous = NORMAL`).
  Wal,
  /// SQLite's defaults, as the reference's server opens its database:
  /// the server reads and writes its request history through a second
  /// connection, which an exclusive lock would shut out.
  Unchanged,
}

const FAST_PRAGMAS: [&str; 5] = [
  "synchronous = OFF",
  "journal_mode = MEMORY",
  "locking_mode = EXCLUSIVE",
  "temp_store = MEMORY",
  "page_size = 1024",
];

const WAL_PRAGMAS: [&str; 5] = [
  "journal_mode = WAL",
  "synchronous = NORMAL",
  "temp_store = MEMORY",
  "busy_timeout = 10000",
  "page_size = 1024",
];

/// A Pact database in one SQLite file.
///
/// The transaction id starts at 0 on every open, even over a database that
/// already holds later ids, as the reference's does; a row written after
/// reopening is then shadowed by any row of that key with a higher id.
#[derive(Debug)]
pub struct SqliteDb {
  conn: Connection,
  pragmas: Pragmas,
  locations: Locations,
  natives: LegacyNatives,
  tx_id: TxId,
  mode: Option<ExecutionMode>,
  /// The id an open scope began at: transactions in it are savepoints
  /// within the scope's own.
  scope: Option<TxId>,
  /// The id the open scope's first commit took.
  scope_start: TxId,
  logs: Vec<TxLog>,
  modules: ModuleCache,
}

/// Modules as last committed, decoded once instead of in every
/// transaction that reads them, each with the size of its stored row.
///
/// An entry is dropped when its module is written, and a module written
/// in the open transaction is read from SQLite until that transaction
/// ends, so a rolled-back upgrade is never cached. A write does not fill
/// the cache either: after a reopen the transaction id restarts, and a row
/// written now can be shadowed by an older one with a higher id.
#[derive(Debug, Default)]
struct ModuleCache {
  committed: BTreeMap<ModuleName, (Arc<StoredModule>, u64)>,
  written: BTreeSet<ModuleName>,
  /// `PRAGMA data_version` when the cache was last known current: it
  /// changes when another connection commits.
  data_version: Option<i64>,
}

pub(crate) fn backend(e: &rusqlite::Error) -> DbError {
  DbError::Backend(e.to_string().into())
}

/// Drops superseded historical rows with `txid < at` from every Pact table on
/// `conn`, keeping only the latest row per key before `at`. With `vacuum`
/// true, compacts the file with `VACUUM`; otherwise checkpoints WAL in place
/// so concurrent readers stay undisturbed. Returns the rows dropped.
///
/// # Errors
///
/// SQLite failing.
pub fn compact_connection(conn: &Connection, at: TxId, vacuum: bool) -> Result<u64, DbError> {
  let tables: Vec<String> = {
    let mut stmt = conn
      .prepare(
        r"SELECT name FROM sqlite_master m WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'
          AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name = 'rowkey')",
      )
      .map_err(|e| backend(&e))?;
    stmt
      .query_map([], |r| r.get(0))
      .map_err(|e| backend(&e))?
      .collect::<Result<_, _>>()
      .map_err(|e| backend(&e))?
  };
  let cutoff = at.0.cast_signed();
  let mut dropped = 0u64;
  for t in tables {
    conn.execute_batch("BEGIN").map_err(|e| backend(&e))?;
    let res = conn.execute(
      &format!(
        "DELETE FROM \"{t}\" WHERE txid < ?1 AND rowid NOT IN \
         (SELECT r FROM (SELECT rowid AS r, max(txid) FROM \"{t}\" WHERE txid < ?1 GROUP BY rowkey))"
      ),
      [cutoff],
    );
    match res {
      Ok(n) => {
        conn.execute_batch("COMMIT").map_err(|e| backend(&e))?;
        dropped += n as u64;
      },
      Err(e) => {
        let _ = conn.execute_batch("ROLLBACK");
        return Err(backend(&e));
      },
    }
  }
  if vacuum {
    conn.execute_batch("VACUUM").map_err(|e| backend(&e))?;
  } else {
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)");
  }
  Ok(dropped)
}

impl SqliteDb {
  /// Opens or creates the database at `path` and creates the system tables
  /// it lacks. Modules are stored with `locations`: [`Locations::Line`] as
  /// the chain and the reference's server store them,
  /// [`Locations::Span`] as its REPL does.
  ///
  /// # Errors
  ///
  /// SQLite failing to open the file or create the tables.
  pub fn open(path: impl AsRef<Path>, pragmas: Pragmas, locations: Locations) -> Result<Self, DbError> {
    Self::init(Connection::open(path).map_err(|e| backend(&e))?, pragmas, locations)
  }

  /// A database held in memory, with [`Pragmas::Fast`].
  ///
  /// # Errors
  ///
  /// SQLite failing to create the tables.
  pub fn open_in_memory(locations: Locations) -> Result<Self, DbError> {
    Self::init(
      Connection::open_in_memory().map_err(|e| backend(&e))?,
      Pragmas::Fast,
      locations,
    )
  }

  /// The database as it stood before transaction `at`, for good: what `at`
  /// and later transactions wrote and the tables they created are
  /// deleted, and the next commit takes `at`. A node reopening a chain
  /// resumes so from the ending transaction id it recorded for its head,
  /// which also undoes a block it was interrupted in.
  ///
  /// # Errors
  ///
  /// A transaction or scope open, or SQLite failing.
  pub fn reset_to(&mut self, at: TxId) -> Result<(), DbError> {
    if self.mode.is_some() || self.scope.is_some() {
      return Err(DbError::Backend("a reset runs outside any transaction or scope".into()));
    }
    self.exec("BEGIN TRANSACTION")?;
    if let Err(e) = self.rewind(at) {
      self.exec("ROLLBACK TRANSACTION")?;
      return Err(e);
    }
    self.exec("COMMIT TRANSACTION")?;
    self.tx_id = at;
    self.modules.committed.clear();
    Ok(())
  }

  /// Compacts superseded rows written before `at` on this open connection
  /// without closing the database, keeping the latest row per key before `at`.
  ///
  /// # Errors
  ///
  /// A transaction or scope open, or SQLite failing.
  pub fn compact_before(&mut self, at: TxId) -> Result<u64, DbError> {
    if self.mode.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "compaction runs outside any transaction or scope".into(),
      ));
    }
    compact_connection(&self.conn, at, false)
  }

  fn init(conn: Connection, pragmas: Pragmas, locations: Locations) -> Result<Self, DbError> {
    // Each read binds its key to `rowkey = ?`, and without the query
    // planner stability guarantee SQLite re-prepares a statement whenever
    // such a parameter is rebound. Every query here orders what it
    // returns, so the plan cannot change a result.
    conn
      .set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)
      .map_err(|e| backend(&e))?;
    let list: &[&str] = match pragmas {
      Pragmas::Fast => &FAST_PRAGMAS,
      Pragmas::Wal => &WAL_PRAGMAS,
      Pragmas::Unchanged => &[],
    };
    for p in list {
      let mut stmt = conn.prepare(&format!("PRAGMA {p}")).map_err(|e| backend(&e))?;
      let mut rows = stmt.query([]).map_err(|e| backend(&e))?;
      while rows.next().map_err(|e| backend(&e))?.is_some() {}
    }
    for t in [KEYSETS, MODULES, DEFPACTS, NAMESPACES, MODULE_SOURCES] {
      conn
        .execute_batch(&format!(
          "CREATE TABLE IF NOT EXISTS \"{t}\"  (rowkey TEXT,    txid UNSIGNED BIGINT NOT NULL,   rowdata BLOB NOT NULL,   UNIQUE (txid, rowkey));\
           CREATE INDEX IF NOT EXISTS \"{t}_ix\" ON \"{t}\" (txid DESC);"
        ))
        .map_err(|e| backend(&e))?;
    }
    conn
      .execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS \"{TABLE_CREATION}\" (tablename TEXT PRIMARY KEY, txid UNSIGNED BIGINT NOT NULL)"
      ))
      .map_err(|e| backend(&e))?;
    Ok(Self {
      conn,
      pragmas,
      locations,
      natives: LegacyNatives::All,
      tx_id: TxId(0),
      mode: None,
      scope: None,
      scope_start: TxId(0),
      logs: Vec::new(),
      modules: ModuleCache::default(),
    })
  }

  /// Empties the module cache if another connection has committed since
  /// it was filled. With [`Pragmas::Fast`]'s exclusive lock or
  /// [`Pragmas::Wal`]'s single-writer discipline, no other connection
  /// writes to the file while this database is open.
  fn check_module_cache(&mut self) -> Result<(), DbError> {
    if matches!(self.pragmas, Pragmas::Fast | Pragmas::Wal) {
      return Ok(());
    }
    let version = self
      .conn
      .prepare_cached("PRAGMA data_version")
      .and_then(|mut stmt| stmt.query_row([], |r| r.get::<_, i64>(0)))
      .map_err(|e| backend(&e))?;
    if self.modules.data_version != Some(version) {
      self.modules.committed.clear();
      self.modules.data_version = Some(version);
    }
    Ok(())
  }

  fn exec(&self, sql: &str) -> Result<(), DbError> {
    self
      .conn
      .prepare_cached(sql)
      .and_then(|mut stmt| stmt.execute([]))
      .map(|_| ())
      .map_err(|e| backend(&e))
  }

  fn read(&self, table: &str, key: &str) -> Result<Option<Vec<u8>>, DbError> {
    let mut stmt = self
      .conn
      .prepare_cached(&format!(
        "SELECT rowdata FROM \"{table}\" WHERE rowkey = ? ORDER BY txid DESC LIMIT 1"
      ))
      .map_err(|e| backend(&e))?;
    stmt
      .query_row([key], |r| r.get::<_, Vec<u8>>(0))
      .optional()
      .map_err(|e| backend(&e))
  }

  fn read_decoded<T>(
    &self,
    table: &str,
    key: &str,
    decode: impl FnOnce(&[u8]) -> Option<T>,
  ) -> Result<Option<T>, DbError> {
    match self.read(table, key)? {
      None => Ok(None),
      Some(bytes) => decode(&bytes)
        .map(Some)
        .ok_or_else(|| DbError::RowReadDecodeFailure(key.into())),
    }
  }

  /// A new user row is inserted; anything else replaces the row of the
  /// same key and transaction id, if there is one.
  fn put(&mut self, table: &str, replace: bool, key: Text, bytes: Vec<u8>) -> Result<(), DbError> {
    let verb = if replace { "INSERT OR REPLACE" } else { "INSERT" };
    let mut stmt = self
      .conn
      .prepare_cached(&format!(
        "{verb} INTO \"{table}\" (txid, rowkey, rowdata) VALUES (?,?,?)"
      ))
      .map_err(|e| backend(&e))?;
    stmt
      .execute(params![self.tx_id.0.cast_signed(), &*key, &bytes])
      .map_err(|_| DbError::WriteError)?;
    self.logs.push(TxLog {
      domain: table.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  /// Drops the user tables created from transaction `at` on and deletes
  /// every row written from `at` on.
  fn rewind(&self, at: TxId) -> Result<(), DbError> {
    let at = at.0.cast_signed();
    let names = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Result<Vec<String>, DbError> {
      let mut stmt = self.conn.prepare(sql).map_err(|e| backend(&e))?;
      stmt
        .query_map(args, |r| r.get::<_, String>(0))
        .map_err(|e| backend(&e))?
        .map(|n| n.map_err(|e| backend(&e)))
        .collect()
    };
    let created = names(
      &format!("SELECT tablename FROM \"{TABLE_CREATION}\" WHERE txid >= ?"),
      &[&at],
    )?;
    for t in created {
      self
        .conn
        .execute(&format!("DROP TABLE IF EXISTS \"{t}\""), [])
        .map_err(|e| backend(&e))?;
    }
    let tables = names(
      r"SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite\_%' ESCAPE '\'",
      &[],
    )?;
    for t in tables {
      self
        .conn
        .execute(&format!("DELETE FROM \"{t}\" WHERE txid >= ?"), [at])
        .map_err(|e| backend(&e))?;
    }
    Ok(())
  }

  /// Distinct keys, ascending by code point.
  fn keys_of(&self, table: &str) -> Result<Vec<Text>, DbError> {
    let mut stmt = self
      .conn
      .prepare_cached(&format!("SELECT DISTINCT rowkey FROM \"{table}\" ORDER BY rowkey DESC"))
      .map_err(|e| backend(&e))?;
    let mut keys = stmt
      .query_map([], |r| r.get::<_, String>(0))
      .map_err(|e| backend(&e))?
      .map(|k| k.map(Text::from).map_err(|e| backend(&e)))
      .collect::<Result<Vec<_>, _>>()?;
    keys.reverse();
    Ok(keys)
  }
}

pub(crate) fn module_source_key(name: &ModuleName, hash: &ModuleHash) -> String {
  format!("{name}{{{}}}", encode_base64url(&hash.0.0))
}

impl SqliteDb {
  /// Ends the open transaction keeping nothing.
  fn end_rolled_back(&self) -> Result<(), DbError> {
    if self.scope.is_some() {
      self.exec("ROLLBACK TO tx")?;
      self.exec("RELEASE tx")
    } else {
      self.exec("ROLLBACK TRANSACTION")
    }
  }
}

impl PactDb for SqliteDb {
  /// A nested begin fails in SQLite. Only a transactional begin returns
  /// the id.
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    self.exec(if self.scope.is_some() {
      "SAVEPOINT tx"
    } else {
      "BEGIN TRANSACTION"
    })?;
    self.logs.clear();
    self.modules.written.clear();
    self.mode = Some(mode);
    Ok(match mode {
      ExecutionMode::Transactional => Some(self.tx_id),
      ExecutionMode::Local => None,
    })
  }

  /// Without an open transaction there is nothing to end, and the logs of
  /// the writes made since are returned.
  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    match self.mode {
      Some(ExecutionMode::Transactional) => {
        self.tx_id = TxId(self.tx_id.0 + 1);
        self.exec(if self.scope.is_some() {
          "RELEASE tx"
        } else {
          "COMMIT TRANSACTION"
        })?;
      },
      Some(ExecutionMode::Local) => self.end_rolled_back()?,
      None => {},
    }
    self.mode = None;
    self.modules.written.clear();
    Ok(std::mem::take(&mut self.logs))
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.mode = None;
    self.modules.written.clear();
    self.end_rolled_back()?;
    self.logs.clear();
    Ok(())
  }

  fn tx_id(&self) -> TxId {
    self.tx_id
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    if self.mode.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "a scope opens outside any transaction or scope".into(),
      ));
    }
    self.exec("SAVEPOINT scope")?;
    self.scope = Some(self.tx_id);
    self.scope_start = self.tx_id;
    Ok(())
  }

  /// The module cache holds modules as of the latest transaction, so it
  /// is emptied here as well as when the scope is discarded.
  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    self.begin_scope()?;
    if let Err(e) = self.rewind(at) {
      self.discard_scope()?;
      return Err(e);
    }
    self.tx_id = at;
    self.scope_start = at;
    self.modules.committed.clear();
    Ok(())
  }

  /// Modules committed inside the scope may have been cached, so the
  /// cache is emptied with it.
  fn discard_scope(&mut self) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    let Some(tx_id) = self.scope.take() else {
      return Err(DbError::NotInTx("discard"));
    };
    self.exec("ROLLBACK TO scope")?;
    self.exec("RELEASE scope")?;
    self.tx_id = tx_id;
    self.modules.committed.clear();
    self.logs.clear();
    Ok(())
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    if self.scope.take().is_none() {
      return Err(DbError::NotInTx("commit"));
    }
    self.exec("RELEASE scope")?;
    self.modules.committed.clear();
    self.logs.clear();
    Ok(())
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope rewinds outside any transaction".into()));
    }
    if self.scope.is_none() {
      return Err(DbError::NotInTx("rewind"));
    }
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if at < self.scope_start {
      return Err(DbError::Backend("a scope rewinds only what it committed".into()));
    }
    self.rewind(at)?;
    self.tx_id = at;
    self.modules.committed.clear();
    self.logs.clear();
    Ok(())
  }

  fn compact_before(&mut self, at: TxId) -> Result<u64, DbError> {
    SqliteDb::compact_before(self, at)
  }

  /// Creating a table that exists succeeds and logs again: there is no
  /// `TableAlreadyExists` here.
  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    let name = render_table_name(table);
    self.exec(&format!(
      "CREATE TABLE IF NOT EXISTS \"{name}\"  (txid UNSIGNED BIG INT,   rowkey TEXT,   rowdata BLOB,   UNIQUE (txid, rowkey))"
    ))?;
    self.exec(&format!(
      "CREATE INDEX IF NOT EXISTS \"{name}_rowkey\" ON \"{name}\" (rowkey, txid)"
    ))?;
    self
      .conn
      .prepare_cached(&format!(
        "INSERT OR IGNORE INTO \"{TABLE_CREATION}\" (tablename, txid) VALUES (?,?)"
      ))
      .and_then(|mut stmt| stmt.execute(params![&*name, self.tx_id.0.cast_signed()]))
      .map_err(|e| backend(&e))?;
    self.logs.push(TxLog {
      domain: USER_TABLES.into(),
      key: table.name.clone(),
      value: encode_user_table(&table.module),
    });
    Ok(())
  }

  /// A table never created is SQLite's error, not `NoSuchTable`.
  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    Ok(
      self
        .read_decoded(&render_table_name(table), key, decode_row)?
        .map(Arc::new),
    )
  }

  /// A write over an existing row stores the new fields merged over the
  /// old ones, for `write` as for `update`.
  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let name = render_table_name(table);
    let old = self.read_decoded(&name, key, decode_row)?;
    let stored = match (wt, old) {
      (WriteType::Insert, Some(_)) => return Err(DbError::RowFound(table.clone(), key.into())),
      (WriteType::Update, None) => return Err(DbError::NoRowFound(table.clone(), key.into())),
      (_, None) => None,
      (_, Some(old)) => Some(Arc::new(Object::from_fields(
        old.iter().chain(row.iter()).map(|(k, v)| (k.clone(), v.clone())),
      ))),
    };
    let replace = stored.is_some();
    let stored = stored.unwrap_or(row);
    self.put(&name, replace, key.into(), encode_row(&stored))
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.keys_of(&render_table_name(table))
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.read_decoded(KEYSETS, &name.to_string(), decode_stored_keyset)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.put(KEYSETS, true, name.to_string().into(), encode_stored_keyset(&keyset))
  }

  /// The size is that of the stored row, which prices the load.
  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    let cacheable = !self.modules.written.contains(name);
    if cacheable {
      self.check_module_cache()?;
      if let Some((module, size)) = self.modules.committed.get(name) {
        return Ok(Some((module.clone(), *size)));
      }
    }
    let key = name.to_string();
    let Some(bytes) = self.read(MODULES, &key)? else {
      return Ok(None);
    };
    let module = StoredModule::decode_with(&bytes, self.locations, self.natives)
      .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
    let read = (Arc::new(module), bytes.len() as u64);
    if cacheable {
      self.modules.committed.insert(name.clone(), read.clone());
    }
    Ok(Some(read))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.modules.committed.remove(name);
    self.modules.written.insert(name.clone());
    self.put(MODULES, true, name.to_string().into(), data.encode(self.locations))
  }

  /// A key that is not a module name fails as the reference's `fail`.
  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self
      .keys_of(MODULES)?
      .iter()
      .map(|k| ModuleName::parse(k).ok_or_else(|| DbError::Backend("unexpected decoding".into())))
      .collect()
  }

  /// The reference looks the source up in `SYS:Modules`, where no key has
  /// this form, so a source is never found and `describe-module` reports
  /// the stored module's code, which is empty.
  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.read_decoded(MODULES, &module_source_key(name, hash), decode_module_source)
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.put(
      MODULE_SOURCES,
      true,
      module_source_key(name, hash).into(),
      encode_module_source(&code),
    )
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.read_decoded(NAMESPACES, &name.0, decode_namespace)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.put(NAMESPACES, true, namespace.name.0.clone(), encode_namespace(&namespace))
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.read_decoded(DEFPACTS, &id.0, decode_defpact)
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.put(DEFPACTS, true, id.0.clone(), encode_defpact(&state))
  }

  /// Empties the module cache when the setting changes, so a module
  /// decoded under one setting is never served under the other.
  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend(
        "the legacy natives are set outside any transaction".into(),
      ));
    }
    if natives != self.natives {
      self.modules.committed.clear();
      self.natives = natives;
    }
    Ok(())
  }
}

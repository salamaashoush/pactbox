//! Pact's SQLite backend, with the reference's schema, encodings and
//! semantics (`Pact.Core.Persistence.SQLite`), so it reads databases the
//! reference wrote and writes databases the reference reads.
//!
//! Every table keeps a row per key and transaction id; a read takes the
//! row with the highest id. A system table is
//! `(rowkey TEXT, txid UNSIGNED BIGINT NOT NULL, rowdata BLOB NOT NULL)`
//! with an index on `txid`, a user table `ns.module_table` is
//! `(txid UNSIGNED BIG INT, rowkey TEXT, rowdata BLOB)`; both are unique on
//! `(txid, rowkey)`.

pub mod codec;

use std::path::Path;
use std::sync::Arc;

use kda_pact_crypto::encode_base64url;
use kda_pact_db::{
  DbError, DefPactState, ExecutionMode, Namespace, PactDb, RowData, StoredModule, TxId, TxLog, TxLogValue, WriteType,
  render_table_name,
};
use kda_pact_ir::Locations;
use kda_pact_value::cbor::decode::{decode_row, decode_stored_keyset};
use kda_pact_value::cbor::{encode_row, encode_stored_keyset};
use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};
use rusqlite::{Connection, OptionalExtension, params};

use crate::codec::{
  decode_defpact, decode_module_source, decode_namespace, encode_defpact, encode_module_source, encode_namespace,
};

const KEYSETS: &str = "SYS:KeySets";
const MODULES: &str = "SYS:Modules";
const DEFPACTS: &str = "SYS:Pacts";
const NAMESPACES: &str = "SYS:Namespaces";
const MODULE_SOURCES: &str = "SYS:ModuleSources";
const USER_TABLES: &str = "SYS:usertables";

/// Connection settings applied at open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pragmas {
  /// `withSqlitePactDb`'s: no sync, an in-memory journal, an exclusive
  /// lock, in-memory temporary storage, and 1 KiB pages for a new file.
  Fast,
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

/// A Pact database in one SQLite file.
///
/// The transaction id starts at 0 on every open, even over a database that
/// already holds later ids, as the reference's does; a row written after
/// reopening is then shadowed by any row of that key with a higher id.
#[derive(Debug)]
pub struct SqliteDb {
  conn: Connection,
  locations: Locations,
  tx_id: TxId,
  mode: Option<ExecutionMode>,
  logs: Vec<TxLog>,
}

fn backend(e: &rusqlite::Error) -> DbError {
  DbError::Backend(e.to_string().into())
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

  fn init(conn: Connection, pragmas: Pragmas, locations: Locations) -> Result<Self, DbError> {
    if pragmas == Pragmas::Fast {
      for p in FAST_PRAGMAS {
        let mut stmt = conn.prepare(&format!("PRAGMA {p}")).map_err(|e| backend(&e))?;
        let mut rows = stmt.query([]).map_err(|e| backend(&e))?;
        while rows.next().map_err(|e| backend(&e))?.is_some() {}
      }
    }
    for t in [KEYSETS, MODULES, DEFPACTS, NAMESPACES, MODULE_SOURCES] {
      conn
        .execute_batch(&format!(
          "CREATE TABLE IF NOT EXISTS \"{t}\"  (rowkey TEXT,    txid UNSIGNED BIGINT NOT NULL,   rowdata BLOB NOT NULL,   UNIQUE (txid, rowkey));\
           CREATE INDEX IF NOT EXISTS \"{t}_ix\" ON \"{t}\" (txid DESC);"
        ))
        .map_err(|e| backend(&e))?;
    }
    Ok(Self {
      conn,
      locations,
      tx_id: TxId(0),
      mode: None,
      logs: Vec::new(),
    })
  }

  fn exec(&self, sql: &str) -> Result<(), DbError> {
    self.conn.execute_batch(sql).map_err(|e| backend(&e))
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
  fn put(&mut self, table: &str, replace: bool, key: Text, bytes: &[u8], value: TxLogValue) -> Result<(), DbError> {
    let verb = if replace { "INSERT OR REPLACE" } else { "INSERT" };
    let mut stmt = self
      .conn
      .prepare_cached(&format!(
        "{verb} INTO \"{table}\" (txid, rowkey, rowdata) VALUES (?,?,?)"
      ))
      .map_err(|e| backend(&e))?;
    stmt
      .execute(params![self.tx_id.0.cast_signed(), &*key, bytes])
      .map_err(|_| DbError::WriteError)?;
    self.logs.push(TxLog {
      domain: table.into(),
      key,
      value,
    });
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

fn module_source_key(name: &ModuleName, hash: &ModuleHash) -> String {
  format!("{name}{{{}}}", encode_base64url(&hash.0.0))
}

impl PactDb for SqliteDb {
  /// A nested begin fails in SQLite. Only a transactional begin returns
  /// the id.
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    self.exec("BEGIN TRANSACTION")?;
    self.logs.clear();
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
        self.exec("COMMIT TRANSACTION")?;
      },
      Some(ExecutionMode::Local) => self.exec("ROLLBACK TRANSACTION")?,
      None => {},
    }
    self.mode = None;
    Ok(std::mem::take(&mut self.logs))
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.mode = None;
    self.exec("ROLLBACK TRANSACTION")?;
    self.logs.clear();
    Ok(())
  }

  fn tx_id(&self) -> TxId {
    self.tx_id
  }

  /// Creating a table that exists succeeds and logs again: there is no
  /// `TableAlreadyExists` here.
  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    let name = render_table_name(table);
    self.exec(&format!(
      "CREATE TABLE IF NOT EXISTS \"{name}\"  (txid UNSIGNED BIG INT,   rowkey TEXT,   rowdata BLOB,   UNIQUE (txid, rowkey))"
    ))?;
    self.logs.push(TxLog {
      domain: USER_TABLES.into(),
      key: table.name.clone(),
      value: TxLogValue::UserTable(table.module.clone()),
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
    self.put(
      &name,
      replace,
      key.into(),
      &encode_row(&stored),
      TxLogValue::Row(stored),
    )
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.keys_of(&render_table_name(table))
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.read_decoded(KEYSETS, &name.to_string(), decode_stored_keyset)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    let bytes = encode_stored_keyset(&keyset);
    self.put(
      KEYSETS,
      true,
      name.to_string().into(),
      &bytes,
      TxLogValue::KeySet(keyset),
    )
  }

  /// The size is that of the stored row, which prices the load.
  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    let key = name.to_string();
    let Some(bytes) = self.read(MODULES, &key)? else {
      return Ok(None);
    };
    let module =
      StoredModule::decode(&bytes, self.locations).ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
    Ok(Some((Arc::new(module), bytes.len() as u64)))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    let bytes = data.encode(self.locations).map_err(|_| DbError::WriteError)?;
    self.put(MODULES, true, name.to_string().into(), &bytes, TxLogValue::Module(data))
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
    let bytes = encode_module_source(&code);
    self.put(
      MODULE_SOURCES,
      true,
      module_source_key(name, hash).into(),
      &bytes,
      TxLogValue::ModuleSource(code),
    )
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.read_decoded(NAMESPACES, &name.0, decode_namespace)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    let bytes = encode_namespace(&namespace);
    self.put(
      NAMESPACES,
      true,
      namespace.name.0.clone(),
      &bytes,
      TxLogValue::Namespace(namespace),
    )
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.read_decoded(DEFPACTS, &id.0, decode_defpact)
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    let bytes = encode_defpact(&state);
    self.put(DEFPACTS, true, id.0.clone(), &bytes, TxLogValue::DefPact(state))
  }
}

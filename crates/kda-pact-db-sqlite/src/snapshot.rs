//! A read-only WAL snapshot of a [`crate::SqliteDb`] with an in-memory write
//! overlay, so many `/local` evaluations run concurrently across threads at
//! any historical transaction id without taking SQLite's write lock or
//! blocking the chain's writer.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use kda_pact_db::codec::{
  decode_defpact, decode_module_source, decode_namespace, encode_defpact, encode_module_source, encode_namespace,
  encode_user_table,
};
use kda_pact_db::{
  DbError, DefPactState, ExecutionMode, LegacyNatives, Namespace, PactDb, RowData, StoredModule, TxId, TxLog,
  WriteType, render_table_name,
};
use kda_pact_ir::Locations;
use kda_pact_value::cbor::decode::{decode_row, decode_stored_keyset};
use kda_pact_value::cbor::{encode_row, encode_stored_keyset};
use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::{
  DEFPACTS, KEYSETS, MODULE_SOURCES, MODULES, NAMESPACES, TABLE_CREATION, USER_TABLES, backend, module_source_key,
};

/// Read-only connection settings for concurrent WAL readers.
const SNAPSHOT_PRAGMAS: [&str; 2] = ["busy_timeout = 10000", "query_only = ON"];

/// An uncommitted or scope-local write in memory, undone on transaction
/// rollback or scope discard.
#[derive(Debug, Clone)]
enum OverlayUndo {
  Table(Text, bool),
  Row(Text, Text, Option<Vec<u8>>),
  KeySet(Text, Option<Vec<u8>>),
  Module(Text, Option<Vec<u8>>),
  Namespace(Text, Option<Vec<u8>>),
  DefPact(Text, Option<Vec<u8>>),
}

#[derive(Debug, Default)]
struct Overlay {
  /// User tables created inside the open scope.
  created_tables: BTreeSet<Text>,
  /// Per-table row bytes written inside the open scope.
  rows: BTreeMap<Text, BTreeMap<Text, Vec<u8>>>,
  keysets: BTreeMap<Text, Vec<u8>>,
  modules: BTreeMap<Text, Vec<u8>>,
  namespaces: BTreeMap<Text, Vec<u8>>,
  defpacts: BTreeMap<Text, Vec<u8>>,
}

impl Overlay {
  fn clear(&mut self) {
    self.created_tables.clear();
    self.rows.clear();
    self.keysets.clear();
    self.modules.clear();
    self.namespaces.clear();
    self.defpacts.clear();
  }

  fn apply_undo(&mut self, undo: OverlayUndo) {
    match undo {
      OverlayUndo::Table(name, existed) => {
        if !existed {
          self.created_tables.remove(&name);
        }
      },
      OverlayUndo::Row(table, key, old) => {
        if let Some(bytes) = old {
          self.rows.entry(table).or_default().insert(key, bytes);
        } else if let Some(t) = self.rows.get_mut(&table) {
          t.remove(&key);
        }
      },
      OverlayUndo::KeySet(key, old) => restore_map(&mut self.keysets, key, old),
      OverlayUndo::Module(key, old) => restore_map(&mut self.modules, key, old),
      OverlayUndo::Namespace(key, old) => restore_map(&mut self.namespaces, key, old),
      OverlayUndo::DefPact(key, old) => restore_map(&mut self.defpacts, key, old),
    }
  }
}

fn restore_map(map: &mut BTreeMap<Text, Vec<u8>>, key: Text, old: Option<Vec<u8>>) {
  match old {
    Some(v) => {
      map.insert(key, v);
    },
    None => {
      map.remove(&key);
    },
  }
}

#[derive(Debug)]
struct OpenTx {
  mode: ExecutionMode,
  undo: Vec<OverlayUndo>,
}

/// A read-only SQLite connection paired with an in-memory write overlay for
/// running `/local` evaluations without ever writing to disk.
#[derive(Debug)]
pub struct SqliteSnapshot {
  conn: Connection,
  locations: Locations,
  natives: LegacyNatives,
  /// Exclusive upper bound on SQLite `txid` visible in the open scope.
  snapshot_at: TxId,
  tx_id: TxId,
  scope_open: bool,
  tx: Option<OpenTx>,
  logs: Vec<TxLog>,
  overlay: Overlay,
  /// Decoded base modules cached across calls at the same `(data_version, snapshot_at, natives)`.
  cached_modules: BTreeMap<ModuleName, (Arc<StoredModule>, u64)>,
  cache_key: Option<(i64, TxId, LegacyNatives)>,
  /// User tables recorded in `UserTableCreation` with `txid >= snapshot_at`,
  /// which must appear missing during the open scope.
  hidden_tables: BTreeSet<String>,
}

impl SqliteSnapshot {
  /// Opens a read-only WAL connection to `path` suitable for repeated
  /// [`PactDb::begin_scope_at`] / [`PactDb::discard_scope`] `/local` runs.
  ///
  /// # Errors
  ///
  /// SQLite failing to open the file or configure read-only mode.
  pub fn open(path: impl AsRef<Path>, locations: Locations) -> Result<Self, DbError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags).map_err(|e| backend(&e))?;
    conn
      .set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG, true)
      .map_err(|e| backend(&e))?;
    for p in SNAPSHOT_PRAGMAS {
      conn.execute_batch(&format!("PRAGMA {p}")).map_err(|e| backend(&e))?;
    }
    Ok(Self {
      conn,
      locations,
      natives: LegacyNatives::All,
      snapshot_at: TxId(0),
      tx_id: TxId(0),
      scope_open: false,
      tx: None,
      logs: Vec::new(),
      overlay: Overlay::default(),
      cached_modules: BTreeMap::new(),
      cache_key: None,
      hidden_tables: BTreeSet::new(),
    })
  }

  fn ensure_table_visible(&self, name: &str) -> Result<(), DbError> {
    if self.overlay.created_tables.contains(name) {
      return Ok(());
    }
    if self.hidden_tables.contains(name) {
      return Err(DbError::Backend(format!("no such table: {name}").into()));
    }
    Ok(())
  }

  /// Reads the latest row in SQLite with `txid < self.snapshot_at`.
  fn read_base(&self, table: &str, key: &str) -> Result<Option<Vec<u8>>, DbError> {
    let mut stmt = self
      .conn
      .prepare_cached(&format!(
        "SELECT rowdata FROM \"{table}\" WHERE rowkey = ?1 AND txid < ?2 ORDER BY txid DESC LIMIT 1"
      ))
      .map_err(|e| backend(&e))?;
    stmt
      .query_row(params![key, self.snapshot_at.0.cast_signed()], |r| r.get(0))
      .optional()
      .map_err(|e| backend(&e))
  }

  fn read_base_or_overlay(
    &self,
    table: &str,
    overlay: &BTreeMap<Text, Vec<u8>>,
    key: &str,
  ) -> Result<Option<Vec<u8>>, DbError> {
    if let Some(bytes) = overlay.get(key) {
      return Ok(Some(bytes.clone()));
    }
    self.read_base(table, key)
  }

  fn read_row_bytes(&self, table_name: &str, key: &str) -> Result<Option<Vec<u8>>, DbError> {
    self.ensure_table_visible(table_name)?;
    if let Some(bytes) = self.overlay.rows.get(table_name).and_then(|t| t.get(key)) {
      return Ok(Some(bytes.clone()));
    }
    if self.overlay.created_tables.contains(table_name) {
      // A newly created table may also exist in SQLite if created in a
      // future tx (hidden at `snapshot_at`), in which case it has no base rows.
      if self.hidden_tables.contains(table_name) {
        return Ok(None);
      }
      // Or it did not exist in SQLite at all before this scope.
      let exists: bool = self
        .conn
        .prepare_cached("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)")
        .and_then(|mut s| s.query_row([table_name], |r| r.get(0)))
        .map_err(|e| backend(&e))?;
      if !exists {
        return Ok(None);
      }
    }
    self.read_base(table_name, key)
  }

  fn base_keys(&self, table: &str) -> Result<BTreeSet<Text>, DbError> {
    let mut stmt = self
      .conn
      .prepare_cached(&format!("SELECT DISTINCT rowkey FROM \"{table}\" WHERE txid < ?1"))
      .map_err(|e| backend(&e))?;
    stmt
      .query_map([self.snapshot_at.0.cast_signed()], |r| r.get::<_, String>(0))
      .map_err(|e| backend(&e))?
      .map(|k| k.map(Text::from).map_err(|e| backend(&e)))
      .collect()
  }

  fn record_undo(&mut self, undo: OverlayUndo) {
    if let Some(tx) = &mut self.tx {
      tx.undo.push(undo);
    }
  }

  fn refresh_cache(&mut self) -> Result<(), DbError> {
    let version: i64 = self
      .conn
      .prepare_cached("PRAGMA data_version")
      .and_then(|mut s| s.query_row([], |r| r.get(0)))
      .map_err(|e| backend(&e))?;
    let key = (version, self.snapshot_at, self.natives);
    if self.cache_key != Some(key) {
      self.cached_modules.clear();
      self.cache_key = Some(key);
    }
    Ok(())
  }
}

impl Drop for SqliteSnapshot {
  fn drop(&mut self) {
    if self.scope_open {
      let _ = self.conn.execute_batch("ROLLBACK");
    }
  }
}

impl PactDb for SqliteSnapshot {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    if self.tx.is_some() {
      return Err(DbError::Backend(
        "cannot start a transaction within a transaction".into(),
      ));
    }
    self.logs.clear();
    self.tx = Some(OpenTx { mode, undo: Vec::new() });
    Ok(match mode {
      ExecutionMode::Transactional => Some(self.tx_id),
      ExecutionMode::Local => None,
    })
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    if let Some(tx) = self.tx.take() {
      match tx.mode {
        ExecutionMode::Transactional => {
          self.tx_id = TxId(self.tx_id.0 + 1);
        },
        ExecutionMode::Local => {
          for undo in tx.undo.into_iter().rev() {
            self.overlay.apply_undo(undo);
          }
        },
      }
    }
    Ok(std::mem::take(&mut self.logs))
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    let Some(tx) = self.tx.take() else {
      return Err(DbError::Backend("cannot rollback - no transaction is active".into()));
    };
    for undo in tx.undo.into_iter().rev() {
      self.overlay.apply_undo(undo);
    }
    self.logs.clear();
    Ok(())
  }

  fn tx_id(&self) -> TxId {
    self.tx_id
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    self.begin_scope_at(self.tx_id)
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    if self.tx.is_some() || self.scope_open {
      return Err(DbError::Backend(
        "a scope opens outside any transaction or scope".into(),
      ));
    }
    // Pin a consistent WAL read snapshot across the entire `/local` evaluation.
    self.conn.execute_batch("BEGIN DEFERRED").map_err(|e| backend(&e))?;
    self.scope_open = true;
    self.snapshot_at = at;
    self.tx_id = at;
    self.overlay.clear();
    self.logs.clear();
    self.hidden_tables.clear();
    let hidden: Result<BTreeSet<String>, DbError> = (|| {
      let mut stmt = self
        .conn
        .prepare_cached(&format!("SELECT tablename FROM \"{TABLE_CREATION}\" WHERE txid >= ?1"))
        .map_err(|e| backend(&e))?;
      stmt
        .query_map([at.0.cast_signed()], |r| r.get::<_, String>(0))
        .map_err(|e| backend(&e))?
        .map(|n| n.map_err(|e| backend(&e)))
        .collect()
    })();
    match hidden {
      Ok(tables) => self.hidden_tables = tables,
      Err(e) => {
        let _ = self.discard_scope();
        return Err(e);
      },
    }
    if let Err(e) = self.refresh_cache() {
      let _ = self.discard_scope();
      return Err(e);
    }
    Ok(())
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    if self.tx.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    if !self.scope_open {
      return Err(DbError::NotInTx("discard"));
    }
    self.scope_open = false;
    self.overlay.clear();
    self.hidden_tables.clear();
    self.logs.clear();
    self.conn.execute_batch("ROLLBACK").map_err(|e| backend(&e))
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    Err(DbError::OpDisallowed)
  }

  fn rewind_scope(&mut self, _at: TxId) -> Result<(), DbError> {
    Err(DbError::OpDisallowed)
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    let name = render_table_name(table);
    let existed = self.overlay.created_tables.contains(&name);
    self.record_undo(OverlayUndo::Table(name.clone(), existed));
    self.overlay.created_tables.insert(name);
    self.logs.push(TxLog {
      domain: USER_TABLES.into(),
      key: table.name.clone(),
      value: encode_user_table(&table.module),
    });
    Ok(())
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    let name = render_table_name(table);
    let Some(bytes) = self.read_row_bytes(&name, key)? else {
      return Ok(None);
    };
    let obj = decode_row(&bytes).ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
    Ok(Some(Arc::new(obj)))
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let name = render_table_name(table);
    let old_bytes = self.read_row_bytes(&name, key)?;
    let old = match old_bytes {
      Some(b) => Some(decode_row(&b).ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?),
      None => None,
    };
    let stored = match (wt, old) {
      (WriteType::Insert, Some(_)) => return Err(DbError::RowFound(table.clone(), key.into())),
      (WriteType::Update, None) => return Err(DbError::NoRowFound(table.clone(), key.into())),
      (_, None) => row,
      (_, Some(old)) => Arc::new(Object::from_fields(
        old.iter().chain(row.iter()).map(|(k, v)| (k.clone(), v.clone())),
      )),
    };
    let key_text: Text = key.into();
    let encoded = encode_row(&stored);
    let prev = self.overlay.rows.get(&name).and_then(|t| t.get(&key_text)).cloned();
    self.record_undo(OverlayUndo::Row(name.clone(), key_text.clone(), prev));
    self
      .overlay
      .rows
      .entry(name.clone())
      .or_default()
      .insert(key_text.clone(), encoded.clone());
    self.logs.push(TxLog {
      domain: name,
      key: key_text,
      value: encoded,
    });
    Ok(())
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    let name = render_table_name(table);
    self.ensure_table_visible(&name)?;
    let mut keys = if self.overlay.created_tables.contains(&name) {
      if self.hidden_tables.contains(&*name) {
        BTreeSet::new()
      } else {
        let exists: bool = self
          .conn
          .prepare_cached("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)")
          .and_then(|mut s| s.query_row([&*name], |r| r.get(0)))
          .map_err(|e| backend(&e))?;
        if exists {
          self.base_keys(&name)?
        } else {
          BTreeSet::new()
        }
      }
    } else {
      self.base_keys(&name)?
    };
    if let Some(t) = self.overlay.rows.get(&name) {
      keys.extend(t.keys().cloned());
    }
    Ok(keys.into_iter().collect())
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    let key = name.to_string();
    let Some(bytes) = self.read_base_or_overlay(KEYSETS, &self.overlay.keysets, &key)? else {
      return Ok(None);
    };
    decode_stored_keyset(&bytes)
      .map(Some)
      .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    let key: Text = name.to_string().into();
    let bytes = encode_stored_keyset(&keyset);
    let prev = self.overlay.keysets.insert(key.clone(), bytes.clone());
    self.record_undo(OverlayUndo::KeySet(key.clone(), prev));
    self.logs.push(TxLog {
      domain: KEYSETS.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    let key = name.to_string();
    if let Some(bytes) = self.overlay.modules.get(key.as_str()) {
      let module = StoredModule::decode_with(bytes, self.locations, self.natives)
        .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
      return Ok(Some((Arc::new(module), bytes.len() as u64)));
    }
    if let Some((module, size)) = self.cached_modules.get(name) {
      return Ok(Some((Arc::clone(module), *size)));
    }
    let Some(bytes) = self.read_base(MODULES, &key)? else {
      return Ok(None);
    };
    let module = StoredModule::decode_with(&bytes, self.locations, self.natives)
      .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
    let entry = (Arc::new(module), bytes.len() as u64);
    self.cached_modules.insert(name.clone(), entry.clone());
    Ok(Some(entry))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    let key: Text = name.to_string().into();
    let bytes = data.encode(self.locations);
    let prev = self.overlay.modules.insert(key.clone(), bytes.clone());
    self.record_undo(OverlayUndo::Module(key.clone(), prev));
    self.logs.push(TxLog {
      domain: MODULES.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    let mut keys = self.base_keys(MODULES)?;
    keys.extend(self.overlay.modules.keys().cloned());
    keys
      .iter()
      .map(|k| ModuleName::parse(k).ok_or_else(|| DbError::Backend("unexpected decoding".into())))
      .collect()
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    let key = module_source_key(name, hash);
    let Some(bytes) = self.read_base_or_overlay(MODULES, &self.overlay.modules, &key)? else {
      return Ok(None);
    };
    decode_module_source(&bytes)
      .map(Some)
      .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    let key: Text = module_source_key(name, hash).into();
    let bytes = encode_module_source(&code);
    self.logs.push(TxLog {
      domain: MODULE_SOURCES.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    let Some(bytes) = self.read_base_or_overlay(NAMESPACES, &self.overlay.namespaces, &name.0)? else {
      return Ok(None);
    };
    decode_namespace(&bytes)
      .map(Some)
      .ok_or_else(|| DbError::RowReadDecodeFailure(name.0.clone()))
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    let key = namespace.name.0.clone();
    let bytes = encode_namespace(&namespace);
    let prev = self.overlay.namespaces.insert(key.clone(), bytes.clone());
    self.record_undo(OverlayUndo::Namespace(key.clone(), prev));
    self.logs.push(TxLog {
      domain: NAMESPACES.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    let Some(bytes) = self.read_base_or_overlay(DEFPACTS, &self.overlay.defpacts, &id.0)? else {
      return Ok(None);
    };
    decode_defpact(&bytes)
      .map(Some)
      .ok_or_else(|| DbError::RowReadDecodeFailure(id.0.clone()))
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    let key = id.0.clone();
    let bytes = encode_defpact(&state);
    let prev = self.overlay.defpacts.insert(key.clone(), bytes.clone());
    self.record_undo(OverlayUndo::DefPact(key.clone(), prev));
    self.logs.push(TxLog {
      domain: DEFPACTS.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    if self.natives != natives {
      self.natives = natives;
      self.cached_modules.clear();
      self.cache_key = None;
    }
    Ok(())
  }
}

/// A thread-safe pool of read-only WAL [`SqliteSnapshot`] connections for
/// lock-free parallel `/local` evaluations on one chain's database.
#[derive(Clone, Debug)]
pub struct SnapshotPool {
  path: PathBuf,
  locations: Locations,
  max_idle: usize,
  idle: Arc<Mutex<Vec<SqliteSnapshot>>>,
}

impl SnapshotPool {
  /// Creates a pool for `path`, retaining up to `max_idle` open read-only
  /// connections with warm decoded module caches.
  #[must_use]
  pub fn new(path: PathBuf, locations: Locations, max_idle: usize) -> Self {
    Self {
      path,
      locations,
      max_idle,
      idle: Arc::new(Mutex::new(Vec::new())),
    }
  }

  /// Checks out a read-only snapshot as a [`PactDb`]; dropping the returned
  /// handle returns the open WAL connection and decoded module cache to the
  /// pool.
  ///
  /// # Errors
  ///
  /// SQLite failing to open a new read-only connection when the pool is
  /// empty.
  pub fn checkout(&self) -> Result<Box<dyn PactDb>, DbError> {
    let snap = {
      let mut guard = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
      guard.pop()
    };
    let snap = match snap {
      Some(s) => s,
      None => SqliteSnapshot::open(&self.path, self.locations)?,
    };
    Ok(Box::new(PooledSnapshot {
      snap: Some(snap),
      idle: Arc::clone(&self.idle),
      max_idle: self.max_idle,
    }))
  }
}

struct PooledSnapshot {
  snap: Option<SqliteSnapshot>,
  idle: Arc<Mutex<Vec<SqliteSnapshot>>>,
  max_idle: usize,
}

impl Drop for PooledSnapshot {
  fn drop(&mut self) {
    if let Some(mut snap) = self.snap.take() {
      // Ensure any open read transaction is released before returning to the pool.
      if snap.scope_open {
        let _ = snap.discard_scope();
      }
      let mut guard = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
      if guard.len() < self.max_idle {
        guard.push(snap);
      }
    }
  }
}

impl PooledSnapshot {
  fn inner_mut(&mut self) -> Result<&mut SqliteSnapshot, DbError> {
    self
      .snap
      .as_mut()
      .ok_or_else(|| DbError::Backend("snapshot already returned to pool".into()))
  }
}

impl PactDb for PooledSnapshot {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    self.inner_mut()?.begin_tx(mode)
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    self.inner_mut()?.commit_tx()
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.inner_mut()?.rollback_tx()
  }

  fn tx_id(&self) -> TxId {
    self.snap.as_ref().map_or(TxId(0), PactDb::tx_id)
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    self.inner_mut()?.begin_scope()
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    self.inner_mut()?.begin_scope_at(at)
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    self.inner_mut()?.discard_scope()
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    self.inner_mut()?.commit_scope()
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    self.inner_mut()?.rewind_scope(at)
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    self.inner_mut()?.create_user_table(table)
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    self.inner_mut()?.read_row(table, key)
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    self.inner_mut()?.write_row(wt, table, key, row)
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.inner_mut()?.keys(table)
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.inner_mut()?.read_keyset(name)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.inner_mut()?.write_keyset(name, keyset)
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    self.inner_mut()?.read_module(name)
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.inner_mut()?.write_module(name, data)
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self.inner_mut()?.module_names()
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.inner_mut()?.read_module_source(name, hash)
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.inner_mut()?.write_module_source(name, hash, code)
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.inner_mut()?.read_namespace(name)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.inner_mut()?.write_namespace(namespace)
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.inner_mut()?.read_defpact(id)
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.inner_mut()?.write_defpact(id, state)
  }

  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    self.inner_mut()?.set_legacy_natives(natives)
  }
}

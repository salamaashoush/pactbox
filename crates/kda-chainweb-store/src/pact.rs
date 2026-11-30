//! `RocksDB`-backed Pact state storage (`chain-<id>/`) with exact observable
//! parity with `kda-pact-db-sqlite`.
//!
//! Each chain owns one `RocksDB` instance sharing the [`crate::Store`]'s LRU
//! block cache and `WriteBufferManager`, with three column families:
//! - `rows`: versioned rows keyed by
//!   `[table_len:2][table_utf8][escaped_rowkey][0x00,0x00][!txid:8]`, with a
//!   10-bit prefix bloom filter over `[..len - 8]` so point reads seek once
//!   and `keys()` scans in exact UTF-8 ascending order.
//! - `tx_index`: `[txid:8][row_prefix]` for `O(rewound rows)` `reset_to` and
//!   atomic `commit_scope`.
//! - `tables`: `table_name_utf8 -> created_tx_id:8` (user table metadata).
//!
//! Transactions and scopes buffer writes in memory (zero disk I/O during
//! mining block priming, `/local` preflight, or discarded candidate forks)
//! and commit atomically in one `WriteBatch`. Concurrent `/local` readers
//! share the live `Arc<ChainDb>` lock-free via a lightweight reader gate
//! (`ReorgGate`) and a shared decoded-module cache.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};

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
use rocksdb::checkpoint::Checkpoint;
use rocksdb::{
  ColumnFamily, ColumnFamilyDescriptor, DB, Direction, IteratorMode, ReadOptions, WriteBatch, WriteOptions,
};

use crate::StoreError;
use crate::db::RocksBudget;
use crate::snapshot::Rows;

pub(crate) const KEYSETS: &str = "SYS:KeySets";
pub(crate) const MODULES: &str = "SYS:Modules";
pub(crate) const DEFPACTS: &str = "SYS:Pacts";
pub(crate) const NAMESPACES: &str = "SYS:Namespaces";
pub(crate) const MODULE_SOURCES: &str = "SYS:ModuleSources";
pub(crate) const USER_TABLES: &str = "SYS:usertables";

const SYSTEM_TABLES: [&str; 5] = [KEYSETS, MODULES, DEFPACTS, NAMESPACES, MODULE_SOURCES];

const CF_ROWS: &str = "rows";
const CF_TX_INDEX: &str = "tx_index";
const CF_TABLES: &str = "tables";

/// Owned reader-writer gate isolating concurrent `/local` readers from rare
/// destructive operations (`reset_to`, rewinding `commit_scope`,
/// `compact_before`). Normal append-only block advances write at `txid >=
/// head_tx_id`, which `/local` reads (`txid < base_tx_id`) ignore without
/// locking.
#[derive(Default)]
struct ReorgGate {
  state: Mutex<GateState>,
  cv: Condvar,
}

#[derive(Default)]
struct GateState {
  readers: usize,
  writer_waiting: bool,
  writer_active: bool,
}

impl ReorgGate {
  fn acquire_read(db: &Arc<ChainDb>) -> GateReadGuard {
    let mut state = db.gate.state.lock().unwrap_or_else(PoisonError::into_inner);
    while state.writer_active || state.writer_waiting {
      state = db.gate.cv.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
    state.readers += 1;
    drop(state);
    GateReadGuard { db: Arc::clone(db) }
  }

  fn acquire_write(&self) -> GateWriteGuard<'_> {
    let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.writer_waiting = true;
    while state.writer_active || state.readers > 0 {
      state = self.cv.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
    state.writer_waiting = false;
    state.writer_active = true;
    drop(state);
    GateWriteGuard { gate: self }
  }
}

struct GateReadGuard {
  db: Arc<ChainDb>,
}

impl Drop for GateReadGuard {
  fn drop(&mut self) {
    let mut state = self.db.gate.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.readers -= 1;
    if state.readers == 0 && state.writer_waiting {
      self.db.gate.cv.notify_all();
    }
  }
}

struct GateWriteGuard<'a> {
  gate: &'a ReorgGate,
}

impl Drop for GateWriteGuard<'_> {
  fn drop(&mut self) {
    let mut state = self.gate.state.lock().unwrap_or_else(PoisonError::into_inner);
    state.writer_active = false;
    self.gate.cv.notify_all();
  }
}

/// Decoded modules shared across the chain writer and concurrent `/local`
/// readers, invalidated whenever a module is written, a reorg commits, or a
/// reset runs.
struct SharedModules {
  natives: LegacyNatives,
  /// Only entries read at the latest tip (outside a rewound scope) live here.
  entries: BTreeMap<ModuleName, (Arc<StoredModule>, u64)>,
}

impl Default for SharedModules {
  fn default() -> Self {
    Self {
      natives: LegacyNatives::All,
      entries: BTreeMap::new(),
    }
  }
}

/// One chain's open `RocksDB` Pact database, shared between the chain's
/// writer ([`RocksPactDb`]), concurrent `/local` snapshot readers, and
/// non-blocking `Checkpoint` backups.
pub(crate) struct ChainDb {
  db: DB,
  wo: WriteOptions,
  gate: ReorgGate,
  modules: RwLock<SharedModules>,
}

impl ChainDb {
  pub(crate) fn open(path: &Path, budget: &RocksBudget) -> Result<Arc<Self>, StoreError> {
    let db_opts = budget.db_options();
    let cfs = vec![
      ColumnFamilyDescriptor::new(CF_ROWS, budget.pact_rows_cf_options()),
      ColumnFamilyDescriptor::new(CF_TX_INDEX, budget.cf_options(false, false)),
      ColumnFamilyDescriptor::new(CF_TABLES, budget.cf_options(false, true)),
    ];
    let db = DB::open_cf_descriptors(&db_opts, path, cfs)?;
    let mut wo = WriteOptions::default();
    wo.set_sync(false);
    Ok(Arc::new(Self {
      db,
      wo,
      gate: ReorgGate::default(),
      modules: RwLock::new(SharedModules::default()),
    }))
  }

  fn cf(&self, name: &str) -> Result<&ColumnFamily, DbError> {
    self
      .db
      .cf_handle(name)
      .ok_or_else(|| DbError::Backend(format!("missing column family {name}").into()))
  }

  fn write_batch(&self, batch: WriteBatch) -> Result<(), DbError> {
    self
      .db
      .write_opt(batch, &self.wo)
      .map_err(|e| DbError::Backend(e.to_string().into()))
  }

  pub(crate) fn checkpoint(&self, dest: &Path) -> Result<(), StoreError> {
    let cp = Checkpoint::new(&self.db)?;
    cp.create_checkpoint(dest)?;
    Ok(())
  }

  fn clear_module_cache(&self) {
    self
      .modules
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .entries
      .clear();
  }

  /// Deletes every row and user table created at or after `at`, atomically.
  pub(crate) fn reset_to(&self, at: TxId) -> Result<(), DbError> {
    let _write_guard = self.gate.acquire_write();
    let mut batch = WriteBatch::default();
    self.stage_rewind(&mut batch, at)?;
    self.write_batch(batch)?;
    self.clear_module_cache();
    Ok(())
  }

  fn stage_rewind(&self, batch: &mut WriteBatch, at: TxId) -> Result<(), DbError> {
    let cf_rows = self.cf(CF_ROWS)?;
    let cf_tx = self.cf(CF_TX_INDEX)?;
    let cf_tables = self.cf(CF_TABLES)?;

    let start = at.0.to_be_bytes();
    for item in self
      .db
      .iterator_cf(cf_tx, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, _) = item.map_err(|e| rocks_err(&e))?;
      if k.len() < 8 {
        continue;
      }
      let mut t = [0u8; 8];
      t.copy_from_slice(&k[0..8]);
      let txid = TxId(u64::from_be_bytes(t));
      let row_prefix = &k[8..];
      batch.delete_cf(cf_rows, encode_row_key(row_prefix, txid));
      batch.delete_cf(cf_tx, k);
    }

    for item in self.db.iterator_cf(cf_tables, IteratorMode::Start) {
      let (k, v) = item.map_err(|e| rocks_err(&e))?;
      if v.len() == 8 {
        let mut t = [0u8; 8];
        t.copy_from_slice(&v);
        if TxId(u64::from_be_bytes(t)) >= at {
          batch.delete_cf(cf_tables, k);
        }
      }
    }
    Ok(())
  }

  /// Drops superseded rows with `txid < at` in place, keeping only the latest
  /// row per `(table, rowkey)` below `at`, and compacts the column families.
  pub(crate) fn compact_before(&self, at: TxId) -> Result<u64, DbError> {
    let _write_guard = self.gate.acquire_write();
    let cf_rows = self.cf(CF_ROWS)?;
    let cf_tx = self.cf(CF_TX_INDEX)?;

    let mut dropped = 0u64;
    let mut batch = WriteBatch::default();
    let mut batch_len = 0usize;
    let mut current_prefix: Vec<u8> = Vec::new();
    let mut kept_below_at = false;

    let mut ro = ReadOptions::default();
    ro.set_total_order_seek(true);
    for item in self.db.iterator_cf_opt(cf_rows, ro, IteratorMode::Start) {
      let (k, _) = item.map_err(|e| rocks_err(&e))?;
      if k.len() < 10 {
        continue;
      }
      let prefix = &k[..k.len() - 8];
      let txid = decode_txid(&k);
      if prefix != current_prefix.as_slice() {
        current_prefix.clear();
        current_prefix.extend_from_slice(prefix);
        kept_below_at = false;
      }
      if txid >= at {
        continue;
      }
      if !kept_below_at {
        // Keys within a prefix are ordered by `!txid` ascending (newest first),
        // so the first entry with `txid < at` is the latest row below `at`.
        kept_below_at = true;
        continue;
      }
      batch.delete_cf(cf_rows, &k);
      batch.delete_cf(cf_tx, encode_tx_index_key(txid, prefix));
      dropped += 1;
      batch_len += 1;
      if batch_len >= 10_000 {
        self.write_batch(std::mem::take(&mut batch))?;
        batch_len = 0;
      }
    }
    if batch_len > 0 {
      self.write_batch(batch)?;
    }
    if dropped > 0 {
      self.db.compact_range_cf(cf_rows, None::<&[u8]>, None::<&[u8]>);
      self.db.compact_range_cf(cf_tx, None::<&[u8]>, None::<&[u8]>);
    }
    Ok(dropped)
  }

  fn table_exists_before(&self, table: &str, cutoff: Option<TxId>) -> Result<bool, DbError> {
    if is_system_table(table) {
      return Ok(true);
    }
    let cf = self.cf(CF_TABLES)?;
    let Some(bytes) = self.db.get_cf(cf, table.as_bytes()).map_err(|e| rocks_err(&e))? else {
      return Ok(false);
    };
    if bytes.len() != 8 {
      return Err(DbError::Backend("corrupt table creation txid".into()));
    }
    let mut arr = [0u8; 8];
    arr.copy_from_slice(&bytes);
    let created = TxId(u64::from_be_bytes(arr));
    Ok(cutoff.is_none_or(|c| created < c))
  }

  fn read_raw_before(&self, table: &str, rowkey: &str, cutoff: Option<TxId>) -> Result<Option<Vec<u8>>, DbError> {
    let max_txid = match cutoff {
      Some(TxId(0)) => return Ok(None),
      Some(TxId(c)) => TxId(c - 1),
      None => TxId(u64::MAX),
    };
    let cf = self.cf(CF_ROWS)?;
    let prefix = encode_row_prefix(table, rowkey);
    let seek_key = encode_row_key(&prefix, max_txid);
    let mut ro = ReadOptions::default();
    ro.set_prefix_same_as_start(true);
    let mut iter = self.db.raw_iterator_cf_opt(cf, ro);
    iter.seek(&seek_key);
    if iter.valid()
      && let Some(found_key) = iter.key()
      && found_key.len() == prefix.len() + 8
      && found_key[..prefix.len()] == prefix[..]
      && let Some(val) = iter.value()
    {
      return Ok(Some(val.to_vec()));
    }
    iter.status().map_err(|e| rocks_err(&e))?;
    Ok(None)
  }

  fn keys_before(&self, table: &str, cutoff: Option<TxId>) -> Result<Vec<Text>, DbError> {
    let cf = self.cf(CF_ROWS)?;
    let table_prefix = encode_table_prefix(table);
    let mut ro = ReadOptions::default();
    ro.set_total_order_seek(true);
    let mut out = Vec::new();
    let mut last_prefix: Vec<u8> = Vec::new();
    for item in self
      .db
      .iterator_cf_opt(cf, ro, IteratorMode::From(&table_prefix, Direction::Forward))
    {
      let (k, _) = item.map_err(|e| rocks_err(&e))?;
      if !k.starts_with(&table_prefix) {
        break;
      }
      if k.len() < table_prefix.len() + 10 {
        continue;
      }
      let txid = decode_txid(&k);
      if cutoff.is_some_and(|c| txid >= c) {
        continue;
      }
      let row_prefix = &k[..k.len() - 8];
      if row_prefix == last_prefix.as_slice() {
        continue;
      }
      last_prefix.clear();
      last_prefix.extend_from_slice(row_prefix);
      let key_str = decode_rowkey(&row_prefix[table_prefix.len()..])
        .ok_or_else(|| DbError::Backend("corrupt encoded rowkey".into()))?;
      out.push(Text::from(key_str));
    }
    Ok(out)
  }

  // ---- Snapshot import helpers (used by `snapshot.rs`) ----

  pub(crate) fn stage_import_table(&self, batch: &mut WriteBatch, table: &str) -> Result<(), StoreError> {
    if !is_system_table(table) {
      let cf_tables = self.cf(CF_TABLES)?;
      batch.put_cf(cf_tables, table.as_bytes(), 0u64.to_be_bytes());
    }
    Ok(())
  }

  pub(crate) fn stage_import_row(
    &self,
    batch: &mut WriteBatch,
    table: &str,
    rowkey: &str,
    txid: TxId,
    rowdata: &[u8],
  ) -> Result<(), StoreError> {
    let cf_rows = self.cf(CF_ROWS)?;
    let cf_tx = self.cf(CF_TX_INDEX)?;
    let prefix = encode_row_prefix(table, rowkey);
    batch.put_cf(cf_rows, encode_row_key(&prefix, txid), rowdata);
    batch.put_cf(cf_tx, encode_tx_index_key(txid, &prefix), []);
    Ok(())
  }

  pub(crate) fn commit_import_batch(&self, batch: WriteBatch) -> Result<(), StoreError> {
    Ok(self.write_batch(batch)?)
  }

  /// Counts total rows and distinct row keys per table across the entire
  /// `RocksDB` Pact database (used to verify an imported snapshot).
  pub(crate) fn table_stats(&self) -> Result<BTreeMap<String, Rows>, StoreError> {
    let cf_rows = self.cf(CF_ROWS)?;
    let cf_tables = self.cf(CF_TABLES)?;
    let mut stats: BTreeMap<String, Rows> = BTreeMap::new();
    for sys in SYSTEM_TABLES {
      stats.insert(sys.to_owned(), Rows::default());
    }
    for item in self.db.iterator_cf(cf_tables, IteratorMode::Start) {
      let (k, _) = item?;
      let name = String::from_utf8(k.to_vec()).map_err(|e| StoreError::Corrupt(e.to_string()))?;
      stats.entry(name).or_default();
    }
    let mut last_prefix: Vec<u8> = Vec::new();
    let mut ro = ReadOptions::default();
    ro.set_total_order_seek(true);
    for item in self.db.iterator_cf_opt(cf_rows, ro, IteratorMode::Start) {
      let (k, _) = item?;
      if k.len() < 12 {
        continue;
      }
      let table_len = usize::from(u16::from_be_bytes([k[0], k[1]]));
      if k.len() < 2 + table_len + 10 {
        continue;
      }
      let table = std::str::from_utf8(&k[2..2 + table_len]).map_err(|e| StoreError::Corrupt(e.to_string()))?;
      let row_prefix = &k[..k.len() - 8];
      let entry = stats.entry(table.to_owned()).or_default();
      entry.rows += 1;
      if row_prefix != last_prefix.as_slice() {
        entry.keys += 1;
        last_prefix.clear();
        last_prefix.extend_from_slice(row_prefix);
      }
    }
    Ok(stats)
  }

  /// Latest raw bytes of every module stored in `SYS:Modules`, ascending by
  /// module name.
  pub(crate) fn latest_modules(&self) -> Result<Vec<(String, Vec<u8>)>, StoreError> {
    let cf_rows = self.cf(CF_ROWS)?;
    let table_prefix = encode_table_prefix(MODULES);
    let mut ro = ReadOptions::default();
    ro.set_total_order_seek(true);
    let mut out = Vec::new();
    let mut last_prefix: Vec<u8> = Vec::new();
    for item in self
      .db
      .iterator_cf_opt(cf_rows, ro, IteratorMode::From(&table_prefix, Direction::Forward))
    {
      let (k, v) = item?;
      if !k.starts_with(&table_prefix) {
        break;
      }
      if k.len() < table_prefix.len() + 10 {
        continue;
      }
      let row_prefix = &k[..k.len() - 8];
      if row_prefix == last_prefix.as_slice() {
        continue;
      }
      last_prefix.clear();
      last_prefix.extend_from_slice(row_prefix);
      let name = decode_rowkey(&row_prefix[table_prefix.len()..])
        .ok_or_else(|| StoreError::Corrupt("corrupt module name".to_owned()))?;
      out.push((name, v.to_vec()));
    }
    Ok(out)
  }

  /// Latest raw bytes of a module's source stored in `SYS:ModuleSources`.
  pub(crate) fn latest_module_source(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
    Ok(self.read_raw_before(MODULE_SOURCES, key, None)?)
  }
}

struct ScopeCommit {
  tx_id: TxId,
  rows: BTreeMap<(String, String), Vec<u8>>,
  tables: BTreeSet<String>,
}

struct ScopeOverlay {
  saved_tx_id: TxId,
  base_tx_id: TxId,
  commits: Vec<ScopeCommit>,
}

/// [`PactDb`] over a chain's `RocksDB` [`ChainDb`].
///
/// Supports both full read-write mode (owned by `ChainWorker`) and
/// read-only MVCC snapshot mode (unlimited concurrent `/local` queries with
/// an in-memory write overlay and shared decoded-module cache).
pub struct RocksPactDb {
  chain_db: Arc<ChainDb>,
  locations: Locations,
  natives: LegacyNatives,
  tx_id: TxId,
  mode: Option<ExecutionMode>,
  tx_rows: BTreeMap<(String, String), Vec<u8>>,
  tx_tables: BTreeSet<String>,
  logs: Vec<TxLog>,
  scope: Option<ScopeOverlay>,
  read_only: bool,
  at_tip: bool,
  /// Held for the lifetime of a read-only `/local` snapshot so concurrent
  /// reorgs or compactions cannot delete rows under it.
  _read_guard: Option<GateReadGuard>,
  /// Local module cache used when reading inside a rewound scope (so a
  /// historical `/local` or fork validation never pollutes the tip cache).
  local_modules: BTreeMap<ModuleName, (Arc<StoredModule>, u64)>,
  written_modules: BTreeSet<ModuleName>,
}

impl RocksPactDb {
  pub(crate) fn open_writer(chain_db: Arc<ChainDb>, locations: Locations, at: TxId) -> Result<Self, DbError> {
    chain_db.reset_to(at)?;
    Ok(Self {
      chain_db,
      locations,
      natives: LegacyNatives::All,
      tx_id: at,
      mode: None,
      tx_rows: BTreeMap::new(),
      tx_tables: BTreeSet::new(),
      logs: Vec::new(),
      scope: None,
      read_only: false,
      at_tip: true,
      _read_guard: None,
      local_modules: BTreeMap::new(),
      written_modules: BTreeSet::new(),
    })
  }

  /// Opens a lock-free read-only snapshot over `chain_db` pinned against
  /// reorgs and compaction for its lifetime. All writes stay in memory and
  /// `commit_scope` / non-scoped writes are refused.
  pub(crate) fn open_snapshot(chain_db: Arc<ChainDb>, locations: Locations, tx_id: TxId, at_tip: bool) -> Self {
    let guard = ReorgGate::acquire_read(&chain_db);
    Self {
      chain_db,
      locations,
      natives: LegacyNatives::All,
      tx_id,
      mode: None,
      tx_rows: BTreeMap::new(),
      tx_tables: BTreeSet::new(),
      logs: Vec::new(),
      scope: None,
      read_only: true,
      at_tip,
      _read_guard: Some(guard),
      local_modules: BTreeMap::new(),
      written_modules: BTreeSet::new(),
    }
  }

  /// Cutoff for reading persisted `RocksDB` rows: inside a scope, rows written
  /// at `>= base_tx_id` are hidden; for a read-only snapshot outside a scope,
  /// rows written at `>= self.tx_id` are hidden.
  fn db_cutoff(&self) -> Option<TxId> {
    if let Some(scope) = &self.scope {
      Some(scope.base_tx_id)
    } else if self.read_only {
      Some(self.tx_id)
    } else {
      None
    }
  }

  fn table_exists(&self, table: &str) -> Result<bool, DbError> {
    if is_system_table(table) || self.tx_tables.contains(table) {
      return Ok(true);
    }
    if let Some(scope) = &self.scope
      && scope.commits.iter().any(|c| c.tables.contains(table))
    {
      return Ok(true);
    }
    self.chain_db.table_exists_before(table, self.db_cutoff())
  }

  fn require_table(&self, table: &str) -> Result<(), DbError> {
    if self.table_exists(table)? {
      Ok(())
    } else {
      Err(DbError::Backend(format!("no such table: {table}").into()))
    }
  }

  fn read_raw(&self, table: &str, key: &str) -> Result<Option<Vec<u8>>, DbError> {
    self.require_table(table)?;
    let lookup = (table.to_owned(), key.to_owned());
    if let Some(bytes) = self.tx_rows.get(&lookup) {
      return Ok(Some(bytes.clone()));
    }
    if let Some(scope) = &self.scope {
      for commit in scope.commits.iter().rev() {
        if let Some(bytes) = commit.rows.get(&lookup) {
          return Ok(Some(bytes.clone()));
        }
      }
    }
    self.chain_db.read_raw_before(table, key, self.db_cutoff())
  }

  fn read_decoded<T>(
    &self,
    table: &str,
    key: &str,
    decode: impl FnOnce(&[u8]) -> Option<T>,
  ) -> Result<Option<T>, DbError> {
    match self.read_raw(table, key)? {
      None => Ok(None),
      Some(bytes) => decode(&bytes)
        .map(Some)
        .ok_or_else(|| DbError::RowReadDecodeFailure(key.into())),
    }
  }

  fn put(&mut self, table: &str, key: Text, bytes: Vec<u8>) -> Result<(), DbError> {
    self.require_table(table)?;
    if self.mode.is_some() {
      self.tx_rows.insert((table.to_owned(), key.to_string()), bytes.clone());
    } else if let Some(scope) = &mut self.scope {
      let mut rows = BTreeMap::new();
      rows.insert((table.to_owned(), key.to_string()), bytes.clone());
      scope.commits.push(ScopeCommit {
        tx_id: self.tx_id,
        rows,
        tables: BTreeSet::new(),
      });
    } else {
      if self.read_only {
        return Err(DbError::Backend("cannot persist writes on a read-only snapshot".into()));
      }
      let cf_rows = self.chain_db.cf(CF_ROWS)?;
      let cf_tx = self.chain_db.cf(CF_TX_INDEX)?;
      let prefix = encode_row_prefix(table, &key);
      let mut batch = WriteBatch::default();
      batch.put_cf(cf_rows, encode_row_key(&prefix, self.tx_id), &bytes);
      batch.put_cf(cf_tx, encode_tx_index_key(self.tx_id, &prefix), []);
      self.chain_db.write_batch(batch)?;
      if table == MODULES {
        self.chain_db.clear_module_cache();
      }
    }
    self.logs.push(TxLog {
      domain: table.into(),
      key,
      value: bytes,
    });
    Ok(())
  }

  fn keys_of(&self, table: &str) -> Result<Vec<Text>, DbError> {
    self.require_table(table)?;
    let mut keys: BTreeSet<Text> = self
      .chain_db
      .keys_before(table, self.db_cutoff())?
      .into_iter()
      .collect();
    if let Some(scope) = &self.scope {
      for commit in &scope.commits {
        for (t, k) in commit.rows.keys() {
          if t == table {
            keys.insert(Text::from(k.as_str()));
          }
        }
      }
    }
    for (t, k) in self.tx_rows.keys() {
      if t == table {
        keys.insert(Text::from(k.as_str()));
      }
    }
    Ok(keys.into_iter().collect())
  }

  fn use_shared_module_cache(&self) -> bool {
    if !self.at_tip {
      return false;
    }
    if self
      .scope
      .as_ref()
      .is_some_and(|s| s.base_tx_id < s.saved_tx_id || !s.commits.is_empty())
    {
      return false;
    }
    true
  }
}

impl PactDb for RocksPactDb {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a transaction is already open".into()));
    }
    self.logs.clear();
    self.tx_rows.clear();
    self.tx_tables.clear();
    self.written_modules.clear();
    self.mode = Some(mode);
    Ok(match mode {
      ExecutionMode::Transactional => Some(self.tx_id),
      ExecutionMode::Local => None,
    })
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    let mode = self.mode.take();
    let rows = std::mem::take(&mut self.tx_rows);
    let tables = std::mem::take(&mut self.tx_tables);
    let wrote_module = !self.written_modules.is_empty();
    self.written_modules.clear();

    if mode == Some(ExecutionMode::Transactional) {
      let commit_tx = self.tx_id;
      if let Some(scope) = &mut self.scope {
        scope.commits.push(ScopeCommit {
          tx_id: commit_tx,
          rows,
          tables,
        });
      } else {
        if self.read_only {
          return Err(DbError::Backend("cannot commit writes on a read-only snapshot".into()));
        }
        if !rows.is_empty() || !tables.is_empty() {
          let cf_rows = self.chain_db.cf(CF_ROWS)?;
          let cf_tx = self.chain_db.cf(CF_TX_INDEX)?;
          let cf_tables = self.chain_db.cf(CF_TABLES)?;
          let mut batch = WriteBatch::default();
          for table in &tables {
            if !is_system_table(table)
              && self
                .chain_db
                .db
                .get_cf(cf_tables, table.as_bytes())
                .map_err(|e| rocks_err(&e))?
                .is_none()
            {
              batch.put_cf(cf_tables, table.as_bytes(), commit_tx.0.to_be_bytes());
            }
          }
          for ((table, key), bytes) in &rows {
            let prefix = encode_row_prefix(table, key);
            batch.put_cf(cf_rows, encode_row_key(&prefix, commit_tx), bytes);
            batch.put_cf(cf_tx, encode_tx_index_key(commit_tx, &prefix), []);
          }
          self.chain_db.write_batch(batch)?;
        }
        if wrote_module {
          self.chain_db.clear_module_cache();
        }
      }
      self.tx_id = TxId(self.tx_id.0 + 1);
    }
    Ok(std::mem::take(&mut self.logs))
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    if self.mode.take().is_none() {
      return Err(DbError::NotInTx("rollback"));
    }
    self.tx_rows.clear();
    self.tx_tables.clear();
    self.written_modules.clear();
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
    self.scope = Some(ScopeOverlay {
      saved_tx_id: self.tx_id,
      base_tx_id: self.tx_id,
      commits: Vec::new(),
    });
    self.local_modules.clear();
    Ok(())
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if self.mode.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "a scope opens outside any transaction or scope".into(),
      ));
    }
    self.scope = Some(ScopeOverlay {
      saved_tx_id: self.tx_id,
      base_tx_id: at,
      commits: Vec::new(),
    });
    self.tx_id = at;
    self.local_modules.clear();
    Ok(())
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    let Some(scope) = self.scope.take() else {
      return Err(DbError::NotInTx("discard"));
    };
    self.tx_id = scope.saved_tx_id;
    self.local_modules.clear();
    self.logs.clear();
    Ok(())
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    if self.read_only {
      return Err(DbError::Backend("cannot commit a scope on a read-only snapshot".into()));
    }
    let Some(scope) = self.scope.take() else {
      return Err(DbError::NotInTx("commit"));
    };
    let rewinding = scope.base_tx_id < scope.saved_tx_id;
    let _write_guard = rewinding.then(|| self.chain_db.gate.acquire_write());

    let mut batch = WriteBatch::default();
    if rewinding {
      self.chain_db.stage_rewind(&mut batch, scope.base_tx_id)?;
    }
    let cf_rows = self.chain_db.cf(CF_ROWS)?;
    let cf_tx = self.chain_db.cf(CF_TX_INDEX)?;
    let cf_tables = self.chain_db.cf(CF_TABLES)?;
    let mut created_in_scope = BTreeSet::new();
    let mut wrote_module = rewinding;

    for commit in &scope.commits {
      for table in &commit.tables {
        if !is_system_table(table)
          && !created_in_scope.contains(table)
          && !self.chain_db.table_exists_before(table, Some(scope.base_tx_id))?
        {
          batch.put_cf(cf_tables, table.as_bytes(), commit.tx_id.0.to_be_bytes());
          created_in_scope.insert(table.clone());
        }
      }
      for ((table, key), bytes) in &commit.rows {
        if table == MODULES {
          wrote_module = true;
        }
        let prefix = encode_row_prefix(table, key);
        batch.put_cf(cf_rows, encode_row_key(&prefix, commit.tx_id), bytes);
        batch.put_cf(cf_tx, encode_tx_index_key(commit.tx_id, &prefix), []);
      }
    }
    self.chain_db.write_batch(batch)?;
    if wrote_module {
      self.chain_db.clear_module_cache();
    }
    self.local_modules.clear();
    self.logs.clear();
    Ok(())
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend("a scope rewinds outside any transaction".into()));
    }
    let Some(scope) = &mut self.scope else {
      return Err(DbError::NotInTx("rewind"));
    };
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if at < scope.base_tx_id {
      return Err(DbError::Backend("a scope rewinds only what it committed".into()));
    }
    scope.commits.retain(|c| c.tx_id < at);
    self.tx_id = at;
    self.local_modules.clear();
    self.logs.clear();
    Ok(())
  }

  fn compact_before(&mut self, at: TxId) -> Result<u64, DbError> {
    if self.read_only {
      return Err(DbError::Backend("cannot compact a read-only snapshot".into()));
    }
    if self.mode.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "compaction runs outside any transaction or scope".into(),
      ));
    }
    self.chain_db.compact_before(at)
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    let name = render_table_name(table);
    let name_str = name.to_string();
    if self.mode.is_some() {
      self.tx_tables.insert(name_str);
    } else if let Some(scope) = &mut self.scope {
      let mut tables = BTreeSet::new();
      tables.insert(name_str);
      scope.commits.push(ScopeCommit {
        tx_id: self.tx_id,
        rows: BTreeMap::new(),
        tables,
      });
    } else {
      if self.read_only {
        return Err(DbError::Backend("cannot create tables on a read-only snapshot".into()));
      }
      if !self.chain_db.table_exists_before(&name_str, None)? {
        let cf_tables = self.chain_db.cf(CF_TABLES)?;
        let mut batch = WriteBatch::default();
        batch.put_cf(cf_tables, name_str.as_bytes(), self.tx_id.0.to_be_bytes());
        self.chain_db.write_batch(batch)?;
      }
    }
    self.logs.push(TxLog {
      domain: USER_TABLES.into(),
      key: table.name.clone(),
      value: encode_user_table(&table.module),
    });
    Ok(())
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    Ok(
      self
        .read_decoded(&render_table_name(table), key, decode_row)?
        .map(Arc::new),
    )
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let name = render_table_name(table);
    let old = self.read_decoded(&name, key, decode_row)?;
    let stored = match (wt, old) {
      (WriteType::Insert, Some(_)) => return Err(DbError::RowFound(table.clone(), key.into())),
      (WriteType::Update, None) => return Err(DbError::NoRowFound(table.clone(), key.into())),
      (_, None) => row,
      (_, Some(old)) => Arc::new(Object::from_fields(
        old.iter().chain(row.iter()).map(|(k, v)| (k.clone(), v.clone())),
      )),
    };
    self.put(&name, key.into(), encode_row(&stored))
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.keys_of(&render_table_name(table))
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.read_decoded(KEYSETS, &name.to_string(), decode_stored_keyset)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.put(KEYSETS, name.to_string().into(), encode_stored_keyset(&keyset))
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    let cacheable = !self.written_modules.contains(name);
    let use_shared = self.use_shared_module_cache();
    if cacheable {
      if use_shared {
        let guard = self.chain_db.modules.read().unwrap_or_else(PoisonError::into_inner);
        if guard.natives == self.natives
          && let Some(hit) = guard.entries.get(name)
        {
          return Ok(Some(hit.clone()));
        }
      } else if let Some(hit) = self.local_modules.get(name) {
        return Ok(Some(hit.clone()));
      }
    }
    let key = name.to_string();
    let Some(bytes) = self.read_raw(MODULES, &key)? else {
      return Ok(None);
    };
    let module = StoredModule::decode_with(&bytes, self.locations, self.natives)
      .ok_or_else(|| DbError::RowReadDecodeFailure(key.into()))?;
    let read = (Arc::new(module), bytes.len() as u64);
    if cacheable {
      if use_shared {
        let mut guard = self.chain_db.modules.write().unwrap_or_else(PoisonError::into_inner);
        if guard.natives != self.natives {
          guard.entries.clear();
          guard.natives = self.natives;
        }
        guard.entries.insert(name.clone(), read.clone());
      } else {
        self.local_modules.insert(name.clone(), read.clone());
      }
    }
    Ok(Some(read))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.local_modules.remove(name);
    self.written_modules.insert(name.clone());
    self.put(MODULES, name.to_string().into(), data.encode(self.locations))
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self
      .keys_of(MODULES)?
      .iter()
      .map(|k| ModuleName::parse(k).ok_or_else(|| DbError::Backend("unexpected decoding".into())))
      .collect()
  }

  /// Matches the reference's lookup in `SYS:Modules` (not `SYS:ModuleSources`).
  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.read_decoded(MODULES, &module_source_key(name, hash), decode_module_source)
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.put(
      MODULE_SOURCES,
      module_source_key(name, hash).into(),
      encode_module_source(&code),
    )
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.read_decoded(NAMESPACES, &name.0, decode_namespace)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.put(NAMESPACES, namespace.name.0.clone(), encode_namespace(&namespace))
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.read_decoded(DEFPACTS, &id.0, decode_defpact)
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.put(DEFPACTS, id.0.clone(), encode_defpact(&state))
  }

  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    if self.mode.is_some() {
      return Err(DbError::Backend(
        "the legacy natives are set outside any transaction".into(),
      ));
    }
    if natives != self.natives {
      self.local_modules.clear();
      self.natives = natives;
    }
    Ok(())
  }
}

// ============================================================================
// Order-preserving, prefix-free key encoding for `CF_ROWS` and `CF_TX_INDEX`
// ============================================================================

fn is_system_table(table: &str) -> bool {
  SYSTEM_TABLES.contains(&table)
}

fn module_source_key(name: &ModuleName, hash: &ModuleHash) -> String {
  format!("{name}{{{}}}", encode_base64url(&hash.0.0))
}

fn rocks_err(e: &rocksdb::Error) -> DbError {
  DbError::Backend(e.to_string().into())
}

fn encode_table_prefix(table: &str) -> Vec<u8> {
  let len = u16::try_from(table.len()).unwrap_or(u16::MAX);
  let mut out = Vec::with_capacity(2 + table.len());
  out.extend_from_slice(&len.to_be_bytes());
  out.extend_from_slice(table.as_bytes());
  out
}

/// Encodes `(table, rowkey)` so lexicographical byte order matches exact
/// UTF-8 order of `rowkey` (even if `rowkey` contains NUL bytes) and no
/// encoded prefix is ever a prefix of another.
fn encode_row_prefix(table: &str, rowkey: &str) -> Vec<u8> {
  let len = u16::try_from(table.len()).unwrap_or(u16::MAX);
  let mut out = Vec::with_capacity(2 + table.len() + rowkey.len() + 2);
  out.extend_from_slice(&len.to_be_bytes());
  out.extend_from_slice(table.as_bytes());
  for &b in rowkey.as_bytes() {
    if b == 0 {
      out.push(0);
      out.push(1);
    } else {
      out.push(b);
    }
  }
  out.push(0);
  out.push(0);
  out
}

fn decode_rowkey(encoded: &[u8]) -> Option<String> {
  if encoded.len() < 2 || encoded[encoded.len() - 2..] != [0, 0] {
    return None;
  }
  let body = &encoded[..encoded.len() - 2];
  let mut bytes = Vec::with_capacity(body.len());
  let mut i = 0;
  while i < body.len() {
    if body[i] == 0 {
      if i + 1 >= body.len() || body[i + 1] != 1 {
        return None;
      }
      bytes.push(0);
      i += 2;
    } else {
      bytes.push(body[i]);
      i += 1;
    }
  }
  String::from_utf8(bytes).ok()
}

fn encode_row_key(prefix: &[u8], txid: TxId) -> Vec<u8> {
  let mut out = Vec::with_capacity(prefix.len() + 8);
  out.extend_from_slice(prefix);
  out.extend_from_slice(&(!txid.0).to_be_bytes());
  out
}

fn decode_txid(full_key: &[u8]) -> TxId {
  let mut arr = [0u8; 8];
  arr.copy_from_slice(&full_key[full_key.len() - 8..]);
  TxId(!u64::from_be_bytes(arr))
}

fn encode_tx_index_key(txid: TxId, row_prefix: &[u8]) -> Vec<u8> {
  let mut out = Vec::with_capacity(8 + row_prefix.len());
  out.extend_from_slice(&txid.0.to_be_bytes());
  out.extend_from_slice(row_prefix);
  out
}

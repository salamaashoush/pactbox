use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};

use kda_pact_crypto::encode_base64url;
use kda_pact_ir::Locations;
use kda_pact_value::cbor::{encode_row, encode_stored_keyset};

use crate::codec::{encode_defpact, encode_module_source, encode_namespace, encode_user_table};
use crate::{
  DbError, DefPactState, ExecutionMode, Namespace, PactDb, RowData, StoredModule, TxId, TxLog, WriteType, future_tx_id,
  render_table_name,
};

/// What `write` does to an existing row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WriteSemantics {
  /// The reference's in-memory database: the new row replaces the old.
  #[default]
  Replace,
  /// The SQLite and Chainweb backends: the new fields are merged over the
  /// old row.
  Merge,
}

/// An in-memory database with the reference's mock semantics: keys ordered
/// by their rendered text, writes allowed outside a transaction, a nested
/// `begin` refused with `None`, and rollback restoring everything except
/// module sources.
///
/// Values are kept decoded; each write's log carries the bytes the
/// reference would have stored.
///
/// Only the latest value of each entry is kept unless the database keeps
/// history ([`MemoryDb::with_history`]), as a chain's does for reads as of
/// an earlier block: then every committed write also records the value it
/// replaced, under its transaction id, and
/// [`PactDb::begin_scope_at`] restores those values in place for the
/// scope, so reads in it take the same path as at the tip.
#[derive(Clone, Debug, Default)]
pub struct MemoryDb {
  tables: BTreeMap<Text, Table>,
  keysets: BTreeMap<Text, KeySet>,
  modules: BTreeMap<Text, ModuleRow>,
  sources: BTreeMap<Text, Text>,
  namespaces: BTreeMap<Text, Namespace>,
  defpacts: BTreeMap<Text, DefPactState>,
  /// Logs of the open transaction, or of writes made outside one under the
  /// current id.
  logs: Vec<TxLog>,
  tx: Option<OpenTx>,
  scope: Option<Scope>,
  tx_id: TxId,
  semantics: WriteSemantics,
  /// What locations a module's stored encoding carries, which sizes it.
  locations: Locations,
  /// With history: each committed write's undo, under the id of the
  /// transaction that made it, in commit order.
  history: Option<Vec<(TxId, Undo)>>,
}

/// A stored module, kept decoded, with the length of the encoding the
/// reference would have stored, which prices a load.
#[derive(Debug, Clone)]
struct ModuleRow {
  name: ModuleName,
  module: Arc<StoredModule>,
  size: u64,
}

#[derive(Debug, Default, Clone)]
struct Table {
  rows: BTreeMap<Text, RowData>,
}

#[derive(Clone, Debug)]
struct OpenTx {
  mode: ExecutionMode,
  undo: Vec<Undo>,
  logs_at_begin: usize,
}

/// What a scope undoes: the transactions committed in it, and the id it
/// began at.
#[derive(Clone, Debug)]
struct Scope {
  /// What [`PactDb::begin_scope_at`] undid, to redo on discarding.
  redo: Vec<Undo>,
  /// The writes committed in the scope, each with its transaction's id.
  undo: Vec<(TxId, Undo)>,
  /// The id to restore on discarding.
  tx_id: TxId,
  /// The id the scope's first commit took.
  start: TxId,
}

/// The previous state of one entry, restored on rollback.
#[derive(Debug, Clone)]
enum Undo {
  Table(Text, Option<Table>),
  Row(Text, Text, Option<RowData>),
  KeySet(Text, Option<KeySet>),
  Module(Text, Option<ModuleRow>),
  Namespace(Text, Option<Namespace>),
  DefPact(Text, Option<DefPactState>),
}

/// The writes undone by [`MemoryDb::rewind`], stored in forward commit order
/// so [`MemoryDb::replay`] can fast-forward back to `end_tx_id`.
#[derive(Clone, Debug)]
pub struct MemorySegment {
  start_tx_id: TxId,
  end_tx_id: TxId,
  writes: Vec<(TxId, Undo)>,
}

impl MemorySegment {
  /// The transaction id the database stood at after the rewind.
  #[must_use]
  pub fn start_tx_id(&self) -> TxId {
    self.start_tx_id
  }

  /// The transaction id the database will stand at after replaying this segment.
  #[must_use]
  pub fn end_tx_id(&self) -> TxId {
    self.end_tx_id
  }
}

impl MemoryDb {
  /// A database whose modules are sized as encoded with `locations`: the
  /// chain's for transactions, the REPL's for scripts.
  #[must_use]
  pub fn new(semantics: WriteSemantics, locations: Locations) -> Self {
    Self {
      semantics,
      locations,
      ..Self::default()
    }
  }

  /// Keeps every committed write's previous value, so that a scope can
  /// open as of any earlier transaction.
  #[must_use]
  pub fn with_history(mut self) -> Self {
    self.history = Some(Vec::new());
    self
  }

  /// Permanently rewinds the database to `at`, undoing every write committed
  /// from `at` onward and returning the undone segment in forward order so
  /// [`MemoryDb::replay`] can fast-forward back to the previous tip.
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, `at` is ahead of the current id, or the
  /// database was not created with [`MemoryDb::with_history`].
  pub fn rewind(&mut self, at: TxId) -> Result<MemorySegment, DbError> {
    if self.tx.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "cannot rewind while a transaction or scope is open".into(),
      ));
    }
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if at == self.tx_id {
      return Ok(MemorySegment {
        start_tx_id: at,
        end_tx_id: at,
        writes: Vec::new(),
      });
    }
    let Some(mut history) = self.history.take() else {
      return Err(DbError::Backend("the database keeps no history".into()));
    };
    let keep = history.partition_point(|(id, _)| *id < at);
    let undone = history.split_off(keep);
    let mut writes: Vec<(TxId, Undo)> = undone
      .into_iter()
      .rev()
      .map(|(id, undo)| (id, self.apply(undo)))
      .collect();
    writes.reverse();
    self.history = Some(history);
    let end_tx_id = self.tx_id;
    self.tx_id = at;
    self.logs.clear();
    Ok(MemorySegment {
      start_tx_id: at,
      end_tx_id,
      writes,
    })
  }

  /// Fast-forwards the database by replaying a [`MemorySegment`] returned by
  /// [`MemoryDb::rewind`]. The database must stand at `segment.start_tx_id()`.
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, or the database is not at
  /// `segment.start_tx_id()`.
  pub fn replay(&mut self, segment: &MemorySegment) -> Result<(), DbError> {
    if self.tx.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "cannot replay while a transaction or scope is open".into(),
      ));
    }
    if self.tx_id != segment.start_tx_id {
      return Err(DbError::Backend(
        format!(
          "cannot replay segment starting at tx {}: database is at tx {}",
          segment.start_tx_id.0, self.tx_id.0
        )
        .into(),
      ));
    }
    let mut history = self.history.take();
    for (id, write) in &segment.writes {
      let undo = self.apply(write.clone());
      if let Some(h) = &mut history {
        h.push((*id, undo));
      }
    }
    self.history = history;
    self.tx_id = segment.end_tx_id;
    self.logs.clear();
    Ok(())
  }

  /// Every user table and its rows, rendered as stable JSON strings, for
  /// state-equality checks.
  #[must_use]
  pub fn dump_tables(&self) -> BTreeMap<Text, BTreeMap<Text, String>> {
    self
      .tables
      .iter()
      .map(|(tname, table)| {
        let rows = table
          .rows
          .iter()
          .map(|(k, v)| {
            (
              k.clone(),
              kda_pact_value::PactValue::Object(Arc::clone(v)).to_stable_json(),
            )
          })
          .collect();
        (tname.clone(), rows)
      })
      .collect()
  }

  fn record(&mut self, undo: impl FnOnce() -> Undo) {
    if let Some(tx) = &mut self.tx {
      tx.undo.push(undo());
    } else if let Some(scope) = &mut self.scope {
      scope.undo.push((self.tx_id, undo()));
    } else if let Some(history) = &mut self.history {
      history.push((self.tx_id, undo()));
    }
  }

  fn log(&mut self, domain: &str, key: Text, value: Vec<u8>) {
    self.logs.push(TxLog {
      domain: domain.into(),
      key,
      value,
    });
  }

  fn restore(&mut self) {
    let Some(tx) = self.tx.take() else { return };
    self.undo(tx.undo);
    self.logs.truncate(tx.logs_at_begin);
  }

  fn undo(&mut self, undo: Vec<Undo>) {
    for undo in undo.into_iter().rev() {
      self.apply(undo);
    }
  }

  /// Restores one entry and returns the undo that puts it back as it was.
  fn apply(&mut self, undo: Undo) -> Undo {
    match undo {
      Undo::Table(k, v) => Undo::Table(k.clone(), put(&mut self.tables, k, v)),
      Undo::Row(t, k, v) => {
        let old = match self.tables.get_mut(&t) {
          Some(table) => put(&mut table.rows, k.clone(), v),
          None => None,
        };
        Undo::Row(t, k, old)
      },
      Undo::KeySet(k, v) => Undo::KeySet(k.clone(), put(&mut self.keysets, k, v)),
      Undo::Module(k, v) => Undo::Module(k.clone(), put(&mut self.modules, k, v)),
      Undo::Namespace(k, v) => Undo::Namespace(k.clone(), put(&mut self.namespaces, k, v)),
      Undo::DefPact(k, v) => Undo::DefPact(k.clone(), put(&mut self.defpacts, k, v)),
    }
  }

  fn table(&self, table: &TableName) -> Result<(Text, &Table), DbError> {
    let name = render_table_name(table);
    match self.tables.get(&name) {
      Some(t) => Ok((name, t)),
      None => Err(DbError::NoSuchTable(table.clone())),
    }
  }
}

fn put<V>(map: &mut BTreeMap<Text, V>, key: Text, value: Option<V>) -> Option<V> {
  match value {
    Some(v) => map.insert(key, v),
    None => map.remove(&key),
  }
}

fn module_key(name: &ModuleName) -> Text {
  name.to_string().into()
}

fn source_key(name: &ModuleName, hash: &ModuleHash) -> Text {
  format!("{name}{{{}}}", encode_base64url(&hash.0.0)).into()
}

impl PactDb for MemoryDb {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    if self.tx.is_some() {
      return Ok(None);
    }
    self.tx = Some(OpenTx {
      mode,
      undo: Vec::new(),
      logs_at_begin: self.logs.len(),
    });
    Ok(match mode {
      ExecutionMode::Transactional => Some(self.tx_id),
      ExecutionMode::Local => None,
    })
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    let Some(tx) = &self.tx else {
      return Err(DbError::NotInTx("commit"));
    };
    match tx.mode {
      ExecutionMode::Transactional => {
        if let Some(tx) = self.tx.take() {
          let id = self.tx_id;
          if let Some(scope) = &mut self.scope {
            scope.undo.extend(tx.undo.into_iter().map(|u| (id, u)));
          } else if let Some(history) = &mut self.history {
            history.extend(tx.undo.into_iter().map(|u| (id, u)));
          }
        }
        self.tx_id = TxId(self.tx_id.0 + 1);
        Ok(std::mem::take(&mut self.logs))
      },
      ExecutionMode::Local => {
        let logs_at_begin = tx.logs_at_begin;
        let logs = self.logs[logs_at_begin..].to_vec();
        self.restore();
        Ok(logs)
      },
    }
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    if self.tx.is_none() {
      return Err(DbError::NotInTx("rollback"));
    }
    self.restore();
    Ok(())
  }

  fn tx_id(&self) -> TxId {
    self.tx_id
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    if self.tx.is_some() || self.scope.is_some() {
      return Err(DbError::Backend(
        "a scope opens outside any transaction or scope".into(),
      ));
    }
    self.scope = Some(Scope {
      redo: Vec::new(),
      undo: Vec::new(),
      tx_id: self.tx_id,
      start: self.tx_id,
    });
    Ok(())
  }

  /// Undoes, newest first, every recorded write from `at` on, keeping the
  /// value each replaced in the scope so that discarding it redoes them.
  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if at < self.tx_id && self.history.is_none() {
      return Err(DbError::Backend("the database keeps no history".into()));
    }
    self.begin_scope()?;
    let history = self.history.take();
    let newer = history.as_deref().unwrap_or_default();
    let newer = &newer[newer.partition_point(|(id, _)| *id < at)..];
    let redo: Vec<Undo> = newer.iter().rev().map(|(_, undo)| self.apply(undo.clone())).collect();
    self.history = history;
    if let Some(scope) = &mut self.scope {
      scope.redo = redo;
      scope.start = at;
    }
    self.tx_id = at;
    Ok(())
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    if self.tx.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    let Some(scope) = self.scope.take() else {
      return Err(DbError::NotInTx("discard"));
    };
    self.undo(scope.undo.into_iter().map(|(_, u)| u).collect());
    self.undo(scope.redo);
    self.tx_id = scope.tx_id;
    self.logs.clear();
    Ok(())
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    if self.tx.is_some() {
      return Err(DbError::Backend("a scope closes outside any transaction".into()));
    }
    let Some(scope) = self.scope.take() else {
      return Err(DbError::NotInTx("commit"));
    };
    if let Some(history) = &mut self.history {
      let keep = history.partition_point(|(id, _)| *id < scope.start);
      history.truncate(keep);
      history.extend(scope.undo);
    }
    self.logs.clear();
    Ok(())
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    if self.tx.is_some() {
      return Err(DbError::Backend("a scope rewinds outside any transaction".into()));
    }
    let Some(scope) = &mut self.scope else {
      return Err(DbError::NotInTx("rewind"));
    };
    if at > self.tx_id {
      return Err(future_tx_id(at, self.tx_id));
    }
    if at < scope.start {
      return Err(DbError::Backend("a scope rewinds only what it committed".into()));
    }
    let keep = scope.undo.partition_point(|(id, _)| *id < at);
    let undone: Vec<Undo> = scope.undo.split_off(keep).into_iter().map(|(_, u)| u).collect();
    self.undo(undone);
    self.tx_id = at;
    self.logs.clear();
    Ok(())
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    let name = render_table_name(table);
    if self.tables.contains_key(&name) {
      return Err(DbError::TableAlreadyExists(table.clone()));
    }
    self.record(|| Undo::Table(name.clone(), None));
    self.tables.insert(name, Table { rows: BTreeMap::new() });
    self.log("SYS:usertables", table.name.clone(), encode_user_table(&table.module));
    Ok(())
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    let (_, t) = self.table(table)?;
    Ok(t.rows.get(key).cloned())
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let (name, t) = self.table(table)?;
    let old = t.rows.get(key).cloned();
    let merged = |old: &RowData, new: &RowData| -> RowData {
      Arc::new(Object::from_fields(
        old.iter().chain(new.iter()).map(|(k, v)| (k.clone(), v.clone())),
      ))
    };
    let stored = match (wt, &old) {
      (WriteType::Insert, Some(_)) => return Err(DbError::RowFound(table.clone(), key.into())),
      (WriteType::Update, None) => return Err(DbError::NoRowFound(table.clone(), key.into())),
      (WriteType::Update, Some(old)) => merged(old, &row),
      (WriteType::Write, Some(old)) if self.semantics == WriteSemantics::Merge => merged(old, &row),
      _ => row,
    };
    let key: Text = key.into();
    self.record(|| Undo::Row(name.clone(), key.clone(), old));
    if let Some(t) = self.tables.get_mut(&name) {
      t.rows.insert(key.clone(), stored.clone());
    }
    self.log(&name, key, encode_row(&stored));
    Ok(())
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    let (_, t) = self.table(table)?;
    Ok(t.rows.keys().cloned().collect())
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    Ok(self.keysets.get(name.to_string().as_str()).cloned())
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    let key: Text = name.to_string().into();
    let old = self.keysets.get(&key).cloned();
    self.record(|| Undo::KeySet(key.clone(), old));
    self.log("SYS:KeySets", key.clone(), encode_stored_keyset(&keyset));
    self.keysets.insert(key, keyset);
    Ok(())
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    Ok(self.modules.get(&module_key(name)).map(|r| (r.module.clone(), r.size)))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    let bytes = data.encode(self.locations);
    let key = module_key(name);
    let old = self.modules.get(&key).cloned();
    self.record(|| Undo::Module(key.clone(), old));
    let row = ModuleRow {
      name: name.clone(),
      module: data,
      size: bytes.len() as u64,
    };
    self.modules.insert(key.clone(), row);
    self.log("SYS:Modules", key, bytes);
    Ok(())
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    Ok(self.modules.values().map(|r| r.name.clone()).collect())
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    Ok(self.sources.get(&source_key(name, hash)).cloned())
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    let key = source_key(name, hash);
    self.log("SYS:ModuleSources", key.clone(), encode_module_source(&code));
    self.sources.insert(key, code);
    Ok(())
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    Ok(self.namespaces.get(&name.0).cloned())
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    let key = namespace.name.0.clone();
    let old = self.namespaces.get(&key).cloned();
    self.record(|| Undo::Namespace(key.clone(), old));
    self.log("SYS:Namespaces", key.clone(), encode_namespace(&namespace));
    self.namespaces.insert(key, namespace);
    Ok(())
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    Ok(self.defpacts.get(&id.0).cloned())
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    let key = id.0.clone();
    let old = self.defpacts.get(&key).cloned();
    self.record(|| Undo::DefPact(key.clone(), old));
    self.log("SYS:Pacts", key.clone(), encode_defpact(&state));
    self.defpacts.insert(key, state);
    Ok(())
  }

  fn clone_memory(&self) -> Option<MemoryDb> {
    Some(self.clone())
  }

  fn rewind_memory(&mut self, at: TxId) -> Result<Option<MemorySegment>, DbError> {
    self.rewind(at).map(Some)
  }

  fn replay_memory(&mut self, segment: &MemorySegment) -> Result<bool, DbError> {
    self.replay(segment).map(|()| true)
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use kda_pact_num::Integer;
  use kda_pact_value::{Field, ModuleName, Object, PactValue, TableName};

  use kda_pact_ir::Locations;

  use super::{MemoryDb, WriteSemantics};
  use crate::{DbError, ExecutionMode, PactDb, TxId, WriteType};

  fn table() -> TableName {
    TableName {
      name: "t".into(),
      module: ModuleName::new("m", None),
    }
  }

  fn row(fields: &[(&str, i64)]) -> Arc<Object> {
    Arc::new(Object::from_fields(
      fields
        .iter()
        .map(|(k, v)| (Field((*k).into()), PactValue::Integer(Integer::from(*v)))),
    ))
  }

  fn fields(o: &Object) -> Vec<String> {
    o.iter().map(|(k, _)| k.0.to_string()).collect()
  }

  #[test]
  fn a_scope_undoes_the_transactions_committed_in_it() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
    db.create_user_table(&table()).unwrap();
    db.write_row(WriteType::Write, &table(), "k", row(&[("a", 1)])).unwrap();
    let before = db.tx_id();
    db.begin_scope().unwrap();
    for v in [2, 3] {
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      db.write_row(WriteType::Write, &table(), "k", row(&[("a", v)])).unwrap();
      db.write_row(WriteType::Write, &table(), &format!("new{v}"), row(&[("a", v)]))
        .unwrap();
      db.commit_tx().unwrap();
    }
    assert_eq!(
      PactValue::Object(db.read_row(&table(), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(&[("a", 3)])).to_stable_json()
    );
    assert!(db.begin_scope().is_err());
    db.discard_scope().unwrap();
    assert_eq!(db.tx_id(), before);
    assert_eq!(
      PactValue::Object(db.read_row(&table(), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(&[("a", 1)])).to_stable_json()
    );
    assert_eq!(
      db.keys(&table()).unwrap(),
      vec!["k".into()] as Vec<kda_pact_value::Text>
    );
    assert!(db.discard_scope().is_err());
  }

  /// A scope goes back to one of its transactions, keeping those before.
  #[test]
  fn a_scope_rewinds_to_one_of_its_transactions() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
    db.create_user_table(&table()).unwrap();
    db.write_row(WriteType::Write, &table(), "k", row(&[("a", 1)])).unwrap();
    let before = db.tx_id();
    assert!(db.rewind_scope(before).is_err());
    db.begin_scope().unwrap();
    let mut marks = Vec::new();
    for v in [2, 3] {
      marks.push(db.tx_id());
      db.begin_tx(ExecutionMode::Transactional).unwrap();
      db.write_row(WriteType::Write, &table(), "k", row(&[("a", v)])).unwrap();
      db.write_row(WriteType::Write, &table(), &format!("new{v}"), row(&[("a", v)]))
        .unwrap();
      db.commit_tx().unwrap();
    }
    db.rewind_scope(marks[1]).unwrap();
    assert_eq!(db.tx_id(), marks[1]);
    assert_eq!(
      PactValue::Object(db.read_row(&table(), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(&[("a", 2)])).to_stable_json()
    );
    assert_eq!(
      db.keys(&table()).unwrap(),
      vec!["k".into(), "new2".into()] as Vec<kda_pact_value::Text>
    );
    db.discard_scope().unwrap();
    assert_eq!(db.tx_id(), before);
    assert_eq!(
      PactValue::Object(db.read_row(&table(), "k").unwrap().unwrap()).to_stable_json(),
      PactValue::Object(row(&[("a", 1)])).to_stable_json()
    );
  }

  #[test]
  fn write_replaces_or_merges() {
    for (semantics, expected) in [
      (WriteSemantics::Replace, vec!["b"]),
      (WriteSemantics::Merge, vec!["a", "b"]),
    ] {
      let mut db = MemoryDb::new(semantics, Locations::Line);
      db.create_user_table(&table()).unwrap();
      db.write_row(WriteType::Write, &table(), "k", row(&[("a", 1)])).unwrap();
      db.write_row(WriteType::Write, &table(), "k", row(&[("b", 2)])).unwrap();
      assert_eq!(fields(&db.read_row(&table(), "k").unwrap().unwrap()), expected);
    }
  }

  #[test]
  fn insert_and_update_check_existence() {
    let mut db = MemoryDb::new(WriteSemantics::Replace, Locations::Line);
    db.create_user_table(&table()).unwrap();
    assert!(matches!(
      db.write_row(WriteType::Update, &table(), "k", row(&[("a", 1)])),
      Err(DbError::NoRowFound(..))
    ));
    db.write_row(WriteType::Insert, &table(), "k", row(&[("a", 1)]))
      .unwrap();
    assert!(matches!(
      db.write_row(WriteType::Insert, &table(), "k", row(&[("a", 1)])),
      Err(DbError::RowFound(..))
    ));
    db.write_row(WriteType::Update, &table(), "k", row(&[("b", 2)]))
      .unwrap();
    assert_eq!(fields(&db.read_row(&table(), "k").unwrap().unwrap()), ["a", "b"]);
    assert!(matches!(
      db.create_user_table(&table()),
      Err(DbError::TableAlreadyExists(_))
    ));
  }

  #[test]
  fn keys_are_ordered_by_code_point() {
    let mut db = MemoryDb::new(WriteSemantics::Replace, Locations::Line);
    db.create_user_table(&table()).unwrap();
    for k in ["é", "b", "B", "a"] {
      db.write_row(WriteType::Write, &table(), k, row(&[])).unwrap();
    }
    let keys: Vec<String> = db.keys(&table()).unwrap().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["B", "a", "b", "é"]);
  }

  #[test]
  fn transactions_roll_back_and_number_commits() {
    let mut db = MemoryDb::new(WriteSemantics::Replace, Locations::Line);
    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(0)));
    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), None);
    db.create_user_table(&table()).unwrap();
    db.rollback_tx().unwrap();
    assert!(matches!(db.read_row(&table(), "k"), Err(DbError::NoSuchTable(_))));
    assert_eq!(db.begin_tx(ExecutionMode::Transactional).unwrap(), Some(TxId(0)));
    db.create_user_table(&table()).unwrap();
    db.write_row(WriteType::Write, &table(), "k", row(&[("a", 1)])).unwrap();
    let logs = db.commit_tx().unwrap();
    let domains: Vec<&str> = logs.iter().map(|l| &*l.domain).collect();
    assert_eq!(domains, ["SYS:usertables", "m_t"]);
    assert_eq!(db.begin_tx(ExecutionMode::Local).unwrap(), None);
    db.write_row(WriteType::Write, &table(), "j", row(&[])).unwrap();
    assert_eq!(db.commit_tx().unwrap().len(), 1);
    assert_eq!(db.tx_id(), TxId(1));
    assert!(db.read_row(&table(), "j").unwrap().is_none());
    assert!(matches!(db.commit_tx(), Err(DbError::NotInTx("commit"))));
  }

  #[test]
  fn rewind_and_replay_roundtrip_tables_and_rows() {
    let mut db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
    let t2 = TableName {
      name: "u".into(),
      module: ModuleName::new("m", None),
    };

    // Base tx 0: create table `t`, insert `k = 1`.
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.create_user_table(&table()).unwrap();
    db.write_row(WriteType::Insert, &table(), "k", row(&[("a", 1)]))
      .unwrap();
    db.commit_tx().unwrap();
    let base_tx = db.tx_id();
    let base_dump = db.dump_tables();

    // Fixture tx 1 & 2: update `k = 2`, insert `j = 10`, create table `u` with `x = 99`.
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.write_row(WriteType::Write, &table(), "k", row(&[("a", 2)])).unwrap();
    db.write_row(WriteType::Insert, &table(), "j", row(&[("a", 10)]))
      .unwrap();
    db.commit_tx().unwrap();
    db.begin_tx(ExecutionMode::Transactional).unwrap();
    db.create_user_table(&t2).unwrap();
    db.write_row(WriteType::Insert, &t2, "x", row(&[("v", 99)])).unwrap();
    db.commit_tx().unwrap();
    let fixture_tx = db.tx_id();
    let fixture_dump = db.dump_tables();

    // Rewind to base -> matches base dump row for row, table `u` gone.
    let seg = db.rewind(base_tx).unwrap();
    assert_eq!(db.tx_id(), base_tx);
    assert_eq!(db.dump_tables(), base_dump);
    assert!(matches!(db.read_row(&t2, "x"), Err(DbError::NoSuchTable(_))));

    // Replay fixture segment -> matches fixture dump row for row.
    db.replay(&seg).unwrap();
    assert_eq!(db.tx_id(), fixture_tx);
    assert_eq!(db.dump_tables(), fixture_dump);

    // Rewind a second time and replay again -> history was faithfully restored too!
    let seg2 = db.rewind(base_tx).unwrap();
    assert_eq!(db.dump_tables(), base_dump);
    db.replay(&seg2).unwrap();
    assert_eq!(db.dump_tables(), fixture_dump);
  }
}

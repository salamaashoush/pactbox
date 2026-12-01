//! A chain's Pact state: its database, seen through what Chainweb's block
//! handle adds to it, and the Pact 5 evaluator over it.
//!
//! Chainweb's Pact 5 database keeps a block's reads and writes in memory
//! until the block ends. Before `chainweb230Pact` its `keys` returned the
//! keys stored before the block followed by every key the block had read
//! or written so far, sorted and not deduplicated, so a key both stored
//! before the block and touched in it came back twice. The block cache
//! here records what a block touches and reproduces that list; from
//! `chainweb230Pact` on, and outside a block, `keys` is the database's.
//!
//! Defpacts are kept under Chainweb's key for them, not Pact's.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_db::{
  DbError, DefPactState, ExecutionMode, LegacyNatives, MemoryDb, MemorySegment, Namespace, PactDb, RowData,
  StoredModule, TxId, TxLog, WriteType,
};
use kda_pact_value::{DefPactId, Hash, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, TableName, Text};
use kda_pact_vm::{Machine, SpvSupport, TxEnv};

/// What a block touched in each user table, by table name.
type Touched = BTreeMap<TableName, BTreeSet<Text>>;

#[derive(Debug, Default)]
struct BlockCache {
  /// Whether a block is open with the pre-`chainweb230Pact` `keys`.
  duplicate_keys: bool,
  /// Rows read (and found) or written by the block's committed
  /// transactions.
  committed: Touched,
  /// Rows touched by the open transaction.
  pending: Touched,
  /// Keys the block created, absent before it.
  created: Touched,
  pending_created: Touched,
  mode: Option<ExecutionMode>,
}

impl BlockCache {
  fn touch(&mut self, table: &TableName, key: &str) {
    if self.duplicate_keys {
      self.pending.entry(table.clone()).or_default().insert(key.into());
    }
  }

  fn end_tx(&mut self, keep: bool) {
    let pending = std::mem::take(&mut self.pending);
    let created = std::mem::take(&mut self.pending_created);
    if keep {
      for (table, keys) in pending {
        self.committed.entry(table).or_default().extend(keys);
      }
      for (table, keys) in created {
        self.created.entry(table).or_default().extend(keys);
      }
    }
    self.mode = None;
  }
}

/// Chainweb keeps a defpact under `PactId "<id>"`, Haskell's `show` of
/// Pact 4's id, which Pact 4 wrote and Pact 5 kept (`convPactId`): rows
/// a snapshot holds are found under it, and a write's log names it, so it
/// enters the command's log hash.
fn stored_defpact_id(id: &DefPactId) -> DefPactId {
  DefPactId(format!("PactId \"{}\"", id.0).into())
}

/// The database as Chainweb's block handle presents it. Each engine holds
/// a handle to the one database.
#[derive(Clone)]
struct BlockDb {
  inner: Rc<RefCell<Box<dyn PactDb>>>,
  cache: Rc<RefCell<BlockCache>>,
}

impl PactDb for BlockDb {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    let id = self.inner.borrow_mut().begin_tx(mode)?;
    let mut cache = self.cache.borrow_mut();
    cache.pending.clear();
    cache.pending_created.clear();
    cache.mode = Some(mode);
    Ok(id)
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    let logs = self.inner.borrow_mut().commit_tx()?;
    let mut cache = self.cache.borrow_mut();
    let keep = cache.mode == Some(ExecutionMode::Transactional);
    cache.end_tx(keep);
    Ok(logs)
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.inner.borrow_mut().rollback_tx()?;
    self.cache.borrow_mut().end_tx(false);
    Ok(())
  }

  fn tx_id(&self) -> TxId {
    self.inner.borrow().tx_id()
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    self.inner.borrow_mut().begin_scope()
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    self.inner.borrow_mut().begin_scope_at(at)
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    self.inner.borrow_mut().discard_scope()
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    self.inner.borrow_mut().commit_scope()
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    self.inner.borrow_mut().rewind_scope(at)
  }

  fn compact_before(&mut self, at: TxId) -> Result<u64, DbError> {
    self.inner.borrow_mut().compact_before(at)
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    self.inner.borrow_mut().create_user_table(table)
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    let row = self.inner.borrow_mut().read_row(table, key)?;
    if row.is_some() {
      self.cache.borrow_mut().touch(table, key);
    }
    Ok(row)
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    let duplicate_keys = self.cache.borrow().duplicate_keys;
    let new = duplicate_keys
      && {
        let cache = self.cache.borrow();
        let seen = |t: &Touched| t.get(table).is_some_and(|k| k.contains(key));
        !seen(&cache.created) && !seen(&cache.pending_created) && !seen(&cache.committed) && !seen(&cache.pending)
      }
      && self.inner.borrow_mut().read_row(table, key)?.is_none();
    self.inner.borrow_mut().write_row(wt, table, key, row)?;
    let mut cache = self.cache.borrow_mut();
    cache.touch(table, key);
    if new {
      cache
        .pending_created
        .entry(table.clone())
        .or_default()
        .insert(key.into());
    }
    Ok(())
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    let keys = self.inner.borrow_mut().keys(table)?;
    let cache = self.cache.borrow();
    if !cache.duplicate_keys {
      return Ok(keys);
    }
    let in_block = |t: &Touched| t.get(table).into_iter().flatten().cloned().collect::<Vec<_>>();
    let created: BTreeSet<Text> = in_block(&cache.created)
      .into_iter()
      .chain(in_block(&cache.pending_created))
      .collect();
    let mut all: Vec<Text> = keys.into_iter().filter(|k| !created.contains(k)).collect();
    let touched: BTreeSet<Text> = in_block(&cache.committed)
      .into_iter()
      .chain(in_block(&cache.pending))
      .collect();
    all.extend(touched);
    all.sort();
    Ok(all)
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.inner.borrow_mut().read_keyset(name)
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.inner.borrow_mut().write_keyset(name, keyset)
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    self.inner.borrow_mut().read_module(name)
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.inner.borrow_mut().write_module(name, data)
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self.inner.borrow_mut().module_names()
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.inner.borrow_mut().read_module_source(name, hash)
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.inner.borrow_mut().write_module_source(name, hash, code)
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.inner.borrow_mut().read_namespace(name)
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.inner.borrow_mut().write_namespace(namespace)
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.inner.borrow_mut().read_defpact(&stored_defpact_id(id))
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.inner.borrow_mut().write_defpact(&stored_defpact_id(id), state)
  }

  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    self.inner.borrow_mut().set_legacy_natives(natives)
  }

  fn clone_memory(&self) -> Option<MemoryDb> {
    self.inner.borrow().clone_memory()
  }

  fn rewind_memory(&mut self, at: TxId) -> Result<Option<MemorySegment>, DbError> {
    let seg = self.inner.borrow_mut().rewind_memory(at)?;
    if seg.is_some() {
      *self.cache.borrow_mut() = BlockCache::default();
    }
    Ok(seg)
  }

  fn replay_memory(&mut self, segment: &MemorySegment) -> Result<bool, DbError> {
    let ok = self.inner.borrow_mut().replay_memory(segment)?;
    if ok {
      *self.cache.borrow_mut() = BlockCache::default();
    }
    Ok(ok)
  }
}

/// A chain's Pact state: its database and the Pact 5 evaluator over it.
pub struct PactState {
  machine: Machine,
  db: BlockDb,
  spv: Option<Rc<dyn SpvSupport>>,
}

impl PactState {
  #[must_use]
  pub fn new(db: Box<dyn PactDb>) -> Self {
    let db = BlockDb {
      inner: Rc::new(RefCell::new(db)),
      cache: Rc::new(RefCell::new(BlockCache::default())),
    };
    Self {
      machine: Machine::new(Box::new(db.clone()), TxEnv::new(Hash(Vec::new().into()))),
      db,
      spv: None,
    }
  }

  pub fn machine(&mut self) -> &mut Machine {
    &mut self.machine
  }

  pub fn db(&mut self) -> &mut dyn PactDb {
    self.machine.db_mut()
  }

  /// An independent clone of the underlying in-memory database, if this state
  /// is backed by [`MemoryDb`].
  #[must_use]
  pub fn clone_memory(&self) -> Option<MemoryDb> {
    self.db.inner.borrow().clone_memory()
  }

  /// Permanently rewinds an in-memory database to `at`, returning the undone
  /// writes for [`PactState::replay_memory`], or `Ok(None)` for non-memory
  /// backends.
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, `at` is in the future, or history is off.
  pub fn rewind_memory(&mut self, at: TxId) -> Result<Option<MemorySegment>, DbError> {
    self.db.rewind_memory(at)
  }

  /// Fast-forwards an in-memory database using a segment returned by
  /// [`PactState::rewind_memory`].
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, or the database is not at the segment's
  /// starting transaction id.
  pub fn replay_memory(&mut self, segment: &MemorySegment) -> Result<bool, DbError> {
    self.db.replay_memory(segment)
  }

  /// SPV verification for the block being run: proofs must lead to a
  /// header in the chain's history up to the block's parent.
  pub fn set_spv(&mut self, spv: Rc<dyn SpvSupport>) {
    self.machine.set_spv(Rc::clone(&spv));
    self.spv = Some(spv);
  }

  #[must_use]
  pub fn spv(&self) -> Option<&Rc<dyn SpvSupport>> {
    self.spv.as_ref()
  }

  /// Opens a block. `duplicate_keys` selects `keys` as Chainweb's Pact 5
  /// database answered it before `chainweb230Pact`.
  pub fn begin_block(&mut self, duplicate_keys: bool) {
    *self.db.cache.borrow_mut() = BlockCache {
      duplicate_keys,
      ..BlockCache::default()
    };
  }

  /// Closes the block: what it touched no longer matters.
  pub fn end_block(&mut self) {
    *self.db.cache.borrow_mut() = BlockCache::default();
  }

  /// Where the block in progress stands, inside a scope, to come back to
  /// with [`PactState::rewind`].
  pub fn mark(&mut self) -> Mark {
    let cache = self.db.cache.borrow();
    Mark {
      tx_id: self.db.tx_id(),
      committed: cache.committed.clone(),
      created: cache.created.clone(),
    }
  }

  /// Undoes what the block's transactions committed since `mark`, the
  /// rows they touched included.
  ///
  /// # Errors
  ///
  /// No scope open, a transaction open, or the database failing.
  pub fn rewind(&mut self, mark: Mark) -> Result<(), DbError> {
    self.db.rewind_scope(mark.tx_id)?;
    let mut cache = self.db.cache.borrow_mut();
    cache.committed = mark.committed;
    cache.created = mark.created;
    Ok(())
  }
}

/// A point in a block in progress ([`PactState::mark`]).
pub struct Mark {
  tx_id: TxId,
  committed: Touched,
  created: Touched,
}

#[cfg(test)]
mod tests {
  use kda_pact_db::{MemoryDb, WriteSemantics};
  use kda_pact_ir::Locations;
  use kda_pact_value::{Field, Object, PactValue};

  use super::*;

  fn table() -> TableName {
    TableName {
      name: "t".into(),
      module: ModuleName::new("m", None),
    }
  }

  fn row(n: i64) -> RowData {
    Arc::new(Object::from_fields([(
      Field("n".into()),
      PactValue::Integer(kda_pact_num::Integer::from(n)),
    )]))
  }

  fn tx(state: &mut PactState, mode: ExecutionMode, f: impl FnOnce(&mut dyn PactDb), keep: bool) {
    let db = state.db();
    db.begin_tx(mode).expect("begin");
    f(db);
    if keep {
      db.commit_tx().expect("commit");
    } else {
      db.rollback_tx().expect("rollback");
    }
  }

  #[test]
  fn defpacts_are_kept_under_chainwebs_key() {
    let mut state = PactState::new(Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)));
    let db = state.db();
    db.begin_tx(ExecutionMode::Transactional).expect("begin");
    db.write_defpact(&DefPactId("abc".into()), DefPactState::Completed)
      .expect("write");
    let logs = db.commit_tx().expect("commit");
    assert_eq!(&*logs[0].key, "PactId \"abc\"");
    assert!(matches!(
      db.read_defpact(&DefPactId("abc".into())),
      Ok(Some(DefPactState::Completed))
    ));
  }

  #[test]
  fn keys_before_chainweb230_repeat_what_the_block_touched() {
    let db = MemoryDb::new(WriteSemantics::Merge, Locations::Line);
    let mut state = PactState::new(Box::new(db));
    let t = table();
    tx(
      &mut state,
      ExecutionMode::Transactional,
      |db| {
        db.create_user_table(&t).expect("table");
        for (k, n) in [("a", 1), ("b", 2), ("c", 3)] {
          db.write_row(WriteType::Insert, &t, k, row(n)).expect("write");
        }
      },
      true,
    );

    state.begin_block(true);
    tx(
      &mut state,
      ExecutionMode::Transactional,
      |db| {
        db.read_row(&t, "a").expect("read");
        db.write_row(WriteType::Insert, &t, "d", row(4)).expect("write");
        db.read_row(&t, "missing").expect("read");
      },
      true,
    );
    tx(
      &mut state,
      ExecutionMode::Transactional,
      |db| {
        db.write_row(WriteType::Update, &t, "b", row(5)).expect("write");
      },
      false,
    );
    let keys = state.db().keys(&t).expect("keys");
    assert_eq!(keys, ["a", "a", "b", "c", "d"].map(Text::from));
    state.end_block();
    assert_eq!(state.db().keys(&t).expect("keys"), ["a", "b", "c", "d"].map(Text::from));

    state.begin_block(false);
    tx(
      &mut state,
      ExecutionMode::Transactional,
      |db| {
        db.read_row(&t, "a").expect("read");
      },
      true,
    );
    assert_eq!(state.db().keys(&t).expect("keys"), ["a", "b", "c", "d"].map(Text::from));
  }
}

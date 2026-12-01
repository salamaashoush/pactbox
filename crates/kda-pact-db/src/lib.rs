//! Pact's storage interface: the domains the reference persists (user
//! tables, keysets, modules and their sources, namespaces, defpact state),
//! transactions over them with their write logs, and an in-memory backend.

pub mod codec;
mod data;
mod memory;

use kda_pact_crypto::PactHash;
use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};

pub use kda_pact_ir::cbor::LegacyNatives;

pub use data::{
  DefPactContinuation, DefPactExec, DefRef, DefView, Namespace, NestedDefPactExec, Provenance, StoredModule, Yield,
};
pub use memory::{MemoryDb, MemorySegment, WriteSemantics};

/// [`PactDb::begin_scope_at`]'s refusal of an id the database has not
/// reached.
#[must_use]
pub fn future_tx_id(at: TxId, current: TxId) -> DbError {
  DbError::Backend(format!("cannot read as of transaction {}: the next is {}", at.0, current.0).into())
}

/// A user table row: an object keyed by field name.
pub type RowData = std::sync::Arc<Object>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TxId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionMode {
  /// Commits persist and advance the transaction id.
  Transactional,
  /// Commits are rolled back, as for `/local`.
  Local,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteType {
  /// Fails if the row exists.
  Insert,
  /// Fails if the row is missing; the new fields are merged over the old.
  Update,
  /// Inserts or overwrites, see [`WriteSemantics`].
  Write,
}

/// One logged write: the domain's rendered table name, the row key, and
/// the bytes the write stored (for a table creation, the stable JSON of its
/// module, which nothing stores).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TxLog {
  pub domain: Text,
  pub key: Text,
  pub value: Vec<u8>,
}

/// `hashTxLogs`: Blake2b-256 over `"D" domain "K" key "V" value` for each
/// log in order, the `logs` field of a command result.
#[must_use]
pub fn hash_tx_logs(logs: &[TxLog]) -> PactHash {
  let mut preimage = Vec::new();
  for log in logs {
    preimage.push(b'D');
    preimage.extend_from_slice(log.domain.as_bytes());
    preimage.push(b'K');
    preimage.extend_from_slice(log.key.as_bytes());
    preimage.push(b'V');
    preimage.extend_from_slice(&log.value);
  }
  PactHash::of(&preimage)
}

/// The reference's `DbOpError`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbError {
  WriteError,
  RowReadDecodeFailure(Text),
  RowFound(TableName, Text),
  NoRowFound(TableName, Text),
  NoSuchTable(TableName),
  TableAlreadyExists(TableName),
  TxAlreadyBegun(Text),
  NotInTx(&'static str),
  OpDisallowed,
  MultipleRowsReturnedFromSingleWrite,
  /// The storage engine itself failed (an I/O error, a corrupt file, a
  /// statement it rejected). The reference lets such an exception escape
  /// as an unknown exception.
  Backend(Text),
}

/// A user table's storage name, `ns.module_table`.
#[must_use]
pub fn render_table_name(t: &TableName) -> Text {
  format!("{}_{}", t.module, t.name).into()
}

/// A stored defpact: running between steps, or finished.
#[derive(Clone, Debug)]
pub enum DefPactState {
  Active(DefPactExec),
  /// The reference's `Nothing` record, written by a last or rollback step.
  Completed,
}

/// The storage interface the evaluator runs against.
///
/// Reads and writes are allowed outside a transaction and are logged under
/// the current transaction id. Every write appends a [`TxLog`] carrying the
/// bytes the reference stores for it.
///
/// # Errors
///
/// What both backends raise: `RowFound` for an insert over an existing
/// row, `NoRowFound` for an update of a missing one, and
/// `RowReadDecodeFailure` for a stored value neither the Pact 4 nor the
/// CBOR format decodes. Beyond those each follows its reference
/// counterpart. [`MemoryDb`], the REPL's database, fails a read, write or
/// `keys` on a table never created with `NoSuchTable`, a second creation
/// with `TableAlreadyExists`, and a commit or rollback outside a
/// transaction with `NotInTx`. The SQLite backend has neither table check:
/// a missing table, a nested begin and a rollback outside a transaction
/// are SQLite's own errors, `Backend`, as is any other failure of the
/// storage engine; a row SQLite refuses to insert is `WriteError`.
pub trait PactDb {
  /// Starts a transaction and returns the id its commit takes: `Some` in
  /// `Transactional` mode, `None` in `Local` mode, whose commit takes none.
  /// A begin while a transaction is open is refused by each backend as its
  /// reference counterpart refuses it: [`MemoryDb`] answers `None`, the
  /// SQLite backend fails.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError>;
  /// Ends the transaction and returns its logs in write order, which the
  /// result's log hash ([`hash_tx_logs`]) is taken over. `Transactional`
  /// mode keeps the writes and advances the id; `Local` mode discards them
  /// and still returns their logs.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError>;
  /// Discards the transaction's writes and logs.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn rollback_tx(&mut self) -> Result<(), DbError>;
  /// The id the next commit will receive.
  fn tx_id(&self) -> TxId;
  /// Opens a scope outside any transaction: transactions committed inside
  /// it are kept only until [`PactDb::discard_scope`], which undoes all of
  /// them and restores the transaction id. Chainweb runs a preflight's gas
  /// purchase, payload and redemption so, each its own transaction, in a
  /// block it then throws away.
  ///
  /// # Errors
  ///
  /// A transaction or scope already open, or the backend failing.
  fn begin_scope(&mut self) -> Result<(), DbError>;
  /// Opens a scope as [`PactDb::begin_scope`] does, over the database as
  /// it stood before transaction `at`: what later transactions wrote, the
  /// tables they created and the modules they upgraded are gone until
  /// [`PactDb::discard_scope`], and the scope's first commit takes `at`.
  /// Chainweb's `/local` with `rewindDepth` reads so from an earlier block.
  ///
  /// # Errors
  ///
  /// As [`PactDb::begin_scope`]; an `at` past the current id; or, other
  /// than at the current id, a database that keeps no history.
  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError>;
  /// Undoes everything since [`PactDb::begin_scope`] or
  /// [`PactDb::begin_scope_at`].
  ///
  /// # Errors
  ///
  /// No scope open, a transaction still open, or the backend failing.
  fn discard_scope(&mut self) -> Result<(), DbError>;
  /// Keeps everything committed since [`PactDb::begin_scope`] or
  /// [`PactDb::begin_scope_at`], closing the scope: a scope opened at an
  /// earlier transaction makes that rewind and the transactions run on top
  /// of it permanent.
  ///
  /// # Errors
  ///
  /// No scope open, a transaction still open, or the backend failing.
  fn commit_scope(&mut self) -> Result<(), DbError>;
  /// Inside an open scope, undoes the transactions committed in it from
  /// `at` on, so that the next commit takes `at` again. Chainweb drops a
  /// command from a block it builds so when the command cannot pay for
  /// its gas or runs out of time, keeping the commands before it.
  ///
  /// # Errors
  ///
  /// No scope open, a transaction open, an `at` the scope did not commit,
  /// or the backend failing.
  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError>;
  /// Compacts superseded rows written before `at` in place, keeping only
  /// the latest row per key before `at`. Returns the number of rows
  /// dropped; backends that do not compact on disk return `0`.
  ///
  /// # Errors
  ///
  /// A transaction or scope open, or the backend failing.
  fn compact_before(&mut self, _at: TxId) -> Result<u64, DbError> {
    Ok(0)
  }

  /// # Errors
  ///
  /// See the trait.
  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError>;
  /// Row keys in ascending order.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError>;

  /// # Errors
  ///
  /// See the trait.
  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError>;

  /// A stored module and the size, in bytes, the backend read for it, which
  /// prices the load.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(std::sync::Arc<StoredModule>, u64)>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_module(&mut self, name: &ModuleName, data: std::sync::Arc<StoredModule>) -> Result<(), DbError>;
  /// Every stored module name, ascending by rendered name.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError>;

  /// # Errors
  ///
  /// See the trait.
  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError>;

  /// # Errors
  ///
  /// See the trait.
  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError>;

  /// Selects the natives a module Pact 4 stored may name when
  /// [`PactDb::read_module`] reads it as Pact 5 does: Chainweb hides
  /// `hash-keccak256` and `hash-poseidon` before its `chainweb228Pact`
  /// fork, so a module naming either does not decode there. It is set
  /// between transactions, per block, and a module decoded under one
  /// setting is never served under the other. The default is
  /// [`LegacyNatives::All`]; a backend that never holds a module Pact 4
  /// stored, as the in-memory one, has nothing the setting changes.
  ///
  /// # Errors
  ///
  /// A transaction open.
  fn set_legacy_natives(&mut self, natives: LegacyNatives) -> Result<(), DbError> {
    let _ = natives;
    Ok(())
  }

  /// An independent clone of this database when it is backed by [`MemoryDb`].
  fn clone_memory(&self) -> Option<MemoryDb> {
    None
  }

  /// Permanently rewinds an in-memory database to `at`, returning the undone
  /// writes for [`PactDb::replay_memory`]. Returns `Ok(None)` for backends
  /// that do not support in-memory rewind.
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, `at` is in the future, or history is off.
  fn rewind_memory(&mut self, _at: TxId) -> Result<Option<MemorySegment>, DbError> {
    Ok(None)
  }

  /// Replays a [`MemorySegment`] returned by [`PactDb::rewind_memory`],
  /// fast-forwarding the database to the segment's end transaction id. Returns
  /// `Ok(false)` for non-memory backends.
  ///
  /// # Errors
  ///
  /// A transaction or scope is open, or the database is not at
  /// `segment.start_tx_id()`.
  fn replay_memory(&mut self, _segment: &MemorySegment) -> Result<bool, DbError> {
    Ok(false)
  }
}

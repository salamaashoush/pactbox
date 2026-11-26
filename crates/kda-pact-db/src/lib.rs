//! Pact's storage interface: the domains the reference persists (user
//! tables, keysets, modules and their sources, namespaces, defpact state),
//! transactions over them with their write logs, and an in-memory backend.

mod data;
mod memory;

use kda_pact_value::{DefPactId, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, Object, TableName, Text};

pub use data::{
  DefPactContinuation, DefPactExec, DefRef, DefView, Namespace, NestedDefPactExec, Provenance, StoredModule, Yield,
};
pub use memory::{MemoryDb, WriteSemantics};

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

/// One logged write, in the domain's rendered table name and row key.
#[derive(Clone, Debug)]
pub struct TxLog {
  pub domain: Text,
  pub key: Text,
  pub value: TxLogValue,
}

/// The value a write stored. Backends that persist bytes encode it with the
/// reference's storage codec; the in-memory backend keeps it as a value.
#[derive(Clone, Debug)]
pub enum TxLogValue {
  Row(RowData),
  KeySet(KeySet),
  Module(std::sync::Arc<StoredModule>),
  ModuleSource(Text),
  Namespace(Namespace),
  DefPact(DefPactState),
  /// A table creation, recorded under `SYS:usertables` with its module.
  UserTable(ModuleName),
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
/// Reads and writes are allowed outside a transaction, as in the reference's
/// in-memory database; a backend that requires one reports `NotInTx`.
///
/// # Errors
///
/// Every operation fails with the backend's [`DbError`]: a missing user
/// table (`NoSuchTable`), an insert over an existing row (`RowFound`), an
/// update of a missing one (`NoRowFound`), an existing table
/// (`TableAlreadyExists`), transaction control without a transaction
/// (`NotInTx`), or an undecodable stored value.
pub trait PactDb {
  /// Starts a transaction. `None` when one is already open (the reference's
  /// in-memory database) rather than an error.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError>;
  /// Ends the transaction and returns its logs in write order. In `Local`
  /// mode the writes are discarded.
  ///
  /// # Errors
  ///
  /// See the trait.
  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError>;
  /// # Errors
  ///
  /// See the trait.
  fn rollback_tx(&mut self) -> Result<(), DbError>;
  /// The id the next commit will receive.
  fn tx_id(&self) -> TxId;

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
}

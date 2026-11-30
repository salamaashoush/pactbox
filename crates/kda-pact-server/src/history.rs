//! Every command result the server has recorded, by request key: the
//! reference's `SYS:PactServiceHistory` table, kept in the Pact database
//! file so a restarted server still answers for, and refuses to rerun,
//! earlier requests.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use kda_pact_crypto::PactHash;
use rusqlite::Connection;

/// A result's JSON, stored and served as written.
pub(crate) type ResultJson = Arc<str>;

/// The results handlers read. Only the executor writes.
#[derive(Debug, Default)]
pub(crate) struct History {
  results: RwLock<HashMap<PactHash, ResultJson>>,
}

impl History {
  pub(crate) fn get(&self, key: &PactHash) -> Option<ResultJson> {
    self
      .results
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .get(key)
      .cloned()
  }

  pub(crate) fn contains(&self, key: &PactHash) -> bool {
    self
      .results
      .read()
      .unwrap_or_else(PoisonError::into_inner)
      .contains_key(key)
  }

  fn insert(&self, key: PactHash, json: ResultJson) {
    self
      .results
      .write()
      .unwrap_or_else(PoisonError::into_inner)
      .insert(key, json);
  }
}

/// The executor's side: where results are persisted, if anywhere.
pub(crate) struct HistoryWriter {
  history: Arc<History>,
  table: Option<Connection>,
}

impl HistoryWriter {
  pub(crate) fn in_memory(history: Arc<History>) -> Self {
    Self { history, table: None }
  }

  /// Opens the history table in the database at `path` and loads every
  /// result it holds.
  pub(crate) fn open(history: Arc<History>, path: &Path) -> rusqlite::Result<Self> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
      "PRAGMA journal_mode = WAL;\n\
       PRAGMA synchronous = NORMAL;\n\
       PRAGMA busy_timeout = 5000;\n\
       CREATE TABLE IF NOT EXISTS \"SYS:PactServiceHistory\"  (reqkey TEXT PRIMARY KEY,   cmddata BLOB)",
    )?;
    {
      let mut stmt = conn.prepare("SELECT reqkey, cmddata FROM \"SYS:PactServiceHistory\"")?;
      let mut rows = stmt.query([])?;
      while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let data: Vec<u8> = row.get(1)?;
        if let (Some(key), Ok(json)) = (PactHash::parse(&key), String::from_utf8(data)) {
          history.insert(key, json.into());
        }
      }
    }
    Ok(Self {
      history,
      table: Some(conn),
    })
  }

  /// Records a result unless its key already has one; `Ok(false)` if it
  /// had.
  pub(crate) fn insert(&self, key: PactHash, json: ResultJson) -> rusqlite::Result<bool> {
    if self.history.contains(&key) {
      return Ok(false);
    }
    if let Some(conn) = &self.table {
      conn
        .prepare_cached("INSERT INTO \"SYS:PactServiceHistory\" (reqkey, cmddata) values (?,?)")?
        .execute(rusqlite::params![key.to_text(), json.as_bytes()])?;
    }
    self.history.insert(key, json);
    Ok(true)
  }
}

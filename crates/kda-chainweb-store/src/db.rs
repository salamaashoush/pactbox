//! Thread-safe access to `blocks.sqlite`: one serialized writer connection and
//! a pool of concurrent read-only WAL connections for file-backed stores, or
//! a single mutex-guarded connection for in-memory stores.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, OpenFlags};

use crate::StoreError;

const MAX_READERS: usize = 32;

#[derive(Clone)]
pub(crate) struct BlocksDb(Arc<Inner>);

enum Inner {
  File {
    path: PathBuf,
    writer: Mutex<Connection>,
    readers: Mutex<Vec<Connection>>,
  },
  Memory(Mutex<Connection>),
}

impl BlocksDb {
  pub(crate) fn file(path: PathBuf, writer: Connection) -> Self {
    Self(Arc::new(Inner::File {
      path,
      writer: Mutex::new(writer),
      readers: Mutex::new(Vec::new()),
    }))
  }

  pub(crate) fn memory(conn: Connection) -> Self {
    Self(Arc::new(Inner::Memory(Mutex::new(conn))))
  }

  /// Opens a fresh read-only WAL connection to `path` with `busy_timeout`
  /// and `query_only = ON`.
  pub(crate) fn open_readonly(path: &Path) -> Result<Connection, StoreError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(path, flags)?;
    conn.execute_batch("PRAGMA busy_timeout = 10000; PRAGMA query_only = ON;")?;
    Ok(conn)
  }

  /// Runs a read-only query. For file-backed stores, checks out a pooled
  /// read-only WAL connection so concurrent readers run in parallel without
  /// blocking each other or the writer.
  pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
    match &*self.0 {
      Inner::File { path, readers, .. } => {
        let conn = {
          let mut pool = readers.lock().unwrap_or_else(PoisonError::into_inner);
          pool.pop()
        };
        let conn = match conn {
          Some(c) => c,
          None => Self::open_readonly(path)?,
        };
        let result = f(&conn);
        let mut pool = readers.lock().unwrap_or_else(PoisonError::into_inner);
        if pool.len() < MAX_READERS {
          pool.push(conn);
        }
        result
      },
      Inner::Memory(conn) => {
        let guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&guard)
      },
    }
  }

  /// Runs a write operation on the serialized writer connection.
  pub(crate) fn write<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
    match &*self.0 {
      Inner::File { writer, .. } => {
        let guard = writer.lock().unwrap_or_else(PoisonError::into_inner);
        f(&guard)
      },
      Inner::Memory(conn) => {
        let guard = conn.lock().unwrap_or_else(PoisonError::into_inner);
        f(&guard)
      },
    }
  }

  /// Runs `f` inside a single `SAVEPOINT store` on the writer connection:
  /// all its writes commit or none do.
  pub(crate) fn atomically<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
    self.write(|conn| {
      conn.execute_batch("SAVEPOINT store")?;
      match f(conn) {
        Ok(t) => {
          conn.execute_batch("RELEASE store")?;
          Ok(t)
        },
        Err(e) => {
          let _ = conn.execute_batch("ROLLBACK TO store; RELEASE store");
          Err(e)
        },
      }
    })
  }
}

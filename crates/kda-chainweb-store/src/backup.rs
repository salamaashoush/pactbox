//! Backups of a running store, as chainweb-node's backup API makes them
//! (`Chainweb.Backup`): the block store first, then each chain's Pact
//! database, into a directory that is itself a store, so the store opens
//! it as it opens its own directory.
//!
//! The block store is copied as of one moment (`VACUUM INTO`, a read
//! transaction, so the node keeps running). A chain's Pact database is
//! copied while the chain's state is closed, and its branch in the copy is
//! then brought to the branch the database was copied at: the blocks the
//! chain ran since the block store was copied, with their payloads, join
//! the copy's branch, and blocks a reorganisation took off leave it. Each
//! chain's state and branch in the copy therefore agree, as the store needs
//! when it opens a chain (it resets the state to the head's ending
//! transaction id).
//!
//! Without the Pact databases a backup holds the headers, payloads and the
//! cut the node followed, and no branch: a node opening it starts each
//! chain again, from its genesis block or a snapshot, and runs the stored
//! blocks.

use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::{BLOCKS, Store, StoreError, chain_file, decode_header};

impl Store {
  /// Copies the block store into `to`, a directory created for it; with
  /// `pact` false, without the branches, whose Pact state the backup will
  /// not hold.
  ///
  /// # Errors
  ///
  /// A store held in memory, a backup already in `to`, or SQLite failing.
  pub fn backup_blocks(&self, to: &Path, pact: bool) -> Result<(), StoreError> {
    if self.dir.is_none() {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    }
    fs::create_dir_all(to).map_err(|e| StoreError::Corrupt(format!("{}: {e}", to.display())))?;
    let target = to.join(BLOCKS);
    self
      .conn
      .execute("VACUUM INTO ?", [target.to_string_lossy().as_ref()])?;
    if !pact {
      let copy = Connection::open(&target)?;
      copy.execute_batch("DELETE FROM branch; DELETE FROM transactions;")?;
    }
    Ok(())
  }

  /// Copies `chain`'s Pact database into `to`, whose block store
  /// [`Store::backup_blocks`] made, and brings the copy's branch of the
  /// chain to the store's. The chain's state must be closed: its database
  /// is held with an exclusive lock while open.
  ///
  /// # Errors
  ///
  /// A store held in memory, no block store in `to`, or SQLite failing.
  pub fn backup_chain(&self, chain: kda_chainweb_version::ChainId, to: &Path) -> Result<(), StoreError> {
    let Some(dir) = &self.dir else {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    };
    let blocks = to.join(BLOCKS);
    if !blocks.exists() {
      return Err(StoreError::Corrupt(format!("no block store in {}", to.display())));
    }
    let live = Connection::open(dir.join(chain_file(chain)))?;
    live.execute("VACUUM INTO ?", [to.join(chain_file(chain)).to_string_lossy().as_ref()])?;
    drop(live);
    self
      .conn
      .execute("ATTACH DATABASE ? AS backup", [blocks.to_string_lossy().as_ref()])?;
    let synced = self.atomically(|| self.sync_backup_branch(chain));
    self.conn.execute_batch("DETACH DATABASE backup")?;
    synced
  }

  /// The attached backup's branch of `chain` made the store's, with the
  /// headers and payloads of blocks it lacks.
  fn sync_backup_branch(&self, chain: kda_chainweb_version::ChainId) -> Result<(), StoreError> {
    let mut missing = self.conn.prepare(
      "SELECT h.header FROM main.branch b JOIN main.headers h ON h.hash = b.hash \
       WHERE b.chain = ?1 AND NOT EXISTS (SELECT 1 FROM backup.headers c WHERE c.hash = b.hash)",
    )?;
    let headers = missing
      .query_map([chain.0], |r| r.get::<_, Vec<u8>>(0))?
      .map(|b| decode_header(&b?))
      .collect::<Result<Vec<_>, _>>()?;
    for h in headers {
      self.conn.execute(
        "INSERT OR IGNORE INTO backup.headers SELECT * FROM main.headers WHERE hash = ?",
        [&h.hash().0[..]],
      )?;
      let has_payload: Option<i64> = self
        .conn
        .query_row(
          "SELECT 1 FROM backup.payloads WHERE hash = ?",
          [&h.payload_hash().0[..]],
          |r| r.get(0),
        )
        .optional()?;
      if has_payload.is_none() {
        self.conn.execute(
          "INSERT OR IGNORE INTO backup.payloads SELECT * FROM main.payloads WHERE hash = ?",
          [&h.payload_hash().0[..]],
        )?;
      }
    }
    for table in ["branch", "transactions"] {
      self
        .conn
        .execute(&format!("DELETE FROM backup.{table} WHERE chain = ?"), params![chain.0])?;
      self.conn.execute(
        &format!("INSERT INTO backup.{table} SELECT * FROM main.{table} WHERE chain = ?"),
        params![chain.0],
      )?;
    }
    Ok(())
  }
}

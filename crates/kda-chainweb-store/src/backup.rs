//! Non-blocking WAL backups of a running store, as chainweb-node's backup API
//! makes them (`Chainweb.Backup`): the block store first, then each chain's
//! Pact database, into a directory that is itself a store, so the store opens
//! it as it opens its own directory.
//!
//! Both `blocks.sqlite` and every `chain-<id>.sqlite` run in WAL mode, so
//! `VACUUM INTO` runs over a read-only connection without closing any chain
//! database or pausing block execution, mining, or HTTP/P2P requests. After
//! copying a chain's database, the backup copy is reset to the exact
//! `end_tx_id` of the head observed before the copy (retrying if a reorg
//! replaced that head mid-copy), and the backup's `blocks.sqlite` branch for
//! that chain is brought to the same height.

use std::fs;
use std::path::Path;

use kda_chainweb_version::ChainId;
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use crate::{BLOCKS, Store, StoreError, chain_file, decode_header, int};

/// Maximum retries when a reorg replaces the observed chain head during
/// `VACUUM INTO`.
const BACKUP_RETRIES: usize = 5;

/// Opens a read-only WAL connection suitable as the source of `VACUUM INTO`
/// (which reads only from the source DB while writing to the destination file,
/// so `PRAGMA query_only = ON` cannot be set).
fn open_source(path: &Path) -> Result<Connection, StoreError> {
  let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
  conn.execute_batch("PRAGMA busy_timeout = 10000;")?;
  Ok(conn)
}

impl Store {
  /// Copies the block store into `to`, a directory created for it; with
  /// `pact` false, without the branches, whose Pact state the backup will
  /// not hold. Runs over a read-only WAL connection so live reads and writes
  /// are never blocked.
  ///
  /// # Errors
  ///
  /// A store held in memory, a backup already in `to`, or SQLite failing.
  pub fn backup_blocks(&self, to: &Path, pact: bool) -> Result<(), StoreError> {
    let Some(dir) = &self.dir else {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    };
    fs::create_dir_all(to).map_err(|e| StoreError::Corrupt(format!("{}: {e}", to.display())))?;
    let target = to.join(BLOCKS);
    let ro = open_source(&dir.join(BLOCKS))?;
    ro.execute("VACUUM INTO ?", [target.to_string_lossy().as_ref()])?;
    drop(ro);
    if !pact {
      let copy = Connection::open(&target)?;
      copy.execute_batch("DELETE FROM branch; DELETE FROM transactions;")?;
    }
    Ok(())
  }

  /// Copies `chain`'s Pact database into `to`, whose block store
  /// [`Store::backup_blocks`] made, and brings the copy's branch of the
  /// chain to match the copied Pact state. Runs over read-only WAL
  /// connections so the chain stays open and serving throughout.
  ///
  /// # Errors
  ///
  /// A store held in memory, no block store in `to`, or SQLite failing.
  pub fn backup_chain(&self, chain: ChainId, to: &Path) -> Result<(), StoreError> {
    let Some(dir) = &self.dir else {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    };
    let blocks = to.join(BLOCKS);
    if !blocks.exists() {
      return Err(StoreError::Corrupt(format!("no block store in {}", to.display())));
    }
    let live_chain = dir.join(chain_file(chain));
    let target_chain = to.join(chain_file(chain));

    for attempt in 0..BACKUP_RETRIES {
      let Some((head, end_tx_id)) = self.head(chain)? else {
        return Ok(());
      };
      if target_chain.exists() {
        let _ = fs::remove_file(&target_chain);
      }
      // Snapshot the live chain database via a read-only WAL connection so
      // the chain worker never has to pause or close its handle.
      let ro = open_source(&live_chain)?;
      ro.execute("VACUUM INTO ?", [target_chain.to_string_lossy().as_ref()])?;
      drop(ro);

      // Verify no reorg replaced `head` while `VACUUM INTO` ran.
      if self.on_branch(chain, head.height())? != Some(head.clone()) {
        let _ = fs::remove_file(&target_chain);
        if attempt + 1 == BACKUP_RETRIES {
          return Err(StoreError::Corrupt(format!(
            "chain {chain} reorged repeatedly during backup"
          )));
        }
        continue;
      }

      // Trim any blocks committed to WAL after `head` so the backup chain DB
      // matches `head`'s exact `end_tx_id`.
      SqliteDb::open(&target_chain, Pragmas::Fast, Locations::Line)?.reset_to(end_tx_id)?;

      self.sync_backup_branch(&blocks, chain, head.height())?;
      return Ok(());
    }
    Ok(())
  }

  /// Brings the backup's `blocks.sqlite` branch for `chain` to match the
  /// live store up to `max_height` (inclusive), reading live `blocks.sqlite`
  /// via a read-only WAL connection and writing only to the backup file.
  fn sync_backup_branch(&self, backup_blocks: &Path, chain: ChainId, max_height: u64) -> Result<(), StoreError> {
    struct HeaderRow {
      hash: Vec<u8>,
      chain: u32,
      height: i64,
      raw: Vec<u8>,
      payload_hash: Option<Vec<u8>>,
    }
    let cap = int(max_height);
    let (branch_rows, tx_rows, headers_data) = self.db.read(|live| {
      let branch_rows: Vec<(u32, i64, Vec<u8>, Option<i64>)> = live
        .prepare("SELECT chain, height, hash, end_tx_id FROM branch WHERE chain = ?1 AND height <= ?2 ORDER BY height")?
        .query_map(params![chain.0, cap], |r| {
          Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
      let tx_rows: Vec<(u32, Vec<u8>, i64, i64)> = live
        .prepare("SELECT chain, request_key, height, position FROM transactions WHERE chain = ?1 AND height <= ?2")?
        .query_map(params![chain.0, cap], |r| {
          Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
      let headers_data: Vec<HeaderRow> = live
        .prepare(
          "SELECT h.hash, h.chain, h.height, h.header, h.payload FROM branch b \
           JOIN headers h ON h.hash = b.hash WHERE b.chain = ?1 AND b.height <= ?2",
        )?
        .query_map(params![chain.0, cap], |r| {
          Ok(HeaderRow {
            hash: r.get(0)?,
            chain: r.get(1)?,
            height: r.get(2)?,
            raw: r.get(3)?,
            payload_hash: r.get(4)?,
          })
        })?
        .collect::<Result<_, _>>()?;
      Ok((branch_rows, tx_rows, headers_data))
    })?;

    let copy = Connection::open(backup_blocks)?;
    copy.execute_batch("BEGIN")?;
    let res = (|| -> Result<(), StoreError> {
      for row in &headers_data {
        let exists: Option<i64> = copy
          .query_row("SELECT 1 FROM headers WHERE hash = ?", [row.hash.as_slice()], |r| {
            r.get(0)
          })
          .optional()?;
        if exists.is_none() {
          copy.execute(
            "INSERT OR IGNORE INTO headers (hash, chain, height, header, payload) VALUES (?, ?, ?, ?, ?)",
            params![row.hash, row.chain, row.height, row.raw, row.payload_hash],
          )?;
        }
        let header = decode_header(&row.raw)?;
        let ph = header.payload_hash();
        let has_payload: Option<i64> = copy
          .query_row("SELECT 1 FROM payloads WHERE hash = ?", [&ph.0[..]], |r| r.get(0))
          .optional()?;
        if has_payload.is_none() {
          let payload_text: Option<String> = self.db.read(|live| {
            Ok(
              live
                .query_row("SELECT payload FROM payloads WHERE hash = ?", [&ph.0[..]], |r| r.get(0))
                .optional()?,
            )
          })?;
          if let Some(text) = payload_text {
            copy.execute(
              "INSERT OR IGNORE INTO payloads (hash, payload) VALUES (?, ?)",
              params![&ph.0[..], text],
            )?;
          }
        }
      }
      copy.execute("DELETE FROM branch WHERE chain = ?", [chain.0])?;
      for (c, height, hash, end_tx_id) in &branch_rows {
        copy.execute(
          "INSERT INTO branch (chain, height, hash, end_tx_id) VALUES (?, ?, ?, ?)",
          params![c, height, hash, end_tx_id],
        )?;
      }
      copy.execute("DELETE FROM transactions WHERE chain = ?", [chain.0])?;
      for (c, req_key, height, position) in &tx_rows {
        copy.execute(
          "INSERT INTO transactions (chain, request_key, height, position) VALUES (?, ?, ?, ?)",
          params![c, req_key, height, position],
        )?;
      }
      Ok(())
    })();
    match res {
      Ok(()) => {
        copy.execute_batch("COMMIT")?;
        Ok(())
      },
      Err(e) => {
        let _ = copy.execute_batch("ROLLBACK");
        Err(e)
      },
    }
  }
}

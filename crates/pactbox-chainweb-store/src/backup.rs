//! Non-blocking hardlink backups of a running store, as chainweb-node's
//! backup API makes them (`Chainweb.Backup`): the `RocksDB` block store first
//! via an instant hardlink `Checkpoint`, then each chain's live `RocksDB` Pact
//! database via `Checkpoint`, into a directory that is itself a store.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use pactbox_chainweb_version::ChainId;
use rocksdb::{Direction, IteratorMode, WriteBatch};

use crate::db::{
  BlocksDb, CF_BRANCH, CF_BRANCH_HASH, CF_HEADERS, CF_PAYLOADS, CF_TXS, CF_TXS_HEIGHT, RocksBudget, branch_key,
  decode_branch_key, decode_branch_val, decode_tx_height_key, tx_height_key, tx_key,
};
use crate::pact::ChainDb;
use crate::{BLOCKS, Store, StoreError, chain_dir, decode_header, stage_header};

/// Maximum retries when a reorg replaces the observed chain head during
/// chain backup.
const BACKUP_RETRIES: usize = 5;

impl Store {
  /// Checkpoints the `RocksDB` block store into `to` via instant hardlinks;
  /// with `pact` false, clears the branches and transaction index whose
  /// Pact state the backup will not hold. Never blocks live reads or writes.
  ///
  /// # Errors
  ///
  /// A store held in memory, a backup already in `to`, or `RocksDB` failing.
  pub fn backup_blocks(&self, to: &Path, pact: bool) -> Result<(), StoreError> {
    if self.dir.is_none() {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    }
    fs::create_dir_all(to).map_err(|e| StoreError::Corrupt(format!("{}: {e}", to.display())))?;
    let target = to.join(BLOCKS);
    if target.exists() {
      return Err(StoreError::Corrupt(format!(
        "backup destination {} already exists",
        target.display()
      )));
    }
    self.db.checkpoint(&target)?;
    if !pact {
      let copy = BlocksDb::open(
        to.to_owned(),
        &target,
        &self.version,
        Arc::new(RocksBudget::new(false)),
        None,
      )?;
      let mut batch = WriteBatch::default();
      for cf_name in [CF_BRANCH, CF_BRANCH_HASH, CF_TXS, CF_TXS_HEIGHT] {
        let cf = copy.cf(cf_name)?;
        for item in copy.db().iterator_cf(cf, IteratorMode::Start) {
          let (k, _) = item?;
          batch.delete_cf(cf, k);
        }
      }
      copy.write_batch(batch)?;
    }
    Ok(())
  }

  /// Checkpoints `chain`'s live `RocksDB` Pact database into `to`, whose block
  /// store [`Store::backup_blocks`] made, and brings the copy's branch of the
  /// chain to match the copied Pact state. Runs via instant `RocksDB` hardlink
  /// `Checkpoint` so live block execution and `/local` never pause.
  ///
  /// # Errors
  ///
  /// A store held in memory, no block store in `to`, or `RocksDB` failing.
  pub fn backup_chain(&self, chain: ChainId, to: &Path) -> Result<(), StoreError> {
    if self.dir.is_none() {
      return Err(StoreError::Corrupt(
        "a store held in memory has no files to back up".to_owned(),
      ));
    }
    let blocks = to.join(BLOCKS);
    if !blocks.exists() {
      return Err(StoreError::Corrupt(format!("no block store in {}", to.display())));
    }
    let target_chain = to.join(chain_dir(chain));
    let chain_db = self.db.chain_db(chain)?;

    for attempt in 0..BACKUP_RETRIES {
      let Some((head, end_tx_id)) = self.head(chain)? else {
        return Ok(());
      };
      if target_chain.exists() {
        let _ = fs::remove_dir_all(&target_chain);
      }
      chain_db.checkpoint(&target_chain)?;

      if self.on_branch(chain, head.height())? != Some(head.clone()) {
        let _ = fs::remove_dir_all(&target_chain);
        if attempt + 1 == BACKUP_RETRIES {
          return Err(StoreError::Corrupt(format!(
            "chain {chain} reorged repeatedly during backup"
          )));
        }
        continue;
      }

      // Trim any blocks committed after `head` so the backup matches `end_tx_id`.
      ChainDb::open(&target_chain, &RocksBudget::new(false))?.reset_to(end_tx_id)?;
      self.sync_backup_branch(to, &blocks, chain, head.height())?;
      return Ok(());
    }
    Ok(())
  }

  /// Brings the backup's `blocks/` branch for `chain` to match the live
  /// store up to `max_height` (inclusive), reading live `RocksDB` lock-free
  /// and writing only to the backup copy.
  fn sync_backup_branch(
    &self,
    backup_root: &Path,
    backup_blocks: &Path,
    chain: ChainId,
    max_height: u64,
  ) -> Result<(), StoreError> {
    let copy = BlocksDb::open(
      backup_root.to_owned(),
      backup_blocks,
      &self.version,
      Arc::new(RocksBudget::new(false)),
      None,
    )?;
    let mut batch = WriteBatch::default();

    let prefix = chain.0.to_be_bytes();
    let copy_branch = copy.cf(CF_BRANCH)?;
    let copy_bh = copy.cf(CF_BRANCH_HASH)?;
    let copy_txs = copy.cf(CF_TXS)?;
    let copy_tx_heights = copy.cf(CF_TXS_HEIGHT)?;
    let copy_payloads = copy.cf(CF_PAYLOADS)?;

    for item in copy.db().iterator_cf(
      copy_branch,
      IteratorMode::From(&branch_key(chain, 0), Direction::Forward),
    ) {
      let (k, v) = item?;
      if k.len() != 12 || k[0..4] != prefix {
        break;
      }
      let (hash, _) = decode_branch_val(&v)?;
      batch.delete_cf(copy_branch, k);
      batch.delete_cf(copy_bh, hash.0);
    }
    let tx_start = tx_height_key(chain, 0, &[0; 32]);
    for item in copy
      .db()
      .iterator_cf(copy_tx_heights, IteratorMode::From(&tx_start, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      let (_, _, rk) = decode_tx_height_key(&k)?;
      batch.delete_cf(copy_tx_heights, k);
      batch.delete_cf(copy_txs, tx_key(chain, &rk));
    }

    let live_branch = self.db.cf(CF_BRANCH)?;
    for item in self.db.db().iterator_cf(
      live_branch,
      IteratorMode::From(&branch_key(chain, 0), Direction::Forward),
    ) {
      let (k, v) = item?;
      if k.len() != 12 || k[0..4] != prefix {
        break;
      }
      let (_, height) = decode_branch_key(&k)?;
      if height > max_height {
        break;
      }
      let (hash, _) = decode_branch_val(&v)?;
      batch.put_cf(copy_branch, &k, &v);
      batch.put_cf(copy_bh, hash.0, &k);
      if copy.get_cf(CF_HEADERS, &hash.0)?.is_none()
        && let Some(raw) = self.db.get_cf(CF_HEADERS, &hash.0)?
      {
        let header = decode_header(&raw)?;
        stage_header(&copy, &mut batch, &header)?;
        let ph = header.payload_hash();
        if copy.get_cf(CF_PAYLOADS, &ph.0)?.is_none()
          && let Some(payload) = self.db.get_cf(CF_PAYLOADS, &ph.0)?
        {
          batch.put_cf(copy_payloads, ph.0, payload);
        }
      }
    }

    let live_th = self.db.cf(CF_TXS_HEIGHT)?;
    for item in self
      .db
      .db()
      .iterator_cf(live_th, IteratorMode::From(&tx_start, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      let (_, height, rk) = decode_tx_height_key(&k)?;
      if height > max_height {
        break;
      }
      let tk = tx_key(chain, &rk);
      if let Some(tv) = self.db.get_cf(CF_TXS, &tk)? {
        batch.put_cf(copy_txs, tk, tv);
        batch.put_cf(copy_tx_heights, k, []);
      }
    }

    copy.write_batch(batch)
  }
}

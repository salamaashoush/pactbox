//! `RocksDB`-backed block store (`blocks/`) and shared memory budget across all
//! `RocksDB` instances in a [`crate::Store`].
//!
//! Every `RocksDB` instance in a store (`blocks/` plus one `chain-<id>/` per
//! running chain) shares a single LRU block [`Cache`] and
//! [`WriteBufferManager`] so total memory stays strictly bounded even with 20
//! chains running concurrently.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use pactbox_chainweb_header::BlockHash;
use pactbox_chainweb_payload::PayloadHash;
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_db::TxId;
use rocksdb::checkpoint::Checkpoint;
use rocksdb::{
  BlockBasedOptions, Cache, ColumnFamily, ColumnFamilyDescriptor, DB, DBCompressionType, Env, Options, SliceTransform,
  WriteBatch, WriteBufferManager, WriteOptions,
};
use tempfile::TempDir;

use crate::pact::ChainDb;
use crate::{BranchState, StoreError, chain_dir};

pub(crate) const CF_META: &str = "meta";
pub(crate) const CF_HEADERS: &str = "headers";
pub(crate) const CF_HEADERS_HEIGHT: &str = "headers_by_height";
pub(crate) const CF_HEADERS_PAYLOAD: &str = "headers_by_payload";
pub(crate) const CF_PAYLOADS: &str = "payloads";
pub(crate) const CF_PAYLOAD_DATA: &str = "payload_data";
pub(crate) const CF_BRANCH: &str = "branch";
pub(crate) const CF_BRANCH_HASH: &str = "branch_by_hash";
pub(crate) const CF_CUT: &str = "cut";
pub(crate) const CF_TXS: &str = "transactions";
pub(crate) const CF_TXS_HEIGHT: &str = "tx_by_height";
pub(crate) const CF_REFUSED: &str = "refused";
pub(crate) const CF_PROVIDER_PAYLOADS: &str = "provider_payloads";
pub(crate) const CF_HEADER_CANDIDATES: &str = "header_candidates";

pub(crate) const ALL_BLOCK_CFS: [&str; 14] = [
  CF_META,
  CF_HEADERS,
  CF_HEADERS_HEIGHT,
  CF_HEADERS_PAYLOAD,
  CF_PAYLOADS,
  CF_PAYLOAD_DATA,
  CF_BRANCH,
  CF_BRANCH_HASH,
  CF_CUT,
  CF_TXS,
  CF_TXS_HEIGHT,
  CF_REFUSED,
  CF_PROVIDER_PAYLOADS,
  CF_HEADER_CANDIDATES,
];

/// What `blocks/` and every `chain-<id>/` `RocksDB` of one
/// [`crate::Store`] share: one environment and its background threads, an
/// LRU block cache, and a write-buffer cap, so a chain's database adds
/// files but no threads or memory of its own.
pub(crate) struct RocksBudget {
  env: Option<Env>,
  cache: Cache,
  write_buffers: WriteBufferManager,
  file_backed: bool,
}

/// Files a chain's Pact database keeps open at once; the rest are opened
/// as read, through the shared cache.
const CHAIN_OPEN_FILES: i32 = 16;

impl RocksBudget {
  #[must_use]
  pub(crate) fn new(file_backed: bool) -> Self {
    let (cache_bytes, wb_bytes) = if file_backed {
      (128 * 1024 * 1024, 64 * 1024 * 1024)
    } else {
      (16 * 1024 * 1024, 8 * 1024 * 1024)
    };
    let cache = Cache::new_lru_cache(cache_bytes);
    let write_buffers = WriteBufferManager::new_write_buffer_manager_with_cache(wb_bytes, false, cache.clone());
    let env = Env::new().ok().map(|mut env| {
      let threads = i32::try_from(Self::background(file_backed)).unwrap_or(4);
      env.set_background_threads(threads);
      env.set_high_priority_background_threads(threads.div_euclid(4).max(1));
      env
    });
    Self {
      env,
      cache,
      write_buffers,
      file_backed,
    }
  }

  fn background(file_backed: bool) -> usize {
    if file_backed {
      std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8))
    } else {
      2
    }
  }

  pub(crate) fn db_options(&self) -> Options {
    let mut opts = Options::default();
    opts.create_if_missing(true);
    opts.create_missing_column_families(true);
    opts.set_write_buffer_manager(&self.write_buffers);
    match &self.env {
      Some(env) => opts.set_env(env),
      None => opts.increase_parallelism(i32::try_from(Self::background(self.file_backed)).unwrap_or(4)),
    }
    opts.set_max_background_jobs(i32::try_from(Self::background(self.file_backed)).unwrap_or(4));
    opts.set_keep_log_file_num(1);
    if self.file_backed {
      opts.set_bytes_per_sync(1024 * 1024);
    }
    opts
  }

  /// [`RocksBudget::db_options`] for a chain's Pact database.
  pub(crate) fn chain_options(&self) -> Options {
    let mut opts = self.db_options();
    opts.set_max_open_files(CHAIN_OPEN_FILES);
    opts
  }

  pub(crate) fn cf_options(&self, zstd_bottom: bool, bloom: bool) -> Options {
    let mut opts = Options::default();
    let mut block_opts = BlockBasedOptions::default();
    block_opts.set_block_cache(&self.cache);
    if bloom {
      block_opts.set_bloom_filter(10.0, false);
    }
    block_opts.set_cache_index_and_filter_blocks(true);
    block_opts.set_pin_l0_filter_and_index_blocks_in_cache(true);
    opts.set_block_based_table_factory(&block_opts);
    opts.set_compression_type(DBCompressionType::Lz4);
    if zstd_bottom {
      opts.set_bottommost_compression_type(DBCompressionType::Zstd);
    }
    if !self.file_backed {
      opts.set_write_buffer_size(4 * 1024 * 1024);
    }
    opts
  }

  /// Column family options tuned for versioned Pact rows keyed by
  /// `[table_len:2][table][escaped_rowkey][0x00,0x00][!txid:8]`: a 10-bit
  /// prefix bloom filter over `[..len - 8]` makes point reads at any `txid`
  /// a single bloom-checked seek.
  pub(crate) fn pact_rows_cf_options(&self) -> Options {
    let mut opts = Options::default();
    opts.set_compression_type(DBCompressionType::Lz4);
    opts.set_bottommost_compression_type(DBCompressionType::Zstd);
    opts.set_prefix_extractor(SliceTransform::create(
      "pact_row",
      |k| &k[..k.len().saturating_sub(8)],
      None,
    ));
    let mut block_opts = BlockBasedOptions::default();
    block_opts.set_block_cache(&self.cache);
    block_opts.set_bloom_filter(10.0, false);
    block_opts.set_whole_key_filtering(false);
    block_opts.set_cache_index_and_filter_blocks(true);
    block_opts.set_pin_l0_filter_and_index_blocks_in_cache(true);
    opts.set_block_based_table_factory(&block_opts);
    if !self.file_backed {
      opts.set_write_buffer_size(4 * 1024 * 1024);
    }
    opts
  }
}

/// Thread-safe handle to the `RocksDB` block store (`blocks/`).
#[derive(Clone)]
pub(crate) struct BlocksDb {
  inner: Arc<BlocksInner>,
}

struct BlocksInner {
  db: DB,
  wo: WriteOptions,
  root: PathBuf,
  budget: Arc<RocksBudget>,
  /// Registry of live open per-chain `RocksDB` instances so `open_chain`,
  /// concurrent `/local` snapshots, compaction, and `Checkpoint` backups
  /// always share the same `Arc<ChainDb>` without conflicting on `RocksDB`'s
  /// directory lock.
  chains: Mutex<BTreeMap<ChainId, Weak<ChainDb>>>,
  /// Per-chain lock serialising read-modify-write branch mutations
  /// (`extend`, `rewind`, `replace_branch`, `start_branch`) on that chain
  /// without blocking any other chain or concurrent reads/inserts.
  branch_locks: BTreeMap<ChainId, Mutex<()>>,
  /// Serialises `set_cut` updates.
  cut_lock: Mutex<()>,
  /// Kept alive for the lifetime of an in-memory store.
  _temp: Option<TempDir>,
}

impl BlocksDb {
  pub(crate) fn open(
    root: PathBuf,
    blocks_path: &Path,
    version: &ChainwebVersion,
    budget: Arc<RocksBudget>,
    temp: Option<TempDir>,
  ) -> Result<Self, StoreError> {
    let db_opts = budget.db_options();
    let cfs: Vec<ColumnFamilyDescriptor> = ALL_BLOCK_CFS
      .iter()
      .map(|&name| {
        let zstd = matches!(name, CF_PAYLOADS | CF_PAYLOAD_DATA | CF_PROVIDER_PAYLOADS);
        let bloom = matches!(
          name,
          CF_HEADERS
            | CF_PAYLOADS
            | CF_PAYLOAD_DATA
            | CF_PROVIDER_PAYLOADS
            | CF_BRANCH_HASH
            | CF_TXS
            | CF_REFUSED
            | CF_HEADER_CANDIDATES
        );
        ColumnFamilyDescriptor::new(name, budget.cf_options(zstd, bloom))
      })
      .collect();
    let db = DB::open_cf_descriptors(&db_opts, blocks_path, cfs)?;
    let mut wo = WriteOptions::default();
    wo.set_sync(false);
    let branch_locks = version.graph.chains().map(|c| (c, Mutex::new(()))).collect();
    Ok(Self {
      inner: Arc::new(BlocksInner {
        db,
        wo,
        root,
        budget,
        chains: Mutex::new(BTreeMap::new()),
        branch_locks,
        cut_lock: Mutex::new(()),
        _temp: temp,
      }),
    })
  }

  pub(crate) fn db(&self) -> &DB {
    &self.inner.db
  }

  pub(crate) fn budget(&self) -> &Arc<RocksBudget> {
    &self.inner.budget
  }

  /// Returns the live shared [`ChainDb`] for `chain`, opening its `RocksDB`
  /// directory under `root` on first access.
  pub(crate) fn chain_db(&self, chain: ChainId) -> Result<Arc<ChainDb>, StoreError> {
    let mut chains = self.inner.chains.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = chains.get(&chain).and_then(Weak::upgrade) {
      return Ok(existing);
    }
    let path = self.inner.root.join(chain_dir(chain));
    let opened = ChainDb::open(&path, &self.inner.budget)?;
    chains.insert(chain, Arc::downgrade(&opened));
    Ok(opened)
  }

  pub(crate) fn cf(&self, name: &str) -> Result<&ColumnFamily, StoreError> {
    self
      .inner
      .db
      .cf_handle(name)
      .ok_or_else(|| StoreError::Corrupt(format!("missing column family {name}")))
  }

  pub(crate) fn write_batch(&self, batch: WriteBatch) -> Result<(), StoreError> {
    self.inner.db.write_opt(batch, &self.inner.wo)?;
    Ok(())
  }

  pub(crate) fn put_cf(&self, cf: &str, key: &[u8], val: &[u8]) -> Result<(), StoreError> {
    let handle = self.cf(cf)?;
    self.inner.db.put_cf_opt(handle, key, val, &self.inner.wo)?;
    Ok(())
  }

  pub(crate) fn get_cf(&self, cf: &str, key: &[u8]) -> Result<Option<Vec<u8>>, StoreError> {
    let handle = self.cf(cf)?;
    Ok(self.inner.db.get_cf(handle, key)?)
  }

  pub(crate) fn lock_chain(&self, chain: ChainId) -> Result<MutexGuard<'_, ()>, StoreError> {
    let lock = self
      .inner
      .branch_locks
      .get(&chain)
      .ok_or(StoreError::UnknownChain(chain))?;
    Ok(lock.lock().unwrap_or_else(PoisonError::into_inner))
  }

  pub(crate) fn lock_cut(&self) -> MutexGuard<'_, ()> {
    self.inner.cut_lock.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn checkpoint(&self, dest: &Path) -> Result<(), StoreError> {
    let cp = Checkpoint::new(&self.inner.db)?;
    cp.create_checkpoint(dest)?;
    Ok(())
  }

  pub(crate) fn compact_cf(&self, name: &str) -> Result<(), StoreError> {
    let handle = self.cf(name)?;
    self.inner.db.compact_range_cf(handle, None::<&[u8]>, None::<&[u8]>);
    Ok(())
  }
}

// ============================================================================
// Fixed-width big-endian key and value codecs
// ============================================================================

pub(crate) fn branch_key(chain: ChainId, height: u64) -> [u8; 12] {
  let mut k = [0u8; 12];
  k[0..4].copy_from_slice(&chain.0.to_be_bytes());
  k[4..12].copy_from_slice(&height.to_be_bytes());
  k
}

pub(crate) fn decode_branch_key(key: &[u8]) -> Result<(ChainId, u64), StoreError> {
  if key.len() != 12 {
    return Err(StoreError::Corrupt("branch key has wrong length".to_owned()));
  }
  let mut c = [0u8; 4];
  let mut h = [0u8; 8];
  c.copy_from_slice(&key[0..4]);
  h.copy_from_slice(&key[4..12]);
  Ok((ChainId(u32::from_be_bytes(c)), u64::from_be_bytes(h)))
}

/// A branch entry: the block's hash, then its state, `0` for none, `1`
/// and the transaction id its Pact state ends at, or `2` for a block
/// another provider accepted.
pub(crate) fn branch_val(hash: &BlockHash, state: BranchState) -> [u8; 41] {
  let mut v = [0u8; 41];
  v[0..32].copy_from_slice(&hash.0);
  match state {
    BranchState::History => {},
    BranchState::Pact(end) => {
      v[32] = 1;
      v[33..41].copy_from_slice(&end.0.to_be_bytes());
    },
    BranchState::Synced => v[32] = 2,
  }
  v
}

pub(crate) fn decode_branch_val(val: &[u8]) -> Result<(BlockHash, BranchState), StoreError> {
  if val.len() != 41 {
    return Err(StoreError::Corrupt("branch value has wrong length".to_owned()));
  }
  let mut hash = [0u8; 32];
  hash.copy_from_slice(&val[0..32]);
  let state = match val[32] {
    0 => BranchState::History,
    1 => {
      let mut t = [0u8; 8];
      t.copy_from_slice(&val[33..41]);
      BranchState::Pact(TxId(u64::from_be_bytes(t)))
    },
    2 => BranchState::Synced,
    other => return Err(StoreError::Corrupt(format!("branch state {other}"))),
  };
  Ok((BlockHash(hash), state))
}

pub(crate) fn header_height_key(chain: ChainId, height: u64, hash: &BlockHash) -> [u8; 44] {
  let mut k = [0u8; 44];
  k[0..4].copy_from_slice(&chain.0.to_be_bytes());
  k[4..12].copy_from_slice(&height.to_be_bytes());
  k[12..44].copy_from_slice(&hash.0);
  k
}

pub(crate) fn decode_header_height_key(key: &[u8]) -> Result<(ChainId, u64, BlockHash), StoreError> {
  if key.len() != 44 {
    return Err(StoreError::Corrupt("header_by_height key has wrong length".to_owned()));
  }
  let mut c = [0u8; 4];
  let mut h = [0u8; 8];
  let mut hash = [0u8; 32];
  c.copy_from_slice(&key[0..4]);
  h.copy_from_slice(&key[4..12]);
  hash.copy_from_slice(&key[12..44]);
  Ok((ChainId(u32::from_be_bytes(c)), u64::from_be_bytes(h), BlockHash(hash)))
}

pub(crate) fn header_payload_key(payload: &PayloadHash, header: &BlockHash) -> [u8; 64] {
  let mut k = [0u8; 64];
  k[0..32].copy_from_slice(&payload.0);
  k[32..64].copy_from_slice(&header.0);
  k
}

pub(crate) fn tx_key(chain: ChainId, rk: &[u8; 32]) -> [u8; 36] {
  let mut k = [0u8; 36];
  k[0..4].copy_from_slice(&chain.0.to_be_bytes());
  k[4..36].copy_from_slice(rk);
  k
}

pub(crate) fn tx_val(height: u64, position: u64) -> [u8; 16] {
  let mut v = [0u8; 16];
  v[0..8].copy_from_slice(&height.to_be_bytes());
  v[8..16].copy_from_slice(&position.to_be_bytes());
  v
}

pub(crate) fn decode_tx_val(val: &[u8]) -> Result<(u64, u64), StoreError> {
  if val.len() != 16 {
    return Err(StoreError::Corrupt("transaction value has wrong length".to_owned()));
  }
  let mut h = [0u8; 8];
  let mut p = [0u8; 8];
  h.copy_from_slice(&val[0..8]);
  p.copy_from_slice(&val[8..16]);
  Ok((u64::from_be_bytes(h), u64::from_be_bytes(p)))
}

pub(crate) fn tx_height_key(chain: ChainId, height: u64, rk: &[u8; 32]) -> [u8; 44] {
  let mut k = [0u8; 44];
  k[0..4].copy_from_slice(&chain.0.to_be_bytes());
  k[4..12].copy_from_slice(&height.to_be_bytes());
  k[12..44].copy_from_slice(rk);
  k
}

pub(crate) fn decode_tx_height_key(key: &[u8]) -> Result<(ChainId, u64, [u8; 32]), StoreError> {
  if key.len() != 44 {
    return Err(StoreError::Corrupt("tx_by_height key has wrong length".to_owned()));
  }
  let mut c = [0u8; 4];
  let mut h = [0u8; 8];
  let mut rk = [0u8; 32];
  c.copy_from_slice(&key[0..4]);
  h.copy_from_slice(&key[4..12]);
  rk.copy_from_slice(&key[12..44]);
  Ok((ChainId(u32::from_be_bytes(c)), u64::from_be_bytes(h), rk))
}

//! Pruning a store, as chainweb-node's `compact` tool and its
//! `--prune-chain-database` startup pruning define what may go.
//!
//! Compaction (`Chainweb.Pact.Backend.Compaction`) picks a target height
//! a safe depth below the lowest head: 1,000 blocks on mainnet01 and
//! testnet04 and none elsewhere, here never less than the node's reorg
//! limit, since a running node must still rewind that far. Each chain's
//! Pact state then keeps, of the rows written before the target block's
//! ending transaction id, only the latest of each key, so the state at the
//! target and every block after it reads as before, and no block below
//! the target has state any more. The block history (the `compact` tool's
//! `RocksDB` part, off by default) drops the payloads of blocks more than
//! 2,000 blocks below the target and, where the version bounds how far
//! back SPV proofs reach, the headers below that window. The transaction
//! index keeps everything unless asked, as `/poll` reads it, and when asked
//! still keeps the blocks within a command's longest TTL of the target:
//! duplicate detection reads that far back, so a node that cut it shorter
//! (as chainweb-node 3.2.1's tool does, at the 2,000 blocks it keeps)
//! would accept a command its peers refuse as already on the chain.
//!
//! Fork pruning (`Chainweb.Chainweb.PruneChainDatabase`) takes the headers
//! of stale forks: per chain, the headers three graph diameters below the
//! highest (one more for `headers`) are pivots, and a header below them
//! that is neither on the branch nor an ancestor of a pivot goes;
//! `headers-checked` then checks every header kept and its payload, and
//! `full` also drops the payloads no header names.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use pactbox_chainweb_header::{BlockHash, BlockHeader, Versions, validate_intrinsic};
use pactbox_chainweb_pact::MAX_TTL;
use pactbox_chainweb_payload::{PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use rocksdb::{Direction, IteratorMode, WriteBatch};

use crate::db::{
  CF_BRANCH, CF_BRANCH_HASH, CF_CUT, CF_HEADER_CANDIDATES, CF_HEADERS, CF_HEADERS_HEIGHT, CF_HEADERS_PAYLOAD,
  CF_PAYLOADS, CF_TXS, CF_TXS_HEIGHT, branch_key, branch_val, decode_branch_key, decode_branch_val,
  decode_header_height_key, decode_tx_height_key, header_height_key, header_payload_key, tx_height_key, tx_key,
};
use crate::{BranchState, Store, StoreError, decode_header};

/// What compaction keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
  /// How far below the lowest head the target is.
  pub depth: u64,
  /// Whether Pact state is compacted (`--no-compact-pact` turns it off).
  pub pact: bool,
  /// Whether old payloads and headers go (`--compact-rocksdb`).
  pub blocks: bool,
  /// Blocks below the target whose payloads stay: the `compact` tool's
  /// `blockHeightKeepDepth`, 2,000.
  pub keep: u64,
  /// Whether the transaction index goes below the payloads kept, and
  /// below the TTL window (`--compact-transaction-index`).
  pub transaction_index: bool,
}

impl Retention {
  /// The `compact` tool's defaults for `version`, never within
  /// `reorg_limit` blocks of the heads.
  #[must_use]
  pub fn chainweb(version: &ChainwebVersion, reorg_limit: u64) -> Self {
    let safe = if matches!(version.name.as_str(), "mainnet01" | "testnet04") {
      1_000
    } else {
      0
    };
    Self {
      depth: reorg_limit.max(safe),
      pact: true,
      blocks: false,
      keep: 2_000,
      transaction_index: false,
    }
  }
}

/// What compaction took.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compacted {
  /// The height whose state and later states remain.
  pub target: u64,
  /// Pact rows dropped, over all chains.
  pub rows: u64,
  pub payloads: u64,
  pub headers: u64,
  pub transactions: u64,
}

/// `--prune-chain-database`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ForkPruning {
  #[default]
  None,
  Headers,
  HeadersChecked,
  Full,
}

impl FromStr for ForkPruning {
  type Err = String;

  /// Chainweb's text, case-insensitive.
  fn from_str(s: &str) -> Result<Self, String> {
    match s.to_lowercase().as_str() {
      "none" => Ok(Self::None),
      "headers" => Ok(Self::Headers),
      "headers-checked" => Ok(Self::HeadersChecked),
      "full" => Ok(Self::Full),
      _ => Err(format!("unknown value for database pruning configuration: \"{s}\"")),
    }
  }
}

impl fmt::Display for ForkPruning {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(match self {
      Self::None => "none",
      Self::Headers => "headers",
      Self::HeadersChecked => "headers-checked",
      Self::Full => "full",
    })
  }
}

/// The blocks a command stays valid for at most: the longest TTL over
/// the version's block delay, as chainweb-node's compaction measures it
/// (`finalHeightToTxIndexHeight`): 5,760 at 30-second blocks.
fn ttl_blocks(version: &ChainwebVersion) -> u64 {
  (MAX_TTL.unsigned_abs() * 1_000_000)
    .checked_div(version.block_delay)
    .unwrap_or(u64::MAX)
}

impl Store {
  /// The height compaction keeps state from: `depth` below the lowest
  /// head of the chains with state, if that is above the highest first
  /// block with state among them; otherwise there is nothing to compact.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn compaction_target(&self, depth: u64) -> Result<Option<u64>, StoreError> {
    let mut latest: Option<u64> = None;
    let mut earliest: Option<u64> = None;
    for chain in self.version.graph.chains() {
      let (Some((head, _)), Some(first)) = (self.head(chain)?, self.first_executed(chain)?) else {
        continue;
      };
      latest = Some(latest.map_or(head.height(), |l| l.min(head.height())));
      earliest = Some(earliest.map_or(first, |e| e.max(first)));
    }
    let (Some(latest), Some(earliest)) = (latest, earliest) else {
      return Ok(None);
    };
    Ok(latest.checked_sub(depth).filter(|t| *t > earliest))
  }

  /// Marks blocks below `target` on `chain` as no longer holding Pact state,
  /// returning the target block's `end_tx_id` for compaction.
  ///
  /// # Errors
  ///
  /// No executed block at `target`, or `RocksDB` failing.
  pub fn clear_executed_below(&self, chain: ChainId, target: u64) -> Result<pactbox_db::TxId, StoreError> {
    let _guard = self.db.lock_chain(chain)?;
    let (_, end) = self
      .executed(chain, target)?
      .ok_or(StoreError::NotExecuted { chain, height: target })?;
    let cf = self.db.cf(CF_BRANCH)?;
    let start = branch_key(chain, 0);
    let prefix = chain.0.to_be_bytes();
    let mut batch = WriteBatch::default();
    for item in self
      .db
      .db()
      .iterator_cf(cf, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, v) = item?;
      if k.len() != 12 || k[0..4] != prefix {
        break;
      }
      let (_, height) = decode_branch_key(&k)?;
      if height >= target {
        break;
      }
      if let (hash, BranchState::Pact(_)) = decode_branch_val(&v)? {
        batch.put_cf(cf, k, branch_val(&hash, BranchState::History));
      }
    }
    self.db.write_batch(batch)?;
    Ok(end)
  }

  /// Compacts `chain`'s Pact state to `target` offline: of the rows written
  /// before the target block's ending transaction id, only each key's latest
  /// stays, and the blocks below the target lose their state.
  ///
  /// # Errors
  ///
  /// A store held in memory, no state at `target`, or storage failing.
  pub fn compact_chain(&self, chain: ChainId, target: u64) -> Result<u64, StoreError> {
    if self.dir.is_none() {
      return Err(StoreError::Corrupt(
        "a store held in memory keeps its Pact state open".to_owned(),
      ));
    }
    let end = self.clear_executed_below(chain, target)?;
    let chain_db = self.db.chain_db(chain)?;
    Ok(chain_db.compact_before(end)?)
  }

  /// Drops the block history compaction at `target` lets go, as
  /// `retention` says: with `blocks`, payloads of blocks more than `keep`
  /// below it and headers and their branch entries below that by the
  /// version's SPV window where it has one; with `transaction_index`, the
  /// index below the payloads kept and below the TTL window. What went:
  /// payloads, headers and indexed transactions.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn compact_blocks(&self, target: u64, retention: &Retention) -> Result<(u64, u64, u64), StoreError> {
    let keep = target.saturating_sub(retention.keep);
    let indexed = target.saturating_sub(retention.keep.max(ttl_blocks(&self.version)));
    let top = self.cut()?.into_values().max_by_key(BlockHeader::height);
    let window = top.and_then(|h| *self.version.spv_proof_root_valid_window.at(h.height(), h.fork_number()));
    let mut batch = WriteBatch::default();

    if !retention.blocks {
      let transactions = if retention.transaction_index {
        self.stage_drop_transactions_below(&mut batch, indexed)?
      } else {
        0
      };
      self.db.write_batch(batch)?;
      if transactions > 0 {
        self.db.compact_cf(CF_TXS)?;
        self.db.compact_cf(CF_TXS_HEIGHT)?;
      }
      return Ok((0, 0, transactions));
    }

    let payloads = self.stage_drop_payloads_below(&mut batch, keep)?;
    self.stage_drop_candidates_below(&mut batch, keep)?;
    let mut headers = 0;
    let mut transactions = 0;
    if let Some(window) = window {
      let below = keep.saturating_sub(window);
      transactions += self.stage_drop_transactions_below(&mut batch, below)?;
      self.stage_drop_branch_below(&mut batch, below)?;
      headers = self.stage_drop_headers_below(&mut batch, below)?;
    }
    if retention.transaction_index {
      // Only count rows not already dropped below `keep - window`.
      let start_from = window.map_or(0, |w| keep.saturating_sub(w));
      transactions += self.stage_drop_transactions_in_range(&mut batch, start_from, indexed)?;
    }
    self.db.write_batch(batch)?;
    if payloads > 0 {
      self.db.compact_cf(CF_PAYLOADS)?;
    }
    if headers > 0 {
      self.db.compact_cf(CF_HEADERS)?;
      self.db.compact_cf(CF_HEADERS_HEIGHT)?;
      self.db.compact_cf(CF_HEADERS_PAYLOAD)?;
      self.db.compact_cf(CF_BRANCH)?;
      self.db.compact_cf(CF_BRANCH_HASH)?;
    }
    if transactions > 0 {
      self.db.compact_cf(CF_TXS)?;
      self.db.compact_cf(CF_TXS_HEIGHT)?;
    }
    Ok((payloads, headers, transactions))
  }

  fn stage_drop_transactions_below(&self, batch: &mut WriteBatch, below: u64) -> Result<u64, StoreError> {
    self.stage_drop_transactions_in_range(batch, 0, below)
  }

  fn stage_drop_transactions_in_range(&self, batch: &mut WriteBatch, from: u64, below: u64) -> Result<u64, StoreError> {
    if from >= below {
      return Ok(0);
    }
    let cf_txs = self.db.cf(CF_TXS)?;
    let cf_th = self.db.cf(CF_TXS_HEIGHT)?;
    let mut dropped = 0u64;
    for chain in self.version.graph.chains() {
      let start = tx_height_key(chain, from, &[0; 32]);
      let prefix = chain.0.to_be_bytes();
      for item in self
        .db
        .db()
        .iterator_cf(cf_th, IteratorMode::From(&start, Direction::Forward))
      {
        let (k, _) = item?;
        if k.len() != 44 || k[0..4] != prefix {
          break;
        }
        let (_, height, rk) = decode_tx_height_key(&k)?;
        if height >= below {
          break;
        }
        batch.delete_cf(cf_th, k);
        batch.delete_cf(cf_txs, tx_key(chain, &rk));
        dropped += 1;
      }
    }
    Ok(dropped)
  }

  /// Drops the candidate headers below `height`: headers whose blocks no
  /// provider accepted, which nothing builds on any more.
  fn stage_drop_candidates_below(&self, batch: &mut WriteBatch, height: u64) -> Result<(), StoreError> {
    let cf = self.db.cf(CF_HEADER_CANDIDATES)?;
    for item in self.db.db().iterator_cf(cf, IteratorMode::Start) {
      let (key, value) = item?;
      if decode_header(&value).is_ok_and(|h| h.height() < height) {
        batch.delete_cf(cf, key);
      }
    }
    Ok(())
  }

  fn stage_drop_payloads_below(&self, batch: &mut WriteBatch, keep: u64) -> Result<u64, StoreError> {
    let cf_heights = self.db.cf(CF_HEADERS_HEIGHT)?;
    let cf_payload_idx = self.db.cf(CF_HEADERS_PAYLOAD)?;
    let cf_payloads = self.db.cf(CF_PAYLOADS)?;
    let mut candidates = BTreeSet::new();
    for chain in self.version.graph.chains() {
      let start = header_height_key(chain, 0, &BlockHash([0; 32]));
      let prefix = chain.0.to_be_bytes();
      for item in self
        .db
        .db()
        .iterator_cf(cf_heights, IteratorMode::From(&start, Direction::Forward))
      {
        let (k, _) = item?;
        if k.len() != 44 || k[0..4] != prefix {
          break;
        }
        let (_, height, hash) = decode_header_height_key(&k)?;
        if height >= keep {
          break;
        }
        if let Some(header) = self.header(&hash)? {
          candidates.insert(header.payload_hash());
        }
      }
    }
    let mut dropped = 0u64;
    for ph in candidates {
      if self.db.get_cf(CF_PAYLOADS, &ph.0)?.is_none() {
        continue;
      }
      // Keep the payload if any header at height >= keep still references it.
      let mut referenced_above = false;
      let start = header_payload_key(&ph, &BlockHash([0; 32]));
      for item in self
        .db
        .db()
        .iterator_cf(cf_payload_idx, IteratorMode::From(&start, Direction::Forward))
      {
        let (k, _) = item?;
        if k.len() != 64 || k[0..32] != ph.0 {
          break;
        }
        let mut h_arr = [0u8; 32];
        h_arr.copy_from_slice(&k[32..64]);
        if let Some(hdr) = self.header(&BlockHash(h_arr))?
          && hdr.height() >= keep
        {
          referenced_above = true;
          break;
        }
      }
      if !referenced_above {
        batch.delete_cf(cf_payloads, ph.0);
        dropped += 1;
      }
    }
    Ok(dropped)
  }

  fn stage_drop_branch_below(&self, batch: &mut WriteBatch, below: u64) -> Result<(), StoreError> {
    let cf_branch = self.db.cf(CF_BRANCH)?;
    let cf_bh = self.db.cf(CF_BRANCH_HASH)?;
    for chain in self.version.graph.chains() {
      let start = branch_key(chain, 0);
      let prefix = chain.0.to_be_bytes();
      for item in self
        .db
        .db()
        .iterator_cf(cf_branch, IteratorMode::From(&start, Direction::Forward))
      {
        let (k, v) = item?;
        if k.len() != 12 || k[0..4] != prefix {
          break;
        }
        let (_, height) = decode_branch_key(&k)?;
        if height >= below {
          break;
        }
        let (hash, _) = decode_branch_val(&v)?;
        batch.delete_cf(cf_branch, k);
        batch.delete_cf(cf_bh, hash.0);
      }
    }
    Ok(())
  }

  fn stage_drop_headers_below(&self, batch: &mut WriteBatch, below: u64) -> Result<u64, StoreError> {
    let cut_hashes = self.cut_hashes()?;
    let cf_headers = self.db.cf(CF_HEADERS)?;
    let cf_heights = self.db.cf(CF_HEADERS_HEIGHT)?;
    let cf_payload_idx = self.db.cf(CF_HEADERS_PAYLOAD)?;
    let mut dropped = 0u64;
    for chain in self.version.graph.chains() {
      let start = header_height_key(chain, 0, &BlockHash([0; 32]));
      let prefix = chain.0.to_be_bytes();
      for item in self
        .db
        .db()
        .iterator_cf(cf_heights, IteratorMode::From(&start, Direction::Forward))
      {
        let (k, _) = item?;
        if k.len() != 44 || k[0..4] != prefix {
          break;
        }
        let (_, height, hash) = decode_header_height_key(&k)?;
        if height >= below {
          break;
        }
        if cut_hashes.contains(&hash) {
          continue;
        }
        if let Some(hdr) = self.header(&hash)? {
          batch.delete_cf(cf_payload_idx, header_payload_key(&hdr.payload_hash(), &hash));
        }
        batch.delete_cf(cf_headers, hash.0);
        batch.delete_cf(cf_heights, k);
        dropped += 1;
      }
    }
    Ok(dropped)
  }

  fn cut_hashes(&self) -> Result<BTreeSet<BlockHash>, StoreError> {
    let cf = self.db.cf(CF_CUT)?;
    let mut hashes = BTreeSet::new();
    for item in self.db.db().iterator_cf(cf, IteratorMode::Start) {
      let (_, v) = item?;
      if let Ok(arr) = <[u8; 32]>::try_from(v.as_ref()) {
        hashes.insert(BlockHash(arr));
      }
    }
    Ok(hashes)
  }

  /// Prunes stale forks as `mode` says; the headers dropped.
  ///
  /// # Errors
  ///
  /// A kept header or payload that fails its check, or `RocksDB` failing.
  pub fn prune_forks(&self, mode: ForkPruning, now: i64) -> Result<u64, StoreError> {
    let depth = 3 * u64::from(self.version.graph.diameter());
    let depth = match mode {
      ForkPruning::None => return Ok(0),
      ForkPruning::Headers | ForkPruning::HeadersChecked => depth + 1,
      ForkPruning::Full => depth,
    };
    let mut dropped = 0;
    for chain in self.version.graph.chains() {
      dropped += self.prune_chain_forks(chain, depth)?;
    }
    if mode == ForkPruning::HeadersChecked {
      self.check_headers(now)?;
    }
    if mode == ForkPruning::Full {
      let cf_payloads = self.db.cf(CF_PAYLOADS)?;
      let cf_hp = self.db.cf(CF_HEADERS_PAYLOAD)?;
      let mut batch = WriteBatch::default();
      for item in self.db.db().iterator_cf(cf_payloads, IteratorMode::Start) {
        let (k, _) = item?;
        let Ok(ph) = <[u8; 32]>::try_from(k.as_ref()) else {
          continue;
        };
        let start = header_payload_key(&PayloadHash(ph), &BlockHash([0; 32]));
        let has_ref = self
          .db
          .db()
          .iterator_cf(cf_hp, IteratorMode::From(&start, Direction::Forward))
          .next()
          .transpose()?
          .is_some_and(|(rk, _)| rk.len() == 64 && rk[0..32] == ph);
        if !has_ref {
          batch.delete_cf(cf_payloads, k);
        }
      }
      self.db.write_batch(batch)?;
      self.db.compact_cf(CF_PAYLOADS)?;
    }
    Ok(dropped)
  }

  fn prune_chain_forks(&self, chain: ChainId, depth: u64) -> Result<u64, StoreError> {
    let cf_hh = self.db.cf(CF_HEADERS_HEIGHT)?;
    let hi = header_height_key(chain, u64::MAX, &BlockHash([0xFF; 32]));
    let prefix = chain.0.to_be_bytes();
    let max = match self
      .db
      .db()
      .iterator_cf(cf_hh, IteratorMode::From(&hi, Direction::Reverse))
      .next()
      .transpose()?
    {
      Some((k, _)) if k.len() == 44 && k[0..4] == prefix => Some(decode_header_height_key(&k)?.1),
      _ => None,
    };
    let Some(pivot) = max.and_then(|m| m.checked_sub(depth)) else {
      return Ok(0);
    };
    let pivots = self.headers_at(chain, pivot)?;
    let mut kept: BTreeSet<BlockHash> = BTreeSet::new();
    for mut h in pivots {
      while !self.on_branch_hash(&h.hash())? && kept.insert(h.hash()) {
        match self.header(&h.parent())? {
          Some(p) => h = p,
          None => break,
        }
      }
    }
    let cut_hashes = self.cut_hashes()?;
    let cf_headers = self.db.cf(CF_HEADERS)?;
    let cf_payload_idx = self.db.cf(CF_HEADERS_PAYLOAD)?;
    let start = header_height_key(chain, 0, &BlockHash([0; 32]));
    let mut batch = WriteBatch::default();
    let mut dropped = 0u64;
    for item in self
      .db
      .db()
      .iterator_cf(cf_hh, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      let (_, height, hash) = decode_header_height_key(&k)?;
      if height >= pivot {
        break;
      }
      if self.on_branch_hash(&hash)? || kept.contains(&hash) || cut_hashes.contains(&hash) {
        continue;
      }
      if let Some(hdr) = self.header(&hash)? {
        batch.delete_cf(cf_payload_idx, header_payload_key(&hdr.payload_hash(), &hash));
      }
      batch.delete_cf(cf_headers, hash.0);
      batch.delete_cf(cf_hh, k);
      dropped += 1;
    }
    self.db.write_batch(batch)?;
    Ok(dropped)
  }

  fn headers_at(&self, chain: ChainId, height: u64) -> Result<Vec<BlockHeader>, StoreError> {
    let cf_hh = self.db.cf(CF_HEADERS_HEIGHT)?;
    let start = header_height_key(chain, height, &BlockHash([0; 32]));
    let prefix = chain.0.to_be_bytes();
    let mut out = Vec::new();
    for item in self
      .db
      .db()
      .iterator_cf(cf_hh, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      let (_, h, hash) = decode_header_height_key(&k)?;
      if h != height {
        break;
      }
      if let Some(hdr) = self.header(&hash)? {
        out.push(hdr);
      }
    }
    Ok(out)
  }

  fn on_branch_hash(&self, hash: &BlockHash) -> Result<bool, StoreError> {
    Ok(self.db.get_cf(CF_BRANCH_HASH, &hash.0)?.is_some())
  }

  /// `headers-checked`: every header is valid on its own and its payload
  /// is stored and hashes to what the header commits to, except a header
  /// on the branch without state (history below an imported block, or
  /// compacted), which may have no payload.
  fn check_headers(&self, now: i64) -> Result<(), StoreError> {
    let versions = Versions::new(vec![self.version.clone()]);
    let cf_headers = self.db.cf(CF_HEADERS)?;
    for item in self.db.db().iterator_cf(cf_headers, IteratorMode::Start) {
      let (_, raw) = item?;
      let header = decode_header(&raw)?;
      validate_intrinsic(&versions, now, &header, header.hash())
        .map_err(|e| StoreError::Corrupt(format!("header {}: {e}", header.hash())))?;
      let history = match self.db.get_cf(CF_BRANCH_HASH, &header.hash().0)? {
        Some(bk) => match self.db.get_cf(CF_BRANCH, &bk)? {
          Some(bv) => decode_branch_val(&bv)?.1 == BranchState::History,
          None => false,
        },
        None => false,
      };
      let payload = self.db.get_cf(CF_PAYLOADS, &header.payload_hash().0)?;
      if history && payload.is_none() {
        continue;
      }
      let payload_bytes =
        payload.ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?;
      let payload_text = String::from_utf8(payload_bytes)
        .map_err(|e| StoreError::Corrupt(format!("the payload of {}: {e}", header.hash())))?;
      let payload = PayloadWithOutputs::parse(&payload_text)
        .map_err(|e| StoreError::Corrupt(format!("the payload of {}: {e}", header.hash())))?;
      if payload.payload.hash != header.payload_hash() {
        return Err(StoreError::Corrupt(format!(
          "the payload of {} hashes to {}",
          header.hash(),
          payload.payload.hash
        )));
      }
    }
    Ok(())
  }
}

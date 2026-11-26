//! One chain's pool of pending transactions, as Chainweb's in-memory
//! mempool keeps it: the pending set, the log of recent insertions peers
//! sync from, the badlist, and the transactions already in blocks.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use kda_chainweb_pact::{InsertError, MAX_PRICE_PLACES, MAX_SIGNATURES, MAX_TTL};
use kda_chainweb_version::ChainId;
use kda_pact_api::{CommandResult, ErrorInfo, OnChainError, PactResult};
use kda_pact_crypto::PactHash;
use kda_pact_num::{Decimal, Integer};

use crate::api::{HighwaterMark, LookupResult, PendingTransactions};
use crate::order;
use crate::transaction::Transaction;

const MICROS: i64 = 1_000_000;
/// How far past the node's clock a transaction may claim to be created.
const CLOCK_GRACE: i64 = 10 * MICROS;
/// The most transactions pending at once; an insert beyond it keeps only
/// what fits.
pub const MAX_PENDING: usize = 10_000;
/// How many transactions in blocks the pool remembers.
const MAX_CURRENT: usize = 1024 * 1024;
/// How many too-large transactions in a row block filling skips before it
/// stops looking.
const MAX_IN_A_ROW: usize = 200;

/// The limits a network's mempool and blocks impose.
#[derive(Clone, Debug)]
pub struct Limits {
  pub block_gas_limit: u64,
  pub min_gas_price: Decimal,
}

impl Default for Limits {
  /// Chainweb's defaults: 150,000 gas a block, at least 10^-8 a unit.
  fn default() -> Self {
    Self {
      block_gas_limit: 150_000,
      min_gas_price: Decimal::new(8, Integer::ONE),
    }
  }
}

/// What a pool checks transactions against.
#[derive(Clone, Debug)]
pub struct Config {
  pub chain: ChainId,
  /// The network's name, which a transaction's network id must be.
  pub network: String,
  pub limits: Limits,
  /// How many recent insertions a peer can sync from before it has to
  /// ask for every pending hash again.
  pub max_recent: usize,
}

impl Config {
  /// Chainweb's configuration for `chain` of `network`.
  #[must_use]
  pub fn new(chain: ChainId, network: impl Into<String>, limits: Limits) -> Self {
    Self {
      chain,
      network: network.into(),
      limits,
      max_recent: 2048,
    }
  }
}

/// The result of checking one transaction of a batch: its position in
/// the batch, its hash, and whether the pool would take it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
  pub index: usize,
  pub hash: PactHash,
  pub result: Result<(), InsertError>,
}

/// What `/poll` reports for a transaction the pool badlisted because it
/// could no longer pay for its gas when a block was built.
#[must_use]
pub fn badlisted_result(req_key: PactHash) -> CommandResult {
  CommandResult {
    req_key: req_key.into(),
    tx_id: None,
    result: PactResult::Failure(OnChainError {
      error_type: "TxFailure".to_owned(),
      message: "Transaction is badlisted because it previously failed to validate.".to_owned(),
      info: ErrorInfo { origin: None, line: 0 },
    }),
    gas: 0,
    logs: None,
    continuation: None,
    meta_data: None,
    events: Vec::new(),
  }
}

/// A `/send` batch refused because some of its transactions fail
/// [`Mempool::insert_check`]: each one's position, hash and reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected(pub Vec<(usize, PactHash, InsertError)>);

impl Rejected {
  /// The refusals among `checked`, if there are any.
  #[must_use]
  pub fn of(checked: Vec<Checked>) -> Option<Self> {
    let refused: Vec<_> = checked
      .into_iter()
      .filter_map(|c| c.result.err().map(|e| (c.index, c.hash, e)))
      .collect();
    (!refused.is_empty()).then_some(Self(refused))
  }
}

/// `sendHandler`'s text; a transaction hash shows as its JSON.
impl fmt::Display for Rejected {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("One or more transactions were invalid: ")?;
    for (n, (i, key, e)) in self.0.iter().enumerate() {
      if n > 0 {
        f.write_str(", ")?;
      }
      write!(f, "Transaction \"{key}\" at index {i} failed with: {e}")?;
    }
    Ok(())
  }
}

/// What a new block asks of the pool: transactions within the gas it has
/// left, other than those it holds already.
#[derive(Clone, Debug, Default)]
pub struct BlockFill {
  pub gas_limit: u64,
  pub exclude: BTreeSet<PactHash>,
  /// How many times this block has been filled before.
  pub count: u64,
}

/// The recent insertions, newest first, each with the log's id when it
/// was recorded.
#[derive(Clone, Debug, Default)]
struct RecentLog {
  next: i64,
  entries: VecDeque<(i64, PactHash)>,
}

impl RecentLog {
  /// Every hash of one insertion takes the same id, the log's next, and
  /// the next id moves past all of them.
  fn record(&mut self, hashes: &[PactHash], max: usize) {
    for h in hashes {
      self.entries.push_front((self.next, *h));
    }
    self.entries.truncate(max);
    self.next = self.next.wrapping_add(i64::try_from(hashes.len()).unwrap_or(i64::MAX));
  }

  /// The hashes recorded since `since`, newest first; `None` when `since`
  /// is older than the log reaches or newer than it.
  fn since(&self, since: i64, max: usize) -> Option<Vec<PactHash>> {
    let oldest = self.next.wrapping_sub(i64::try_from(max).unwrap_or(i64::MAX));
    if since <= oldest || since > self.next {
      return None;
    }
    Some(
      self
        .entries
        .iter()
        .take_while(|(id, _)| *id >= since)
        .map(|(_, h)| *h)
        .collect(),
    )
  }
}

/// A chain's pending transactions. Every operation that depends on the
/// time takes the node's clock, `now`, in microseconds since the POSIX
/// epoch.
#[derive(Clone, Debug)]
pub struct Mempool {
  config: Config,
  nonce: i64,
  pending: BTreeMap<PactHash, Transaction>,
  recent: RecentLog,
  /// Transactions that failed to validate, until their expiry.
  badlist: BTreeMap<PactHash, i64>,
  /// Transactions in blocks that have not expired, by expiry.
  current: BTreeSet<(i64, PactHash)>,
}

impl Mempool {
  /// An empty pool. `nonce` tells peers syncing from it that it is not
  /// a pool they synced from before; Chainweb draws it at random.
  #[must_use]
  pub fn new(config: Config, nonce: i64) -> Self {
    Self {
      config,
      nonce,
      pending: BTreeMap::new(),
      recent: RecentLog::default(),
      badlist: BTreeMap::new(),
      current: BTreeSet::new(),
    }
  }

  #[must_use]
  pub fn config(&self) -> &Config {
    &self.config
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.pending.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.pending.is_empty()
  }

  /// The pending hashes, in Chainweb's order (`order`).
  #[must_use]
  pub fn pending_hashes(&self) -> Vec<PactHash> {
    let mut hashes: Vec<PactHash> = self.pending.keys().copied().collect();
    hashes.sort_by_cached_key(order::key);
    hashes
  }

  /// `mempoolMember`: whether each hash is pending.
  #[must_use]
  pub fn member(&self, hashes: &[PactHash]) -> Vec<bool> {
    hashes.iter().map(|h| self.pending.contains_key(h)).collect()
  }

  /// `mempoolLookup`: each hash's pending transaction.
  #[must_use]
  pub fn lookup(&self, hashes: &[PactHash]) -> Vec<LookupResult<&Transaction>> {
    hashes
      .iter()
      .map(|h| self.pending.get(h).map_or(LookupResult::Missing, LookupResult::Pending))
      .collect()
  }

  /// `mempoolCheckBadList`: whether each hash is badlisted.
  #[must_use]
  pub fn check_badlist(&self, hashes: &[PactHash]) -> Vec<bool> {
    hashes.iter().map(|h| self.is_badlisted(h)).collect()
  }

  #[must_use]
  pub fn is_badlisted(&self, hash: &PactHash) -> bool {
    self.badlist.contains_key(hash)
  }

  /// `validateOne`: the checks the pool makes of a transaction by itself,
  /// in Chainweb's order. Its time is checked against the node's clock,
  /// with ten seconds' grace for a creation time ahead of it.
  ///
  /// # Errors
  ///
  /// The first check that fails.
  pub fn validate(&self, tx: &Transaction, now: i64) -> Result<(), InsertError> {
    let limits = &self.config.limits;
    if tx.gas_limit() > limits.block_gas_limit {
      return Err(InsertError::Oversized(limits.block_gas_limit));
    }
    if tx.gas_price().places() > MAX_PRICE_PLACES {
      return Err(InsertError::Other(format!(
        "This transaction's gas price: {} is not correctly rounded. It should be rounded to at most 12 decimal places.",
        tx.gas_price()
      )));
    }
    if *tx.gas_price() < limits.min_gas_price {
      return Err(InsertError::Undersized(
        tx.gas_price().clone(),
        limits.min_gas_price.clone(),
      ));
    }
    ttl_check(tx, now)?;
    if self.current.contains(&(tx.expiry(), tx.hash())) {
      return Err(InsertError::Duplicate);
    }
    if self.is_badlisted(&tx.hash()) {
      return Err(InsertError::Badlisted);
    }
    self.metadata(tx)
  }

  /// `preInsertSingle`: the transaction's chain, signature count and
  /// network.
  fn metadata(&self, tx: &Transaction) -> Result<(), InsertError> {
    let payload = tx.payload();
    let chain = &payload.meta.chain_id;
    if chain.parse::<u32>().is_err() {
      return Err(InsertError::Other("Unparsable ChainId".to_owned()));
    }
    if *chain != self.config.chain.to_string() {
      return Err(InsertError::MetadataMismatch);
    }
    if tx.command().sigs.len() > MAX_SIGNATURES {
      return Err(InsertError::Other("Too many signatures".to_owned()));
    }
    if payload.network_id.as_deref() != Some(self.config.network.as_str()) {
      return Err(InsertError::MetadataMismatch);
    }
    Ok(())
  }

  /// `mempoolInsertCheckVerbose`, what `/send` asks: each transaction's
  /// [`Mempool::validate`], then `check`, the Pact service's pre-insert
  /// check on the chain's latest state, for those that pass. Results are
  /// by position, except that a hash repeated in the batch has one
  /// result, at its last position, as Chainweb keys them by hash.
  pub fn insert_check(
    &self,
    txs: &[Transaction],
    now: i64,
    mut check: impl FnMut(&Transaction) -> Result<(), InsertError>,
  ) -> Vec<Checked> {
    let mut results: BTreeMap<PactHash, (usize, Result<(), InsertError>)> = BTreeMap::new();
    for (i, tx) in txs.iter().enumerate() {
      results.insert(tx.hash(), (i, self.validate(tx, now)));
    }
    let mut passed: Vec<(PactHash, usize)> = results
      .iter()
      .filter(|(_, (_, r))| r.is_ok())
      .map(|(h, (i, _))| (*h, *i))
      .collect();
    passed.sort_by_cached_key(|(h, _)| order::key(h));
    for (hash, i) in passed {
      if let Err(e) = check(&txs[i]) {
        results.insert(hash, (i, Err(e)));
      }
    }
    let mut checked: Vec<Checked> = results
      .into_iter()
      .map(|(hash, (index, result))| Checked { index, hash, result })
      .collect();
    checked.sort_by_key(|c| c.index);
    checked
  }

  /// `mempoolInsert` with its checks, as transactions from a peer arrive:
  /// those that fail [`Mempool::validate`] or `check` are dropped
  /// silently.
  pub fn insert_checked(
    &mut self,
    txs: Vec<Transaction>,
    now: i64,
    mut check: impl FnMut(&Transaction) -> Result<(), InsertError>,
  ) {
    let valid: Vec<Transaction> = txs.into_iter().filter(|tx| self.validate(tx, now).is_ok()).collect();
    let checked = valid.into_iter().filter(|tx| check(tx).is_ok()).collect();
    self.insert_unchecked(checked);
  }

  /// `mempoolInsert` without checks, after `/send` has checked a batch or
  /// for transactions a reorganisation returns: as many as fit under
  /// [`MAX_PENDING`] join the pending set and the recent log.
  pub fn insert_unchecked(&mut self, txs: Vec<Transaction>) {
    let room = MAX_PENDING.saturating_sub(self.pending.len());
    let mut hashes = Vec::with_capacity(txs.len().min(room));
    for tx in txs.into_iter().take(room) {
      hashes.push(tx.hash());
      self.pending.insert(tx.hash(), tx);
    }
    self.recent.record(&hashes, self.config.max_recent);
  }

  /// `mempoolMarkValidated`: transactions now in a block leave the
  /// pending set, and are remembered until they expire so that a peer
  /// that has not seen the block cannot insert them again.
  pub fn mark_validated(&mut self, txs: &[Transaction], now: i64) {
    for tx in txs {
      self.pending.remove(&tx.hash());
    }
    self.prune_current(now);
    for tx in txs {
      self.current.insert((tx.expiry(), tx.hash()));
    }
    self.prune_current(now);
  }

  /// Forgets transactions in blocks that have expired; past
  /// [`MAX_CURRENT`], also the soonest to expire, at least a thousand.
  /// Chainweb drops random ones there; either way the pool can only fail
  /// to recognise a transaction it has seen in a block, which the Pact
  /// service's own check then catches.
  fn prune_current(&mut self, now: i64) {
    self.current = self.current.split_off(&(now, PactHash::from_bytes([0; 32])));
    let len = self.current.len();
    if len >= MAX_CURRENT {
      for _ in 0..len.min((len - MAX_CURRENT).max(1000)) {
        self.current.pop_first();
      }
    }
  }

  /// `mempoolAddToBadList`: the transactions leave the pending set and
  /// are refused for the longest time-to-live from `now`.
  pub fn add_to_badlist(&mut self, hashes: &[PactHash], now: i64) {
    let until = now.wrapping_add(MAX_TTL * MICROS);
    for h in hashes {
      self.pending.remove(h);
      self.badlist.insert(*h, until);
    }
  }

  /// `mempoolPrune`: expired transactions leave the pending set and the
  /// badlist.
  pub fn prune(&mut self, now: i64) {
    self.pending.retain(|_, tx| tx.expiry() > now);
    self.badlist.retain(|_, until| *until > now);
  }

  /// `mempoolGetPendingTransactions` as `getPending` answers it: every
  /// pending hash, or with the high-water mark of an earlier answer from
  /// this pool those inserted since (newest first) if its log reaches
  /// back that far.
  #[must_use]
  pub fn get_pending(&self, since: Option<HighwaterMark>) -> PendingTransactions {
    let recent = since
      .filter(|hw| hw.nonce == self.nonce)
      .and_then(|hw| self.recent.since(hw.tx_id, self.config.max_recent));
    let hashes = match recent {
      Some(hashes) => hashes.into_iter().filter(|h| self.pending.contains_key(h)).collect(),
      None => self.pending_hashes(),
    };
    PendingTransactions {
      hashes,
      high_water_mark: HighwaterMark {
        nonce: self.nonce,
        tx_id: self.recent.next,
      },
    }
  }

  /// `mempoolGetBlock`: transactions for a new block, in Chainweb's order.
  ///
  /// Expired transactions are pruned first. Then, in rounds until a round
  /// finds nothing, the pending transactions outside `fill.exclude` are
  /// taken by gas price, highest first, each whose gas limit fits what is
  /// left (skipping at most 200 in a row that do not), and validated by
  /// `check`, the Pact service's check against the new block's parent. A
  /// transaction that fails it, or whose gas limit exceeds the block gas
  /// limit, is badlisted until it expires. The chosen transactions stay
  /// pending until a block holding them is marked validated.
  ///
  /// The result is ordered by gas price, highest first; among equal
  /// prices, later rounds first and within a round the reverse of the
  /// order they were taken in.
  pub fn get_block<T>(
    &mut self,
    fill: &BlockFill,
    now: i64,
    mut check: impl FnMut(&Transaction) -> Result<T, InsertError>,
  ) -> Vec<T> {
    self.prune(now);
    let block_gas_limit = self.config.limits.block_gas_limit;
    let mut candidates: Vec<(PactHash, Decimal)> = self
      .pending
      .iter()
      .filter(|(h, _)| !fill.exclude.contains(h))
      .map(|(h, tx)| (*h, tx.gas_price().clone()))
      .collect();
    candidates.sort_by_cached_key(|(h, _)| order::key(h));
    // Stable, so equal prices keep the `HashMap` order.
    candidates.sort_by(|a, b| b.1.cmp(&a.1));
    let mut remaining = fill.gas_limit;
    let mut rounds: Vec<Vec<(Decimal, T)>> = Vec::new();
    loop {
      let batch = self.next_batch(&mut candidates, remaining);
      if batch.is_empty() {
        break;
      }
      let mut good = Vec::new();
      for hash in batch.into_iter().rev() {
        let Some(tx) = self.pending.get(&hash) else {
          continue;
        };
        match check(tx) {
          Ok(out) if tx.gas_limit() <= block_gas_limit => {
            remaining -= tx.gas_limit();
            good.push((tx.gas_price().clone(), out));
          },
          _ => {
            let expiry = tx.expiry();
            self.pending.remove(&hash);
            self.badlist.insert(hash, expiry);
          },
        }
      }
      rounds.push(good);
    }
    let mut out: Vec<(Decimal, T)> = rounds.into_iter().rev().flatten().collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, t)| t).collect()
  }

  /// One round of block filling: from the candidates in order, those
  /// whose gas limits fit `remaining`, removed from the candidates.
  fn next_batch(&self, candidates: &mut Vec<(PactHash, Decimal)>, remaining: u64) -> Vec<PactHash> {
    let mut left = remaining;
    let mut in_a_row = 0;
    let mut taken = Vec::new();
    for (hash, _) in candidates.iter() {
      if in_a_row >= MAX_IN_A_ROW || left == 0 {
        break;
      }
      let size = self.pending.get(hash).map_or(u64::MAX, Transaction::gas_limit);
      if size <= left {
        left -= size;
        taken.push(*hash);
        in_a_row = 0;
      } else {
        in_a_row += 1;
      }
    }
    candidates.retain(|(h, _)| !taken.contains(h));
    taken
  }

  /// Chainweb's `processFork` once the transactions of the blocks that
  /// left the chain (`orphaned`) and of those that joined it (`mined`)
  /// are known: an orphaned transaction not mined again, and within its
  /// time-to-live by `now`, is pending again; every mined one is marked
  /// validated. The number reintroduced.
  pub fn process_fork(&mut self, orphaned: Vec<Transaction>, mined: Vec<Transaction>, now: i64) -> usize {
    let mined: BTreeMap<PactHash, Transaction> = mined.into_iter().map(|tx| (tx.hash(), tx)).collect();
    let orphaned: BTreeMap<PactHash, Transaction> = orphaned.into_iter().map(|tx| (tx.hash(), tx)).collect();
    let mut back: Vec<Transaction> = orphaned
      .into_values()
      .filter(|tx| !mined.contains_key(&tx.hash()) && ttl_check(tx, now).is_ok())
      .collect();
    back.sort_by_cached_key(|tx| order::key(&tx.hash()));
    let count = back.len();
    self.insert_unchecked(back);
    let mut mined: Vec<Transaction> = mined.into_values().collect();
    mined.sort_by_cached_key(|tx| order::key(&tx.hash()));
    self.mark_validated(&mined, now);
    count
  }
}

/// `txTTLCheck`: created before `now` plus ten seconds, and neither `now`
/// nor the creation time past the expiry.
///
/// # Errors
///
/// `TimeInFuture` or `TtlExpired`.
pub fn ttl_check(tx: &Transaction, now: i64) -> Result<(), InsertError> {
  if tx.creation_time() >= now.wrapping_add(CLOCK_GRACE) {
    return Err(InsertError::TimeInFuture);
  }
  if !(now < tx.expiry() && tx.creation_time() < tx.expiry()) {
    return Err(InsertError::TtlExpired);
  }
  Ok(())
}

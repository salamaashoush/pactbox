//! Chainweb's mempool synchronisation between peers (`syncMempools'`),
//! without its transport. A session first pulls every pending hash from
//! the remote pool, fetches the transactions the local pool lacks and
//! pushes those the remote lacks; after that it polls the remote for
//! what it inserted since the last high-water mark and fetches those.
//!
//! [`Peer`] is the remote pool's P2P API (`getPending`, `lookup`,
//! `insert`); [`Missing`] and [`push_batches`] are the steps over the
//! local pool, for a transport that drives the exchange itself.

use std::collections::BTreeSet;

use kda_chainweb_pact::InsertError;
use kda_pact_crypto::PactHash;

use crate::api::{HighwaterMark, LookupResult, PendingTransactions};
use crate::pool::Mempool;
use crate::transaction::Transaction;

/// The most transactions a session fetches from one peer.
pub const MAX_FETCH: usize = 5000;
/// The pending hashes a pool hands out at a time; each group's
/// transactions the remote lacks go out in one insertion.
pub const CHUNK: usize = 1024;

/// A remote pool, as its P2P API offers it.
pub trait Peer {
  type Error;

  /// `getPending`: the remote's pending hashes, or those inserted since
  /// `since`, and its high-water mark.
  ///
  /// # Errors
  ///
  /// The transport's.
  fn get_pending(&mut self, since: Option<HighwaterMark>) -> Result<PendingTransactions, Self::Error>;

  /// `lookup`: the remote's pending transactions with these hashes.
  ///
  /// # Errors
  ///
  /// The transport's.
  fn lookup(&mut self, hashes: &[PactHash]) -> Result<Vec<LookupResult<Transaction>>, Self::Error>;

  /// `insert`: transactions for the remote to check and add.
  ///
  /// # Errors
  ///
  /// The transport's.
  fn insert(&mut self, txs: Vec<Transaction>) -> Result<(), Self::Error>;
}

/// What a remote's pending hashes ask of the local pool (`syncChunk`):
/// the hashes it lacks, in the groups they arrived in, and every hash the
/// remote has. Once a group would bring the count of missing hashes to
/// [`MAX_FETCH`], that group and every later one are ignored.
#[derive(Clone, Debug, Default)]
pub struct Missing {
  count: usize,
  groups: Vec<Vec<PactHash>>,
  remote: BTreeSet<PactHash>,
  too_many: bool,
}

impl Missing {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// Adds one group of the remote's pending hashes.
  pub fn add(&mut self, local: &Mempool, hashes: &[PactHash]) {
    if self.too_many {
      return;
    }
    let members = local.member(hashes);
    let missing: Vec<PactHash> = hashes
      .iter()
      .zip(members)
      .filter(|(_, known)| !known)
      .map(|(h, _)| *h)
      .collect();
    let count = self.count + missing.len();
    if count >= MAX_FETCH {
      self.too_many = true;
      return;
    }
    self.count = count;
    self.groups.push(missing);
    self.remote.extend(hashes.iter().copied());
  }

  /// How many hashes the local pool lacks.
  #[must_use]
  pub fn count(&self) -> usize {
    self.count
  }

  /// The groups of missing hashes, in the order they are fetched: the
  /// latest group first.
  #[must_use]
  pub fn groups(&self) -> Vec<&[PactHash]> {
    self.groups.iter().rev().map(Vec::as_slice).collect()
  }

  /// Every hash the remote reported, while the count stayed under
  /// [`MAX_FETCH`].
  #[must_use]
  pub fn remote(&self) -> &BTreeSet<PactHash> {
    &self.remote
  }
}

/// The local pool's pending transactions that `remote` lacks, one batch
/// for each group of [`CHUNK`] pending hashes that has any.
#[must_use]
pub fn push_batches(local: &Mempool, remote: &BTreeSet<PactHash>) -> Vec<Vec<Transaction>> {
  local
    .pending_hashes()
    .chunks(CHUNK)
    .filter_map(|chunk| {
      let wanted: Vec<PactHash> = chunk.iter().filter(|h| !remote.contains(h)).copied().collect();
      let txs: Vec<Transaction> = local
        .lookup(&wanted)
        .into_iter()
        .filter_map(|r| match r {
          LookupResult::Pending(tx) => Some(tx.clone()),
          LookupResult::Missing => None,
        })
        .collect();
      (!txs.is_empty()).then_some(txs)
    })
    .collect()
}

/// How the local pool checks what it fetches: the node's clock and the
/// Pact service's pre-insert check.
pub struct Local<'a, F> {
  pub pool: &'a mut Mempool,
  pub now: i64,
  pub check: F,
}

/// One sync session with a peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
  high_water_mark: HighwaterMark,
}

/// What one exchange moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exchanged {
  /// Transactions fetched from the remote (before the local checks).
  pub fetched: usize,
  /// Transactions pushed to the remote.
  pub pushed: usize,
}

impl Session {
  /// The initial exchange: every pending hash of the remote, the
  /// transactions the local pool lacks fetched and inserted with its
  /// checks, and those the remote lacks pushed to it.
  ///
  /// # Errors
  ///
  /// The transport's.
  pub fn start<P: Peer, F>(local: &mut Local<'_, F>, remote: &mut P) -> Result<(Self, Exchanged), P::Error>
  where
    F: FnMut(&Transaction) -> Result<(), InsertError>,
  {
    let (missing, high_water_mark) = Self::pull(local, remote, None)?;
    let fetched = fetch(local, remote, &missing)?;
    let mut pushed = 0;
    for batch in push_batches(local.pool, missing.remote()) {
      pushed += batch.len();
      remote.insert(batch)?;
    }
    Ok((Self { high_water_mark }, Exchanged { fetched, pushed }))
  }

  /// A later exchange: the remote's insertions since the last high-water
  /// mark, fetched as at the start. Nothing is pushed.
  ///
  /// # Errors
  ///
  /// The transport's.
  pub fn poll<P: Peer, F>(&mut self, local: &mut Local<'_, F>, remote: &mut P) -> Result<Exchanged, P::Error>
  where
    F: FnMut(&Transaction) -> Result<(), InsertError>,
  {
    let (missing, high_water_mark) = Self::pull(local, remote, Some(self.high_water_mark))?;
    let fetched = fetch(local, remote, &missing)?;
    self.high_water_mark = high_water_mark;
    Ok(Exchanged { fetched, pushed: 0 })
  }

  /// The remote's high-water mark as of the last exchange.
  #[must_use]
  pub fn high_water_mark(&self) -> HighwaterMark {
    self.high_water_mark
  }

  fn pull<P: Peer, F>(
    local: &Local<'_, F>,
    remote: &mut P,
    since: Option<HighwaterMark>,
  ) -> Result<(Missing, HighwaterMark), P::Error> {
    let pending = remote.get_pending(since)?;
    let mut missing = Missing::new();
    missing.add(local.pool, &pending.hashes);
    Ok((missing, pending.high_water_mark))
  }
}

fn fetch<P: Peer, F>(local: &mut Local<'_, F>, remote: &mut P, missing: &Missing) -> Result<usize, P::Error>
where
  F: FnMut(&Transaction) -> Result<(), InsertError>,
{
  let mut fetched = 0;
  for group in missing.groups() {
    let txs: Vec<Transaction> = remote
      .lookup(group)?
      .into_iter()
      .filter_map(|r| match r {
        LookupResult::Pending(tx) => Some(tx),
        LookupResult::Missing => None,
      })
      .collect();
    fetched += txs.len();
    local.pool.insert_checked(txs, local.now, &mut local.check);
  }
  Ok(fetched)
}

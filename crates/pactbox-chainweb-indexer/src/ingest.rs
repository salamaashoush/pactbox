//! The writer: one loop over a [`Source`], per chain and per round. A
//! chain whose head moved past the indexed head gets the blocks above it
//! a page at a time, each page the indexed head's descendants, committed
//! with the head row. A block that is not a child of the indexed head
//! means the source reorganised: the writer walks down to the height
//! where the source and the index agree, deletes above it, and goes on.
//! An empty chain starts at its floor, so a fresh index and a running one
//! take the same path, and every chain's index is a contiguous run from
//! its floor to its head.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pactbox_chainweb_sync::{BlockStream, SourcedBlock, StreamError};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, ForkHeight};
use tokio::sync::broadcast;

use crate::account;
use crate::decode;
use crate::index::{Account, Index, IndexError, Read};
use crate::metrics::Metrics;
use crate::source::{Heads, Source};

/// Blocks indexed in one commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Indexed {
  pub chain: ChainId,
  pub from: u64,
  pub to: u64,
}

/// What a writer indexes.
#[derive(Clone, Debug)]
pub struct Config {
  pub database: PathBuf,
  pub version: ChainwebVersion,
  /// The lowest height indexed on every chain; by default the `pact5`
  /// fork's, or each chain's genesis height when `from_genesis` is true.
  pub floor: Option<u64>,
  /// Index full history from each chain's genesis height (including pre-Pact 5 blocks).
  pub from_genesis: bool,
  /// Blocks read and committed at a time.
  pub page: usize,
  /// Pages one chain gets in a round before the next chain's turn.
  pub pages_per_round: usize,
  /// Stale account balances refreshed when the index is caught up.
  pub refresh: usize,
}

impl Config {
  #[must_use]
  pub fn new(database: PathBuf, version: ChainwebVersion) -> Self {
    Self {
      database,
      version,
      floor: None,
      from_genesis: false,
      page: 200,
      pages_per_round: 8,
      refresh: 100,
    }
  }

  /// The lowest height of `chain` the index holds, before the source's
  /// own limits; `None` for a chain the decoder cannot read.
  #[must_use]
  pub fn floor(&self, chain: ChainId) -> Option<u64> {
    let genesis = self.version.genesis_height(chain)?;
    if self.from_genesis && self.floor.is_none() {
      return Some(genesis);
    }
    let floor = match self.floor {
      Some(f) => f,
      None => match self.version.forks.height(Fork::Pact5, chain) {
        ForkHeight::Genesis => genesis,
        ForkHeight::Height(h) => h,
        ForkHeight::Number(_) | ForkHeight::Never => return None,
      },
    };
    Some(floor.max(genesis))
  }
}

/// The writer over one source.
pub struct Writer<S> {
  index: Index,
  source: S,
  config: Config,
  events: broadcast::Sender<Indexed>,
  metrics: Arc<Metrics>,
}

impl<S: Source> Writer<S> {
  /// Opens or creates the index `config` names, to fill from `source`.
  ///
  /// # Errors
  ///
  /// The index failing to open.
  pub fn open(config: Config, source: S, events: broadcast::Sender<Indexed>) -> Result<Self, IndexError> {
    Self::open_with_metrics(config, source, events, Arc::new(Metrics::new()))
  }

  /// Opens or creates the index with a shared [`Metrics`] collector.
  ///
  /// # Errors
  ///
  /// The index failing to open.
  pub fn open_with_metrics(
    config: Config,
    source: S,
    events: broadcast::Sender<Indexed>,
    metrics: Arc<Metrics>,
  ) -> Result<Self, IndexError> {
    let conn = crate::index::open(&config.database, &config.version)?;
    Ok(Self {
      index: Index::new(conn),
      source,
      config,
      events,
      metrics,
    })
  }

  #[must_use]
  pub fn metrics(&self) -> Arc<Metrics> {
    Arc::clone(&self.metrics)
  }

  /// One round over every chain of the source: whether anything changed.
  ///
  /// # Errors
  ///
  /// The source or the index failing, or a block that does not decode.
  pub fn round(&mut self) -> Result<bool, IndexError> {
    let heads: Heads = self.source.heads().map_err(source_error)?;
    let mut progressed = false;
    for (&chain, &head) in &heads {
      self.metrics.record_source_head(chain, head.0);
      progressed |= self.chain(chain, head)?;
    }
    Ok(progressed)
  }

  /// Rounds until a round changes nothing.
  ///
  /// # Errors
  ///
  /// As [`Writer::round`].
  pub fn catch_up(&mut self) -> Result<(), IndexError> {
    while self.round()? {}
    Ok(())
  }

  fn chain(
    &mut self,
    chain: ChainId,
    (top, top_hash): (u64, pactbox_chainweb_header::BlockHash),
  ) -> Result<bool, IndexError> {
    let Some(floor) = self.config.floor(chain) else {
      return Ok(false);
    };
    let row = if let Some(row) = self.index.chain(chain)? {
      row
    } else {
      self.index.add_chain(chain, floor)?;
      crate::index::ChainRow { floor, head: None }
    };
    let mut progressed = false;
    if row.head.is_none() {
      if top < row.floor {
        return Ok(false);
      }
      let Some((floor, first)) = self.first(chain, row.floor, top)? else {
        return Ok(false);
      };
      self.index.add_chain(chain, floor)?;
      self.commit(chain, vec![first])?;
      progressed = true;
    }
    let page = self.config.page.max(1);
    for _ in 0..self.config.pages_per_round.max(1) {
      let Some((height, hash)) = self.index.chain(chain)?.and_then(|r| r.head) else {
        return Ok(progressed);
      };
      if hash == top_hash {
        return Ok(progressed);
      }
      let from = self
        .index
        .header_at(chain, height)?
        .ok_or_else(|| IndexError::Corrupt(format!("no header at the head of chain {chain}")))?;
      let mut got = Vec::new();
      let mut diverged = false;
      for item in BlockStream::new(&mut self.source, from, page).take(page) {
        match item {
          Ok(block) => got.push(block),
          Err(StreamError::NotAChild { .. }) => {
            diverged = true;
            break;
          },
          Err(StreamError::PayloadMismatch { height }) => {
            return Err(IndexError::Source(format!(
              "chain {chain} at {height}: a payload other than its header's"
            )));
          },
          Err(StreamError::Source(e)) => return Err(source_error(e)),
        }
      }
      let full = got.len() == page;
      if !got.is_empty() {
        self.commit(chain, got)?;
        progressed = true;
      }
      if diverged
        || (!full
          && self
            .index
            .chain(chain)?
            .and_then(|r| r.head)
            .is_some_and(|(h, hash)| hash != top_hash && top <= h))
      {
        let below = self
          .index
          .chain(chain)?
          .and_then(|r| r.head)
          .map_or(top, |(h, _)| h.min(top));
        let fork = self.fork_point(chain, below)?;
        self.index.rewind(chain, fork)?;
        self.metrics.record_reorg(chain, fork.unwrap_or(0));
        progressed = true;
        if fork.is_none() {
          return Ok(progressed);
        }
        continue;
      }
      if !full {
        return Ok(progressed);
      }
    }
    Ok(progressed)
  }

  /// The chain's first block at or above `floor`: the floor's, or where
  /// the source holds no payloads that low, the lowest it holds.
  fn first(&mut self, chain: ChainId, floor: u64, top: u64) -> Result<Option<(u64, SourcedBlock)>, IndexError> {
    if let Some(b) = self.source.block(chain, floor).map_err(source_error)? {
      return Ok(Some((floor, b)));
    }
    let (mut missing, mut held) = (floor, top);
    let Some(mut found) = self.source.block(chain, top).map_err(source_error)? else {
      return Ok(None);
    };
    while held - missing > 1 {
      let mid = missing + (held - missing) / 2;
      match self.source.block(chain, mid).map_err(source_error)? {
        Some(b) => {
          held = mid;
          found = b;
        },
        None => missing = mid,
      }
    }
    Ok(Some((held, found)))
  }

  /// The highest height at or below `top` where the index and the source
  /// hold the same block; `None` when they agree nowhere above the floor.
  fn fork_point(&mut self, chain: ChainId, top: u64) -> Result<Option<u64>, IndexError> {
    let floor = self.index.chain(chain)?.map_or(0, |r| r.floor);
    let mut h = top;
    while h >= floor {
      let ours = self.index.hash_at(chain, h)?;
      let theirs = self
        .source
        .block(chain, h)
        .map_err(source_error)?
        .map(|(b, _)| b.hash());
      if ours.is_some() && ours == theirs {
        return Ok(Some(h));
      }
      if h == 0 {
        break;
      }
      h -= 1;
    }
    Ok(None)
  }

  fn commit(&mut self, chain: ChainId, blocks: Vec<SourcedBlock>) -> Result<(), IndexError> {
    let (Some(from), Some(to)) = (
      blocks.first().map(|(h, _)| h.height()),
      blocks.last().map(|(h, _)| h.height()),
    ) else {
      return Ok(());
    };
    let decoded = blocks
      .into_iter()
      .map(|(header, payload)| {
        let height = header.height();
        decode::block(header, &payload).map_err(|error| IndexError::Decode { chain, height, error })
      })
      .collect::<Result<Vec<_>, _>>()?;
    let block_count = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
    let tx_count: u64 = decoded
      .iter()
      .map(|b| u64::try_from(b.transactions.len()).unwrap_or(u64::MAX))
      .sum();
    let event_count: u64 = decoded
      .iter()
      .map(|b| {
        let cb = u64::try_from(b.coinbase_events.len()).unwrap_or(u64::MAX);
        let txs: u64 = b
          .transactions
          .iter()
          .map(|t| u64::try_from(t.events.len()).unwrap_or(u64::MAX))
          .sum();
        cb.saturating_add(txs)
      })
      .sum();
    self.index.append(chain, &decoded)?;
    self
      .metrics
      .record_commit(chain, block_count, tx_count, event_count, to);
    let _ = self.events.send(Indexed { chain, from, to });
    Ok(())
  }

  /// Reads up to `limit` stale balances through the source and caches
  /// them; how many it read.
  ///
  /// # Errors
  ///
  /// The index failing. An account the source cannot read stays stale.
  pub fn refresh(&mut self, limit: usize) -> Result<usize, IndexError> {
    let stale = self.index.stale(limit)?;
    let now = SystemTime::now()
      .duration_since(UNIX_EPOCH)
      .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let mut read = 0;
    for (chain, module, account, token) in stale {
      let at = self.index.chain(chain)?.and_then(|r| r.head).map_or(0, |(h, _)| h);
      let command = account::details_command(&self.config.version.name, chain, &module, &account, &token, now);
      let Ok(result) = self.source.local(chain, &command) else {
        continue;
      };
      let found = account::Details::of(&result.result);
      let key = Account {
        chain,
        module: &module,
        name: &account,
        token: &token,
      };
      self.index.refreshed(
        &key,
        &Read {
          balance: found.balance,
          guard: found.guard.map(|g| g.to_stable_json()),
          keys: found.keys,
          at,
        },
      )?;
      read += 1;
    }
    Ok(read)
  }

  /// Indexes until `stop` is set: rounds while they change something,
  /// then refreshes stale balances and waits for the source to move.
  pub fn run(mut self, stop: &AtomicBool) {
    let idle = Duration::from_secs(1);
    let mut last_error = String::new();
    while !stop.load(Ordering::Relaxed) {
      match self.round() {
        Ok(true) => last_error.clear(),
        Ok(false) => {
          last_error.clear();
          match self.refresh(self.config.refresh) {
            Ok(n) => self.metrics.record_refresh(u64::try_from(n).unwrap_or(u64::MAX)),
            Err(e) => {
              self.metrics.record_error();
              crate::ui::print_writer_error(&format!("refreshing balances: {e}"));
            },
          }
          self.source.changed(idle);
        },
        Err(e) => {
          self.metrics.record_error();
          let text = e.to_string();
          if text != last_error {
            crate::ui::print_writer_error(&text);
            last_error = text;
          }
          self.source.changed(idle);
        },
      }
    }
  }
}

fn source_error(e: impl std::error::Error) -> IndexError {
  IndexError::Source(e.to_string())
}

/// A writer running on a thread of its own.
pub struct Indexer {
  stop: Arc<AtomicBool>,
  thread: Option<JoinHandle<()>>,
  events: broadcast::Sender<Indexed>,
  metrics: Arc<Metrics>,
}

impl Indexer {
  /// Opens the index and starts filling it from `source` on a thread of
  /// its own.
  ///
  /// # Errors
  ///
  /// The index failing to open, or the thread failing to start.
  pub fn start<S: Source + Send + 'static>(config: Config, source: S) -> Result<Self, IndexError> {
    let (events, _) = broadcast::channel(1024);
    let metrics = Arc::new(Metrics::new());
    let writer = Writer::open_with_metrics(config, source, events.clone(), Arc::clone(&metrics))?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopping = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
      .name("indexer".to_owned())
      .spawn(move || writer.run(&stopping))
      .map_err(|e| IndexError::Source(e.to_string()))?;
    Ok(Self {
      stop,
      thread: Some(thread),
      events,
      metrics,
    })
  }

  /// The commits from now on.
  #[must_use]
  pub fn subscribe(&self) -> broadcast::Receiver<Indexed> {
    self.events.subscribe()
  }

  #[must_use]
  pub fn events(&self) -> broadcast::Sender<Indexed> {
    self.events.clone()
  }

  /// Live Prometheus metrics collector for this indexer.
  #[must_use]
  pub fn metrics(&self) -> Arc<Metrics> {
    Arc::clone(&self.metrics)
  }
}

impl Drop for Indexer {
  fn drop(&mut self) {
    self.stop.store(true, Ordering::Relaxed);
    if let Some(t) = self.thread.take() {
      let _ = t.join();
    }
  }
}

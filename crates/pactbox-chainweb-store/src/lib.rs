//! A node's storage: the header store, payload store, cut, branches,
//! transaction index, and refused-block table in a `RocksDB` database
//! (`blocks/`), and each chain's Pact state in its own database.
//!
//! A branch starts at the chain's genesis block ([`Store::init_genesis`])
//! or at a block whose state came from elsewhere
//! ([`Store::import_snapshot`]); either way through
//! [`Store::start_branch`]. Headers below such a start can join the branch
//! for SPV with no state of their own.
//!
//! [`Store::replay`] fills a chain from a [`BlockSource`]: each block is
//! checked against its predecessor, run by the Pact service on the
//! chain's state with SPV bounded to the chain's own history, and added to
//! the branch only once its outputs match.

mod backup;
mod compact;
mod db;
mod headers;
mod oracle;
mod pact;
mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use pactbox_api::Command;
use pactbox_chainweb_header::{BlockHash, BlockHeader, Cut, Versions, genesis_header};
use pactbox_chainweb_pact::{BlockError, Executor, PactState};
use pactbox_chainweb_payload::{MinimalPayload, PayloadData, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_sync::{BlockSource, BlockStream, StreamError};
use pactbox_chainweb_version::{ChainId, ChainwebVersion};
use pactbox_crypto::PactHash;
use pactbox_db::{DbError, PactDb, TxId};
use pactbox_ir::Locations;
use rocksdb::{Direction, IteratorMode, WriteBatch};

use db::{
  BlocksDb, CF_BRANCH, CF_BRANCH_HASH, CF_CUT, CF_HEADER_CANDIDATES, CF_HEADERS, CF_HEADERS_HEIGHT, CF_HEADERS_PAYLOAD,
  CF_META, CF_PAYLOAD_DATA, CF_PAYLOADS, CF_PROVIDER_PAYLOADS, CF_REFUSED, CF_TXS, CF_TXS_HEIGHT, RocksBudget,
  branch_key, branch_val, decode_branch_key, decode_branch_val, decode_header_height_key, decode_tx_height_key,
  decode_tx_val, header_height_key, header_payload_key, tx_height_key, tx_key, tx_val,
};

pub use compact::{Compacted, ForkPruning, Retention};
pub use headers::headers_beside;
pub use oracle::StoreOracle;
pub use pact::RocksPactDb;
pub use snapshot::{ImportError, Imported, Rows, Snapshot, consensus_final};

#[derive(Debug)]
pub enum StoreError {
  Rocks(rocksdb::Error),
  Sqlite(rusqlite::Error),
  Db(DbError),
  /// The store was created for another version.
  Version {
    stored: u32,
    opened: u32,
  },
  UnknownChain(ChainId),
  /// A header that does not extend the chain's branch.
  NotTheHead {
    chain: ChainId,
    height: u64,
  },
  /// A stored header or payload that no longer decodes.
  Corrupt(String),
  /// The chain's branch has already started.
  Initialised(ChainId),
  /// No block whose Pact state the store holds at this height.
  NotExecuted {
    chain: ChainId,
    height: u64,
  },
  /// Headers that do not chain up to the block a branch starts at.
  NotAHistory {
    chain: ChainId,
    height: u64,
  },
  /// A block's proof leads to a header the store does not have, which may
  /// be one of the proof window's that it lacks: the block is not known to
  /// be invalid.
  HistoryTooShort {
    chain: ChainId,
    header: BlockHash,
    stored_from: u64,
    needed_from: u64,
  },
}

impl fmt::Display for StoreError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Rocks(e) => write!(f, "{e}"),
      Self::Sqlite(e) => write!(f, "{e}"),
      Self::Db(e) => write!(f, "{e:?}"),
      Self::Version { stored, opened } => {
        write!(f, "the store holds version {stored:#010x}, not {opened:#010x}")
      },
      Self::UnknownChain(c) => write!(f, "no chain {c}"),
      Self::NotTheHead { chain, height } => write!(f, "block {height} does not extend chain {chain}'s head"),
      Self::Corrupt(what) => write!(f, "corrupt store: {what}"),
      Self::Initialised(c) => write!(f, "chain {c}'s branch has already started"),
      Self::NotExecuted { chain, height } => {
        write!(f, "chain {chain} has no block with Pact state at height {height}")
      },
      Self::NotAHistory { chain, height } => {
        write!(
          f,
          "the header at height {height} is not an ancestor of chain {chain}'s first block"
        )
      },
      Self::HistoryTooShort {
        chain,
        header,
        stored_from,
        needed_from,
      } => write!(
        f,
        "chain {chain}'s history is too short to check a proof leading to block {header}: headers are stored from \
         height {stored_from}, proofs reach back to {needed_from}; import the snapshot again with the node's \
         rocksDb directory beside its sqlite directory"
      ),
    }
  }
}

impl std::error::Error for StoreError {}

impl From<rocksdb::Error> for StoreError {
  fn from(e: rocksdb::Error) -> Self {
    Self::Rocks(e)
  }
}

impl From<rusqlite::Error> for StoreError {
  fn from(e: rusqlite::Error) -> Self {
    Self::Sqlite(e)
  }
}

impl From<DbError> for StoreError {
  fn from(e: DbError) -> Self {
    Self::Db(e)
  }
}

/// Why a replay stopped.
#[derive(Debug)]
pub enum ReplayError<E> {
  Stream(StreamError<E>),
  Block { height: u64, error: BlockError },
  Store(StoreError),
}

impl<E: fmt::Display> fmt::Display for ReplayError<E> {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Stream(e) => write!(f, "{e}"),
      Self::Block { height, error } => write!(f, "block {height}: {error}"),
      Self::Store(e) => write!(f, "{e}"),
    }
  }
}

impl<E: std::error::Error + 'static> std::error::Error for ReplayError<E> {}

impl<E> From<StoreError> for ReplayError<E> {
  fn from(e: StoreError) -> Self {
    Self::Store(e)
  }
}

/// Heights and transaction ids in SQLite's signed integers (used when reading
/// Haskell SQLite snapshots).
pub(crate) fn int(n: u64) -> i64 {
  n.cast_signed()
}

pub(crate) fn uint(n: i64) -> u64 {
  n.cast_unsigned()
}

#[derive(Clone)]
pub struct Store {
  db: BlocksDb,
  dir: Option<PathBuf>,
  version: ChainwebVersion,
}

/// One chain's Pact state, as the store's head for the chain left it.
pub struct ChainState {
  pub chain: ChainId,
  pub state: PactState,
}

/// What the store holds for a block on a chain's branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchState {
  /// A header below the block the branch started at, kept for SPV.
  History,
  /// A block whose Pact state ends at this transaction id.
  Pact(TxId),
  /// A block of a chain Pact does not run: its provider accepted it, or
  /// the chain's provider is disabled and its headers are followed alone.
  Synced,
}

/// The tag of a Minimal payload in the provider payload store.
const MINIMAL: u8 = 1;
const EVM: u8 = 2;
const EVM_CANDIDATE: u8 = 3;
const MINIMAL_CANDIDATE: u8 = 4;

impl Store {
  /// Opens or creates the store in `dir`: `RocksDB` block store in `blocks/`
  /// and per-chain Pact databases alongside it.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a store created for another version.
  pub fn open(dir: &Path, version: ChainwebVersion) -> Result<Self, StoreError> {
    std::fs::create_dir_all(dir).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let budget = Arc::new(RocksBudget::new(true));
    let db = BlocksDb::open(dir.to_owned(), &dir.join(BLOCKS), &version, budget, None)?;
    Self::init(db, Some(dir.to_owned()), version)
  }

  /// A temporary store (automatically deleted on drop), chains' Pact state
  /// included.
  ///
  /// # Errors
  ///
  /// `RocksDB` or temp-dir creation failing.
  pub fn in_memory(version: ChainwebVersion) -> Result<Self, StoreError> {
    let temp = tempfile::tempdir().map_err(|e| StoreError::Corrupt(e.to_string()))?;
    let budget = Arc::new(RocksBudget::new(false));
    let root = temp.path().to_owned();
    let blocks_path = root.join(BLOCKS);
    let db = BlocksDb::open(root, &blocks_path, &version, budget, Some(temp))?;
    Self::init(db, None, version)
  }

  fn init(db: BlocksDb, dir: Option<PathBuf>, version: ChainwebVersion) -> Result<Self, StoreError> {
    let version_key = b"version";
    match db.get_cf(CF_META, version_key)? {
      Some(bytes) => {
        let arr: [u8; 4] = bytes
          .try_into()
          .map_err(|_| StoreError::Corrupt("stored version code is not 4 bytes".to_owned()))?;
        let stored = u32::from_be_bytes(arr);
        if stored != version.code {
          return Err(StoreError::Version {
            stored,
            opened: version.code,
          });
        }
      },
      None => {
        db.put_cf(CF_META, version_key, &version.code.to_be_bytes())?;
      },
    }
    Ok(Self { db, dir, version })
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  /// Whether this store is backed by a persistent directory on disk.
  #[must_use]
  pub fn is_file_backed(&self) -> bool {
    self.dir.is_some()
  }

  /// Stores a header the node accepts, which it then serves.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_header(&self, header: &BlockHeader) -> Result<(), StoreError> {
    let mut batch = WriteBatch::default();
    stage_header(&self.db, &mut batch, header)?;
    self.db.write_batch(batch)
  }

  /// A header the node accepts and serves: one that joined a chain's
  /// branch once its provider accepted its block, or was stored as
  /// accepted ([`Store::insert_header`]).
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a stored header that no longer decodes.
  pub fn header(&self, hash: &BlockHash) -> Result<Option<BlockHeader>, StoreError> {
    self
      .db
      .get_cf(CF_HEADERS, &hash.0)?
      .map(|b| decode_header(&b))
      .transpose()
  }

  /// Keeps a header that passed header validation until its chain's
  /// provider has accepted its block, when it joins the headers the node
  /// serves. The node does not serve it before.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_candidate_header(&self, header: &BlockHeader) -> Result<(), StoreError> {
    let hash = header.hash();
    if self.db.get_cf(CF_HEADERS, &hash.0)?.is_some() {
      return Ok(());
    }
    self.db.put_cf(CF_HEADER_CANDIDATES, &hash.0, &header.encode())
  }

  /// A header the node accepts or holds as a candidate.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a stored header that no longer decodes.
  pub fn known_header(&self, hash: &BlockHash) -> Result<Option<BlockHeader>, StoreError> {
    if let Some(h) = self.header(hash)? {
      return Ok(Some(h));
    }
    self
      .db
      .get_cf(CF_HEADER_CANDIDATES, &hash.0)?
      .map(|b| decode_header(&b))
      .transpose()
  }

  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_payload(&self, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    let mut batch = WriteBatch::default();
    stage_payload(&self.db, &mut batch, payload)?;
    self.db.write_batch(batch)
  }

  /// Stores a payload without its outputs, as a pushed cut carries one,
  /// until running its block gives them ([`Store::insert_payload`]).
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_payload_data(&self, data: &PayloadData) -> Result<(), StoreError> {
    if self.db.get_cf(CF_PAYLOADS, &data.payload.hash.0)?.is_some() {
      return Ok(());
    }
    self
      .db
      .put_cf(CF_PAYLOAD_DATA, &data.payload.hash.0, data.to_json().as_bytes())
  }

  /// A payload stored without its outputs.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or stored data that no longer decodes.
  pub fn payload_data(&self, hash: &PayloadHash) -> Result<Option<PayloadData>, StoreError> {
    let Some(bytes) = self.db.get_cf(CF_PAYLOAD_DATA, &hash.0)? else {
      return Ok(None);
    };
    let text = String::from_utf8(bytes).map_err(|e| StoreError::Corrupt(e.to_string()))?;
    PayloadData::parse(&text)
      .map(Some)
      .map_err(|e| StoreError::Corrupt(e.to_string()))
  }

  /// Stores a header with its payload, both or neither.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_block(&self, header: &BlockHeader, payload: &PayloadWithOutputs) -> Result<(), StoreError> {
    let mut batch = WriteBatch::default();
    stage_payload(&self.db, &mut batch, payload)?;
    stage_header(&self.db, &mut batch, header)?;
    self.db.write_batch(batch)
  }

  /// # Errors
  ///
  /// `RocksDB` failing, or a stored payload that no longer decodes.
  pub fn payload(&self, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, StoreError> {
    payload_on(&self.db, hash)
  }

  /// Keeps a Minimal payload under its hash.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_minimal_payload(&self, payload: &MinimalPayload) -> Result<(), StoreError> {
    let mut value = vec![MINIMAL];
    value.extend(payload.encode());
    self.db.put_cf(CF_PROVIDER_PAYLOADS, &payload.hash().0, &value)
  }

  /// The validated Minimal payload kept under `hash`. Candidates are not
  /// returned: Chainweb serves only payloads its provider validated.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a payload under `hash` that is not a Minimal
  /// one or no longer decodes.
  pub fn minimal_payload(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, StoreError> {
    let Some(value) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)? else {
      return Ok(None);
    };
    match value.split_first() {
      Some((&MINIMAL, bytes)) => MinimalPayload::decode(bytes)
        .map(Some)
        .map_err(|_| StoreError::Corrupt(format!("Minimal payload {hash}"))),
      Some((&MINIMAL_CANDIDATE, _)) => Ok(None),
      _ => Err(StoreError::Corrupt(format!("payload {hash} is not a Minimal payload"))),
    }
  }

  /// Keeps a Minimal payload fetched from a peer or mined, which its
  /// provider has not validated yet, unless a validated one is kept.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_minimal_candidate(&self, payload: &MinimalPayload) -> Result<(), StoreError> {
    let hash = payload.hash();
    if let Some(existing) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)?
      && existing.first() == Some(&MINIMAL)
    {
      return Ok(());
    }
    let mut value = vec![MINIMAL_CANDIDATE];
    value.extend(payload.encode());
    self.db.put_cf(CF_PROVIDER_PAYLOADS, &hash.0, &value)
  }

  /// The Minimal payload kept under `hash`, candidate or validated.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a payload under `hash` that no longer decodes.
  pub fn minimal_candidate(&self, hash: &PayloadHash) -> Result<Option<MinimalPayload>, StoreError> {
    let Some(value) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)? else {
      return Ok(None);
    };
    match value.split_first() {
      Some((&(MINIMAL | MINIMAL_CANDIDATE), bytes)) => MinimalPayload::decode(bytes)
        .map(Some)
        .map_err(|_| StoreError::Corrupt(format!("Minimal payload {hash}"))),
      _ => Ok(None),
    }
  }

  /// Keeps an EVM payload's RLP bytes under its Chainweb payload hash.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_evm_payload(&self, hash: &PayloadHash, rlp: &[u8]) -> Result<(), StoreError> {
    let mut value = Vec::with_capacity(1 + rlp.len());
    value.push(EVM);
    value.extend_from_slice(rlp);
    self.db.put_cf(CF_PROVIDER_PAYLOADS, &hash.0, &value)
  }

  /// The validated EVM payload RLP bytes kept under `hash`. Candidates are
  /// not returned, matching Chainweb's rule that unvalidated payloads are
  /// never served.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a payload under `hash` that is not an EVM one.
  pub fn evm_payload(&self, hash: &PayloadHash) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(value) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)? else {
      return Ok(None);
    };
    match value.split_first() {
      Some((&EVM, bytes)) => Ok(Some(bytes.to_vec())),
      Some((&EVM_CANDIDATE, _)) => Ok(None),
      _ => Err(StoreError::Corrupt(format!("payload {hash} is not an EVM payload"))),
    }
  }

  /// Stores an unvalidated EVM payload candidate fetched from a peer, unless
  /// a validated payload is already stored under `hash`.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn insert_evm_candidate(&self, hash: &PayloadHash, rlp: &[u8]) -> Result<(), StoreError> {
    if let Some(existing) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)?
      && existing.first() == Some(&EVM)
    {
      return Ok(());
    }
    let mut value = Vec::with_capacity(1 + rlp.len());
    value.push(EVM_CANDIDATE);
    value.extend_from_slice(rlp);
    self.db.put_cf(CF_PROVIDER_PAYLOADS, &hash.0, &value)
  }

  /// Returns an EVM payload candidate (or validated payload) kept under `hash`.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn evm_candidate(&self, hash: &PayloadHash) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(value) = self.db.get_cf(CF_PROVIDER_PAYLOADS, &hash.0)? else {
      return Ok(None);
    };
    match value.split_first() {
      Some((&(EVM | EVM_CANDIDATE), bytes)) => Ok(Some(bytes.to_vec())),
      _ => Ok(None),
    }
  }

  /// The chain's head and the transaction id its Pact state ended at.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn head(&self, chain: ChainId) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
    Ok(match tip_on(&self.db, chain)? {
      Some((header, BranchState::Pact(end))) => Some((header, end)),
      _ => None,
    })
  }

  /// The chain's head, whatever runs its blocks: the last block its
  /// provider accepted.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn tip(&self, chain: ChainId) -> Result<Option<BlockHeader>, StoreError> {
    Ok(tip_on(&self.db, chain)?.map(|(header, _)| header))
  }

  /// The height of the chain's lowest block whose Pact state the store
  /// holds: its genesis block or the block it was imported at.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn first_executed(&self, chain: ChainId) -> Result<Option<u64>, StoreError> {
    let cf = self.db.cf(CF_BRANCH)?;
    let start = branch_key(chain, 0);
    let prefix = chain.0.to_be_bytes();
    for item in self
      .db
      .db()
      .iterator_cf(cf, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, v) = item?;
      if k.len() != 12 || k[0..4] != prefix {
        break;
      }
      if let (_, BranchState::Pact(_)) = decode_branch_val(&v)? {
        let (_, height) = decode_branch_key(&k)?;
        return Ok(Some(height));
      }
    }
    Ok(None)
  }

  /// The height of the chain's lowest block on its branch, with state or
  /// without.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn branch_start(&self, chain: ChainId) -> Result<Option<u64>, StoreError> {
    let cf = self.db.cf(CF_BRANCH)?;
    let start = branch_key(chain, 0);
    let Some(item) = self
      .db
      .db()
      .iterator_cf(cf, IteratorMode::From(&start, Direction::Forward))
      .next()
    else {
      return Ok(None);
    };
    let (k, _) = item?;
    if k.len() != 12 || k[0..4] != chain.0.to_be_bytes() {
      return Ok(None);
    }
    Ok(Some(decode_branch_key(&k)?.1))
  }

  /// The block at `height` on the chain's branch and the transaction id
  /// its Pact state ended at, if the store holds its state.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn executed(&self, chain: ChainId, height: u64) -> Result<Option<(BlockHeader, TxId)>, StoreError> {
    let Some(bytes) = self.db.get_cf(CF_BRANCH, &branch_key(chain, height))? else {
      return Ok(None);
    };
    let (hash, BranchState::Pact(end)) = decode_branch_val(&bytes)? else {
      return Ok(None);
    };
    let Some(header) = self.header(&hash)? else {
      return Err(StoreError::Corrupt(format!("branch header {hash} is missing")));
    };
    Ok(Some((header, end)))
  }

  /// The header at `height` on the chain's branch.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, StoreError> {
    let Some(bytes) = self.db.get_cf(CF_BRANCH, &branch_key(chain, height))? else {
      return Ok(None);
    };
    let (hash, _) = decode_branch_val(&bytes)?;
    self.header(&hash)
  }

  /// The cut of the branches: every chain's head, the last block its
  /// provider accepted there.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn cut(&self) -> Result<BTreeMap<ChainId, BlockHeader>, StoreError> {
    let mut cut = BTreeMap::new();
    for chain in self.version.graph.chains() {
      if let Some((h, _)) = tip_on(&self.db, chain)? {
        cut.insert(chain, h);
      }
    }
    Ok(cut)
  }

  /// Adds `header`, already stored, to its chain's branch, its Pact state
  /// ending at `end_tx_id`. It must be the head's child.
  ///
  /// # Errors
  ///
  /// A header that does not extend the branch, or `RocksDB` failing.
  pub fn extend(&self, header: &BlockHeader, end_tx_id: TxId) -> Result<(), StoreError> {
    let chain = header.chain();
    let _guard = self.db.lock_chain(chain)?;
    let extends = tip_on(&self.db, chain)?.is_some_and(|(head, state)| {
      matches!(state, BranchState::Pact(_)) && header.parent() == head.hash() && header.height() == head.height() + 1
    });
    if !extends {
      return Err(StoreError::NotTheHead {
        chain,
        height: header.height(),
      });
    }
    let payload = payload_on(&self.db, &header.payload_hash())?
      .ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?;
    let mut batch = WriteBatch::default();
    stage_branch_entry(&self.db, &mut batch, header, BranchState::Pact(end_tx_id))?;
    stage_transactions(&self.db, &mut batch, header, &payload)?;
    self.db.write_batch(batch)
  }

  /// Moves the branch of a chain Pact does not run to `blocks`, ascending,
  /// which leave it at the block at `fork_height`, every header already
  /// stored; the headers that left the branch, lowest first.
  ///
  /// # Errors
  ///
  /// No block at `fork_height` on the branch, `blocks` that do not chain
  /// up to it, or `RocksDB` failing.
  pub fn replace_synced(
    &self,
    chain: ChainId,
    fork_height: u64,
    blocks: &[BlockHeader],
  ) -> Result<Vec<BlockHeader>, StoreError> {
    let _guard = self.db.lock_chain(chain)?;
    let fork = self.on_branch(chain, fork_height)?.ok_or(StoreError::NotExecuted {
      chain,
      height: fork_height,
    })?;
    let mut parent = fork.hash();
    for (i, h) in blocks.iter().enumerate() {
      if h.chain() != chain || h.parent() != parent || h.height() != fork_height + 1 + i as u64 {
        return Err(StoreError::NotTheHead {
          chain,
          height: h.height(),
        });
      }
      parent = h.hash();
    }
    let mut batch = WriteBatch::default();
    let left = stage_rewind(&self.db, &mut batch, chain, fork_height)?;
    for h in blocks {
      stage_branch_entry(&self.db, &mut batch, h, BranchState::Synced)?;
    }
    self.db.write_batch(batch)?;
    Ok(left)
  }

  /// Takes the chain's branch back to the block at `height`, which must
  /// be one whose Pact state the store holds: the blocks above it leave
  /// the branch, and their transactions the index. Reopen the chain
  /// ([`Store::open_chain`]) for its state as of the new head. The headers
  /// that left, lowest first.
  ///
  /// # Errors
  ///
  /// No block with Pact state at `height` on the branch, or `RocksDB` failing.
  pub fn rewind(&self, chain: ChainId, height: u64) -> Result<Vec<BlockHeader>, StoreError> {
    let _guard = self.db.lock_chain(chain)?;
    let mut batch = WriteBatch::default();
    let left = stage_rewind(&self.db, &mut batch, chain, height)?;
    self.db.write_batch(batch)?;
    Ok(left)
  }

  /// Replaces `chain`'s canonical branch above `fork_height` with
  /// `blocks` atomically, returning the orphaned headers lowest first.
  /// Any `Some(payload)` is inserted into the payload store before the
  /// block's transactions are indexed.
  ///
  /// # Errors
  ///
  /// No block with Pact state at `fork_height`, a missing payload, or
  /// `RocksDB` failing.
  pub fn replace_branch(
    &self,
    chain: ChainId,
    fork_height: u64,
    blocks: &[(BlockHeader, TxId, Option<PayloadWithOutputs>)],
  ) -> Result<Vec<BlockHeader>, StoreError> {
    let _guard = self.db.lock_chain(chain)?;
    let mut batch = WriteBatch::default();
    let left = stage_rewind(&self.db, &mut batch, chain, fork_height)?;
    for (header, end_tx_id, new_payload) in blocks {
      let payload = if let Some(p) = new_payload {
        stage_payload(&self.db, &mut batch, p)?;
        p.clone()
      } else {
        payload_on(&self.db, &header.payload_hash())?
          .ok_or_else(|| StoreError::Corrupt(format!("the payload of {} is missing", header.hash())))?
      };
      stage_branch_entry(&self.db, &mut batch, header, BranchState::Pact(*end_tx_id))?;
      stage_transactions(&self.db, &mut batch, header, &payload)?;
    }
    self.db.write_batch(batch)?;
    Ok(left)
  }

  /// Records a block hash Pact refused so it stays refused across restarts.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn mark_refused(&self, hash: &BlockHash) -> Result<(), StoreError> {
    self.db.put_cf(CF_REFUSED, &hash.0, &[])
  }

  /// Every block hash persisted as refused.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing or a stored hash with the wrong length.
  pub fn refused(&self) -> Result<BTreeSet<BlockHash>, StoreError> {
    let cf = self.db.cf(CF_REFUSED)?;
    let mut out = BTreeSet::new();
    for item in self.db.db().iterator_cf(cf, IteratorMode::Start) {
      let (k, _) = item?;
      let arr: [u8; 32] = k
        .as_ref()
        .try_into()
        .map_err(|_| StoreError::Corrupt("a refused block hash".to_owned()))?;
      out.insert(BlockHash(arr));
    }
    Ok(out)
  }

  /// Where the command `request_key` is on the chain's branch: its
  /// block's header and its position in the block.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn locate(&self, chain: ChainId, request_key: &PactHash) -> Result<Option<(BlockHeader, usize)>, StoreError> {
    self.locate_up_to(chain, request_key, u64::MAX)
  }

  /// As [`Store::locate`], ignoring blocks above `max_height` (used when
  /// validating a candidate fork before replacing the branch above it).
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn locate_up_to(
    &self,
    chain: ChainId,
    request_key: &PactHash,
    max_height: u64,
  ) -> Result<Option<(BlockHeader, usize)>, StoreError> {
    let Some(bytes) = self.db.get_cf(CF_TXS, &tx_key(chain, request_key.as_bytes()))? else {
      return Ok(None);
    };
    let (height, position) = decode_tx_val(&bytes)?;
    if height > max_height {
      return Ok(None);
    }
    let Some(header) = self.on_branch(chain, height)? else {
      return Ok(None);
    };
    let position = usize::try_from(position).map_err(|_| StoreError::Corrupt("a transaction position".to_owned()))?;
    Ok(Some((header, position)))
  }

  /// Up to `limit` of the chain's stored headers, on its branch or not,
  /// ascending by height and then hash from `from`, none above `max`.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn headers_from(
    &self,
    chain: ChainId,
    from: Bound<(u64, BlockHash)>,
    max: Option<u64>,
    limit: usize,
  ) -> Result<Vec<BlockHeader>, StoreError> {
    if limit == 0 {
      return Ok(Vec::new());
    }
    let (start_key, exclude_exact) = match from {
      Bound::Unbounded => (header_height_key(chain, 0, &BlockHash([0; 32])), false),
      Bound::Included((h, hash)) => (header_height_key(chain, h, &hash), false),
      Bound::Excluded((h, hash)) => (header_height_key(chain, h, &hash), true),
    };
    let cf = self.db.cf(CF_HEADERS_HEIGHT)?;
    let prefix = chain.0.to_be_bytes();
    let mut out = Vec::with_capacity(limit.min(1024));
    for item in self
      .db
      .db()
      .iterator_cf(cf, IteratorMode::From(&start_key, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      if exclude_exact && k.as_ref() == start_key.as_slice() {
        continue;
      }
      let (_, height, hash) = decode_header_height_key(&k)?;
      if max.is_some_and(|m| height > m) {
        break;
      }
      if let Some(header) = self.header(&hash)? {
        out.push(header);
        if out.len() >= limit {
          break;
        }
      }
    }
    Ok(out)
  }

  /// Starts a chain's branch at `first`, its Pact state ending at
  /// `end_tx_id`: the chain's genesis header, or a later block whose state
  /// the chain's database already holds. `history`, the headers below
  /// `first` in ascending order up to its parent, joins the branch too, as
  /// headers whose Pact state the store does not hold: SPV proofs may lead
  /// to them. The headers are stored with it.
  ///
  /// # Errors
  ///
  /// A chain whose branch has started, a history that does not lead to
  /// `first`, or `RocksDB` failing.
  pub fn start_branch(&self, history: &[BlockHeader], first: &BlockHeader, end_tx_id: TxId) -> Result<(), StoreError> {
    let chain = first.chain();
    let _guard = self.db.lock_chain(chain)?;
    let mut batch = WriteBatch::default();
    self.stage_start_branch(&mut batch, history, first, BranchState::Pact(end_tx_id))?;
    self.db.write_batch(batch)
  }

  /// Starts the branch of a chain Pact does not run at `first`, its
  /// genesis header, stored with it.
  ///
  /// # Errors
  ///
  /// A chain whose branch has started, or `RocksDB` failing.
  pub fn start_synced(&self, first: &BlockHeader) -> Result<(), StoreError> {
    let _guard = self.db.lock_chain(first.chain())?;
    let mut batch = WriteBatch::default();
    self.stage_start_branch(&mut batch, &[], first, BranchState::Synced)?;
    self.db.write_batch(batch)
  }

  pub(crate) fn stage_start_branch(
    &self,
    batch: &mut WriteBatch,
    history: &[BlockHeader],
    first: &BlockHeader,
    state: BranchState,
  ) -> Result<(), StoreError> {
    let chain = first.chain();
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    if self.branch_start(chain)?.is_some() {
      return Err(StoreError::Initialised(chain));
    }
    for (h, next) in history.iter().zip(history.iter().skip(1).chain([first])) {
      if h.chain() != chain || next.parent() != h.hash() || next.height() != h.height() + 1 {
        return Err(StoreError::NotAHistory {
          chain,
          height: h.height(),
        });
      }
    }
    for h in history {
      stage_branch_entry(&self.db, batch, h, BranchState::History)?;
    }
    stage_branch_entry(&self.db, batch, first, state)
  }

  /// Records `cut` as the cut the node follows, its headers already
  /// stored. It is apart from the branches' [`Store::cut`]: a node follows
  /// headers ahead of what Pact has run.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing.
  pub fn set_cut(&self, cut: &Cut) -> Result<(), StoreError> {
    let _guard = self.db.lock_cut();
    let cf = self.db.cf(CF_CUT)?;
    let mut batch = WriteBatch::default();
    for item in self.db.db().iterator_cf(cf, IteratorMode::Start) {
      let (k, _) = item?;
      batch.delete_cf(cf, k);
    }
    for (chain, h) in cut.headers() {
      batch.put_cf(cf, chain.0.to_be_bytes(), h.hash().0);
    }
    self.db.write_batch(batch)
  }

  /// The cut last recorded by [`Store::set_cut`], if any.
  ///
  /// # Errors
  ///
  /// `RocksDB` failing, or a recorded cut whose headers are missing or no
  /// longer form a cut.
  pub fn stored_cut(&self) -> Result<Option<Cut>, StoreError> {
    let cf = self.db.cf(CF_CUT)?;
    let mut headers = BTreeMap::new();
    for item in self.db.db().iterator_cf(cf, IteratorMode::Start) {
      let (k, v) = item?;
      let c_arr: [u8; 4] = k
        .as_ref()
        .try_into()
        .map_err(|_| StoreError::Corrupt("cut chain key is not 4 bytes".to_owned()))?;
      let h_arr: [u8; 32] = v
        .as_ref()
        .try_into()
        .map_err(|_| StoreError::Corrupt("cut header hash is not 32 bytes".to_owned()))?;
      let chain = ChainId(u32::from_be_bytes(c_arr));
      let hash = BlockHash(h_arr);
      let header = self
        .known_header(&hash)?
        .ok_or_else(|| StoreError::Corrupt(format!("the cut's header on chain {chain} is missing")))?;
      headers.insert(chain, header);
    }
    if headers.is_empty() {
      return Ok(None);
    }
    Cut::new(&Versions::new(vec![self.version.clone()]), headers)
      .map(Some)
      .map_err(|e| StoreError::Corrupt(format!("the stored cut: {e}")))
  }

  /// The chain's Pact state as its head left it. A block interrupted
  /// before it joined the branch is undone.
  ///
  /// # Errors
  ///
  /// A chain the version does not have, or `RocksDB` failing.
  pub fn open_chain(&self, chain: ChainId) -> Result<ChainState, StoreError> {
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let chain_db = self.db.chain_db(chain)?;
    let end = self.head(chain)?.map_or(TxId(0), |(_, end)| end);
    let db = RocksPactDb::open_writer(chain_db, Locations::Line, end)?;
    Ok(ChainState {
      chain,
      state: PactState::new(Box::new(db)),
    })
  }

  /// Opens a lock-free read-only `RocksDB` snapshot over `chain`'s Pact state
  /// for concurrent `/local` evaluations without blocking the chain writer.
  /// Set `at_tip` to `true` only when reading at the chain's latest executed
  /// head so historical `rewindDepth` queries never read the tip module cache.
  ///
  /// # Errors
  ///
  /// A chain the version does not have, or `RocksDB` failing.
  pub fn local_snapshot(&self, chain: ChainId, at: TxId, at_tip: bool) -> Result<Box<dyn PactDb>, StoreError> {
    if !self.version.graph.contains(chain) {
      return Err(StoreError::UnknownChain(chain));
    }
    let chain_db = self.db.chain_db(chain)?;
    Ok(Box::new(RocksPactDb::open_snapshot(
      chain_db,
      Locations::Line,
      at,
      at_tip,
    )))
  }

  /// Starts `chain` from its genesis payload: runs it on the chain's empty
  /// state, checks its outputs, and makes its genesis header the head,
  /// its transactions indexed as any block's are.
  ///
  /// # Errors
  ///
  /// A chain that already has a genesis block, a genesis payload whose
  /// outputs differ, or storage failing.
  pub fn init_genesis(
    &self,
    chain: &mut ChainState,
    executor: &mut Executor,
    payload: &PayloadWithOutputs,
  ) -> Result<BlockHeader, ReplayError<std::convert::Infallible>> {
    self.init_genesis_under(chain, executor, payload, payload.payload.hash)
  }

  /// [`Store::init_genesis`] under a genesis header that commits to
  /// `committed`. The Chainweb Revolution branch's evm-development pins
  /// genesis payload hashes in its headers that are not the hashes of the
  /// payloads its Pact chains run, and peers' headers commit to the pins.
  ///
  /// # Errors
  ///
  /// As [`Store::init_genesis`].
  pub fn init_genesis_under(
    &self,
    chain: &mut ChainState,
    executor: &mut Executor,
    payload: &PayloadWithOutputs,
    committed: PayloadHash,
  ) -> Result<BlockHeader, ReplayError<std::convert::Infallible>> {
    let id = chain.chain;
    if self.head(id)?.is_some() {
      return Err(StoreError::Initialised(id).into());
    }
    let header = genesis_header(&self.version, id, committed).ok_or(StoreError::UnknownChain(id))?;
    executor
      .genesis(&mut chain.state, &self.version, id, payload)
      .map_err(|error| ReplayError::Block {
        height: header.height(),
        error,
      })?;
    let _guard = self.db.lock_chain(id)?;
    let mut batch = WriteBatch::default();
    stage_payload(&self.db, &mut batch, payload)?;
    self.stage_start_branch(&mut batch, &[], &header, BranchState::Pact(chain.state.db().tx_id()))?;
    stage_transactions(&self.db, &mut batch, &header, payload)?;
    self.db.write_batch(batch)?;
    Ok(header)
  }

  /// SPV verification for a block whose parent is `parent`: proofs lead to
  /// a header on the chain's branch from the version's proof window up to
  /// the parent.
  #[must_use]
  pub fn oracle(&self, parent: &BlockHeader) -> StoreOracle {
    StoreOracle::new(self.db.clone(), &self.version, parent, self.stored_from(parent.chain()))
  }

  /// The lowest header SPV proofs in the block after `parent` need stored.
  fn needed_from(&self, parent: &BlockHeader) -> u64 {
    StoreOracle::new(self.db.clone(), &self.version, parent, 0).needed_from()
  }

  /// The height of `chain`'s lowest stored header; a chain without a
  /// branch, or a store that fails, has none to vouch for.
  fn stored_from(&self, chain: ChainId) -> u64 {
    self.branch_start(chain).ok().flatten().unwrap_or(u64::MAX)
  }

  /// SPV verification for a block on a candidate fork whose parent is
  /// `parent`: headers on `branch` above `fork_height` are ignored and
  /// `overlay` supplies the candidate fork's headers up to `parent`.
  #[must_use]
  pub fn oracle_on_fork(
    &self,
    parent: &BlockHeader,
    fork_height: u64,
    overlay: BTreeMap<BlockHash, u64>,
  ) -> StoreOracle {
    StoreOracle::on_fork(
      self.db.clone(),
      &self.version,
      parent,
      self.stored_from(parent.chain()),
      fork_height,
      overlay,
    )
  }

  /// Replays `chain` from its head: each block `source` delivers is
  /// stored, run on the chain's state and, once its outputs match, made
  /// the head. Stops when the source has nothing more or after `limit`
  /// blocks; the number replayed. After an error, reopen the chain
  /// ([`Store::open_chain`]) to undo the block that failed.
  ///
  /// # Errors
  ///
  /// A chain with no head, a source failing or handing out blocks that do
  /// not chain, a block whose outputs differ, or storage failing.
  pub fn replay<S: BlockSource>(
    &self,
    chain: &mut ChainState,
    executor: &mut Executor,
    source: &mut S,
    page: usize,
    limit: Option<u64>,
  ) -> Result<u64, ReplayError<S::Error>> {
    let (mut parent, _) = self.head(chain.chain)?.ok_or(StoreError::UnknownChain(chain.chain))?;
    let mut replayed = 0;
    for block in BlockStream::new(source, parent.clone(), page) {
      if limit.is_some_and(|l| replayed >= l) {
        break;
      }
      let (header, payload) = block.map_err(ReplayError::Stream)?;
      self.insert_block(&header, &payload)?;
      let oracle = Rc::new(self.oracle(&parent));
      chain.state.set_spv(oracle.clone());
      let db_error = std::cell::RefCell::new(None);
      let validated = executor.validate(
        &mut chain.state,
        &self.version,
        &parent,
        &header,
        &payload,
        |key| match self.locate(chain.chain, key) {
          Ok(found) => found.is_some(),
          Err(e) => {
            *db_error.borrow_mut() = Some(e);
            true
          },
        },
      );
      if let Some(e) = db_error.into_inner() {
        return Err(ReplayError::Store(e));
      }
      validated.map_err(|error| match oracle.doubt() {
        Some(doubt) => ReplayError::Store(doubt),
        None => ReplayError::Block {
          height: header.height(),
          error,
        },
      })?;
      self.extend(&header, chain.state.db().tx_id())?;
      parent = header;
      replayed += 1;
    }
    Ok(replayed)
  }
}

/// The `RocksDB` block store directory inside a store's root directory.
const BLOCKS: &str = "blocks";

/// A chain's `RocksDB` Pact database directory inside a store's root directory.
pub(crate) fn chain_dir(chain: ChainId) -> String {
  format!("chain-{chain}")
}

pub(crate) fn decode_header(bytes: &[u8]) -> Result<BlockHeader, StoreError> {
  match BlockHeader::decode(bytes) {
    Some((header, carried)) if header.hash() == carried => Ok(header),
    _ => Err(StoreError::Corrupt("a stored header does not decode".to_owned())),
  }
}

pub(crate) fn stage_header(db: &BlocksDb, batch: &mut WriteBatch, header: &BlockHeader) -> Result<(), StoreError> {
  let cf_headers = db.cf(CF_HEADERS)?;
  let cf_heights = db.cf(CF_HEADERS_HEIGHT)?;
  let cf_payload_idx = db.cf(CF_HEADERS_PAYLOAD)?;
  let hash = header.hash();
  batch.put_cf(cf_headers, hash.0, header.encode());
  batch.delete_cf(db.cf(CF_HEADER_CANDIDATES)?, hash.0);
  batch.put_cf(
    cf_heights,
    header_height_key(header.chain(), header.height(), &hash),
    [],
  );
  batch.put_cf(cf_payload_idx, header_payload_key(&header.payload_hash(), &hash), []);
  Ok(())
}

pub(crate) fn stage_payload(
  db: &BlocksDb,
  batch: &mut WriteBatch,
  payload: &PayloadWithOutputs,
) -> Result<(), StoreError> {
  let cf_payloads = db.cf(CF_PAYLOADS)?;
  let cf_pd = db.cf(CF_PAYLOAD_DATA)?;
  batch.put_cf(cf_payloads, payload.payload.hash.0, payload.to_json().as_bytes());
  batch.delete_cf(cf_pd, payload.payload.hash.0);
  Ok(())
}

pub(crate) fn payload_on(db: &BlocksDb, hash: &PayloadHash) -> Result<Option<PayloadWithOutputs>, StoreError> {
  let Some(bytes) = db.get_cf(CF_PAYLOADS, &hash.0)? else {
    return Ok(None);
  };
  let text = String::from_utf8(bytes).map_err(|e| StoreError::Corrupt(e.to_string()))?;
  PayloadWithOutputs::parse(&text)
    .map(Some)
    .map_err(|e| StoreError::Corrupt(e.to_string()))
}

fn tip_on(db: &BlocksDb, chain: ChainId) -> Result<Option<(BlockHeader, BranchState)>, StoreError> {
  let cf = db.cf(CF_BRANCH)?;
  let hi = branch_key(chain, u64::MAX);
  let prefix = chain.0.to_be_bytes();
  let Some(item) = db
    .db()
    .iterator_cf(cf, IteratorMode::From(&hi, Direction::Reverse))
    .next()
  else {
    return Ok(None);
  };
  let (k, v) = item?;
  if k.len() != 12 || k[0..4] != prefix {
    return Ok(None);
  }
  let (hash, state) = decode_branch_val(&v)?;
  if state == BranchState::History {
    return Err(StoreError::Corrupt(format!("chain {chain}'s head has no state")));
  }
  let bytes = db
    .get_cf(CF_HEADERS, &hash.0)?
    .ok_or_else(|| StoreError::Corrupt(format!("chain {chain}'s head header {hash} is missing")))?;
  Ok(Some((decode_header(&bytes)?, state)))
}

pub(crate) fn stage_branch_entry(
  db: &BlocksDb,
  batch: &mut WriteBatch,
  header: &BlockHeader,
  state: BranchState,
) -> Result<(), StoreError> {
  stage_header(db, batch, header)?;
  let cf_branch = db.cf(CF_BRANCH)?;
  let cf_bh = db.cf(CF_BRANCH_HASH)?;
  let bk = branch_key(header.chain(), header.height());
  let hash = header.hash();
  batch.put_cf(cf_branch, bk, branch_val(&hash, state));
  batch.put_cf(cf_bh, hash.0, bk);
  Ok(())
}

pub(crate) fn stage_transactions(
  db: &BlocksDb,
  batch: &mut WriteBatch,
  header: &BlockHeader,
  payload: &PayloadWithOutputs,
) -> Result<(), StoreError> {
  let cf_txs = db.cf(CF_TXS)?;
  let cf_th = db.cf(CF_TXS_HEIGHT)?;
  let chain = header.chain();
  let height = header.height();
  // A block may repeat a command; `/poll` and SPV proofs answer with its
  // first output, as chainweb-node finds it by the first matching hash.
  let mut indexed = BTreeSet::new();
  for (position, tx) in payload.transactions.transactions.iter().enumerate() {
    let key = Command::from_json(tx)
      .map_err(|e| StoreError::Corrupt(format!("a transaction of {}: {e}", header.hash())))?
      .hash;
    if !indexed.insert(key) {
      continue;
    }
    let pos = u64::try_from(position).unwrap_or(u64::MAX);
    batch.put_cf(cf_txs, tx_key(chain, key.as_bytes()), tx_val(height, pos));
    batch.put_cf(cf_th, tx_height_key(chain, height, key.as_bytes()), []);
  }
  Ok(())
}

fn stage_rewind(
  db: &BlocksDb,
  batch: &mut WriteBatch,
  chain: ChainId,
  height: u64,
) -> Result<Vec<BlockHeader>, StoreError> {
  let Some(at_bytes) = db.get_cf(CF_BRANCH, &branch_key(chain, height))? else {
    return Err(StoreError::NotExecuted { chain, height });
  };
  if decode_branch_val(&at_bytes)?.1 == BranchState::History {
    return Err(StoreError::NotExecuted { chain, height });
  }
  let cf_branch = db.cf(CF_BRANCH)?;
  let cf_branch_hash = db.cf(CF_BRANCH_HASH)?;
  let cf_txs = db.cf(CF_TXS)?;
  let cf_tx_heights = db.cf(CF_TXS_HEIGHT)?;
  let prefix = chain.0.to_be_bytes();
  let mut left = Vec::new();
  if let Some(above) = height.checked_add(1) {
    let start = branch_key(chain, above);
    for item in db
      .db()
      .iterator_cf(cf_branch, IteratorMode::From(&start, Direction::Forward))
    {
      let (k, v) = item?;
      if k.len() != 12 || k[0..4] != prefix {
        break;
      }
      let (hash, _) = decode_branch_val(&v)?;
      if let Some(raw) = db.get_cf(CF_HEADERS, &hash.0)? {
        left.push(decode_header(&raw)?);
      }
      batch.delete_cf(cf_branch, k);
      batch.delete_cf(cf_branch_hash, hash.0);
    }
    let tx_start = tx_height_key(chain, above, &[0; 32]);
    for item in db
      .db()
      .iterator_cf(cf_tx_heights, IteratorMode::From(&tx_start, Direction::Forward))
    {
      let (k, _) = item?;
      if k.len() != 44 || k[0..4] != prefix {
        break;
      }
      let (_, _, rk) = decode_tx_height_key(&k)?;
      batch.delete_cf(cf_tx_heights, k);
      batch.delete_cf(cf_txs, tx_key(chain, &rk));
    }
  }
  Ok(left)
}

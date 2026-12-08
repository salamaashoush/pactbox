//! One chain: its own Pact database and evaluator, its blocks, and the
//! block it is building.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use pactbox_api::{Command, CommandResult};
use pactbox_chainweb_header::{BlockHash, BlockHeader, HeaderFields};
use pactbox_chainweb_mempool::{Checked, Config, Mempool, Transaction};
use pactbox_chainweb_pact::{
  BlockEnv, ExecSettings, GasPurchaseFailure, LocalCommand, LocalResult, Miner, PactState, Submitted, apply_coinbase,
  apply_command, apply_genesis, no_coinbase, pre_insert_check, with_block_metadata,
};
use pactbox_chainweb_payload::{BlockOutputs, BlockPayload, BlockTransactions, PayloadHash};
use pactbox_chainweb_spv::{self as spv, HeaderOracle};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork};
use pactbox_crypto::PactHash;
use pactbox_db::{DbError, DefPactExec, ExecutionMode, MemoryDb, MemorySegment, TxId, WriteType};
use pactbox_num::Decimal;
use pactbox_value::{Field, KeySet, KeySetName, ModuleName, Object, PactValue, TableName, Text};
use pactbox_vm::{ChainData, Machine, PactError, SpvSupport};

use crate::genesis::GenesisTx;

/// A sealed block: its header, payload, and each command's result.
#[derive(Clone, Debug)]
pub struct Block {
  pub header: BlockHeader,
  pub payload: BlockPayload,
  pub transactions: BlockTransactions,
  pub outputs: BlockOutputs,
  pub results: Vec<CommandResult>,
  /// The id of the block's first transaction: the previous block's
  /// `end_tx_id`, or 0 for the genesis block.
  pub first_tx_id: TxId,
  /// The id the transaction after the block's last takes, Chainweb's
  /// `endingtxid`: the database as the block left it is the database
  /// before this transaction.
  pub end_tx_id: TxId,
}

/// Every header a chain has built, by hash.
type HeaderIndex = Rc<RefCell<BTreeMap<BlockHash, u64>>>;

/// An independent, thread-safe snapshot of a single chain's in-memory state.
#[derive(Clone, Debug)]
pub struct ChainSnapshot {
  pub(crate) db: MemoryDb,
  pub(crate) blocks: Vec<Block>,
  pub(crate) headers: BTreeMap<BlockHash, u64>,
  pub(crate) payloads: BTreeMap<PayloadHash, u64>,
  pub(crate) pending: Vec<(Vec<u8>, CommandResult)>,
  pub(crate) coinbase: Option<Vec<u8>>,
  pub(crate) located: BTreeMap<PactHash, (u64, usize)>,
  pub(crate) mempool: Mempool,
}

/// The blocks and database writes undone by rewinding one chain, kept in
/// forward order so [`Chain::replay_delta`] can fast-forward back to the
/// rewound tip.
#[derive(Clone, Debug)]
pub(crate) struct ChainDelta {
  pub(crate) blocks: Vec<Block>,
  pub(crate) db_segment: MemorySegment,
  pub(crate) end_coinbase: Option<Vec<u8>>,
  pub(crate) end_mempool: Mempool,
}

#[cfg(feature = "rest")]
impl ChainSnapshot {
  #[must_use]
  pub(crate) fn head(&self) -> &Block {
    &self.blocks[self.blocks.len() - 1]
  }

  #[must_use]
  pub(crate) fn block(&self, height: u64) -> Option<&Block> {
    self.blocks.get(usize::try_from(height).ok()?)
  }

  #[must_use]
  pub(crate) fn block_by_hash(&self, hash: &BlockHash) -> Option<&Block> {
    let height = *self.headers.get(hash)?;
    self.block(height)
  }

  #[must_use]
  pub(crate) fn block_by_payload(&self, hash: &PayloadHash) -> Option<&Block> {
    let height = *self.payloads.get(hash)?;
    self.block(height)
  }

  #[must_use]
  pub(crate) fn locate(&self, key: &PactHash) -> Option<(u64, usize)> {
    self.located.get(key).copied()
  }

  #[must_use]
  pub(crate) fn poll_confirmed(&self, key: &PactHash, depth: u64) -> Option<CommandResult> {
    if let Some(&(height, index)) = self.located.get(key) {
      let block = self.block(height)?;
      if self.head().header.height().saturating_sub(height) < depth {
        return None;
      }
      return Some(with_block_metadata(block.results.get(index)?.clone(), &block.header));
    }
    self
      .mempool
      .is_badlisted(key)
      .then(|| pactbox_chainweb_mempool::badlisted_result(*key))
  }
}

pub struct Chain {
  id: ChainId,
  state: PactState,
  version: ChainwebVersion,
  blocks: Vec<Block>,
  headers: HeaderIndex,
  /// Every sealed block's payload hash, by height, for O(1) lookup.
  payloads: BTreeMap<PayloadHash, u64>,
  /// The block being built: each command's JSON and result.
  pending: Vec<(Vec<u8>, CommandResult)>,
  /// The coinbase output of the block being built, if it paid one.
  coinbase: Option<Vec<u8>>,
  /// Where each sealed command is: block height and index.
  located: BTreeMap<PactHash, (u64, usize)>,
  /// The chain's mempool: its checks, the badlist (commands dropped from
  /// a block because they could not pay for gas) and the commands in
  /// sealed blocks.
  mempool: Mempool,
  spv_window: Option<u64>,
  /// While [`Chain::as_of`] runs: the height of the block read from,
  /// which stands in for the head as the parent of the block being built.
  reading: Option<u64>,
  /// Optional JSONL block journal persisted alongside SQLite state so a
  /// reopened `--persist` devnet resumes from its exact block tip without
  /// re-running genesis or losing block hashes.
  #[cfg(feature = "sqlite")]
  journal: Option<std::path::PathBuf>,
}

impl Chain {
  pub(crate) fn new(
    id: ChainId,
    state: PactState,
    version: ChainwebVersion,
    spv_window: Option<u64>,
    mempool: Config,
  ) -> Self {
    Self {
      id,
      state,
      version,
      blocks: Vec::new(),
      headers: Rc::default(),
      payloads: BTreeMap::new(),
      pending: Vec::new(),
      coinbase: None,
      located: BTreeMap::new(),
      mempool: Mempool::new(mempool, 0),
      spv_window,
      reading: None,
      #[cfg(feature = "sqlite")]
      journal: None,
    }
  }

  /// Captures a cloneable snapshot of this chain when backed by [`MemoryDb`].
  #[must_use]
  pub fn snapshot(&self) -> Option<ChainSnapshot> {
    let db = self.state.clone_memory()?;
    Some(ChainSnapshot {
      db,
      blocks: self.blocks.clone(),
      headers: self.headers.borrow().clone(),
      payloads: self.payloads.clone(),
      pending: self.pending.clone(),
      coinbase: self.coinbase.clone(),
      located: self.located.clone(),
      mempool: self.mempool.clone(),
    })
  }

  /// Rebuilds a chain from a [`ChainSnapshot`].
  #[must_use]
  pub(crate) fn from_snapshot(
    id: ChainId,
    version: ChainwebVersion,
    spv_window: Option<u64>,
    snap: &ChainSnapshot,
  ) -> Self {
    Self {
      id,
      state: PactState::new(Box::new(snap.db.clone())),
      version,
      blocks: snap.blocks.clone(),
      headers: Rc::new(RefCell::new(snap.headers.clone())),
      payloads: snap.payloads.clone(),
      pending: snap.pending.clone(),
      coinbase: snap.coinbase.clone(),
      located: snap.located.clone(),
      mempool: snap.mempool.clone(),
      spv_window,
      reading: None,
      #[cfg(feature = "sqlite")]
      journal: None,
    }
  }

  /// Enables persisting every sealed block to `path` (JSONL).
  #[cfg(feature = "sqlite")]
  pub(crate) fn set_journal(&mut self, path: std::path::PathBuf) {
    self.journal = Some(path);
  }

  /// Restores previously sealed blocks from a persisted journal.
  #[cfg(feature = "sqlite")]
  pub(crate) fn restore_blocks(&mut self, blocks: Vec<Block>) {
    self.blocks.clear();
    self.headers.borrow_mut().clear();
    self.payloads.clear();
    self.located.clear();
    for block in blocks {
      let height = block.header.height();
      self.headers.borrow_mut().insert(block.header.hash(), height);
      self.payloads.insert(block.payload.hash, height);
      for (i, res) in block.results.iter().enumerate() {
        if let Some(key) = res.req_key.hash() {
          self.located.insert(key, (height, i));
        }
      }
      self.blocks.push(block);
    }
  }

  /// Restores this chain's state in place from `snap`.
  pub(crate) fn restore(&mut self, snap: &ChainSnapshot) {
    self.state = PactState::new(Box::new(snap.db.clone()));
    self.blocks.clone_from(&snap.blocks);
    *self.headers.borrow_mut() = snap.headers.clone();
    self.payloads.clone_from(&snap.payloads);
    self.pending.clone_from(&snap.pending);
    self.coinbase.clone_from(&snap.coinbase);
    self.located.clone_from(&snap.located);
    self.mempool = snap.mempool.clone();
    self.reading = None;
  }

  pub(crate) fn has_pending(&self) -> bool {
    !self.pending.is_empty()
  }

  pub(crate) fn open_tx_id(&mut self) -> TxId {
    self.state.db().tx_id()
  }

  pub(crate) fn coinbase_bytes(&self) -> Option<Vec<u8>> {
    self.coinbase.clone()
  }

  pub(crate) fn mempool_clone(&self) -> Mempool {
    self.mempool.clone()
  }

  /// Checks whether this chain is backed by an in-memory database without
  /// cloning its state.
  pub(crate) fn is_memory(&mut self) -> bool {
    let cur = self.state.db().tx_id();
    matches!(self.state.rewind_memory(cur), Ok(Some(_)))
  }

  /// Permanently rewinds this chain to sealed block `height` (whose open block
  /// starts at `open_tx_id`), returning the undone blocks and database writes
  /// for replay, or `Ok(None)` if not backed by [`MemoryDb`].
  pub(crate) fn rewind_to(
    &mut self,
    height: u64,
    open_tx_id: TxId,
    coinbase: Option<Vec<u8>>,
    mempool: Mempool,
  ) -> Result<Option<ChainDelta>, DbError> {
    let Some(db_segment) = self.state.rewind_memory(open_tx_id)? else {
      return Ok(None);
    };
    let keep = usize::try_from(height.saturating_add(1)).unwrap_or(self.blocks.len());
    let dropped = if keep < self.blocks.len() {
      self.blocks.split_off(keep)
    } else {
      Vec::new()
    };
    {
      let mut headers = self.headers.borrow_mut();
      for block in &dropped {
        headers.remove(&block.header.hash());
        self.payloads.remove(&block.payload.hash);
        for result in &block.results {
          if let Some(key) = result.req_key.hash() {
            self.located.remove(&key);
          }
        }
      }
    }
    let end_coinbase = std::mem::replace(&mut self.coinbase, coinbase);
    let end_mempool = std::mem::replace(&mut self.mempool, mempool);
    self.pending.clear();
    self.reading = None;
    Ok(Some(ChainDelta {
      blocks: dropped,
      db_segment,
      end_coinbase,
      end_mempool,
    }))
  }

  /// Fast-forwards this chain by replaying a [`ChainDelta`] previously
  /// returned by [`Chain::rewind_to`].
  pub(crate) fn replay_delta(&mut self, delta: &ChainDelta) -> Result<bool, DbError> {
    if !self.state.replay_memory(&delta.db_segment)? {
      return Ok(false);
    }
    {
      let mut headers = self.headers.borrow_mut();
      for block in &delta.blocks {
        let height = block.header.height();
        headers.insert(block.header.hash(), height);
        self.payloads.insert(block.payload.hash, height);
        for (i, result) in block.results.iter().enumerate() {
          if let Some(key) = result.req_key.hash() {
            self.located.insert(key, (height, i));
          }
        }
        self.blocks.push(block.clone());
      }
    }
    self.coinbase.clone_from(&delta.end_coinbase);
    self.mempool = delta.end_mempool.clone();
    self.pending.clear();
    self.reading = None;
    Ok(true)
  }

  /// Every user table and its rows, rendered as stable JSON, when backed by
  /// [`MemoryDb`].
  #[must_use]
  pub fn dump_tables(&self) -> Option<BTreeMap<Text, BTreeMap<Text, String>>> {
    self.state.clone_memory().map(|db| db.dump_tables())
  }

  #[must_use]
  pub fn id(&self) -> ChainId {
    self.id
  }

  /// The latest sealed block, the parent of the one being built.
  #[must_use]
  pub fn head(&self) -> &Block {
    &self.blocks[self.blocks.len() - 1]
  }

  #[must_use]
  pub fn height(&self) -> u64 {
    self.head().header.height()
  }

  /// The parent of the block being built: the head, or while
  /// [`Chain::as_of`] runs the block it reads from.
  #[must_use]
  pub fn parent(&self) -> &Block {
    self.reading.and_then(|h| self.block(h)).unwrap_or_else(|| self.head())
  }

  /// Runs `f` on the chain as it stood after block `height`, as Chainweb's
  /// `readFrom` does: the database as that block left it, and the chain
  /// data, forks and SPV headers of a block built on it. Nothing `f` does
  /// is kept.
  ///
  /// # Errors
  ///
  /// A height past the head, or the database failing to open or discard
  /// the scope.
  pub fn as_of<T>(&mut self, height: u64, f: impl FnOnce(&mut Self) -> T) -> Result<T, DbError> {
    let at = self
      .block(height)
      .ok_or_else(|| DbError::Backend(format!("no block at height {height}").into()))?
      .end_tx_id;
    self.state.db().begin_scope_at(at)?;
    let outer = self.reading.replace(height);
    let r = f(self);
    self.reading = outer;
    self.state.db().discard_scope()?;
    Ok(r)
  }

  #[must_use]
  pub fn block(&self, height: u64) -> Option<&Block> {
    self.blocks.get(usize::try_from(height).ok()?)
  }

  #[must_use]
  pub fn block_by_hash(&self, hash: &BlockHash) -> Option<&Block> {
    let height = *self.headers.borrow().get(hash)?;
    self.block(height)
  }

  /// O(1) lookup of a sealed block by its payload hash.
  #[must_use]
  pub fn block_by_payload(&self, hash: &PayloadHash) -> Option<&Block> {
    let height = *self.payloads.get(hash)?;
    self.block(height)
  }

  #[must_use]
  pub fn blocks(&self) -> &[Block] {
    &self.blocks
  }

  /// The results of the commands in the block being built.
  pub fn pending(&self) -> impl Iterator<Item = &CommandResult> {
    self.pending.iter().map(|(_, r)| r)
  }

  /// A sealed command's result, with the block metadata `/poll` adds.
  #[must_use]
  pub fn poll(&self, req_key: &PactHash) -> Option<CommandResult> {
    let &(height, index) = self.located.get(req_key)?;
    let block = self.block(height)?;
    Some(with_block_metadata(block.results.get(index)?.clone(), &block.header))
  }

  /// Where a sealed command is: its block height and index.
  #[must_use]
  pub fn locate(&self, req_key: &PactHash) -> Option<(u64, usize)> {
    self.located.get(req_key).copied()
  }

  /// `base` with the flags the network's forks set for a command's payload
  /// in the block being built.
  #[must_use]
  pub fn payload_flags(&self, base: pactbox_vm::Flags) -> pactbox_vm::Flags {
    block_env(&self.version, self.id, &self.blocks, self.reading).payload_flags(base)
  }

  /// The chain data of a command in the block being built: the height
  /// after the parent's, and the parent's time and hash.
  #[must_use]
  pub fn chain_data(&self, sender: &str, gas_limit: u64, gas_price: Decimal) -> ChainData {
    block_env(&self.version, self.id, &self.blocks, self.reading).chain_data(sender, gas_limit, gas_price)
  }

  /// SPV verification for the block being built: proofs must lead to a
  /// header in this chain's history up to the parent.
  #[must_use]
  pub fn spv(&self) -> Rc<ChainSpv> {
    let upper = self.parent().header.height();
    let lower = self.spv_window.map_or(0, |w| upper.saturating_sub(w));
    Rc::new(ChainSpv {
      chain: self.id,
      headers: Rc::clone(&self.headers),
      lower,
      upper,
      post_chainweb231: self.version.forks.active(Fork::Chainweb231Pact, self.id, upper, 0),
    })
  }

  /// The chain's Pact state, for the Pact service to run blocks on.
  pub fn state_mut(&mut self) -> &mut PactState {
    &mut self.state
  }

  /// The evaluator over this chain's database, for a host that runs forms
  /// on the chain directly (the REPL).
  pub fn machine_mut(&mut self) -> &mut Machine {
    self.state.machine()
  }

  /// Adds a command a host ran on this chain's database itself (a REPL
  /// transaction) to the block being built, with its result.
  pub fn add_transaction(&mut self, command: &Command, result: CommandResult) {
    self.pending.push((command.to_json().into_bytes(), result));
  }

  /// Whether a command with this request key is in a block or the block
  /// being built.
  #[must_use]
  pub fn contains(&self, req_key: &PactHash) -> bool {
    in_blocks(&self.located, &self.pending, req_key)
  }

  #[must_use]
  pub fn is_badlisted(&self, req_key: &PactHash) -> bool {
    self.mempool.is_badlisted(req_key)
  }

  /// The mempool's checks of a `/send` batch at the node's clock `now`,
  /// the Pact service's pre-insert check running on the block being
  /// built, whose commands count as being in a block.
  pub(crate) fn insert_check(
    &mut self,
    txs: &[Transaction],
    now: i64,
    settings: &ExecSettings,
    miner: &Miner,
  ) -> Vec<Checked> {
    let block = block_env(&self.version, self.id, &self.blocks, self.reading);
    let (located, pending, state) = (&self.located, &self.pending, &mut self.state);
    let in_block = |key: &PactHash| in_blocks(located, pending, key);
    self.mempool.insert_check(txs, now, |tx| {
      pre_insert_check(state, &block, settings, miner, tx.command(), tx.payload(), in_block)
    })
  }

  /// Runs a command in the block being built and, unless `mode` is local,
  /// adds it to the block as `command_json`. With fees, a command that
  /// cannot pay for its gas is left out of the block and badlisted at the
  /// node's clock `now`, as Chainweb drops it.
  pub(crate) fn execute(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    command_json: Vec<u8>,
    sub: &Submitted<'_>,
    now: i64,
  ) -> Result<CommandResult, GasPurchaseFailure> {
    match self.apply(settings, miner, sub) {
      Ok(r) => {
        self.pending.push((command_json, r.clone()));
        Ok(r)
      },
      Err(e) => {
        self.mempool.add_to_badlist(&[sub.req_key], now);
        Err(e)
      },
    }
  }

  /// Runs a command transactionally on the block being built, without
  /// adding it to the block.
  fn apply(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    sub: &Submitted<'_>,
  ) -> Result<CommandResult, GasPurchaseFailure> {
    self.state.set_spv(self.spv());
    let block = block_env(&self.version, self.id, &self.blocks, self.reading);
    apply_command(self.state.machine(), &block, settings, miner, sub)
  }

  /// `/local`: the command against the block being built, which
  /// [`Chain::as_of`] places on the block it reads from and discards.
  pub(crate) fn execute_local(
    &mut self,
    local: LocalCommand<'_>,
    settings: &ExecSettings,
    miner: &Miner,
    block_gas_limit: u64,
  ) -> LocalResult {
    self.state.set_spv(self.spv());
    let block = block_env(&self.version, self.id, &self.blocks, self.reading);
    local.run(&mut self.state, &block, settings, miner, block_gas_limit)
  }

  /// Runs a genesis transaction and adds it to the genesis block.
  pub(crate) fn execute_genesis(&mut self, tx: &GenesisTx, chain: ChainData) -> Result<(), Box<PactError>> {
    let result = apply_genesis(
      self.state.machine(),
      &self.version.forks,
      self.id,
      &tx.command,
      &tx.payload,
      chain,
    )?;
    self.pending.push((tx.command.to_json().into_bytes(), result));
    Ok(())
  }

  /// Copies the pending genesis transaction list from a template chain so
  /// identical chains avoid re-executing genesis transactions.
  pub(crate) fn set_pending_genesis(&mut self, pending: Vec<(Vec<u8>, CommandResult)>) {
    self.pending = pending;
  }

  /// The pending genesis transaction list, before [`Chain::seal_genesis`]
  /// consumes it.
  pub(crate) fn pending_entries(&self) -> &[(Vec<u8>, CommandResult)] {
    &self.pending
  }

  /// Writes a keyset into the state outside any transaction, as Chainweb
  /// only does at genesis.
  pub(crate) fn seed_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    let db = self.state.db();
    db.begin_tx(ExecutionMode::Transactional)?;
    db.write_keyset(name, keyset)?;
    db.commit_tx().map(drop)
  }

  /// Writes a coin account into the state: its row in `coin`'s table, as
  /// `coin.create-account` and a credit would leave it.
  pub(crate) fn seed_account(&mut self, account: &crate::install::SeededAccount) -> Result<(), DbError> {
    let table = TableName {
      name: Text::from("coin-table"),
      module: ModuleName::new("coin", None),
    };
    let row = Object::from_fields([
      (
        Field(Text::from("balance")),
        PactValue::Decimal(account.balance.clone()),
      ),
      (
        Field(Text::from("guard")),
        PactValue::Guard(Arc::new(account.guard.clone())),
      ),
    ]);
    let db = self.state.db();
    db.begin_tx(ExecutionMode::Transactional)?;
    db.write_row(WriteType::Insert, &table, &account.name, Arc::new(row))?;
    db.commit_tx().map(drop)
  }

  /// Seals the genesis block, holding the genesis transactions.
  pub(crate) fn seal_genesis(&mut self, mut fields: HeaderFields) {
    let block = self.build(Miner::none().to_json().into_bytes());
    fields.payload_hash = block.payload.hash;
    self.commit(fields, block);
  }

  /// The block being built on top of the head, carrying `miner_data`: its
  /// transactions, outputs and payload, ready for its header.
  pub(crate) fn build(&self, miner_data: Vec<u8>) -> Built {
    let transactions = BlockTransactions {
      miner_data,
      transactions: self.pending.iter().map(|(json, _)| json.clone()).collect(),
    };
    let outputs = BlockOutputs {
      coinbase: self
        .coinbase
        .clone()
        .unwrap_or_else(|| no_coinbase().to_json().into_bytes()),
      outputs: self.pending.iter().map(|(_, r)| r.to_json().into_bytes()).collect(),
    };
    let payload = BlockPayload::new(&transactions, &outputs);
    Built {
      transactions,
      outputs,
      payload,
    }
  }

  /// Starts the block after the head: with fees, the miner's coinbase for
  /// `reward` runs before any command. A coinbase that fails leaves the
  /// block paying none.
  pub(crate) fn open_block(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    reward: &Decimal,
  ) -> Result<(), Box<PactError>> {
    self.coinbase = None;
    let block = block_env(&self.version, self.id, &self.blocks, None);
    self.state.begin_block(!block.active(Fork::Chainweb230Pact));
    self.coinbase = apply_coinbase(self.state.machine(), &block, settings, miner, reward)?;
    Ok(())
  }

  /// Seals a non-Pact (Minimal or EVM) block whose payload is managed by a
  /// separate provider in [`crate::Network`].
  pub(crate) fn seal_provider(&mut self, fields: HeaderFields) {
    let height = fields.height;
    let payload_hash = fields.payload_hash;
    let first_tx_id = self.blocks.last().map_or(TxId(0), |b| b.end_tx_id);
    let end_tx_id = first_tx_id;
    let header = BlockHeader::new(fields);
    self.headers.borrow_mut().insert(header.hash(), height);
    self.payloads.insert(payload_hash, height);
    self.blocks.push(Block {
      header,
      payload: BlockPayload {
        transactions_hash: PayloadHash([0; 32]),
        outputs_hash: PayloadHash([0; 32]),
        hash: payload_hash,
      },
      transactions: BlockTransactions {
        transactions: Vec::new(),
        miner_data: Vec::new(),
      },
      outputs: BlockOutputs {
        coinbase: Vec::new(),
        outputs: Vec::new(),
      },
      results: Vec::new(),
      first_tx_id,
      end_tx_id,
    });
  }

  /// Seals the block being built on top of the head under the header
  /// `fields`, which commit to its payload.
  pub(crate) fn seal(&mut self, fields: HeaderFields, block: Built) {
    let creation_time = fields.creation_time;
    self.commit(fields, block);
    // The block's commands leave the mempool as a new head's do, the
    // block's time standing in for the node's clock.
    let sealed: Vec<Transaction> = self
      .head()
      .transactions
      .transactions
      .iter()
      .filter_map(|json| Transaction::decode(json, pactbox_chainweb_pact::sig_schemes(&self.version, self.id)).ok())
      .collect();
    self.mempool.mark_validated(&sealed, creation_time);
  }

  /// Adds the block being built, as [`Chain::build`] made it, under its
  /// header.
  fn commit(&mut self, fields: HeaderFields, block: Built) {
    let height = fields.height;
    let Built {
      transactions,
      outputs,
      payload,
    } = block;
    let first_tx_id = self.blocks.last().map_or(TxId(0), |b| b.end_tx_id);
    let end_tx_id = self.state.db().tx_id();
    self.coinbase = None;
    let mut results = Vec::with_capacity(self.pending.len());
    for (i, (_, result)) in std::mem::take(&mut self.pending).into_iter().enumerate() {
      if let Some(key) = result.req_key.hash() {
        self.located.insert(key, (height, i));
      }
      results.push(result);
    }
    let header = BlockHeader::new(fields);
    self.headers.borrow_mut().insert(header.hash(), height);
    self.payloads.insert(payload.hash, height);
    self.blocks.push(Block {
      header,
      payload,
      transactions,
      outputs,
      results,
      first_tx_id,
      end_tx_id,
    });
    #[cfg(feature = "sqlite")]
    if let Some(path) = &self.journal
      && let Some(sealed) = self.blocks.last()
    {
      let _ = append_block_journal(path, sealed);
    }
  }
}

#[cfg(feature = "sqlite")]
fn append_block_journal(path: &std::path::Path, block: &Block) -> std::io::Result<()> {
  use pactbox_crypto::encode_base64url;
  use pactbox_value::json::Json;
  use std::io::Write as _;

  let record = Json::object([
    ("h", Json::String(encode_base64url(&block.header.encode()))),
    ("m", Json::String(encode_base64url(&block.transactions.miner_data))),
    (
      "txs",
      Json::Array(
        block
          .transactions
          .transactions
          .iter()
          .map(|t| Json::String(encode_base64url(t)))
          .collect(),
      ),
    ),
    ("cb", Json::String(encode_base64url(&block.outputs.coinbase))),
    (
      "outs",
      Json::Array(
        block
          .outputs
          .outputs
          .iter()
          .map(|o| Json::String(encode_base64url(o)))
          .collect(),
      ),
    ),
    ("first", Json::Number(block.first_tx_id.0.to_string())),
    ("end", Json::Number(block.end_tx_id.0.to_string())),
  ]);
  let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
  writeln!(f, "{}", record.encode())?;
  f.flush()
}

/// Loads previously sealed blocks from a JSONL block journal. Any trailing
/// truncated line from an unclean shutdown is ignored so SQLite `reset_to`
/// rewinds cleanly to the last complete block's `end_tx_id`.
#[cfg(feature = "sqlite")]
pub(crate) fn load_block_journal(path: &std::path::Path) -> Vec<Block> {
  use pactbox_crypto::decode_base64url;
  use pactbox_value::json::Json;

  let Ok(raw) = std::fs::read_to_string(path) else {
    return Vec::new();
  };
  let mut blocks = Vec::new();
  for line in raw.lines() {
    let trimmed = line.trim();
    if trimmed.is_empty() {
      continue;
    }
    let Some(json) = Json::parse(trimmed) else {
      break;
    };
    let b64 = |key: &str| -> Option<Vec<u8>> {
      let s = json.get(key)?.as_str()?;
      decode_base64url(s.as_bytes()).ok()
    };
    let b64_list = |key: &str| -> Option<Vec<Vec<u8>>> {
      let arr = json.get(key)?.as_array()?;
      arr
        .iter()
        .map(|v| decode_base64url(v.as_str()?.as_bytes()).ok())
        .collect()
    };
    let u64_field = |key: &str| -> Option<u64> {
      match json.get(key)? {
        Json::Number(n) => n.parse::<u64>().ok(),
        _ => None,
      }
    };
    let Some(header_bytes) = b64("h") else { break };
    let Some((header, _)) = BlockHeader::decode(&header_bytes) else {
      break;
    };
    let Some(miner_data) = b64("m") else { break };
    let Some(tx_bytes) = b64_list("txs") else { break };
    let Some(coinbase) = b64("cb") else { break };
    let Some(out_bytes) = b64_list("outs") else { break };
    let Some(first) = u64_field("first") else { break };
    let Some(end) = u64_field("end") else { break };

    let mut results = Vec::with_capacity(out_bytes.len());
    let mut bad = false;
    for raw_out in &out_bytes {
      let Ok(text) = std::str::from_utf8(raw_out) else {
        bad = true;
        break;
      };
      let Ok(cr) = CommandResult::from_json(text) else {
        bad = true;
        break;
      };
      results.push(cr);
    }
    if bad {
      break;
    }
    let transactions = BlockTransactions {
      miner_data,
      transactions: tx_bytes,
    };
    let outputs = BlockOutputs {
      coinbase,
      outputs: out_bytes,
    };
    let payload = BlockPayload::new(&transactions, &outputs);
    blocks.push(Block {
      header,
      payload,
      transactions,
      outputs,
      results,
      first_tx_id: TxId(first),
      end_tx_id: TxId(end),
    });
  }
  blocks
}

/// The payload of a block about to be sealed.
pub(crate) struct Built {
  transactions: BlockTransactions,
  outputs: BlockOutputs,
  pub(crate) payload: BlockPayload,
}

/// Whether a command is in a sealed block or the block being built.
fn in_blocks(
  located: &BTreeMap<PactHash, (u64, usize)>,
  pending: &[(Vec<u8>, CommandResult)],
  req_key: &PactHash,
) -> bool {
  located.contains_key(req_key) || pending.iter().any(|(_, r)| r.req_key == *req_key)
}

/// The block being built on `blocks`: on the head, or while
/// [`Chain::as_of`] runs on the block it reads from.
fn block_env<'a>(
  version: &'a ChainwebVersion,
  chain: ChainId,
  blocks: &'a [Block],
  reading: Option<u64>,
) -> BlockEnv<'a> {
  let parent = reading
    .and_then(|h| usize::try_from(h).ok())
    .and_then(|h| blocks.get(h))
    .unwrap_or_else(|| &blocks[blocks.len() - 1]);
  BlockEnv {
    version,
    chain,
    parent: &parent.header,
  }
}

/// A chain's SPV support while it builds a block: `verify-spv` and
/// cross-chain continuations, against its headers from the proof window's
/// start up to the block's parent.
pub struct ChainSpv {
  chain: ChainId,
  headers: HeaderIndex,
  lower: u64,
  upper: u64,
  post_chainweb231: bool,
}

impl HeaderOracle for ChainSpv {
  fn chain(&self) -> ChainId {
    self.chain
  }

  fn post_chainweb231(&self) -> bool {
    self.post_chainweb231
  }

  fn in_bounds(&self, hash: &BlockHash) -> bool {
    self
      .headers
      .borrow()
      .get(hash)
      .is_some_and(|h| (self.lower..=self.upper).contains(h))
  }
}

impl SpvSupport for ChainSpv {
  fn verify(&self, proof_type: &str, payload: &Object) -> Result<Object, Text> {
    spv::verify_spv(self, proof_type, payload)
  }

  fn verify_continuation(&self, proof: &str) -> Result<DefPactExec, Text> {
    spv::verify_continuation(self, proof)
  }
}

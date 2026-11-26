//! One chain: its own Pact database and evaluator, its blocks, and the
//! block it is building.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use kda_chainweb_header::{BlockHash, BlockHeader, HeaderFields};
use kda_chainweb_mempool::{Checked, Config, Mempool, Transaction};
use kda_chainweb_pact::{
  BlockEnv, ExecSettings, GasPurchaseFailure, Miner, PactState, Submitted, apply_coinbase, apply_command,
  apply_genesis, apply_local_command, no_coinbase, pre_insert_check, public_data,
};
use kda_chainweb_payload::{BlockOutputs, BlockPayload, BlockTransactions, PayloadHash};
use kda_chainweb_spv::{self as spv, HeaderOracle};
use kda_chainweb_version::{ChainId, ChainwebVersion, Fork};
use kda_pact_api::{Command, CommandResult, ErrorInfo, OnChainError, PactResult};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, DefPactExec, TxId};
use kda_pact_num::Decimal;
use kda_pact_value::json::Json;
use kda_pact_value::{Object, Text};
use kda_pact_vm::{ChainData, Machine, PactError, SpvSupport};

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

pub struct Chain {
  id: ChainId,
  state: PactState,
  version: ChainwebVersion,
  blocks: Vec<Block>,
  headers: HeaderIndex,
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
      pending: Vec::new(),
      coinbase: None,
      located: BTreeMap::new(),
      mempool: Mempool::new(mempool, 0),
      spv_window,
      reading: None,
    }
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
    let mut result = block.results.get(index)?.clone();
    let h = &block.header;
    result.meta_data = Some(Json::Object(BTreeMap::from([
      ("blockHeight".to_owned(), Json::Number(h.height().to_string())),
      ("blockTime".to_owned(), Json::Number(h.creation_time().to_string())),
      ("blockHash".to_owned(), Json::String(h.hash().to_string())),
      ("prevBlockHash".to_owned(), Json::String(h.parent().to_string())),
    ])));
    Some(result)
  }

  /// Where a sealed command is: its block height and index.
  #[must_use]
  pub fn locate(&self, req_key: &PactHash) -> Option<(u64, usize)> {
    self.located.get(req_key).copied()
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

  /// `/local` without preflight: the payload alone, against the block
  /// being built, keeping nothing; the result carries the public data it
  /// ran with.
  pub(crate) fn execute_local(&mut self, settings: &ExecSettings, sub: &Submitted<'_>) -> CommandResult {
    self.state.set_spv(self.spv());
    let block = block_env(&self.version, self.id, &self.blocks, self.reading);
    apply_local_command(self.state.machine(), &block, settings, sub)
  }

  /// `/local` with preflight: the whole of `applyCmd`, buying and
  /// redeeming gas, inside [`Chain::as_of`], which keeps nothing. A
  /// failure to pay is the result's error.
  pub(crate) fn execute_preflight(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    sub: &Submitted<'_>,
  ) -> CommandResult {
    let req_key = sub.req_key;
    let gas_limit = sub.payload.meta.gas_limit;
    let data = public_data(
      &self.chain_data(&sub.payload.meta.sender, gas_limit, sub.payload.meta.gas_price.clone()),
      &sub.payload,
    );
    // Chainweb runs the purchase, payload and redemption as transactions of
    // a block it then discards, so the payload sees the purchase.
    let mut result = match self.apply(settings, miner, sub) {
      Ok(r) => r,
      Err(e) => CommandResult {
        req_key: req_key.into(),
        tx_id: None,
        result: PactResult::Failure(OnChainError {
          error_type: "EvalError".to_owned(),
          message: e.to_string().chars().take(256).collect(),
          info: ErrorInfo { origin: None, line: 0 },
        }),
        gas: gas_limit,
        logs: None,
        continuation: None,
        meta_data: None,
        events: Vec::new(),
      },
    };
    result.meta_data = Some(data);
    result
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

  /// Seals the genesis block, holding the genesis transactions.
  pub(crate) fn seal_genesis(&mut self, fields: HeaderFields) {
    let pending = std::mem::take(&mut self.pending);
    self.push_block(fields, Miner::none().to_json().into_bytes(), pending);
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

  /// Seals the block being built on top of the head, created at
  /// `creation_time` (microseconds since the POSIX epoch).
  pub(crate) fn seal(&mut self, version: u32, adjacents: Vec<(ChainId, BlockHash)>, creation_time: i64, miner: &Miner) {
    let parent = &self.head().header;
    let fields = parent.fields();
    let height = parent.height() + 1;
    let header = HeaderFields {
      fork_state: 0,
      creation_time,
      parent: parent.hash(),
      adjacents,
      target: fields.target,
      payload_hash: PayloadHash([0; 32]),
      chain: self.id,
      weight: add_u256(&fields.weight, DEVELOPMENT_DIFFICULTY),
      height,
      version,
      epoch_start: if height.is_multiple_of(EPOCH_LENGTH) {
        parent.creation_time()
      } else {
        fields.epoch_start
      },
      nonce: 0,
    };
    let pending = std::mem::take(&mut self.pending);
    self.push_block(header, miner.to_json().into_bytes(), pending);
    // The block's commands leave the mempool as a new head's do, the
    // block's time standing in for the node's clock.
    let sealed: Vec<Transaction> = self
      .head()
      .transactions
      .transactions
      .iter()
      .filter_map(|json| Transaction::decode(json).ok())
      .collect();
    self.mempool.mark_validated(&sealed, creation_time);
  }

  /// Seals a block from its header fields, miner data and commands, with
  /// the coinbase the block opened with; the payload hash is computed
  /// here.
  pub(crate) fn push_block(
    &mut self,
    mut fields: HeaderFields,
    miner_data: Vec<u8>,
    commands: Vec<(Vec<u8>, CommandResult)>,
  ) {
    let height = fields.height;
    let mut transactions = BlockTransactions {
      miner_data,
      transactions: Vec::with_capacity(commands.len()),
    };
    let mut outputs = BlockOutputs {
      coinbase: self
        .coinbase
        .take()
        .unwrap_or_else(|| no_coinbase().to_json().into_bytes()),
      outputs: Vec::with_capacity(commands.len()),
    };
    let mut results = Vec::with_capacity(commands.len());
    let first_tx_id = self.blocks.last().map_or(TxId(0), |b| b.end_tx_id);
    let end_tx_id = self.state.db().tx_id();
    for (i, (json, result)) in commands.into_iter().enumerate() {
      if let Some(key) = result.req_key.hash() {
        self.located.insert(key, (height, i));
      }
      transactions.transactions.push(json);
      outputs.outputs.push(result.to_json().into_bytes());
      results.push(result);
    }
    let payload = BlockPayload::new(&transactions, &outputs);
    fields.payload_hash = payload.hash;
    let header = BlockHeader::new(fields);
    self.headers.borrow_mut().insert(header.hash(), height);
    self.blocks.push(Block {
      header,
      payload,
      transactions,
      outputs,
      results,
      first_tx_id,
      end_tx_id,
    });
  }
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

/// The weight a block adds on the development target, which the local
/// network never adjusts.
const DEVELOPMENT_DIFFICULTY: u64 = 100_000;

/// Blocks per difficulty epoch; a header records when its epoch began.
const EPOCH_LENGTH: u64 = 120;

fn add_u256(a: &[u8; 32], b: u64) -> [u8; 32] {
  let mut out = *a;
  let mut carry = u128::from(b);
  for byte in &mut out {
    if carry == 0 {
      break;
    }
    let sum = u128::from(*byte) + carry;
    *byte = (sum & 0xff) as u8;
    carry = sum >> 8;
  }
  out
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

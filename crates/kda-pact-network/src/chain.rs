//! One chain: its own Pact database and evaluator, its blocks, and the
//! block it is building.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use kda_pact_api::{
  Command, CommandResult, ErrorInfo, FailureReport, OnChainError, PactResult, PactRpc, Payload, Verifier,
};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DbError, DefPactExec, DefPactState, ExecutionMode, TxId};
use kda_pact_num::Decimal;
use kda_pact_syntax::Parse;
use kda_pact_value::json::Json;
use kda_pact_value::{Hash, Object, QualifiedName, Text};
use kda_pact_vm::state::{DefPactStep, QualCap};
use kda_pact_vm::{ChainData, Flag, Flags, GasModel, Machine, NamespacePolicy, PactError, SpvSupport, TxEnv, TxResult};

use crate::apply::{self, GasPurchaseFailure, Paying};
use crate::genesis::GenesisTx;
use crate::graph::ChainId;
use crate::header::{BlockHash, BlockHeader, DEVELOPMENT_DIFFICULTY, HeaderFields};
use crate::miner::Miner;
use crate::output::unhandled;
use crate::payload::{BlockOutputs, BlockPayload, BlockTransactions};
use crate::spv::{self, HeaderOracle};
use crate::version::{Fork, Forks};

/// The forks whose flags each of Chainweb's code paths consults: a
/// command's payload, buying and redeeming gas and the coinbase, and a
/// genesis transaction.
const PAYLOAD_FORKS: [Fork; 4] = [
  Fork::Chainweb228Pact,
  Fork::Chainweb230Pact,
  Fork::Chainweb231Pact,
  Fork::Chainweb32,
];
const FEE_FORKS: [Fork; 1] = [Fork::Chainweb230Pact];
const GENESIS_FORKS: [Fork; 2] = [Fork::Chainweb230Pact, Fork::Chainweb231Pact];

/// Who pays for a command's gas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fees {
  /// Nobody: the payload runs alone, as in the REPL.
  None,
  /// The sender, through `coin`, as Chainweb's `applyCmd` has it: gas is
  /// bought before the payload and redeemed to the miner after it,
  /// verifier plugins are checked, and each block opens with the miner's
  /// coinbase.
  Coin,
}

/// How commands run: the execution flags, the namespace policy, the gas
/// model and who pays, the same on every chain.
#[derive(Clone, Debug)]
pub struct ExecSettings {
  pub flags: Flags,
  pub namespace_policy: NamespacePolicy,
  pub gas_model: GasModel,
  pub fees: Fees,
}

impl ExecSettings {
  /// What Chainweb runs user commands with: its flags, the `ns` module
  /// deciding which namespaces may be defined and no modules at the root,
  /// the table gas model, and gas paid through `coin`.
  #[must_use]
  pub fn chainweb() -> Self {
    Self {
      flags: Flags::chainweb(),
      namespace_policy: NamespacePolicy::Smart {
        allow_root: false,
        manager: kda_pact_value::QualifiedName {
          name: "validate".into(),
          module: kda_pact_value::ModuleName::new("ns", None),
        },
      },
      gas_model: GasModel::Table,
      fees: Fees::Coin,
    }
  }

  /// The REPL's: no flags, modules anywhere, no gas.
  #[must_use]
  pub fn permissive() -> Self {
    Self {
      flags: Flags::default(),
      namespace_policy: NamespacePolicy::Simple,
      gas_model: GasModel::Free,
      fees: Fees::None,
    }
  }
}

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

/// The coinbase output of a block that pays none: the genesis block, and
/// every block of a network without fees.
fn no_coinbase() -> CommandResult {
  CommandResult {
    req_key: PactHash::of(b"").into(),
    tx_id: None,
    result: PactResult::Success(kda_pact_value::PactValue::String("NO_COINBASE".into())),
    gas: 0,
    logs: None,
    continuation: None,
    meta_data: None,
    events: Vec::new(),
  }
}

/// Every header a chain has built, by hash.
type HeaderIndex = Rc<RefCell<BTreeMap<BlockHash, u64>>>;

pub struct Chain {
  id: ChainId,
  machine: Machine,
  forks: Forks,
  blocks: Vec<Block>,
  headers: HeaderIndex,
  /// The block being built: each command's JSON and result.
  pending: Vec<(Vec<u8>, CommandResult)>,
  /// The coinbase output of the block being built, if it paid one.
  coinbase: Option<Vec<u8>>,
  /// Where each sealed command is: block height and index.
  located: BTreeMap<PactHash, (u64, usize)>,
  /// Commands dropped from a block because they could not pay for gas.
  badlisted: BTreeSet<PactHash>,
  spv_window: Option<u64>,
  /// While [`Chain::as_of`] runs: the height of the block read from,
  /// which stands in for the head as the parent of the block being built.
  reading: Option<u64>,
}

/// A command as a chain runs it.
pub(crate) struct Submitted<'a> {
  pub command_json: Vec<u8>,
  pub req_key: PactHash,
  pub payload: Payload,
  /// The parsed code of an `exec` payload, when the command was verified.
  pub code: Option<&'a Parse>,
  /// Bytes of the payload text and its signatures' JSON.
  pub size: usize,
}

impl Chain {
  pub(crate) fn new(id: ChainId, machine: Machine, forks: Forks, spv_window: Option<u64>) -> Self {
    Self {
      id,
      machine,
      forks,
      blocks: Vec::new(),
      headers: Rc::default(),
      pending: Vec::new(),
      coinbase: None,
      located: BTreeMap::new(),
      badlisted: BTreeSet::new(),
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
    self.machine.db_mut().begin_scope_at(at)?;
    let outer = self.reading.replace(height);
    let r = f(self);
    self.reading = outer;
    self.machine.db_mut().discard_scope()?;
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
  pub fn chain_data(&self, sender: &str, gas_limit: u64, gas_price: kda_pact_num::Decimal) -> ChainData {
    let parent = &self.parent().header;
    ChainData {
      chain_id: self.id.to_string().into(),
      block_height: parent.height() + 1,
      block_time: parent.creation_time(),
      prev_block_hash: parent.hash().to_string().into(),
      sender: sender.into(),
      gas_limit,
      gas_price,
    }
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
    })
  }

  /// The evaluator over this chain's database, for a host that runs forms
  /// on the chain directly (the REPL).
  pub fn machine_mut(&mut self) -> &mut Machine {
    &mut self.machine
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
    self.located.contains_key(req_key) || self.pending.iter().any(|(_, r)| r.req_key == *req_key)
  }

  #[must_use]
  pub fn is_badlisted(&self, req_key: &PactHash) -> bool {
    self.badlisted.contains(req_key)
  }

  /// Whether the defpact `id` has completed on this chain.
  pub(crate) fn defpact_completed(&mut self, id: &kda_pact_value::DefPactId) -> bool {
    matches!(
      self.machine.db_mut().read_defpact(id),
      Ok(Some(DefPactState::Completed))
    )
  }

  /// `base` with the flags of `forks` for the block being built, which
  /// carries the parent's fork number.
  fn fork_flags(&self, base: Flags, forks: &[Fork]) -> Flags {
    let parent = self.parent().header.fields();
    let fork_number = u32::try_from(parent.fork_state & 0xffff_ffff).unwrap_or(u32::MAX);
    self.forks.flags(base, forks, self.id, parent.height + 1, fork_number)
  }

  /// The environment a command's payload runs in on the block being
  /// built.
  fn payload_env(&self, settings: &ExecSettings, req_key: PactHash, payload: &Payload, mode: ExecutionMode) -> TxEnv {
    let meta = &payload.meta;
    let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
    env.mode = mode;
    env.flags = self.fork_flags(settings.flags, &PAYLOAD_FORKS);
    env.namespace_policy = settings.namespace_policy.clone();
    env.gas_model = settings.gas_model;
    if settings.gas_model == GasModel::Table {
      env.gas_limit = Some(meta.gas_limit.saturating_mul(1000));
    }
    env.chain = self.chain_data(&meta.sender, meta.gas_limit, meta.gas_price.clone());
    env.signers = payload.signers.iter().map(apply::signer).collect();
    for v in payload.verifiers.iter().flatten() {
      let Verifier { name, clist, .. } = v;
      let caps = env.verifiers.entry(name.as_str().into()).or_default();
      for cap in clist {
        let cap = apply::qual_cap(cap);
        if !caps.contains(&cap) {
          caps.push(cap);
        }
      }
    }
    env.data = match &payload.rpc {
      PactRpc::Exec(e) => e.data.clone(),
      PactRpc::Continuation(c) => c.data.clone(),
    };
    env
  }

  /// Runs a command in the block being built and, unless `mode` is local,
  /// adds it to the block. With fees, a command that cannot pay for its
  /// gas is left out of the block and badlisted, as Chainweb drops it.
  pub(crate) fn execute(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    sub: Submitted<'_>,
  ) -> Result<CommandResult, GasPurchaseFailure> {
    match self.apply(settings, miner, &sub) {
      Ok(r) => {
        self.pending.push((sub.command_json, r.clone()));
        Ok(r)
      },
      Err(e) => {
        self.badlisted.insert(sub.req_key);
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
    let env = self.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Transactional);
    self.machine.set_spv(self.spv());
    let rpc = sub.payload.rpc.clone();
    let code = sub.code;
    let run = move |m: &mut Machine| match rpc {
      PactRpc::Exec(e) => match code {
        Some(parsed) => m.exec_parsed(&e.code, parsed),
        None => m.exec(&e.code),
      },
      PactRpc::Continuation(c) => m.continue_pact(
        DefPactStep {
          step: c.step,
          rollback: c.rollback,
          id: c.pact_id,
          resume: None,
        },
        c.proof.as_deref(),
      ),
    };
    let result = match settings.fees {
      Fees::None => {
        let failure_gas = match settings.gas_model {
          GasModel::Table => sub.payload.meta.gas_limit,
          GasModel::Free => 0,
        };
        self.machine.set_tx_env(env);
        let tx = run(&mut self.machine);
        CommandResult::from_tx_result(sub.req_key, tx, FailureReport::Chain { gas_limit: failure_gas })
      },
      Fees::Coin => {
        let verifiers = sub.payload.verifiers.as_deref().unwrap_or_default();
        let paying = Paying {
          req_key: sub.req_key,
          rpc: &sub.payload.rpc,
          meta: &sub.payload.meta,
          signers: &sub.payload.signers,
          verifiers,
          size: sub.size,
          miner,
          fee_flags: self.fork_flags(apply::fee_flags(), &FEE_FORKS),
        };
        apply::apply_cmd(&mut self.machine, env, &paying, run)?
      },
    };
    Ok(result)
  }

  /// `/local` without preflight: the payload alone, against the block
  /// being built, keeping nothing; the result carries the public data it
  /// ran with.
  pub(crate) fn execute_local(&mut self, settings: &ExecSettings, sub: &Submitted<'_>) -> CommandResult {
    let env = self.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Local);
    self.machine.set_spv(self.spv());
    let data = public_data(&env.chain, &sub.payload);
    let code = sub.code;
    let rpc = sub.payload.rpc.clone();
    let run = move |m: &mut Machine| match rpc {
      PactRpc::Exec(e) => match code {
        Some(parsed) => m.exec_parsed(&e.code, parsed),
        None => m.exec(&e.code),
      },
      PactRpc::Continuation(c) => m.continue_pact(
        DefPactStep {
          step: c.step,
          rollback: c.rollback,
          id: c.pact_id,
          resume: None,
        },
        c.proof.as_deref(),
      ),
    };
    let verifiers = sub.payload.verifiers.as_deref().unwrap_or_default();
    let mut result = apply::apply_local(
      &mut self.machine,
      env,
      sub.req_key,
      sub.payload.meta.gas_limit,
      verifiers,
      run,
    );
    if matches!(result.result, PactResult::Success(_)) {
      result.meta_data = Some(data);
    }
    result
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

  /// Runs `coin.buy-gas` for a command against the block being built and
  /// keeps nothing, as the mempool tries a command before accepting it.
  pub(crate) fn try_buy_gas(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    sub: &Submitted<'_>,
  ) -> Result<(), GasPurchaseFailure> {
    let env = self.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Local);
    let paying = Paying {
      req_key: sub.req_key,
      rpc: &sub.payload.rpc,
      meta: &sub.payload.meta,
      signers: &sub.payload.signers,
      verifiers: &[],
      size: sub.size,
      miner,
      fee_flags: self.fork_flags(apply::fee_flags(), &FEE_FORKS),
    };
    apply::buy_gas(&mut self.machine, env, &paying).map(|_| ())
  }

  /// Runs a genesis transaction as Chainweb's `runGenesisPayload` does,
  /// with `coin.GENESIS` and `coin.COINBASE` granted, no gas and the simple
  /// namespace policy, and adds it to the genesis block.
  pub(crate) fn execute_genesis(&mut self, tx: &GenesisTx, chain: ChainData) -> Result<(), Box<PactError>> {
    let PactRpc::Exec(exec) = &tx.payload.rpc else {
      return Err(Box::new(unhandled("a genesis transaction runs code")));
    };
    let req_key = tx.command.hash;
    let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
    env.chain = chain;
    env.data = exec.data.clone();
    env.signers = tx.payload.signers.iter().map(apply::signer).collect();
    env.flags = self.forks.flags(
      Flags::default().with(Flag::DisableRuntimeRtc),
      &GENESIS_FORKS,
      self.id,
      0,
      0,
    );
    self.machine.set_tx_env(env);
    let coin = |name: &str| QualCap {
      name: QualifiedName {
        name: name.into(),
        module: kda_pact_value::ModuleName::new("coin", None),
      },
      args: Vec::new(),
    };
    let tx_result = self
      .machine
      .exec_granted(&exec.code, [coin("GENESIS"), coin("COINBASE")]);
    let values = tx_result.result?;
    let tx_result = TxResult {
      result: Ok(values),
      ..tx_result
    };
    let report = FailureReport::Chain { gas_limit: 0 };
    self.pending.push((
      tx.command.to_json().into_bytes(),
      CommandResult::from_tx_result(req_key, tx_result, report),
    ));
    Ok(())
  }

  /// Seals the genesis block, holding the genesis transactions.
  pub(crate) fn seal_genesis(&mut self, fields: HeaderFields) {
    let pending = std::mem::take(&mut self.pending);
    self.push_block(fields, Miner::none().to_json().into_bytes(), pending);
  }

  /// Starts the block after the head: with fees, `coin.coinbase` pays the
  /// miner `reward` before any command runs, with the chain data Chainweb
  /// gives it (no sender, chain id or gas, the parent's height, time and
  /// hash). A coinbase that fails leaves the block paying none.
  pub(crate) fn open_block(
    &mut self,
    settings: &ExecSettings,
    miner: &Miner,
    reward: &Decimal,
  ) -> Result<(), Box<PactError>> {
    self.coinbase = None;
    if settings.fees == Fees::None {
      return Ok(());
    }
    let parent = self.head().header.hash().to_string();
    let mut env = TxEnv::new(Hash(parent.as_bytes().to_vec().into()));
    env.chain = ChainData {
      chain_id: Text::default(),
      sender: Text::default(),
      gas_limit: 0,
      gas_price: Decimal::default(),
      ..self.chain_data("", 0, Decimal::default())
    };
    let flags = self.fork_flags(apply::fee_flags(), &FEE_FORKS);
    let tx = apply::coinbase(&mut self.machine, env, miner, reward, flags);
    self.coinbase = Some(apply::coinbase_output(tx, &parent)?);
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
      payload_hash: BlockHash([0; 32]),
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
    let end_tx_id = self.machine.db_mut().tx_id();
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

/// `ctxToPublicData` in its stable JSON, the metadata `/local` reports:
/// the command's public metadata and the block it ran against.
fn public_data(chain: &ChainData, payload: &Payload) -> Json {
  let number = |n: String| Json::Number(n);
  Json::Object(BTreeMap::from([
    (
      "publicMeta".to_owned(),
      Json::parse(&payload.meta.to_json()).unwrap_or(Json::Null),
    ),
    ("blockTime".to_owned(), number(chain.block_time.to_string())),
    (
      "prevBlockHash".to_owned(),
      Json::String(chain.prev_block_hash.to_string()),
    ),
    ("blockHeight".to_owned(), number(chain.block_height.to_string())),
  ]))
}

/// A chain's SPV support while it builds a block: `verify-spv` and
/// cross-chain continuations, against its headers from the proof window's
/// start up to the block's parent.
pub struct ChainSpv {
  chain: ChainId,
  headers: HeaderIndex,
  lower: u64,
  upper: u64,
}

impl HeaderOracle for ChainSpv {
  fn chain(&self) -> ChainId {
    self.chain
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

//! One chain: its own Pact database and evaluator, its blocks, and the
//! block it is building.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use kda_pact_api::{Command, CommandResult, FailureReport, PactResult, PactRpc, Payload, Signer, Verifier};
use kda_pact_crypto::PactHash;
use kda_pact_db::{DefPactExec, ExecutionMode};
use kda_pact_syntax::Parse;
use kda_pact_value::json::Json;
use kda_pact_value::{Hash, Object, QualifiedName, Text};
use kda_pact_vm::state::{DefPactStep, QualCap};
use kda_pact_vm::{ChainData, Flags, GasModel, Machine, NamespacePolicy, PactError, SpvSupport, TxEnv, TxResult};

use crate::graph::ChainId;
use crate::header::{BlockHash, BlockHeader, HeaderFields};
use crate::output::unhandled;
use crate::payload::{BlockOutputs, BlockPayload, BlockTransactions};
use crate::spv::{self, HeaderOracle};

/// How commands run: the execution flags, the namespace policy and the
/// gas model, the same on every chain.
#[derive(Clone, Debug)]
pub struct ExecSettings {
  pub flags: Flags,
  pub namespace_policy: NamespacePolicy,
  pub gas_model: GasModel,
}

impl ExecSettings {
  /// What Chainweb runs user commands with: its flags, the `ns` module
  /// deciding which namespaces may be defined and no modules at the root,
  /// and the table gas model.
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
    }
  }

  /// The REPL's: no flags, modules anywhere, no gas.
  #[must_use]
  pub fn permissive() -> Self {
    Self {
      flags: Flags::default(),
      namespace_policy: NamespacePolicy::Simple,
      gas_model: GasModel::Free,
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
}

/// The data Chainweb's miner field and empty coinbase record in every
/// devnet block.
const MINER_DATA: &[u8] = br#"{"account":"NoMiner","predicate":"<","public-keys":[]}"#;

fn no_coinbase() -> CommandResult {
  CommandResult {
    req_key: PactHash::of(b""),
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
  blocks: Vec<Block>,
  headers: HeaderIndex,
  /// The block being built: each command's JSON and result.
  pending: Vec<(Vec<u8>, CommandResult)>,
  /// Where each sealed command is: block height and index.
  located: BTreeMap<PactHash, (u64, usize)>,
  spv_window: Option<u64>,
}

impl Chain {
  pub(crate) fn new(id: ChainId, machine: Machine, spv_window: Option<u64>) -> Self {
    Self {
      id,
      machine,
      blocks: Vec::new(),
      headers: Rc::default(),
      pending: Vec::new(),
      located: BTreeMap::new(),
      spv_window,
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
    let parent = &self.head().header;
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
    let upper = self.height();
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

  /// Runs a command in the block being built and, unless `mode` is local,
  /// adds it to the block.
  pub(crate) fn execute(
    &mut self,
    settings: &ExecSettings,
    command_json: Vec<u8>,
    req_key: PactHash,
    payload: Payload,
    code: Option<&Parse>,
    mode: ExecutionMode,
  ) -> CommandResult {
    let meta = &payload.meta;
    let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
    env.mode = mode;
    env.flags = settings.flags;
    env.namespace_policy = settings.namespace_policy.clone();
    env.gas_model = settings.gas_model;
    let failure_gas = match settings.gas_model {
      GasModel::Table => {
        env.gas_limit = Some(meta.gas_limit.saturating_mul(1000));
        meta.gas_limit
      },
      GasModel::Free => 0,
    };
    env.chain = self.chain_data(&meta.sender, meta.gas_limit, meta.gas_price.clone());
    env.signers = payload.signers.into_iter().map(signer).collect();
    for v in payload.verifiers.into_iter().flatten() {
      let Verifier { name, clist, .. } = v;
      let caps = env.verifiers.entry(name.into()).or_default();
      for cap in clist {
        let cap = QualCap {
          name: cap.name,
          args: cap.args,
        };
        if !caps.contains(&cap) {
          caps.push(cap);
        }
      }
    }
    self.machine.set_spv(self.spv());
    let tx = match payload.rpc {
      PactRpc::Exec(e) => {
        env.data = e.data;
        self.machine.set_tx_env(env);
        match code {
          Some(parsed) => self.machine.exec_parsed(&e.code, parsed),
          None => self.machine.exec(&e.code),
        }
      },
      PactRpc::Continuation(c) => {
        env.data = c.data;
        self.machine.set_tx_env(env);
        let step = DefPactStep {
          step: c.step,
          rollback: c.rollback,
          id: c.pact_id,
          resume: None,
        };
        self.machine.continue_pact(step, c.proof.as_deref())
      },
    };
    let report = FailureReport::Chain { gas_limit: failure_gas };
    let result = CommandResult::from_tx_result(req_key, tx, report);
    self.record(mode, command_json, result)
  }

  /// Runs a genesis transaction with `caps` granted and adds it to the
  /// genesis block.
  pub(crate) fn execute_genesis(
    &mut self,
    command_json: Vec<u8>,
    req_key: PactHash,
    payload: Payload,
    caps: &[QualifiedName],
    chain: ChainData,
  ) -> Result<(), Box<PactError>> {
    let PactRpc::Exec(exec) = payload.rpc else {
      return Err(Box::new(unhandled("a genesis transaction runs code")));
    };
    let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
    env.chain = chain;
    env.data = exec.data;
    env.signers = payload.signers.into_iter().map(signer).collect();
    self.machine.set_tx_env(env);
    let granted = caps.iter().map(|name| QualCap {
      name: name.clone(),
      args: Vec::new(),
    });
    let tx = self.machine.exec_granted(&exec.code, granted);
    let values = tx.result?;
    let tx = TxResult {
      result: Ok(values),
      ..tx
    };
    let report = FailureReport::Chain { gas_limit: 0 };
    self
      .pending
      .push((command_json, CommandResult::from_tx_result(req_key, tx, report)));
    Ok(())
  }

  /// Seals the genesis block, holding the genesis transactions.
  pub(crate) fn seal_genesis(&mut self, fields: HeaderFields) {
    let pending = std::mem::take(&mut self.pending);
    self.push_block(fields, pending);
  }

  fn record(&mut self, mode: ExecutionMode, command_json: Vec<u8>, result: CommandResult) -> CommandResult {
    if mode == ExecutionMode::Transactional {
      self.pending.push((command_json, result.clone()));
    }
    result
  }

  /// Seals the block being built on top of the head.
  pub(crate) fn seal(&mut self, version: u32, adjacents: Vec<(ChainId, BlockHash)>, interval: i64) {
    let parent = &self.head().header;
    let fields = parent.fields();
    let height = parent.height() + 1;
    let header = HeaderFields {
      fork_state: 0,
      creation_time: parent.creation_time() + interval,
      parent: parent.hash(),
      adjacents,
      target: [0xff; 32],
      payload_hash: BlockHash([0; 32]),
      chain: self.id,
      weight: add_u256(&fields.weight, 1),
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
    self.push_block(header, pending);
  }

  /// Seals a block from its header fields and commands; the payload hash
  /// is computed here.
  pub(crate) fn push_block(&mut self, mut fields: HeaderFields, commands: Vec<(Vec<u8>, CommandResult)>) {
    let height = fields.height;
    let mut transactions = BlockTransactions {
      miner_data: MINER_DATA.to_vec(),
      transactions: Vec::with_capacity(commands.len()),
    };
    let mut outputs = BlockOutputs {
      coinbase: no_coinbase().to_json().into_bytes(),
      outputs: Vec::with_capacity(commands.len()),
    };
    let mut results = Vec::with_capacity(commands.len());
    for (i, (json, result)) in commands.into_iter().enumerate() {
      self.located.insert(result.req_key, (height, i));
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

/// A signer's key and the capabilities it signed for; a later signer with
/// the same key replaces an earlier one.
fn signer(s: Signer) -> (Text, Vec<QualCap>) {
  let mut caps: Vec<QualCap> = Vec::with_capacity(s.clist.len());
  for c in s.clist {
    let cap = QualCap {
      name: c.name,
      args: c.args,
    };
    if !caps.contains(&cap) {
      caps.push(cap);
    }
  }
  (s.pub_key.into(), caps)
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

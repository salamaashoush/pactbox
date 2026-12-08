//! Validating a block's payload: given its parent and its header, run the
//! block's upgrades, coinbase and transactions on the parent's Pact state
//! and check that their outputs hash to what the payload records. Blocks
//! run on Pact 5 from the `pact5` fork on; earlier blocks are not
//! executed, so a node starts from a snapshot of the chain's state at or
//! after the fork.
//!
//! The caller owns the state: [`PactState`] holds the chain's database as
//! the parent left it, with SPV support bounded to the parent's history.
//! What the block writes stays written; a caller that only checks wraps
//! the call in a scope it discards.

use std::collections::BTreeMap;
use std::fmt;

use pactbox_api::{Command, CommandResult, PactResult, PactRpc, Payload};
use pactbox_chainweb_header::{BlockHash, BlockHeader, genesis_parent_hash};
use pactbox_chainweb_payload::{BlockOutputs, BlockTransactions, PayloadData, PayloadHash, PayloadWithOutputs};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork};
use pactbox_crypto::PactHash;
use pactbox_db::{DbError, LegacyNatives};
use pactbox_syntax::{Entry, Parse, parse};
use pactbox_value::PactValue;
use pactbox_value::json::Json;
use pactbox_vm::{ChainData, PactError};

use crate::apply::GasPurchaseFailure;
use crate::engine::{Engine, GenesisEnv, Pact5};
use crate::exec::{BlockEnv, Submitted};
use crate::miner::{Miner, block_reward};
use crate::state::PactState;
use crate::validate::{InsertError, validate_parsed};

/// Whether the block at `height` on `chain` is executed: from the
/// `pact5` fork's height on, on Pact 5.
#[must_use]
pub fn executes(version: &ChainwebVersion, chain: ChainId, height: u64) -> bool {
  version.forks.active(Fork::Pact5, chain, height, 0)
}

/// Where executed outputs first differ from the payload's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difference {
  Coinbase,
  /// The output of the transaction at this index.
  Output(usize),
}

/// Why a block's payload was refused.
#[derive(Debug)]
pub enum BlockError {
  /// The header is not the parent's child on the parent's chain.
  NotAChild {
    parent: BlockHash,
    header: BlockHash,
  },
  /// The header commits to another payload.
  PayloadMismatch {
    header: PayloadHash,
    payload: PayloadHash,
  },
  /// The block is before the `pact5` fork, which is not executed.
  PreFork {
    height: u64,
  },
  /// A chain the version does not have.
  UnknownChain(ChainId),
  /// The block runs an upgrade its engine does not run.
  UnsupportedUpgrade {
    height: u64,
    upgrade: String,
  },
  /// An upgrade that failed.
  Upgrade {
    height: u64,
    error: String,
  },
  MinerData,
  Coinbase(Box<PactError>),
  Genesis(Box<PactError>),
  /// A transaction that is not a command's JSON with a readable payload.
  Transaction {
    index: usize,
    error: String,
  },
  /// A transaction that failed Chainweb's consensus validation
  /// (`validateRawChainwebTx`: parse, duplicate, hash, chain, signatures, time).
  InvalidTransaction {
    index: usize,
    error: InsertError,
  },
  /// A transaction that could not pay for its gas, which no valid block
  /// holds.
  GasPurchase {
    index: usize,
    failure: GasPurchaseFailure,
  },
  /// A transaction that failed with a gas limit above what the block had
  /// left, which Chainweb refuses (`BlockGasLimitExceeded`).
  BlockGasLimitExceeded {
    index: usize,
    gas_limit: u64,
  },
  /// The database refused the block's record settings.
  Storage(DbError),
  /// Executing the block gave other outputs than it records.
  OutputsMismatch {
    expected: PayloadHash,
    actual: PayloadHash,
    first: Option<Difference>,
  },
}

impl fmt::Display for BlockError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NotAChild { parent, header } => write!(f, "header {header} is not a child of {parent}"),
      Self::PayloadMismatch { header, payload } => {
        write!(f, "the header commits to payload {header}, not {payload}")
      },
      Self::UnknownChain(c) => write!(f, "no chain {c}"),
      Self::PreFork { height } => write!(
        f,
        "block {height} is before the pact5 fork: pre-fork blocks are not executed; bootstrap from a snapshot"
      ),
      Self::UnsupportedUpgrade { height, upgrade } => write!(f, "block {height} runs {upgrade}, not supported"),
      Self::Upgrade { height, error } => write!(f, "the upgrade at block {height} failed: {error}"),
      Self::MinerData => f.write_str("the payload's miner data is not a miner"),
      Self::Coinbase(e) => write!(f, "the coinbase failed: {e}"),
      Self::Genesis(e) => write!(f, "a genesis transaction failed: {e}"),
      Self::Storage(e) => write!(f, "storage: {e:?}"),
      Self::Transaction { index, error } => write!(f, "transaction {index}: {error}"),
      Self::InvalidTransaction { index, error } => write!(f, "transaction {index}: {error}"),
      Self::GasPurchase { index, failure } => write!(f, "transaction {index}: {failure}"),
      Self::BlockGasLimitExceeded { index, gas_limit } => write!(
        f,
        "transaction {index} failed with a gas limit of {gas_limit}, more than the block had left"
      ),
      Self::OutputsMismatch {
        expected,
        actual,
        first,
      } => {
        write!(f, "the outputs hash to {actual}, the payload records {expected}")?;
        match first {
          Some(Difference::Coinbase) => f.write_str(", first at the coinbase"),
          Some(Difference::Output(i)) => write!(f, ", first at transaction {i}"),
          None => Ok(()),
        }
      },
    }
  }
}

impl std::error::Error for BlockError {}

/// A validated block: the outputs it recorded and the gas its
/// transactions used.
#[derive(Debug)]
pub struct Executed {
  pub outputs: BlockOutputs,
  pub gas: u64,
}

/// The block executor: the same for every height from the `pact5` fork
/// on.
#[derive(Default)]
pub struct Executor {
  pub(crate) pact5: Pact5,
}

impl Executor {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// Runs `header`'s block on `state`, whose state is `parent`'s, and
  /// checks its outputs against `payload`. `in_block` reports whether a
  /// request key already exists in an earlier block on the chain.
  ///
  /// # Errors
  ///
  /// The first check that fails, a block before the `pact5` fork, or
  /// outputs that differ from the payload's.
  pub fn validate(
    &mut self,
    state: &mut PactState,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    header: &BlockHeader,
    payload: &PayloadWithOutputs,
    in_block: impl Fn(&PactHash) -> bool,
  ) -> Result<Executed, BlockError> {
    let executed = self.run(
      state,
      version,
      parent,
      header,
      (payload.payload.hash, &payload.transactions),
      in_block,
    )?;
    check(&executed, payload)?;
    Ok(executed)
  }

  /// Runs `header`'s block on `state`, whose state is `parent`'s, from
  /// its transactions alone, as a block whose payload came without
  /// outputs: the payload with the outputs it gave, which must hash to
  /// what the payload commits to.
  ///
  /// # Errors
  ///
  /// As [`Executor::validate`].
  pub fn validate_data(
    &mut self,
    state: &mut PactState,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    header: &BlockHeader,
    data: PayloadData,
    in_block: impl Fn(&PactHash) -> bool,
  ) -> Result<PayloadWithOutputs, BlockError> {
    let executed = self.run(
      state,
      version,
      parent,
      header,
      (data.payload.hash, &data.transactions),
      in_block,
    )?;
    let expected = data.payload.outputs_hash;
    data
      .with_outputs(executed.outputs)
      .map_err(|actual| BlockError::OutputsMismatch {
        expected,
        actual,
        first: None,
      })
  }

  fn run(
    &mut self,
    state: &mut PactState,
    version: &ChainwebVersion,
    parent: &BlockHeader,
    header: &BlockHeader,
    (payload, transactions): (PayloadHash, &BlockTransactions),
    in_block: impl Fn(&PactHash) -> bool,
  ) -> Result<Executed, BlockError> {
    if header.parent() != parent.hash() || header.chain() != parent.chain() || header.height() != parent.height() + 1 {
      return Err(BlockError::NotAChild {
        parent: parent.hash(),
        header: header.hash(),
      });
    }
    if header.payload_hash() != payload {
      return Err(BlockError::PayloadMismatch {
        header: header.payload_hash(),
        payload,
      });
    }
    let block = BlockEnv {
      version,
      chain: header.chain(),
      parent,
    };
    let height = header.height();
    if !executes(version, block.chain, height) {
      return Err(BlockError::PreFork { height });
    }
    set_legacy_natives(state, version, block.chain, height, block.fork_number())?;
    state.begin_block(!block.active(Fork::Chainweb230Pact));
    let r = execute(&mut self.pact5, state, &block, transactions, in_block);
    state.end_block();
    r
  }
}

impl Executor {
  /// Runs `chain`'s genesis payload on an empty `state` and checks its
  /// outputs against the payload's.
  ///
  /// # Errors
  ///
  /// A chain the version does not have, a genesis before the `pact5`
  /// fork, a transaction that fails, or outputs that differ from the
  /// payload's.
  pub fn genesis(
    &mut self,
    state: &mut PactState,
    version: &ChainwebVersion,
    chain: ChainId,
    payload: &PayloadWithOutputs,
  ) -> Result<Executed, BlockError> {
    let height = version.genesis_height(chain).ok_or(BlockError::UnknownChain(chain))?;
    if !executes(version, chain, height) {
      return Err(BlockError::PreFork { height });
    }
    set_legacy_natives(state, version, chain, height, 0)?;
    let env = GenesisEnv {
      version,
      chain,
      chain_data: ChainData {
        chain_id: chain.to_string().into(),
        block_height: height,
        block_time: version.genesis.time.get(chain).copied().unwrap_or_default(),
        prev_block_hash: genesis_parent_hash(version.code, chain).to_string().into(),
        ..ChainData::default()
      },
    };
    let mut outputs = Vec::with_capacity(payload.transactions.transactions.len());
    for (index, tx) in payload.transactions.transactions.iter().enumerate() {
      let command = Command::from_json(tx).map_err(|e| BlockError::Transaction {
        index,
        error: e.to_string(),
      })?;
      outputs.push(self.pact5.genesis(state, &env, &command)?);
    }
    let executed = Executed {
      outputs: BlockOutputs {
        coinbase: no_coinbase().to_json().into_bytes(),
        outputs,
      },
      gas: 0,
    };
    check(&executed, payload)?;
    Ok(executed)
  }
}

/// How Pact 5 reads the modules Pact 4 stored, by the fork table:
/// `hash-keccak256` and `hash-poseidon` hidden from them before
/// `chainweb228Pact` (`pact5Serialiser`). The executor sets it before each
/// block it runs; a caller running a block's engine itself sets it first.
///
/// # Errors
///
/// A transaction open on `state`.
pub fn set_legacy_natives(
  state: &mut PactState,
  version: &ChainwebVersion,
  chain: ChainId,
  height: u64,
  fork_number: u32,
) -> Result<(), BlockError> {
  let natives = if version.forks.active(Fork::Chainweb228Pact, chain, height, fork_number) {
    LegacyNatives::All
  } else {
    LegacyNatives::WithoutKeccakAndPoseidon
  };
  state.db().set_legacy_natives(natives).map_err(BlockError::Storage)
}

/// A command's result as `/poll` answers it: with the block that holds it,
/// its height, time, hash and parent.
#[must_use]
pub fn with_block_metadata(mut result: CommandResult, header: &BlockHeader) -> CommandResult {
  result.meta_data = Some(Json::Object(BTreeMap::from([
    ("blockHeight".to_owned(), Json::Number(header.height().to_string())),
    ("blockTime".to_owned(), Json::Number(header.creation_time().to_string())),
    ("blockHash".to_owned(), Json::String(header.hash().to_string())),
    ("prevBlockHash".to_owned(), Json::String(header.parent().to_string())),
  ])));
  result
}

/// The coinbase output of a block that pays none: a genesis block, and
/// every block of a network without fees.
#[must_use]
pub fn no_coinbase() -> CommandResult {
  CommandResult {
    req_key: PactHash::of(b"").into(),
    tx_id: None,
    result: PactResult::Success(PactValue::String("NO_COINBASE".into())),
    gas: 0,
    logs: None,
    continuation: None,
    meta_data: None,
    events: Vec::new(),
  }
}

fn check(executed: &Executed, payload: &PayloadWithOutputs) -> Result<(), BlockError> {
  let actual = PayloadHash(executed.outputs.tree().root());
  let expected = payload.payload.outputs_hash;
  if actual == expected {
    return Ok(());
  }
  Err(BlockError::OutputsMismatch {
    expected,
    actual,
    first: first_difference(&executed.outputs, &payload.outputs),
  })
}

/// [`Executor::validate`] on a new executor.
///
/// # Errors
///
/// As [`Executor::validate`].
pub fn validate_block(
  state: &mut PactState,
  version: &ChainwebVersion,
  parent: &BlockHeader,
  header: &BlockHeader,
  payload: &PayloadWithOutputs,
  in_block: impl Fn(&PactHash) -> bool,
) -> Result<Executed, BlockError> {
  Executor::new().validate(state, version, parent, header, payload, in_block)
}

fn execute(
  engine: &mut dyn Engine,
  state: &mut PactState,
  block: &BlockEnv<'_>,
  transactions: &BlockTransactions,
  in_block: impl Fn(&PactHash) -> bool,
) -> Result<Executed, BlockError> {
  let height = block.height();
  let miner = Miner::from_json(&transactions.miner_data).ok_or(BlockError::MinerData)?;
  let mut prepared: Vec<(Command, Payload, Option<Parse>)> = Vec::with_capacity(transactions.transactions.len());
  for (index, tx) in transactions.transactions.iter().enumerate() {
    let command = Command::from_json(tx).map_err(|e| BlockError::Transaction {
      index,
      error: e.to_string(),
    })?;
    let payload = Payload::from_json_with(&command.cmd, block.sig_schemes()).map_err(|e| BlockError::Transaction {
      index,
      error: e.to_string(),
    })?;
    let code = match &payload.rpc {
      PactRpc::Exec(e) => {
        let parsed = parse(&e.code, Entry::Program);
        if let Some(err) = parsed.consensus_error() {
          return Err(BlockError::InvalidTransaction {
            index,
            error: InsertError::PactParseError(err.repl_message(&e.code, &parsed.tokens)),
          });
        }
        Some(parsed)
      },
      PactRpc::Continuation(_) => None,
    };
    // Each command is checked against the chain before the block, not
    // against the block's earlier commands: chainweb-node 3.2.1's
    // `execExistingBlock` accepts a block that repeats a command and runs
    // it again on the state the first run left.
    validate_parsed(block, &command, &payload, &in_block)
      .map_err(|error| BlockError::InvalidTransaction { index, error })?;
    prepared.push((command, payload, code));
  }
  engine.upgrade(state, block)?;
  let reward = block_reward(height, block.version.graph_at(height).order());
  let coinbase = engine.coinbase(state, block, &miner, &reward)?;
  // Chainweb lowers each command's gas limit to what the block has left.
  let mut remaining = *block.version.max_block_gas_limit.at(height, block.fork_number());
  let mut outputs = Vec::with_capacity(prepared.len());
  let mut gas = 0u64;
  for (index, (command, payload, code)) in prepared.into_iter().enumerate() {
    let sub = Submitted {
      code: code.as_ref(),
      ..Submitted::new(&command, payload)
    };
    let out = engine.command(state, block, &miner, sub, index, remaining)?;
    if let Some(left) = remaining {
      if out.failed && out.gas_limit > left {
        return Err(BlockError::BlockGasLimitExceeded {
          index,
          gas_limit: out.gas_limit,
        });
      }
      remaining = Some(left.saturating_sub(out.gas));
    }
    gas = gas.saturating_add(out.gas);
    outputs.push(out.output);
  }
  Ok(Executed {
    outputs: BlockOutputs { coinbase, outputs },
    gas,
  })
}

/// Where `actual` first differs from `expected`, the coinbase before the
/// transactions.
#[must_use]
pub fn first_difference(actual: &BlockOutputs, expected: &BlockOutputs) -> Option<Difference> {
  if actual.coinbase != expected.coinbase {
    return Some(Difference::Coinbase);
  }
  let n = actual.outputs.len().max(expected.outputs.len());
  (0..n)
    .find(|&i| actual.outputs.get(i) != expected.outputs.get(i))
    .map(Difference::Output)
}

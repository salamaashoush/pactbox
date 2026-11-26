//! Building a block to mine, as Chainweb's `newBlock` and `continueBlock`
//! build one: on the parent's state, the block's upgrades and the miner's
//! coinbase, then transactions taken from the mempool in rounds until it
//! has none left that fit, the block's gas runs out or the rounds reach
//! the block gas limit over a thousand. Each command runs with its gas
//! limit lowered to what the block has left. A command that cannot pay
//! for its gas is left out and reported, for the mempool to badlist.
//!
//! Refilling a block keeps the commands it holds and adds more: they run
//! again first, in their order, so the block grows as Chainweb's block in
//! progress does.

use std::collections::BTreeSet;

use kda_chainweb_payload::{BlockOutputs, BlockTransactions, PayloadWithOutputs};
use kda_chainweb_version::Fork;
use kda_pact_api::Command;
use kda_pact_crypto::PactHash;

use crate::block::{BlockError, Executor, executes, set_legacy_natives};
use crate::engine::Engine;
use crate::exec::BlockEnv;
use crate::miner::{Miner, block_reward};
use crate::state::PactState;

/// What a new block asks of the mempool: transactions within the gas it
/// has left, other than those it has taken or refused already.
#[derive(Clone, Debug, Default)]
pub struct BlockFill {
  pub gas_limit: u64,
  pub exclude: BTreeSet<PactHash>,
  /// How many times this block has been filled before.
  pub count: u64,
}

/// A block built to be mined.
#[derive(Debug)]
pub struct NewBlock {
  pub payload: PayloadWithOutputs,
  /// The commands it holds, in order: where a refill starts.
  pub commands: Vec<Command>,
  /// The gas the block has left.
  pub gas_left: u64,
  /// Commands that could not pay for their gas.
  pub invalid: Vec<PactHash>,
}

impl Executor {
  /// Builds `block` paying `miner`, on `state`, whose state is its
  /// parent's: the commands of `start` again, then what `fill` offers
  /// under `block_gas_limit`. What the block writes stays written; a
  /// caller that keeps the state wraps the call in a scope it discards.
  ///
  /// # Errors
  ///
  /// A block before the `pact5` fork, or an upgrade, coinbase or command
  /// that fails in a way no block can hold.
  pub fn new_block(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    block_gas_limit: u64,
    start: &[Command],
    fill: impl FnMut(&BlockFill) -> Vec<Command>,
  ) -> Result<NewBlock, BlockError> {
    let version = block.version;
    let height = block.height();
    if !executes(version, block.chain, height) {
      return Err(BlockError::PreFork { height });
    }
    set_legacy_natives(state, version, block.chain, height, block.fork_number())?;
    state.begin_block(!block.active(Fork::Chainweb230Pact));
    let built = build(&mut self.pact5, state, block, miner, block_gas_limit, start, fill);
    state.end_block();
    built
  }
}

fn build(
  engine: &mut dyn Engine,
  state: &mut PactState,
  block: &BlockEnv<'_>,
  miner: &Miner,
  block_gas_limit: u64,
  start: &[Command],
  mut fill: impl FnMut(&BlockFill) -> Vec<Command>,
) -> Result<NewBlock, BlockError> {
  let height = block.height();
  engine.upgrade(state, block)?;
  let reward = block_reward(height, block.version.graph_at(height).order());
  let coinbase = engine.coinbase(state, block, miner, &reward)?;
  let mut built = Built {
    commands: Vec::new(),
    outputs: Vec::new(),
    invalid: Vec::new(),
    remaining: block_gas_limit,
  };
  built.run(engine, state, block, miner, start.to_vec())?;
  let mut request = BlockFill {
    gas_limit: built.remaining,
    exclude: built.commands.iter().map(|c| c.hash).collect(),
    count: 0,
  };
  let fetch_limit = block_gas_limit / 1000;
  while request.count <= fetch_limit && built.remaining > 0 {
    let offered = fill(&request);
    if offered.is_empty() {
      break;
    }
    request.exclude.extend(offered.iter().map(|c| c.hash));
    built.run(engine, state, block, miner, offered)?;
    request.gas_limit = built.remaining;
    request.count += 1;
  }
  let transactions = BlockTransactions {
    miner_data: miner.to_json().into_bytes(),
    transactions: built.commands.iter().map(|c| c.to_json().into_bytes()).collect(),
  };
  let outputs = BlockOutputs {
    coinbase,
    outputs: built.outputs,
  };
  Ok(NewBlock {
    payload: PayloadWithOutputs::new(transactions, outputs),
    commands: built.commands,
    gas_left: built.remaining,
    invalid: built.invalid,
  })
}

struct Built {
  commands: Vec<Command>,
  outputs: Vec<Vec<u8>>,
  invalid: Vec<PactHash>,
  remaining: u64,
}

impl Built {
  fn run(
    &mut self,
    engine: &mut dyn Engine,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    commands: Vec<Command>,
  ) -> Result<(), BlockError> {
    for command in commands {
      let index = self.commands.len();
      match engine.command(state, block, miner, &command, index, Some(self.remaining)) {
        Ok(out) => {
          self.remaining = self.remaining.saturating_sub(out.gas);
          self.outputs.push(out.output);
          self.commands.push(command);
        },
        Err(BlockError::GasPurchase { .. }) => self.invalid.push(command.hash),
        Err(e) => return Err(e),
      }
    }
    Ok(())
  }
}

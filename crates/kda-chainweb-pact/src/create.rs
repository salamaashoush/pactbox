//! Building a block to mine, as Chainweb's `newBlock` and `continueBlock`
//! build one: on the parent's state, the block's upgrades and the miner's
//! coinbase, then transactions taken from the mempool in rounds until it
//! has none left that fit, the block's gas runs out or the rounds reach
//! the block gas limit over a thousand. Each command runs with its gas
//! limit lowered to what the block has left. A command that cannot pay
//! for its gas, or redeem it, is undone and left out, and reported for the
//! mempool to badlist; the commands before it stay.
//!
//! Each command also runs against Chainweb's transaction time limit: one
//! still running when it passes is stopped at its next gas charge,
//! undone, left out and reported as well, and the block takes nothing
//! more, as Chainweb stops filling a block once a command timed out.
//!
//! Refilling a block keeps the commands it holds and adds more: they run
//! again first, in their order, so the block grows as Chainweb's block in
//! progress does.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use kda_chainweb_payload::{BlockOutputs, BlockTransactions, PayloadWithOutputs};
use kda_chainweb_version::Fork;
use kda_pact_api::{Command, Payload};
use kda_pact_crypto::PactHash;

use crate::block::{BlockError, Executor, executes, set_legacy_natives};
use crate::engine::Engine;
use crate::exec::{BlockEnv, Submitted};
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

/// What a block built to be mined may hold and spend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLimits {
  /// The node's block gas limit.
  pub gas: u64,
  /// How long one command may run.
  pub tx_time: Duration,
}

impl BlockLimits {
  /// Chainweb's limits for a block gas limit: the transaction time limit
  /// is 2.5 microseconds a unit of gas with a headroom of five, rounded
  /// half to even (`continueBlock`'s `txTimeLimit`).
  #[must_use]
  pub fn chainweb(gas: u64) -> Self {
    let twice = u128::from(gas) * 25;
    let half = twice / 2;
    let micros = if twice % 2 == 1 && half % 2 == 1 {
      half + 1
    } else {
      half
    };
    Self {
      gas,
      tx_time: Duration::from_micros(u64::try_from(micros).unwrap_or(u64::MAX)),
    }
  }
}

/// A block built to be mined.
#[derive(Debug)]
pub struct NewBlock {
  pub payload: PayloadWithOutputs,
  /// The commands it holds, in order: where a refill starts.
  pub commands: Vec<Command>,
  /// The gas the block has left.
  pub gas_left: u64,
  /// Commands that could not pay for or redeem their gas, or ran out of
  /// time.
  pub invalid: Vec<PactHash>,
  /// The command that ran out of time, which ended the filling.
  pub timed_out: Option<PactHash>,
}

impl Executor {
  /// Builds `block` paying `miner`, on `state`, whose state is its
  /// parent's, inside a scope the caller opened and discards: the
  /// commands of `start` again, then what `fill` offers within `limits`.
  ///
  /// # Errors
  ///
  /// A block before the `pact5` fork, an upgrade, coinbase or command
  /// that fails in a way no block can hold, or no scope open.
  pub fn new_block(
    &mut self,
    state: &mut PactState,
    block: &BlockEnv<'_>,
    miner: &Miner,
    limits: BlockLimits,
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
    let (arm, armed) = mpsc::channel();
    let interrupt = Arc::new(AtomicBool::new(false));
    let built = std::thread::scope(|s| {
      let raised = Arc::clone(&interrupt);
      s.spawn(move || watch(&armed, &raised));
      state.machine().set_interrupt(Some(Arc::clone(&interrupt)));
      let built = Built {
        commands: Vec::new(),
        outputs: Vec::new(),
        invalid: Vec::new(),
        remaining: limits.gas,
        timed_out: None,
        timer: Timer {
          arm,
          interrupt: &interrupt,
          limit: limits.tx_time,
        },
      };
      let built = build(&mut self.pact5, state, block, miner, built, start, fill);
      state.machine().set_interrupt(None);
      built
    });
    state.end_block();
    built
  }
}

/// The transaction time limit's clock, run beside the block being built.
struct Timer<'a> {
  arm: mpsc::Sender<Option<Instant>>,
  interrupt: &'a AtomicBool,
  limit: Duration,
}

impl Timer<'_> {
  fn start(&self) -> Instant {
    let started = Instant::now();
    self.interrupt.store(false, Ordering::Relaxed);
    let _ = self.arm.send(Some(started + self.limit));
    started
  }

  /// Stops the clock; whether the command ran out of time. A command that
  /// finished after the limit ran out of time too, as Chainweb's
  /// `newTimeout` counts it.
  fn stop(&self, started: Instant) -> bool {
    let _ = self.arm.send(None);
    self.interrupt.load(Ordering::Relaxed) || started.elapsed() > self.limit
  }
}

/// Raises `interrupt` when an armed deadline passes, until the block's
/// builder hangs up.
fn watch(armed: &mpsc::Receiver<Option<Instant>>, interrupt: &AtomicBool) {
  let mut deadline: Option<Instant> = None;
  loop {
    let next = match deadline {
      Some(d) => armed.recv_timeout(d.saturating_duration_since(Instant::now())),
      None => armed.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match next {
      Ok(d) => deadline = d,
      Err(RecvTimeoutError::Timeout) => {
        interrupt.store(true, Ordering::Relaxed);
        deadline = None;
      },
      Err(RecvTimeoutError::Disconnected) => return,
    }
  }
}

/// Fills `built`, empty and with the block's whole gas left.
fn build(
  engine: &mut dyn Engine,
  state: &mut PactState,
  block: &BlockEnv<'_>,
  miner: &Miner,
  mut built: Built<'_>,
  start: &[Command],
  mut fill: impl FnMut(&BlockFill) -> Vec<Command>,
) -> Result<NewBlock, BlockError> {
  let height = block.height();
  let block_gas_limit = built.remaining;
  engine.upgrade(state, block)?;
  let reward = block_reward(height, block.version.graph_at(height).order());
  let coinbase = engine.coinbase(state, block, miner, &reward)?;
  built.run(engine, state, block, miner, start.to_vec())?;
  let mut request = BlockFill {
    gas_limit: built.remaining,
    exclude: built.commands.iter().map(|c| c.hash).collect(),
    count: 0,
  };
  let fetch_limit = block_gas_limit / 1000;
  while request.count <= fetch_limit && built.remaining > 0 && built.timed_out.is_none() {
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
    timed_out: built.timed_out,
  })
}

struct Built<'a> {
  commands: Vec<Command>,
  outputs: Vec<Vec<u8>>,
  invalid: Vec<PactHash>,
  remaining: u64,
  timed_out: Option<PactHash>,
  timer: Timer<'a>,
}

impl Built<'_> {
  /// Runs `commands` in turn until one runs out of time.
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
      let payload = Payload::from_json(&command.cmd).map_err(|e| BlockError::Transaction {
        index,
        error: e.to_string(),
      })?;
      let sub = Submitted::new(&command, payload);
      let mark = state.mark();
      let started = self.timer.start();
      let ran = engine.command(state, block, miner, sub, index, Some(self.remaining));
      let late = self.timer.stop(started);
      match ran {
        Ok(_) | Err(_) if late => {
          state.rewind(mark).map_err(BlockError::Storage)?;
          self.invalid.push(command.hash);
          self.timed_out = Some(command.hash);
          return Ok(());
        },
        Ok(out) => {
          self.remaining = self.remaining.saturating_sub(out.gas);
          self.outputs.push(out.output);
          self.commands.push(command);
        },
        Err(BlockError::GasPurchase { .. }) => {
          state.rewind(mark).map_err(BlockError::Storage)?;
          self.invalid.push(command.hash);
        },
        Err(e) => return Err(e),
      }
    }
    Ok(())
  }
}

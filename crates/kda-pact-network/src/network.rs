//! A network of chains that advance together: every chain seals a block in
//! each round, each header committing to its neighbours' previous headers,
//! as a Chainweb cut does.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::fmt;
#[cfg(feature = "sqlite")]
use std::path::PathBuf;
use std::time::Duration;

use kda_chainweb_header::{BlockHash, BlockHeader, ValidationError, child_fields, genesis_fields};
use kda_chainweb_mempool::{Config, InsertError, Limits, Rejected, Transaction, Unreadable, badlisted_result};
use kda_chainweb_pact::{
  ExecSettings, GasPurchaseFailure, Invalid, LocalCommand, LocalRefusal, LocalResult, Miner, MiningPolicy,
  MiningSchedule, MiningStep, PactState, Submitted, block_reward,
};
use kda_chainweb_payload::{BlockOutputs, BlockPayload, PayloadHash};
use kda_chainweb_spv::{OutputProof, ProofError, ProofSource, output_proof};
use kda_chainweb_version::{ChainId, ChainwebVersion};
use kda_pact_api::{Command, CommandResult, LocalOptions, PactRpc, Payload};
use kda_pact_crypto::PactHash;
use kda_pact_db::{MemoryDb, PactDb, WriteSemantics};
#[cfg(feature = "sqlite")]
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use kda_pact_syntax::{Entry, parse};

use kda_pact_vm::{ChainData, PactError};

use crate::chain::Chain;
use crate::genesis;
use crate::install::{LocalPackage, operator_keyset};
use crate::tx::Tx;

/// Where each chain keeps its Pact state.
#[derive(Clone, Debug)]
pub enum Backend {
  /// In memory, keeping each entry's earlier values for reads as of an
  /// earlier block.
  Memory,
  /// One SQLite file per chain, `chain-<id>.sqlite` in the directory.
  #[cfg(feature = "sqlite")]
  Sqlite(PathBuf),
}

/// When a block is created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockTime {
  /// This many microseconds after its parent.
  Interval(i64),
  /// Now, by the system clock, and after its parent; the network first
  /// seals a round so that its heads are current, as a running node's
  /// are.
  WallClock,
}

/// When blocks are sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mining {
  /// As the schedule decides from the commands the chains take in and
  /// the rounds sealed ([`Network::produce`]).
  OnDemand(MiningPolicy),
  /// Only when [`Network::mine`] is called.
  Manual,
}

#[derive(Clone, Debug)]
pub struct NetworkConfig {
  pub version: ChainwebVersion,
  pub backend: Backend,
  pub settings: ExecSettings,
  /// Start every chain from its version's genesis block; without it the
  /// genesis blocks hold nothing.
  pub genesis: bool,
  pub mining: Mining,
  pub block_time: BlockTime,
  /// How many blocks back a proof's root may be; `None` for any.
  pub spv_proof_window: Option<u64>,
  /// Who the blocks pay, with fees.
  pub miner: Miner,
  pub limits: Limits,
  /// Installed in the first block after genesis, which they need; with
  /// wall-clock blocks, in the first block after the round that brings the
  /// heads to the present.
  pub packages: Vec<LocalPackage>,
}

impl NetworkConfig {
  /// Chainweb's `development` network over twenty chains, its genesis,
  /// Chainweb's execution settings and limits, a block for each batch of
  /// commands, thirty seconds a block, no miner, in memory.
  #[must_use]
  pub fn development() -> Self {
    Self {
      version: ChainwebVersion::development(),
      backend: Backend::Memory,
      settings: ExecSettings::chainweb(),
      genesis: true,
      mining: Mining::OnDemand(MiningPolicy::immediate()),
      block_time: BlockTime::Interval(30_000_000),
      spv_proof_window: None,
      miner: Miner::none(),
      limits: Limits::default(),
      packages: Vec::new(),
    }
  }
}

#[derive(Debug)]
pub enum NetworkError {
  UnknownChain(ChainId),
  /// A chain's database could not be opened.
  Database(ChainId, String),
  /// A genesis request file that does not build.
  GenesisRequest(String),
  /// A genesis transaction failed.
  Genesis(ChainId, usize, Box<PactError>),
  /// The miner's coinbase failed.
  Coinbase(ChainId, Box<PactError>),
  /// A command that could not pay for its gas.
  GasPurchase(GasPurchaseFailure),
  /// Commands Chainweb's mempool refuses.
  Rejected(Rejected),
  /// A new block's header could not be made.
  Header(ChainId, ValidationError),
  /// No SPV proof.
  Proof(ProofError),
  /// A command whose payload is not JSON Chainweb can read.
  Unreadable(Unreadable),
  /// A command `/local` cannot validate, and why.
  Invalid(Invalid),
  /// Packages to install on a network without the genesis they need.
  PackagesWithoutGenesis,
  /// A package's transaction failed.
  Install {
    chain: ChainId,
    file: String,
    error: String,
  },
}

impl fmt::Display for NetworkError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownChain(c) => write!(f, "Unknown chain id: {c}"),
      Self::Database(c, e) => write!(f, "chain {c}: cannot open its database: {e}"),
      Self::GenesisRequest(e) => write!(f, "genesis: {e}"),
      Self::Genesis(c, i, e) => write!(f, "chain {c}: genesis transaction {i} failed: {e}"),
      Self::Coinbase(c, e) => write!(f, "chain {c}: the coinbase failed: {e}"),
      Self::GasPurchase(e) => write!(f, "{e}"),
      Self::Rejected(r) => write!(f, "{r}"),
      Self::Header(c, e) => write!(f, "chain {c}: cannot make the next block's header: {e}"),
      Self::Proof(e) => write!(f, "{e}"),
      Self::Unreadable(e) => write!(f, "{e}"),
      Self::Invalid(e) => write!(f, "{e}"),
      Self::PackagesWithoutGenesis => f.write_str("packages are installed after genesis, and there is none"),
      Self::Install { chain, file, error } => write!(f, "chain {chain}: installing {file} failed: {error}"),
    }
  }
}

impl std::error::Error for NetworkError {}

impl From<ProofError> for NetworkError {
  fn from(e: ProofError) -> Self {
    Self::Proof(e)
  }
}

pub struct Network {
  version: ChainwebVersion,
  settings: ExecSettings,
  schedule: Option<MiningSchedule>,
  /// The schedule's clock with blocks at fixed intervals, which moves
  /// only as the schedule needs it to.
  simulated: Duration,
  block_time: BlockTime,
  miner: Miner,
  limits: Limits,
  chains: Vec<Chain>,
  nonces: u64,
}

impl Network {
  /// Opens every chain's database, runs the genesis transactions on each
  /// and seals their genesis blocks.
  ///
  /// # Errors
  ///
  /// A database that cannot be opened, a genesis transaction or the first
  /// coinbase that fails, or with wall-clock blocks, a first round that
  /// cannot be mined.
  pub fn new(config: NetworkConfig) -> Result<Self, NetworkError> {
    let NetworkConfig {
      version,
      backend,
      settings,
      genesis,
      mining,
      block_time,
      spv_proof_window,
      miner,
      limits,
      packages,
    } = config;
    if !genesis && !packages.is_empty() {
      return Err(NetworkError::PackagesWithoutGenesis);
    }
    let graph = version.graph.clone();
    let transactions = if genesis {
      genesis::development().map_err(|e| NetworkError::GenesisRequest(e.to_string()))?
    } else {
      Vec::new()
    };
    let mut chains = Vec::with_capacity(graph.order());
    for cid in graph.chains() {
      let db: Box<dyn PactDb> = match &backend {
        Backend::Memory => Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history()),
        #[cfg(feature = "sqlite")]
        Backend::Sqlite(dir) => open_sqlite(dir, cid)?,
      };
      let mempool = Config::new(cid, version.name.clone(), limits.clone());
      let mut chain = Chain::new(cid, PactState::new(db), version.clone(), spv_proof_window, mempool);
      let fields = genesis_fields(&version, cid, PayloadHash([0; 32])).ok_or(NetworkError::UnknownChain(cid))?;
      for (i, tx) in genesis::on_chain(&transactions, cid).enumerate() {
        let chain_data = ChainData {
          chain_id: cid.to_string().into(),
          block_height: 0,
          block_time: fields.creation_time,
          prev_block_hash: fields.parent.to_string().into(),
          ..ChainData::default()
        };
        chain
          .execute_genesis(tx, chain_data)
          .map_err(|e| NetworkError::Genesis(cid, i, e))?;
      }
      for name in packages.iter().flat_map(|p| &p.root_keysets) {
        chain
          .seed_keyset(name, operator_keyset())
          .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))?;
      }
      for account in packages.iter().flat_map(|p| &p.accounts) {
        chain
          .seed_account(account)
          .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))?;
      }
      chain.seal_genesis(fields);
      chains.push(chain);
    }
    let mut network = Self {
      version,
      settings,
      schedule: None,
      simulated: Duration::ZERO,
      block_time,
      miner,
      limits,
      chains,
      nonces: 0,
    };
    let reward = network.reward();
    for chain in &mut network.chains {
      chain
        .open_block(&network.settings, &network.miner, &reward)
        .map_err(|e| NetworkError::Coinbase(chain.id(), e))?;
    }
    if network.block_time == BlockTime::WallClock {
      network.mine()?;
    }
    if !packages.is_empty() {
      network.install(&packages)?;
    }
    network.set_mining(mining);
    Ok(network)
  }

  #[must_use]
  pub fn version(&self) -> &ChainwebVersion {
    &self.version
  }

  #[must_use]
  pub fn settings(&self) -> &ExecSettings {
    &self.settings
  }

  #[must_use]
  pub fn miner(&self) -> &Miner {
    &self.miner
  }

  #[must_use]
  pub fn mining(&self) -> Mining {
    self
      .schedule
      .as_ref()
      .map_or(Mining::Manual, |s| Mining::OnDemand(*s.policy()))
  }

  /// Mines from now on as `mining` says; blocks a schedule owed are
  /// forgotten.
  pub fn set_mining(&mut self, mining: Mining) {
    self.schedule = match mining {
      Mining::OnDemand(policy) => Some(MiningSchedule::new(
        policy,
        self.version.graph.chains().collect(),
        self.clock(),
      )),
      Mining::Manual => None,
    };
  }

  /// A service starting: the schedule's first blocks, on every chain.
  pub fn start_producing(&mut self) {
    if let Some(s) = &mut self.schedule {
      s.start();
    }
  }

  /// The schedule's clock: the system clock with blocks made at its time,
  /// or a simulated one.
  fn clock(&self) -> Duration {
    match self.block_time {
      BlockTime::WallClock => Duration::from_micros(u64::try_from(wall_clock()).unwrap_or(0)),
      BlockTime::Interval(_) => self.simulated,
    }
  }

  /// Tells the schedule that `cid` took in commands.
  pub fn inserted(&mut self, cid: ChainId) {
    let now = self.clock();
    if let Some(s) = &mut self.schedule {
      s.inserted(cid, now);
    }
  }

  /// Seals the rounds the schedule wants by now. On the simulated clock,
  /// time moves on until the commands taken in have every block they are
  /// owed; on the system clock, the answer is how long until the schedule
  /// wants another, `None` for not until commands or rounds come. Each
  /// round seals every chain: chains advance together here.
  ///
  /// # Errors
  ///
  /// As [`Network::mine`].
  pub fn produce(&mut self) -> Result<Option<Duration>, NetworkError> {
    loop {
      let now = self.clock();
      let Some(schedule) = &mut self.schedule else {
        return Ok(None);
      };
      match schedule.step(now) {
        MiningStep::Produce(_) => self.mine()?,
        MiningStep::Wait(at) => match self.block_time {
          BlockTime::Interval(_) if schedule.pending() => self.simulated = at,
          BlockTime::Interval(_) => return Ok(None),
          BlockTime::WallClock => return Ok(Some(at.saturating_sub(now))),
        },
        MiningStep::Rest => return Ok(None),
      }
    }
  }

  #[must_use]
  pub fn chains(&self) -> &[Chain] {
    &self.chains
  }

  #[must_use]
  pub fn chain(&self, cid: ChainId) -> Option<&Chain> {
    self.chains.get(cid.index())
  }

  pub fn chain_mut(&mut self, cid: ChainId) -> Option<&mut Chain> {
    self.chains.get_mut(cid.index())
  }

  fn chain_or_err(&mut self, cid: ChainId) -> Result<&mut Chain, NetworkError> {
    self.chains.get_mut(cid.index()).ok_or(NetworkError::UnknownChain(cid))
  }

  /// The reward of the block being built, the same height on every chain.
  fn reward(&self) -> kda_pact_num::Decimal {
    let height = self.chains.first().map_or(1, |c| c.height() + 1);
    block_reward(height, self.chains.len())
  }

  /// The node's clock, in microseconds since the POSIX epoch: the system
  /// clock, or with blocks at fixed intervals the next block's time.
  #[must_use]
  pub fn now(&self) -> i64 {
    match self.block_time {
      BlockTime::WallClock => wall_clock(),
      BlockTime::Interval(i) => self
        .chains
        .first()
        .map_or(0, |c| c.head().header.creation_time().saturating_add(i)),
    }
  }

  /// The command `tx` becomes on `cid`: a fresh nonce unless it has one,
  /// created at the time of the block being built.
  ///
  /// # Errors
  ///
  /// An unknown chain.
  pub fn command(&mut self, cid: ChainId, tx: &Tx) -> Result<Command, NetworkError> {
    self.build(cid, tx).map(|(command, _)| command)
  }

  fn build(&mut self, cid: ChainId, tx: &Tx) -> Result<(Command, Payload), NetworkError> {
    let created = self.chain_or_err(cid)?.head().header.creation_time() / 1_000_000;
    if !tx.has_nonce() {
      self.nonces += 1;
    }
    let payload = tx.payload(&self.version.name, cid, created, &format!("local-{}", self.nonces));
    Ok((tx.command(&payload), payload))
  }

  /// Runs `tx` on `cid` without checking signatures, as the REPL trusts
  /// `env-sigs`, and returns its result; the schedule then seals what it
  /// wants, and a result in a sealed block carries its metadata.
  ///
  /// # Errors
  ///
  /// An unknown chain, with fees a command that cannot pay for its gas,
  /// or a block that cannot be mined.
  pub fn send(&mut self, cid: ChainId, tx: &Tx) -> Result<CommandResult, NetworkError> {
    let (command, payload) = self.build(cid, tx)?;
    let sub = Submitted::new(&command, payload);
    let result = self.run(cid, command.to_json().into_bytes(), &sub)?;
    self.after_command(cid, result)
  }

  fn run(&mut self, cid: ChainId, command_json: Vec<u8>, sub: &Submitted<'_>) -> Result<CommandResult, NetworkError> {
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    let now = self.now();
    self
      .chain_or_err(cid)?
      .execute(&settings, &miner, command_json, sub, now)
      .map_err(NetworkError::GasPurchase)
  }

  /// Runs the same command on every chain, each with its own chain id.
  ///
  /// # Errors
  ///
  /// The first chain whose command could not be built or paid for, or a
  /// block that cannot be mined.
  pub fn send_all(&mut self, tx: &Tx) -> Result<Vec<CommandResult>, NetworkError> {
    let mut results = Vec::with_capacity(self.chains.len());
    for i in 0..self.chains.len() {
      let cid = self.chains[i].id();
      let (command, payload) = self.build(cid, tx)?;
      let sub = Submitted::new(&command, payload);
      results.push(self.run(cid, command.to_json().into_bytes(), &sub)?);
      self.inserted(cid);
    }
    self.produce()?;
    for (i, r) in results.iter_mut().enumerate() {
      if let Some(polled) = r.req_key.hash().and_then(|k| self.chains[i].poll(&k)) {
        *r = polled;
      }
    }
    Ok(results)
  }

  /// Runs a signed command on `cid` as Chainweb's `/send` would.
  ///
  /// # Errors
  ///
  /// As [`Network::submit_batch`].
  pub fn submit(&mut self, cid: ChainId, command: &Command) -> Result<CommandResult, NetworkError> {
    self.submit_batch(cid, std::slice::from_ref(command))?;
    let key = command.hash;
    let chain = self.chain_or_err(cid)?;
    if let Some(r) = chain.poll(&key) {
      return Ok(r);
    }
    chain
      .pending()
      .find(|r| r.req_key == key)
      .cloned()
      .ok_or(NetworkError::Rejected(Rejected(vec![(0, key, InsertError::Badlisted)])))
  }

  /// Chainweb's `/send`: every command must pass the mempool's checks
  /// (readable payload, gas limit and price, TTL, chain and network,
  /// signatures, no earlier command with its request key, a gas purchase
  /// that succeeds) or none is accepted. Accepted commands join the block
  /// being built, in order, a request key repeated in the batch once; one
  /// that can no longer pay for its gas when its turn comes is left out
  /// and badlisted.
  ///
  /// # Errors
  ///
  /// An unknown chain, an unreadable payload, the commands refused and
  /// why, or a block that cannot be mined.
  pub fn submit_batch(&mut self, cid: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, NetworkError> {
    self.chain_or_err(cid)?;
    let txs = commands
      .iter()
      .map(Transaction::of_command)
      .collect::<Result<Vec<_>, _>>()
      .map_err(NetworkError::Unreadable)?;
    let now = self.now();
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    if let Some(rejected) = Rejected::of(self.chains[cid.index()].insert_check(&txs, now, &settings, &miner)) {
      return Err(NetworkError::Rejected(rejected));
    }
    let mut keys = Vec::with_capacity(txs.len());
    let mut run = BTreeSet::new();
    for tx in txs {
      keys.push(tx.hash());
      if !run.insert(tx.hash()) {
        continue;
      }
      let (command, payload) = tx.into_parts();
      let parsed = match &payload.rpc {
        PactRpc::Exec(e) => Some(parse(&e.code, Entry::Program)),
        PactRpc::Continuation(_) => None,
      };
      let sub = Submitted {
        code: parsed.as_ref(),
        ..Submitted::new(&command, payload)
      };
      // A command that can no longer pay is badlisted, as Chainweb's
      // block builder drops it; `/poll` reports that.
      let _ = self.run(cid, command.to_json().into_bytes(), &sub);
    }
    self.inserted(cid);
    self.produce()?;
    Ok(keys)
  }

  /// Chainweb's `/local`: a command against a new block on the head, or
  /// on the block `rewind_depth` below it, keeping nothing; the block being
  /// built is not part of it (`kda_chainweb_pact`'s [`LocalCommand`]).
  ///
  /// # Errors
  ///
  /// An unknown chain, or a command that cannot be validated.
  pub fn local(&mut self, cid: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, NetworkError> {
    self.chain_or_err(cid)?;
    let local = match LocalCommand::check(command, options) {
      Ok(local) => local,
      Err(LocalRefusal::Invalid(e)) => return Err(NetworkError::Invalid(e)),
      Err(LocalRefusal::Metadata(failures)) => return Ok(LocalResult::MetadataFailure(failures)),
    };
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    let block_gas_limit = self.limits.block_gas_limit;
    let chain = &mut self.chains[cid.index()];
    // Chainweb's `readFromNthParent`, which never goes past genesis.
    let height = chain.height().saturating_sub(options.rewind_depth);
    chain
      .as_of(height, |c| c.execute_local(local, &settings, &miner, block_gas_limit))
      .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))
  }

  fn after_command(&mut self, cid: ChainId, result: CommandResult) -> Result<CommandResult, NetworkError> {
    self.inserted(cid);
    self.produce()?;
    Ok(
      match result.req_key.hash().and_then(|k| self.chains[cid.index()].poll(&k)) {
        Some(polled) => polled,
        None => result,
      },
    )
  }

  /// Seals a block on every chain: a new cut. Each header is made as
  /// Chainweb's miner makes it, on its chain's head with its neighbours'
  /// heads before the round as adjacent parents, voting for the version's
  /// fork number. Each chain then opens its next block, with fees by paying
  /// the miner its coinbase.
  ///
  /// # Errors
  ///
  /// A header whose fields Chainweb's arithmetic cannot compute; no chain
  /// is sealed then.
  pub fn mine(&mut self) -> Result<(), NetworkError> {
    let heads: Vec<BlockHeader> = self.chains.iter().map(|c| c.head().header.clone()).collect();
    let now = match self.block_time {
      BlockTime::WallClock => Some(wall_clock()),
      BlockTime::Interval(_) => None,
    };
    let miner_data = self.miner.to_json().into_bytes();
    let mut sealed = Vec::with_capacity(self.chains.len());
    for chain in &self.chains {
      let adjacents: Vec<&BlockHeader> = self
        .version
        .graph
        .adjacent(chain.id())
        .iter()
        .map(|a| &heads[a.index()])
        .collect();
      let parent = &chain.head().header;
      let time = match (self.block_time, now) {
        (BlockTime::Interval(i), _) => parent.creation_time().saturating_add(i),
        (BlockTime::WallClock, now) => now
          .unwrap_or(parent.creation_time())
          .max(parent.creation_time().saturating_add(1)),
      };
      let block = chain.build(miner_data.clone());
      let fields = child_fields(
        &self.version,
        parent,
        &adjacents,
        block.payload.hash,
        time,
        0,
        self.version.fork_number,
      )
      .map_err(|e| NetworkError::Header(chain.id(), e))?;
      sealed.push((fields, block));
    }
    for (chain, (fields, block)) in self.chains.iter_mut().zip(sealed) {
      chain.seal(fields, block);
    }
    let reward = self.reward();
    for chain in &mut self.chains {
      // A coinbase that worked for the first block works for every one;
      // were it to fail, the block would pay none.
      let _ = chain.open_block(&self.settings, &self.miner, &reward);
    }
    let now = self.clock();
    if let Some(s) = &mut self.schedule {
      s.advanced(now);
    }
    Ok(())
  }

  /// A sealed command's result on `cid`, as `/poll` returns it, or the
  /// failure Chainweb reports for a command it badlisted.
  #[must_use]
  pub fn poll(&self, cid: ChainId, req_key: &PactHash) -> Option<CommandResult> {
    self.poll_confirmed(cid, req_key, 0)
  }

  /// [`Network::poll`] of a command at least `depth` blocks below the
  /// head, as `/poll?confirmationDepth=` asks.
  #[must_use]
  pub fn poll_confirmed(&self, cid: ChainId, req_key: &PactHash, depth: u64) -> Option<CommandResult> {
    let chain = self.chain(cid)?;
    if let Some((height, _)) = chain.locate(req_key) {
      return (height.saturating_add(depth) <= chain.height())
        .then(|| chain.poll(req_key))
        .flatten();
    }
    chain.is_badlisted(req_key).then(|| badlisted_result(*req_key))
  }

  /// `/spv`: the proof that the command `req_key` on `source` produced its
  /// output, for redemption on `target`. Its root is the first header on
  /// `target` that can reach the command's block, so the proof exists once
  /// `target` has advanced as many blocks past it as the chains are apart.
  ///
  /// # Errors
  ///
  /// An unknown chain, a command not in a sealed block of `source`, or a
  /// target that has not reached the header the proof needs.
  pub fn spv_proof(&self, source: ChainId, req_key: &PactHash, target: ChainId) -> Result<OutputProof, ProofError> {
    match output_proof(self, &self.version.graph, source, req_key, target) {
      Ok(proof) => proof,
      Err(never) => match never {},
    }
  }

  /// [`Network::spv_proof`], first sealing as many rounds as `target`
  /// needs to reach the proof's root, as a client waits for a live
  /// network to.
  ///
  /// # Errors
  ///
  /// As [`Network::spv_proof`], except that the target is always reached,
  /// or a block that cannot be mined.
  pub fn mine_spv_proof(
    &mut self,
    source: ChainId,
    req_key: &PactHash,
    target: ChainId,
  ) -> Result<OutputProof, NetworkError> {
    let src = self.chain(source).ok_or(ProofError::UnknownChain(source))?;
    let trg = self.chain(target).ok_or(ProofError::UnknownChain(target))?;
    let (height, _) = src.locate(req_key).ok_or(ProofError::TransactionNotFound(*req_key))?;
    let distance = self
      .version
      .graph
      .distance(target, source)
      .ok_or(ProofError::TargetNotReachable)?;
    let needed = height + distance as u64;
    for _ in trg.height()..needed {
      self.mine()?;
    }
    self.spv_proof(source, req_key, target).map_err(NetworkError::Proof)
  }
}

/// The chains' sealed blocks, which proofs are built from.
impl ProofSource for Network {
  type Error = Infallible;

  fn locate(&self, chain: ChainId, key: &PactHash) -> Result<Option<(BlockHeader, usize)>, Infallible> {
    Ok(self.chain(chain).and_then(|c| {
      let (height, index) = c.locate(key)?;
      Some((c.block(height)?.header.clone(), index))
    }))
  }

  fn on_branch(&self, chain: ChainId, height: u64) -> Result<Option<BlockHeader>, Infallible> {
    Ok(
      self
        .chain(chain)
        .and_then(|c| c.block(height))
        .map(|b| b.header.clone()),
    )
  }

  fn header(&self, chain: ChainId, hash: &BlockHash) -> Result<Option<BlockHeader>, Infallible> {
    Ok(
      self
        .chain(chain)
        .and_then(|c| c.block_by_hash(hash))
        .map(|b| b.header.clone()),
    )
  }

  fn outputs(&self, header: &BlockHeader) -> Result<Option<(BlockPayload, BlockOutputs)>, Infallible> {
    Ok(
      self
        .chain(header.chain())
        .and_then(|c| c.block_by_hash(&header.hash()))
        .map(|b| (b.payload, b.outputs.clone())),
    )
  }
}

fn wall_clock() -> i64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

#[cfg(feature = "sqlite")]
fn open_sqlite(dir: &std::path::Path, cid: ChainId) -> Result<Box<dyn PactDb>, NetworkError> {
  Ok(Box::new(
    SqliteDb::open(dir.join(format!("chain-{cid}.sqlite")), Pragmas::Fast, Locations::Line)
      .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))?,
  ))
}

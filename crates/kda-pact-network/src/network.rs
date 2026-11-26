//! A network of chains that advance together: every chain seals a block in
//! each round, each header committing to its neighbours' previous headers,
//! as a Chainweb cut does.

use std::fmt;
#[cfg(feature = "sqlite")]
use std::path::PathBuf;

use kda_pact_api::{Command, CommandResult, ErrorInfo, OnChainError, PactResult, PactRpc, Payload};
use kda_pact_crypto::PactHash;
use kda_pact_db::{MemoryDb, PactDb, WriteSemantics};
#[cfg(feature = "sqlite")]
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use kda_pact_syntax::{Entry, parse};
use kda_pact_value::Hash;
use kda_pact_vm::{ChainData, Machine, PactError, TxEnv};

use crate::apply::GasPurchaseFailure;
use crate::chain::{Block, Chain, ExecSettings, Fees, Submitted};
use crate::genesis;
use crate::graph::ChainId;
use crate::header::{
  BlockHash, HeaderFields, PARENT_POSITION, PAYLOAD_POSITION, development_target, genesis_parent_hash,
};
use crate::merkle::{MerkleProof, MerkleTree};
use crate::miner::{Miner, block_reward};
use crate::payload::OUTPUTS_POSITION;
use crate::spv::{OutputProof, ProofError};
use crate::tx::Tx;
use crate::validate::{self, InsertError, Limits};
use crate::version::ChainwebVersion;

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
  /// After every command sent to the network, so each is in a block of its
  /// own and its result can be polled and proved at once.
  PerCommand,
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
  /// The genesis headers' creation time, in microseconds since the POSIX
  /// epoch.
  pub genesis_time: i64,
  pub block_time: BlockTime,
  /// How many blocks back a proof's root may be; `None` for any.
  pub spv_proof_window: Option<u64>,
  /// Who the blocks pay, with fees.
  pub miner: Miner,
  pub limits: Limits,
}

impl NetworkConfig {
  /// Chainweb's `development` network over twenty chains, its genesis,
  /// Chainweb's execution settings and limits, a block per command, thirty
  /// seconds a block, no miner, in memory.
  #[must_use]
  pub fn development() -> Self {
    Self {
      version: ChainwebVersion::development(),
      backend: Backend::Memory,
      settings: ExecSettings::chainweb(),
      genesis: true,
      mining: Mining::PerCommand,
      genesis_time: DEVELOPMENT_GENESIS_TIME,
      block_time: BlockTime::Interval(30_000_000),
      spv_proof_window: None,
      miner: Miner::none(),
      limits: Limits::default(),
    }
  }
}

/// 2019-07-17T18:28:37.613832Z, the development network's genesis time.
const DEVELOPMENT_GENESIS_TIME: i64 = 1_563_388_117_613_832;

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
  /// Commands Chainweb's mempool refuses: each one's index, request key
  /// and reason.
  Rejected(Vec<(usize, PactHash, InsertError)>),
  /// A command whose payload is not JSON Chainweb can read.
  Unreadable(String),
  /// A command `/local` cannot validate, and why.
  Invalid(String),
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
      // `sendHandler`'s text; a transaction hash shows as its JSON.
      Self::Rejected(errors) => {
        f.write_str("One or more transactions were invalid: ")?;
        for (n, (i, key, e)) in errors.iter().enumerate() {
          if n > 0 {
            f.write_str(", ")?;
          }
          write!(f, "Transaction \"{key}\" at index {i} failed with: {e}")?;
        }
        Ok(())
      },
      Self::Unreadable(e) => write!(f, "reading JSON for transaction failed: {e}"),
      Self::Invalid(e) => write!(f, "Validation failed: {e}"),
    }
  }
}

impl std::error::Error for NetworkError {}

/// How `/local` runs a command.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalOptions {
  /// Run the whole of `applyCmd`, gas purchase included, after Chainweb's
  /// metadata checks.
  pub preflight: bool,
  /// Skip signature checks.
  pub skip_signatures: bool,
  /// Run against the block this many below the head, as its child would
  /// see the chain; past the genesis block, against the genesis block.
  pub rewind_depth: u64,
}

/// What `/local` answers.
#[derive(Clone, Debug)]
pub enum LocalResult {
  /// The result without preflight.
  Legacy(CommandResult),
  /// The result of a preflight, with its warnings (Pact 5 has none).
  Preflight(CommandResult),
  /// Why the command fails the metadata checks.
  MetadataFailure(Vec<String>),
}

pub struct Network {
  version: ChainwebVersion,
  settings: ExecSettings,
  mining: Mining,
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
  /// A database that cannot be opened, or a genesis transaction or the
  /// first coinbase that fails.
  pub fn new(config: NetworkConfig) -> Result<Self, NetworkError> {
    let NetworkConfig {
      version,
      backend,
      settings,
      genesis,
      mining,
      genesis_time,
      block_time,
      spv_proof_window,
      miner,
      limits,
    } = config;
    let graph = version.graph.clone();
    let transactions = if genesis {
      genesis::transactions(&version).map_err(|e| NetworkError::GenesisRequest(e.to_string()))?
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
      let machine = Machine::new(db, TxEnv::new(Hash(Vec::new().into())));
      let mut chain = Chain::new(cid, machine, version.forks.clone(), spv_proof_window);
      let parent = genesis_parent_hash(version.code, cid);
      for (i, tx) in genesis::on_chain(&transactions, cid).enumerate() {
        let chain_data = ChainData {
          chain_id: cid.to_string().into(),
          block_height: 0,
          block_time: genesis_time,
          prev_block_hash: parent.to_string().into(),
          ..ChainData::default()
        };
        chain
          .execute_genesis(tx, chain_data)
          .map_err(|e| NetworkError::Genesis(cid, i, e))?;
      }
      let adjacents = graph
        .adjacent(cid)
        .iter()
        .map(|&a| (a, genesis_parent_hash(version.code, a)))
        .collect();
      chain.seal_genesis(HeaderFields {
        fork_state: 0,
        creation_time: genesis_time,
        parent,
        adjacents,
        target: development_target(),
        payload_hash: BlockHash([0; 32]),
        chain: cid,
        weight: [0; 32],
        height: 0,
        version: version.code,
        epoch_start: genesis_time,
        nonce: 0,
      });
      chains.push(chain);
    }
    let mut network = Self {
      version,
      settings,
      mining,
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
      network.mine();
    }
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
    self.mining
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
  /// `env-sigs`, and returns its result; with [`Mining::PerCommand`] the
  /// command's block is sealed first, so the result carries its metadata.
  ///
  /// # Errors
  ///
  /// An unknown chain, or with fees a command that cannot pay for its
  /// gas.
  pub fn send(&mut self, cid: ChainId, tx: &Tx) -> Result<CommandResult, NetworkError> {
    let (command, payload) = self.build(cid, tx)?;
    let sub = Submitted {
      command_json: command.to_json().into_bytes(),
      req_key: command.hash,
      payload,
      code: None,
      size: size(&command),
    };
    let result = self.run(cid, sub)?;
    Ok(self.after_command(cid, result))
  }

  fn run(&mut self, cid: ChainId, sub: Submitted<'_>) -> Result<CommandResult, NetworkError> {
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    self
      .chain_or_err(cid)?
      .execute(&settings, &miner, sub)
      .map_err(NetworkError::GasPurchase)
  }

  /// Runs the same command on every chain, each with its own chain id.
  ///
  /// # Errors
  ///
  /// The first chain whose command could not be built or paid for.
  pub fn send_all(&mut self, tx: &Tx) -> Result<Vec<CommandResult>, NetworkError> {
    let mining = std::mem::replace(&mut self.mining, Mining::Manual);
    let results: Result<Vec<_>, _> = (0..self.chains.len())
      .map(|i| self.send(self.chains[i].id(), tx))
      .collect();
    self.mining = mining;
    let mut results = results?;
    if self.mining == Mining::PerCommand {
      self.mine();
      for (i, r) in results.iter_mut().enumerate() {
        if let Some(polled) = r.req_key.hash().and_then(|k| self.chains[i].poll(&k)) {
          *r = polled;
        }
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
      .ok_or(NetworkError::Rejected(vec![(0, key, InsertError::Badlisted)]))
  }

  /// Chainweb's `/send`: every command must pass the mempool's checks
  /// (readable payload, gas limit and price, TTL, chain and network,
  /// signatures, no earlier command with its request key, a gas purchase
  /// that succeeds) or none is accepted. Accepted commands join the block
  /// being built, in order; one that can no longer pay for its gas when
  /// its turn comes is left out and badlisted.
  ///
  /// # Errors
  ///
  /// An unknown chain, an unreadable payload, or the commands refused and
  /// why.
  pub fn submit_batch(&mut self, cid: ChainId, commands: &[Command]) -> Result<Vec<PactHash>, NetworkError> {
    self.chain_or_err(cid)?;
    let payloads = commands
      .iter()
      .map(|c| Payload::from_json(&c.cmd))
      .collect::<Result<Vec<_>, _>>()
      .map_err(|e| NetworkError::Unreadable(e.to_string()))?;
    let mut rejected = Vec::new();
    for (i, (command, payload)) in commands.iter().zip(&payloads).enumerate() {
      if let Err(e) = self.check(cid, command, payload) {
        rejected.push((i, command.hash, e));
      }
    }
    if !rejected.is_empty() {
      return Err(NetworkError::Rejected(rejected));
    }
    let mut keys = Vec::with_capacity(commands.len());
    for (command, payload) in commands.iter().zip(payloads) {
      let parsed = match &payload.rpc {
        PactRpc::Exec(e) => Some(parse(&e.code, Entry::Program)),
        PactRpc::Continuation(_) => None,
      };
      let sub = Submitted {
        command_json: command.to_json().into_bytes(),
        req_key: command.hash,
        payload,
        code: parsed.as_ref(),
        size: size(command),
      };
      // A command that can no longer pay is badlisted, as Chainweb's
      // block builder drops it; `/poll` reports that.
      let _ = self.run(cid, sub);
      keys.push(command.hash);
    }
    if self.mining == Mining::PerCommand {
      self.mine();
    }
    Ok(keys)
  }

  /// The mempool's checks of one command, in Chainweb's order.
  fn check(&mut self, cid: ChainId, command: &Command, payload: &Payload) -> Result<(), InsertError> {
    let now = self.now();
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    let network = self.version.name.clone();
    let limits = self.limits.clone();
    let chain = &mut self.chains[cid.index()];
    validate::mempool(payload, &limits, now)?;
    if chain.contains(&command.hash) {
      return Err(InsertError::Duplicate);
    }
    if chain.is_badlisted(&command.hash) {
      return Err(InsertError::Badlisted);
    }
    validate::metadata(payload, &command.sigs, &cid.to_string(), &network)?;
    if let PactRpc::Exec(e) = &payload.rpc {
      let parsed = parse(&e.code, Entry::Program);
      if let Some(err) = parsed.consensus_error() {
        return Err(InsertError::PactParseError(err.repl_message(&e.code, &parsed.tokens)));
      }
    }
    validate::hash_and_sigs(command, payload)?;
    validate::times(payload, chain.head().header.creation_time())?;
    if settings.fees == Fees::Coin {
      let sub = Submitted {
        command_json: Vec::new(),
        req_key: command.hash,
        payload: payload.clone(),
        code: None,
        size: size(command),
      };
      chain
        .try_buy_gas(&settings, &miner, &sub)
        .map_err(|e| InsertError::BuyGas(e.to_string()))?;
    }
    if let PactRpc::Continuation(c) = &payload.rpc
      && chain.defpact_completed(&c.pact_id)
    {
      return Err(InsertError::DefPactComplete(kda_pact_value::show::string(&c.pact_id.0)));
    }
    Ok(())
  }

  /// Chainweb's `/local`: a command against a new block on the head, or
  /// on the block `rewind_depth` below it, keeping nothing; the block being
  /// built is not part of it. Its payload must decode and, unless
  /// signatures are skipped, its hash and signatures hold; with preflight
  /// it must also pass the metadata checks a block makes.
  ///
  /// # Errors
  ///
  /// An unknown chain.
  pub fn local(&mut self, cid: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, NetworkError> {
    self.chain_or_err(cid)?;
    let computed = PactHash::of(command.cmd.as_bytes());
    if options.skip_signatures && computed != command.hash {
      return Err(NetworkError::Invalid(format!(
        "Hash Mismatch, received {} but our hashing resulted in {computed}",
        command.hash
      )));
    }
    let payload = Payload::from_json(&command.cmd).map_err(|e| NetworkError::Invalid(e.to_string()))?;
    let parsed = match &payload.rpc {
      PactRpc::Exec(e) => Some(parse(&e.code, Entry::Program)),
      PactRpc::Continuation(_) => None,
    };
    let unparsable = parsed.as_ref().is_some_and(|p| p.consensus_error().is_some());
    if !options.skip_signatures && !unparsable {
      if computed != command.hash {
        return Ok(LocalResult::MetadataFailure(vec![
          "The hash of the payload was invalid.".to_owned(),
        ]));
      }
      if let Err(e) = validate::signatures(command, &payload) {
        return Ok(LocalResult::MetadataFailure(vec![e]));
      }
    }
    let settings = self.settings.clone();
    let miner = self.miner.clone();
    let network = self.version.name.clone();
    let limits = self.limits.clone();
    let chain = &mut self.chains[cid.index()];
    // Chainweb's `readFromNthParent`, which never goes past genesis.
    let height = chain.height().saturating_sub(options.rewind_depth);
    let sub = Submitted {
      command_json: Vec::new(),
      req_key: command.hash,
      payload,
      code: parsed.as_ref(),
      size: size(command),
    };
    // Code that does not parse fails as without preflight.
    if !options.preflight || unparsable {
      return chain
        .as_of(height, |c| LocalResult::Legacy(c.execute_local(&settings, &sub)))
        .map_err(|e| NetworkError::Database(cid, format!("{e:?}")));
    }
    let parent_time = chain.block(height).map_or(0, |b| b.header.creation_time());
    let failures = validate::preflight(
      command,
      &sub.payload,
      &limits,
      &cid.to_string(),
      &network,
      parent_time,
      !options.skip_signatures,
    );
    if !failures.is_empty() {
      return Ok(LocalResult::MetadataFailure(failures));
    }
    chain
      .as_of(height, |c| {
        LocalResult::Preflight(c.execute_preflight(&settings, &miner, &sub))
      })
      .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))
  }

  fn after_command(&mut self, cid: ChainId, result: CommandResult) -> CommandResult {
    if self.mining == Mining::Manual {
      return result;
    }
    self.mine();
    match result.req_key.hash().and_then(|k| self.chains[cid.index()].poll(&k)) {
      Some(polled) => polled,
      None => result,
    }
  }

  /// Seals a block on every chain: a new cut. Each header's adjacent
  /// parents are its neighbours' heads before the round. Each chain then
  /// opens its next block, with fees by paying the miner its coinbase.
  pub fn mine(&mut self) {
    let heads: Vec<BlockHash> = self.chains.iter().map(|c| c.head().header.hash()).collect();
    let now = match self.block_time {
      BlockTime::WallClock => Some(wall_clock()),
      BlockTime::Interval(_) => None,
    };
    for chain in &mut self.chains {
      let adjacents = self
        .version
        .graph
        .adjacent(chain.id())
        .iter()
        .map(|&a| (a, heads[a.index()]))
        .collect();
      let parent = chain.head().header.creation_time();
      let time = match (self.block_time, now) {
        (BlockTime::Interval(i), _) => parent.saturating_add(i),
        (BlockTime::WallClock, now) => now.unwrap_or(parent).max(parent.saturating_add(1)),
      };
      chain.seal(self.version.code, adjacents, time, &self.miner);
    }
    let reward = self.reward();
    for chain in &mut self.chains {
      // A coinbase that worked for the first block works for every one;
      // were it to fail, the block would pay none.
      let _ = chain.open_block(&self.settings, &self.miner, &reward);
    }
  }

  /// Seals rounds until every chain's head is no older than `age`
  /// microseconds by the node's clock.
  pub fn refresh(&mut self, age: i64) {
    let now = self.now();
    if self
      .chains
      .iter()
      .any(|c| now.saturating_sub(c.head().header.creation_time()) > age)
    {
      self.mine();
    }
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
    chain.is_badlisted(req_key).then(|| CommandResult {
      req_key: (*req_key).into(),
      tx_id: None,
      result: PactResult::Failure(OnChainError {
        error_type: "TxFailure".to_owned(),
        message: "Transaction is badlisted because it previously failed to validate.".to_owned(),
        info: ErrorInfo { origin: None, line: 0 },
      }),
      gas: 0,
      logs: None,
      continuation: None,
      meta_data: None,
      events: Vec::new(),
    })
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
    let src = self.chain(source).ok_or(ProofError::UnknownChain(source))?;
    let trg = self.chain(target).ok_or(ProofError::UnknownChain(target))?;
    let (height, index) = src.locate(req_key).ok_or(ProofError::TransactionNotFound(*req_key))?;
    let path = self
      .version
      .graph
      .shortest_path(target, source)
      .ok_or(ProofError::TargetNotReachable)?;
    let target_height = height + path.len() as u64;
    let mut current = trg.block(target_height).ok_or(ProofError::TargetNotReachable)?;
    let mut crossings: Vec<(usize, &Block)> = Vec::with_capacity(path.len());
    for &next in &path {
      let header = &current.header;
      let position = header.adjacent_position(next).ok_or(ProofError::TargetNotReachable)?;
      let parent = header.adjacent_parent(next).ok_or(ProofError::TargetNotReachable)?;
      crossings.push((position, current));
      current = self.chains[next.index()]
        .block_by_hash(&parent)
        .ok_or(ProofError::TargetNotReachable)?;
    }
    crossings.reverse();
    let block = src.block(height).ok_or(ProofError::TransactionNotFound(*req_key))?;
    let mut chain = Vec::new();
    while current.header.height() > height {
      chain.push(current);
      current = src
        .block_by_hash(&current.header.parent())
        .ok_or(ProofError::TargetNotReachable)?;
    }
    chain.reverse();
    let (subject, position) = block
      .outputs
      .output(index)
      .ok_or(ProofError::TransactionNotFound(*req_key))?;
    let mut trees: Vec<(usize, MerkleTree)> = vec![
      (position, block.outputs.tree()),
      (OUTPUTS_POSITION, block.payload.tree()),
      (PAYLOAD_POSITION, block.header.tree()),
    ];
    trees.extend(chain.iter().map(|b| (PARENT_POSITION, b.header.tree())));
    trees.extend(crossings.iter().map(|(p, b)| (*p, b.header.tree())));
    let refs: Vec<(usize, &MerkleTree)> = trees.iter().map(|(p, t)| (*p, t)).collect();
    let proof = MerkleProof::compose(subject, &refs)?;
    Ok(OutputProof { chain: target, proof })
  }

  /// [`Network::spv_proof`], first sealing as many rounds as `target`
  /// needs to reach the proof's root, as a client waits for a live
  /// network to.
  ///
  /// # Errors
  ///
  /// As [`Network::spv_proof`], except that the target is always reached.
  pub fn mine_spv_proof(
    &mut self,
    source: ChainId,
    req_key: &PactHash,
    target: ChainId,
  ) -> Result<OutputProof, ProofError> {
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
      self.mine();
    }
    self.spv_proof(source, req_key, target)
  }
}

/// The bytes Chainweb charges initial gas for: the payload text and each
/// signature's JSON, measured on the command's own encoding of them.
fn size(command: &Command) -> usize {
  let bare = Command {
    sigs: Vec::new(),
    ..command.clone()
  };
  let commas = command.sigs.len().saturating_sub(1);
  command.cmd.len() + command.to_json().len() - bare.to_json().len() - commas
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

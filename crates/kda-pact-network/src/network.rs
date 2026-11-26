//! A network of chains that advance together: every chain seals a block in
//! each round, each header committing to its neighbours' previous headers,
//! as a Chainweb cut does.

use std::fmt;
use std::path::PathBuf;

use kda_pact_api::{Command, CommandError, CommandResult, Payload};
use kda_pact_crypto::PactHash;
use kda_pact_db::{ExecutionMode, MemoryDb, PactDb, WriteSemantics};
use kda_pact_db_sqlite::{Pragmas, SqliteDb};
use kda_pact_ir::Locations;
use kda_pact_value::Hash;
use kda_pact_vm::{ChainData, Machine, PactError, TxEnv};

use crate::chain::{Block, Chain, ExecSettings};
use crate::genesis::Genesis;
use crate::graph::ChainId;
use crate::header::{BlockHash, HeaderFields, PARENT_POSITION, PAYLOAD_POSITION, genesis_parent_hash};
use crate::merkle::{MerkleProof, MerkleTree};
use crate::payload::OUTPUTS_POSITION;
use crate::spv::{OutputProof, ProofError};
use crate::tx::Tx;
use crate::version::ChainwebVersion;

/// Where each chain keeps its Pact state.
#[derive(Clone, Debug)]
pub enum Backend {
  Memory,
  /// One SQLite file per chain, `chain-<id>.sqlite` in the directory.
  Sqlite(PathBuf),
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
  pub genesis: Genesis,
  pub mining: Mining,
  /// The genesis headers' creation time, in microseconds since the POSIX
  /// epoch.
  pub genesis_time: i64,
  /// Microseconds between a block's creation time and its parent's.
  pub block_interval: i64,
  /// How many blocks back a proof's root may be; `None` for any.
  pub spv_proof_window: Option<u64>,
}

impl NetworkConfig {
  /// Kadena's devnet: the `development` network over twenty chains, its
  /// genesis, Chainweb's execution settings, a block per command, thirty
  /// seconds a block, in memory.
  #[must_use]
  pub fn development() -> Self {
    Self {
      version: ChainwebVersion::development(),
      backend: Backend::Memory,
      settings: ExecSettings::chainweb(),
      genesis: Genesis::development(),
      mining: Mining::PerCommand,
      genesis_time: DEVELOPMENT_GENESIS_TIME,
      block_interval: 30_000_000,
      spv_proof_window: None,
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
  /// A genesis transaction failed.
  Genesis(ChainId, usize, Box<PactError>),
  /// A command Chainweb would refuse before running it: a bad signature
  /// or hash, or one addressed to another chain or network.
  Rejected(String),
}

impl fmt::Display for NetworkError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnknownChain(c) => write!(f, "Unknown chain id: {c}"),
      Self::Database(c, e) => write!(f, "chain {c}: cannot open its database: {e}"),
      Self::Genesis(c, i, e) => write!(f, "chain {c}: genesis transaction {i} failed: {e}"),
      Self::Rejected(e) => f.write_str(e),
    }
  }
}

impl std::error::Error for NetworkError {}

impl From<CommandError> for NetworkError {
  fn from(e: CommandError) -> Self {
    Self::Rejected(e.to_string())
  }
}

pub struct Network {
  version: ChainwebVersion,
  settings: ExecSettings,
  mining: Mining,
  block_interval: i64,
  chains: Vec<Chain>,
  nonces: u64,
}

impl Network {
  /// Opens every chain's database, runs the genesis transactions on each
  /// and seals their genesis blocks.
  ///
  /// # Errors
  ///
  /// A database that cannot be opened, or a genesis transaction that
  /// fails.
  pub fn new(config: NetworkConfig) -> Result<Self, NetworkError> {
    let NetworkConfig {
      version,
      backend,
      settings,
      genesis,
      mining,
      genesis_time,
      block_interval,
      spv_proof_window,
    } = config;
    let graph = version.graph.clone();
    let mut chains = Vec::with_capacity(graph.order());
    for cid in graph.chains() {
      let db = open(&backend, cid)?;
      let machine = Machine::new(db, TxEnv::new(Hash(Vec::new().into())));
      let mut chain = Chain::new(cid, machine, spv_proof_window);
      let parent = genesis_parent_hash(version.code, cid);
      for (i, g) in genesis.transactions.iter().enumerate() {
        let payload = g
          .tx
          .payload(&version.name, cid, genesis_time / 1_000_000, &format!("genesis-{i}"));
        let command = g.tx.command(&payload);
        let chain_data = ChainData {
          chain_id: cid.to_string().into(),
          block_height: 0,
          block_time: genesis_time,
          prev_block_hash: parent.to_string().into(),
          ..ChainData::default()
        };
        chain
          .execute_genesis(
            command.to_json().into_bytes(),
            command.hash,
            payload,
            &g.caps,
            chain_data,
          )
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
        target: [0xff; 32],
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
    Ok(Self {
      version,
      settings,
      mining,
      block_interval,
      chains,
      nonces: 0,
    })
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
    let payload = tx.payload(&self.version.name, cid, created, &format!("devnet-{}", self.nonces));
    Ok((tx.command(&payload), payload))
  }

  /// Runs `tx` on `cid` without checking signatures, as the REPL trusts
  /// `env-sigs`, and returns its result; with [`Mining::PerCommand`] the
  /// command's block is sealed first, so the result carries its metadata.
  ///
  /// # Errors
  ///
  /// An unknown chain.
  pub fn send(&mut self, cid: ChainId, tx: &Tx) -> Result<CommandResult, NetworkError> {
    let (command, payload) = self.build(cid, tx)?;
    let settings = self.settings.clone();
    let chain = self.chain_or_err(cid)?;
    let result = chain.execute(
      &settings,
      command.to_json().into_bytes(),
      command.hash,
      payload,
      None,
      ExecutionMode::Transactional,
    );
    Ok(self.after_command(cid, result))
  }

  /// Runs the same command on every chain, each with its own chain id.
  ///
  /// # Errors
  ///
  /// The first chain whose command could not be built.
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
        if let Some(polled) = self.chains[i].poll(&r.req_key) {
          *r = polled;
        }
      }
    }
    Ok(results)
  }

  /// Runs a signed command on `cid` as Chainweb's `/send` would: its hash
  /// and signatures must hold and it must name this network and chain.
  ///
  /// # Errors
  ///
  /// An unknown chain, or a command Chainweb would refuse.
  pub fn submit(&mut self, cid: ChainId, command: &Command) -> Result<CommandResult, NetworkError> {
    self.run_verified(cid, command, ExecutionMode::Transactional)
  }

  /// Runs a signed command on `cid` as `/local` would: against the state
  /// the next block would see, keeping nothing.
  ///
  /// # Errors
  ///
  /// As [`Network::submit`].
  pub fn local(&mut self, cid: ChainId, command: &Command) -> Result<CommandResult, NetworkError> {
    self.run_verified(cid, command, ExecutionMode::Local)
  }

  fn run_verified(
    &mut self,
    cid: ChainId,
    command: &Command,
    mode: ExecutionMode,
  ) -> Result<CommandResult, NetworkError> {
    let verified = command.verify()?;
    let payload = verified.payload;
    if payload.network_id.as_deref() != Some(self.version.name.as_str()) {
      return Err(NetworkError::Rejected(format!(
        "Network id mismatch: expected {}, got {}",
        self.version.name,
        payload.network_id.as_deref().unwrap_or("none")
      )));
    }
    if payload.meta.chain_id != cid.to_string() {
      return Err(NetworkError::Rejected(format!(
        "Chain id mismatch: expected {cid}, got {}",
        payload.meta.chain_id
      )));
    }
    let settings = self.settings.clone();
    let chain = self.chain_or_err(cid)?;
    let result = chain.execute(
      &settings,
      command.to_json().into_bytes(),
      command.hash,
      payload,
      verified.code.as_ref(),
      mode,
    );
    Ok(match mode {
      ExecutionMode::Transactional => self.after_command(cid, result),
      ExecutionMode::Local => result,
    })
  }

  fn after_command(&mut self, cid: ChainId, result: CommandResult) -> CommandResult {
    if self.mining == Mining::Manual {
      return result;
    }
    self.mine();
    self.chains[cid.index()].poll(&result.req_key).unwrap_or(result)
  }

  /// Seals a block on every chain: a new cut. Each header's adjacent
  /// parents are its neighbours' heads before the round.
  pub fn mine(&mut self) {
    let heads: Vec<BlockHash> = self.chains.iter().map(|c| c.head().header.hash()).collect();
    for chain in &mut self.chains {
      let adjacents = self
        .version
        .graph
        .adjacent(chain.id())
        .iter()
        .map(|&a| (a, heads[a.index()]))
        .collect();
      chain.seal(self.version.code, adjacents, self.block_interval);
    }
  }

  /// A sealed command's result on `cid`, as `/poll` returns it.
  #[must_use]
  pub fn poll(&self, cid: ChainId, req_key: &PactHash) -> Option<CommandResult> {
    self.chain(cid)?.poll(req_key)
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

fn open(backend: &Backend, cid: ChainId) -> Result<Box<dyn PactDb>, NetworkError> {
  Ok(match backend {
    Backend::Memory => Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line)),
    Backend::Sqlite(dir) => Box::new(
      SqliteDb::open(dir.join(format!("chain-{cid}.sqlite")), Pragmas::Fast, Locations::Line)
        .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))?,
    ),
  })
}

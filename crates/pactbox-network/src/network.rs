//! A network of chains that advance together: every chain seals a block in
//! each round, each header committing to its neighbours' previous headers,
//! as a Chainweb cut does.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::fmt;
#[cfg(feature = "sqlite")]
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use pactbox_api::{Command, CommandResult, LocalOptions, PactRpc, Payload};
#[cfg(feature = "evm")]
use pactbox_chainweb_evm::{Address as EvmAddress, SimEvmChain, SpvEventError, XEventId};
use pactbox_chainweb_genesis::genesis_payload_hash;
use pactbox_chainweb_header::{BlockHash, BlockHeader, ValidationError, child_fields, genesis_fields};
use pactbox_chainweb_mempool::{Config, InsertError, Limits, Rejected, Transaction, Unreadable, badlisted_result};
use pactbox_chainweb_pact::{
  ExecSettings, GasPurchaseFailure, Invalid, LocalCommand, LocalRefusal, LocalResult, Miner, MiningPolicy,
  MiningSchedule, MiningStep, PactState, Submitted, block_reward, miner_reward,
};
use pactbox_chainweb_payload::{BlockOutputs, BlockPayload, MinimalPayload, PayloadHash};
use pactbox_chainweb_spv::{OutputProof, ProofError, ProofSource, output_proof};
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_crypto::{PactHash, blake2b_256};
use pactbox_db::{MemoryDb, PactDb, WriteSemantics};
#[cfg(feature = "sqlite")]
use pactbox_db_sqlite::{Pragmas, SqliteDb};
use pactbox_ir::Locations;
use pactbox_syntax::{Entry, parse};

use pactbox_vm::{ChainData, PactError};

use crate::chain::{Chain, ChainSnapshot};
use crate::genesis;
use crate::install::{LocalPackage, operator_keyset};
use crate::snapshot::{NetworkDelta, SnapshotId, SnapshotNode, SnapshotStore};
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
  /// Beneficiary / reward-withdrawal address for simulated EVM chains.
  #[cfg(feature = "evm")]
  pub evm_miner: EvmAddress,
}

#[cfg(feature = "evm")]
const DEFAULT_EVM_MINER: EvmAddress = EvmAddress::new([
  0xd4, 0x2d, 0x71, 0xcd, 0xc2, 0xa0, 0xa7, 0x8f, 0xe7, 0xfb, 0xe7, 0x23, 0x6c, 0x19, 0x92, 0x5f, 0x62, 0xc4, 0x42,
  0xba,
]);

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
      #[cfg(feature = "evm")]
      evm_miner: DEFAULT_EVM_MINER,
    }
  }

  /// Chainweb Revolution's 98-chain `evm-development` network (20 Pact chains,
  /// 5 EVM chains, 73 Minimal chains), in memory.
  #[must_use]
  pub fn evm_development() -> Self {
    Self {
      version: ChainwebVersion::evm_development(),
      ..Self::development()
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
  /// Snapshots and forks are supported only on the in-memory backend.
  SnapshotsRequireMemory,
  /// A snapshot id that was never created or was released.
  UnknownSnapshot(SnapshotId),
  /// Setting the clock before the latest block's creation time.
  TimeBeforeHead {
    requested: i64,
    head: i64,
  },
  /// A non-Pact payload provider (Minimal or EVM) failed.
  Provider(ChainId, String),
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
      Self::SnapshotsRequireMemory => f.write_str("snapshots and forks require the in-memory backend (not SQLite)"),
      Self::UnknownSnapshot(id) => write!(f, "unknown snapshot id: {id}"),
      Self::TimeBeforeHead { requested, head } => {
        write!(f, "cannot set time ({requested}) before the latest block ({head})")
      },
      Self::Provider(c, e) => write!(f, "chain {c}: {e}"),
    }
  }
}

impl std::error::Error for NetworkError {}

impl From<ProofError> for NetworkError {
  fn from(e: ProofError) -> Self {
    Self::Proof(e)
  }
}

/// An independent, thread-safe snapshot of an entire in-memory [`Network`].
#[derive(Clone, Debug)]
pub struct NetworkSnapshot {
  pub(crate) version: ChainwebVersion,
  pub(crate) settings: ExecSettings,
  pub(crate) block_time: BlockTime,
  pub(crate) mining: Mining,
  pub(crate) miner: Miner,
  pub(crate) limits: Limits,
  pub(crate) spv_proof_window: Option<u64>,
  pub(crate) chains: Vec<ChainSnapshot>,
  pub(crate) minimal: BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>>,
  #[cfg(feature = "evm")]
  pub(crate) evm: BTreeMap<ChainId, SimEvmChain>,
  pub(crate) simulated: Duration,
  pub(crate) nonces: u64,
  pub(crate) clock_offset_micros: i64,
}

impl NetworkSnapshot {
  /// Materializes an independent [`Network`] from this snapshot on the current
  /// thread.
  #[must_use]
  pub fn to_network(&self) -> Network {
    let chains = self
      .version
      .graph
      .chains()
      .zip(&self.chains)
      .map(|(cid, cs)| Chain::from_snapshot(cid, self.version.clone(), self.spv_proof_window, cs))
      .collect();
    let mut network = Network {
      version: self.version.clone(),
      settings: self.settings.clone(),
      schedule: None,
      simulated: self.simulated,
      block_time: self.block_time,
      miner: self.miner.clone(),
      limits: self.limits.clone(),
      spv_proof_window: self.spv_proof_window,
      chains,
      minimal: self.minimal.clone(),
      #[cfg(feature = "evm")]
      evm: self.evm.clone(),
      nonces: self.nonces,
      clock_offset_micros: self.clock_offset_micros,
      snapshots: SnapshotStore::default(),
    };
    network.set_mining(self.mining);
    network
  }
}

/// Pre-executed development genesis state for chain 0 and chains 1..19.
struct GenesisTemplates {
  chain0: (MemoryDb, Vec<(Vec<u8>, CommandResult)>),
  chain_n: (MemoryDb, Vec<(Vec<u8>, CommandResult)>),
}

fn genesis_templates(version: &ChainwebVersion) -> Result<&'static GenesisTemplates, NetworkError> {
  static TEMPLATES: OnceLock<GenesisTemplates> = OnceLock::new();
  if let Some(t) = TEMPLATES.get() {
    return Ok(t);
  }
  let transactions = genesis::development().map_err(|e| NetworkError::GenesisRequest(e.to_string()))?;
  // Execute the shared prefix (all requests that apply to both chain 0 and chain 1) once.
  let base_db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
  let mut base = Chain::new(
    ChainId(0),
    PactState::new(Box::new(base_db)),
    version.clone(),
    None,
    Config::new(ChainId(0), version.name.clone(), Limits::default()),
  );
  let fields0 =
    genesis_fields(version, ChainId(0), PayloadHash([0; 32])).ok_or(NetworkError::UnknownChain(ChainId(0)))?;
  let mut shared_count = 0usize;
  for (i, (req, tx)) in transactions.iter().enumerate() {
    if req.first == ChainId(0) && req.last == ChainId(19) {
      let chain_data = ChainData {
        chain_id: "0".into(),
        block_height: 0,
        block_time: fields0.creation_time,
        prev_block_hash: fields0.parent.to_string().into(),
        ..ChainData::default()
      };
      base
        .execute_genesis(tx, chain_data)
        .map_err(|e| NetworkError::Genesis(ChainId(0), i, e))?;
      shared_count += 1;
    }
  }
  let shared_db = base
    .state_mut()
    .clone_memory()
    .ok_or_else(|| NetworkError::Database(ChainId(0), "cannot clone genesis template".to_owned()))?;
  let shared_pending = base.pending_entries().to_vec();

  // Finish chain 0 (`grants0.yaml`).
  let mut c0 = base;
  for (i, (req, tx)) in transactions.iter().enumerate() {
    if req.holds(ChainId(0)) && !(req.first == ChainId(0) && req.last == ChainId(19)) {
      let chain_data = ChainData {
        chain_id: "0".into(),
        block_height: 0,
        block_time: fields0.creation_time,
        prev_block_hash: fields0.parent.to_string().into(),
        ..ChainData::default()
      };
      c0.execute_genesis(tx, chain_data)
        .map_err(|e| NetworkError::Genesis(ChainId(0), shared_count + i, e))?;
    }
  }
  let chain0_db = c0
    .state_mut()
    .clone_memory()
    .ok_or_else(|| NetworkError::Database(ChainId(0), "cannot clone chain 0 genesis".to_owned()))?;
  let chain0_pending = c0.pending_entries().to_vec();

  // Finish chain N (`grantsN.yaml`) from the shared prefix.
  let c1_id = ChainId(1);
  let fields1 = genesis_fields(version, c1_id, PayloadHash([0; 32])).unwrap_or(fields0);
  let mut cn = Chain::new(
    c1_id,
    PactState::new(Box::new(shared_db)),
    version.clone(),
    None,
    Config::new(c1_id, version.name.clone(), Limits::default()),
  );
  cn.set_pending_genesis(shared_pending);
  for (i, (req, tx)) in transactions.iter().enumerate() {
    if req.holds(c1_id) && !(req.first == ChainId(0) && req.last == ChainId(19)) {
      let chain_data = ChainData {
        chain_id: "1".into(),
        block_height: 0,
        block_time: fields1.creation_time,
        prev_block_hash: fields1.parent.to_string().into(),
        ..ChainData::default()
      };
      cn.execute_genesis(tx, chain_data)
        .map_err(|e| NetworkError::Genesis(c1_id, shared_count + i, e))?;
    }
  }
  let other_db = cn
    .state_mut()
    .clone_memory()
    .ok_or_else(|| NetworkError::Database(c1_id, "cannot clone chain N genesis".to_owned()))?;
  let other_pending = cn.pending_entries().to_vec();

  let _ = TEMPLATES.set(GenesisTemplates {
    chain0: (chain0_db, chain0_pending),
    chain_n: (other_db, other_pending),
  });
  TEMPLATES
    .get()
    .ok_or_else(|| NetworkError::Database(ChainId(0), "genesis template cache missing".to_owned()))
}

fn template_key(config: &NetworkConfig) -> Option<[u8; 32]> {
  let (Backend::Memory, BlockTime::Interval(interval_micros)) = (&config.backend, config.block_time) else {
    return None;
  };
  // The whole version, forks and rules included: two networks that differ
  // only in a fork run differently from genesis.
  let desc = format!(
    "{:?}|{}|{}|{:?}|{:?}|{:?}|{:?}|{:?}",
    config.version,
    config.genesis,
    interval_micros,
    config.spv_proof_window,
    config.miner,
    config.settings,
    config.limits,
    config.packages,
  );
  Some(blake2b_256(desc.as_bytes()))
}

fn network_cache() -> &'static Mutex<BTreeMap<[u8; 32], NetworkSnapshot>> {
  static CACHE: OnceLock<Mutex<BTreeMap<[u8; 32], NetworkSnapshot>>> = OnceLock::new();
  CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

#[cfg(feature = "sqlite")]
fn try_resume_sqlite_chains(
  version: &ChainwebVersion,
  dir: &std::path::Path,
  spv_proof_window: Option<u64>,
  limits: &Limits,
) -> Result<Option<Vec<Chain>>, NetworkError> {
  let graph = &version.graph;
  let mut loaded = Vec::with_capacity(graph.order() as usize);
  for cid in graph.chains() {
    let journal_path = dir.join(format!("chain-{cid}.blocks.jsonl"));
    let blocks = crate::chain::load_block_journal(&journal_path);
    if blocks.is_empty() {
      return Ok(None);
    }
    loaded.push((cid, journal_path, blocks));
  }
  let mut chains = Vec::with_capacity(graph.order() as usize);
  for (cid, journal_path, blocks) in loaded {
    let mempool = Config::new(cid, version.name.clone(), limits.clone());
    let end_tx_id = blocks.last().map_or(pactbox_db::TxId(0), |b| b.end_tx_id);
    let mut db = open_sqlite_db(dir, cid)?;
    db.reset_to(end_tx_id)
      .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))?;
    let mut c = Chain::new(
      cid,
      PactState::new(Box::new(db)),
      version.clone(),
      spv_proof_window,
      mempool,
    );
    c.restore_blocks(blocks);
    c.set_journal(journal_path);
    chains.push(c);
  }
  Ok(Some(chains))
}

struct BuiltChains {
  chains: Vec<Chain>,
  minimal: BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>>,
  #[cfg(feature = "evm")]
  evm: BTreeMap<ChainId, SimEvmChain>,
  resumed: bool,
}

impl BuiltChains {
  fn push_non_pact(
    &mut self,
    version: &ChainwebVersion,
    cid: ChainId,
    kind: ProviderKind,
    spv_proof_window: Option<u64>,
    mempool: Config,
    #[cfg(feature = "evm")] evm_miner: EvmAddress,
  ) -> Result<(), NetworkError> {
    let db = MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history();
    let mut c = Chain::new(
      cid,
      PactState::new(Box::new(db)),
      version.clone(),
      spv_proof_window,
      mempool,
    );
    let pin = match kind {
      ProviderKind::Minimal => {
        let gen_payload = MinimalPayload::genesis(version.code, cid, 0);
        let pin = genesis_payload_hash(version, cid).unwrap_or_else(|| gen_payload.hash());
        self
          .minimal
          .entry(cid)
          .or_default()
          .insert(gen_payload.hash(), gen_payload);
        pin
      },
      ProviderKind::Evm { .. } => {
        #[cfg(feature = "evm")]
        {
          let sim = SimEvmChain::new(version.clone(), cid, evm_miner).map_err(|e| NetworkError::Provider(cid, e))?;
          let pin = sim.head().payload_hash;
          self.evm.insert(cid, sim);
          pin
        }
        #[cfg(not(feature = "evm"))]
        {
          genesis_payload_hash(version, cid).unwrap_or(PayloadHash([0; 32]))
        }
      },
      ProviderKind::Pact => unreachable!("only called for non-Pact providers"),
    };
    let fields = genesis_fields(version, cid, pin).ok_or(NetworkError::UnknownChain(cid))?;
    c.seal_provider(fields);
    self.chains.push(c);
    Ok(())
  }
}

fn seed_packages(cid: ChainId, chain: &mut Chain, packages: &[LocalPackage]) -> Result<(), NetworkError> {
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
  Ok(())
}

fn build_chains(
  version: &ChainwebVersion,
  backend: &Backend,
  genesis: bool,
  spv_proof_window: Option<u64>,
  limits: &Limits,
  packages: &[LocalPackage],
  #[cfg(feature = "evm")] evm_miner: EvmAddress,
) -> Result<BuiltChains, NetworkError> {
  let graph = version.graph.clone();
  #[cfg(feature = "sqlite")]
  if !version.is_revolution()
    && let Backend::Sqlite(dir) = backend
    && let Some(chains) = try_resume_sqlite_chains(version, dir, spv_proof_window, limits)?
  {
    return Ok(BuiltChains {
      chains,
      minimal: BTreeMap::new(),
      #[cfg(feature = "evm")]
      evm: BTreeMap::new(),
      resumed: true,
    });
  }
  let has_pact = graph
    .chains()
    .any(|cid| version.provider(cid) == Some(ProviderKind::Pact));
  let use_mem_templates = has_pact && genesis && matches!(backend, Backend::Memory);
  let mem_templates = use_mem_templates.then(|| genesis_templates(version)).transpose()?;
  let transactions = if has_pact && genesis && !use_mem_templates {
    genesis::development().map_err(|e| NetworkError::GenesisRequest(e.to_string()))?
  } else {
    &[]
  };
  let mut built = BuiltChains {
    chains: Vec::with_capacity(graph.order() as usize),
    minimal: BTreeMap::new(),
    #[cfg(feature = "evm")]
    evm: BTreeMap::new(),
    resumed: false,
  };

  for cid in graph.chains() {
    let mempool = Config::new(cid, version.name.clone(), limits.clone());
    if let Some(kind @ (ProviderKind::Minimal | ProviderKind::Evm { .. })) = version.provider(cid) {
      built.push_non_pact(
        version,
        cid,
        kind,
        spv_proof_window,
        mempool,
        #[cfg(feature = "evm")]
        evm_miner,
      )?;
      continue;
    }
    let fields = genesis_fields(version, cid, PayloadHash([0; 32])).ok_or(NetworkError::UnknownChain(cid))?;
    #[cfg(feature = "sqlite")]
    let mut sqlite_journal: Option<std::path::PathBuf> = None;
    let mut chain = if let Some(templates) = mem_templates {
      let (db, pending) = if cid == ChainId(0) {
        &templates.chain0
      } else {
        &templates.chain_n
      };
      let mut c = Chain::new(
        cid,
        PactState::new(Box::new(db.clone())),
        version.clone(),
        spv_proof_window,
        mempool,
      );
      c.set_pending_genesis(pending.clone());
      c
    } else {
      let db: Box<dyn PactDb> = match backend {
        Backend::Memory => Box::new(MemoryDb::new(WriteSemantics::Merge, Locations::Line).with_history()),
        #[cfg(feature = "sqlite")]
        Backend::Sqlite(dir) => {
          let journal_path = dir.join(format!("chain-{cid}.blocks.jsonl"));
          let _ = std::fs::remove_file(&journal_path);
          sqlite_journal = Some(journal_path);
          Box::new(open_sqlite_db(dir, cid)?)
        },
      };
      let mut c = Chain::new(cid, PactState::new(db), version.clone(), spv_proof_window, mempool);
      for (i, tx) in genesis::on_chain(transactions, cid).enumerate() {
        let chain_data = ChainData {
          chain_id: cid.to_string().into(),
          block_height: 0,
          block_time: fields.creation_time,
          prev_block_hash: fields.parent.to_string().into(),
          ..ChainData::default()
        };
        c.execute_genesis(tx, chain_data)
          .map_err(|e| NetworkError::Genesis(cid, i, e))?;
      }
      c
    };
    seed_packages(cid, &mut chain, packages)?;
    #[cfg(feature = "sqlite")]
    if let Some(journal_path) = sqlite_journal {
      chain.set_journal(journal_path);
    }
    chain.seal_genesis(fields);
    built.chains.push(chain);
  }
  Ok(built)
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
  spv_proof_window: Option<u64>,
  chains: Vec<Chain>,
  minimal: BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>>,
  #[cfg(feature = "evm")]
  evm: BTreeMap<ChainId, SimEvmChain>,
  nonces: u64,
  /// Offset added to the wall clock for time-traveling tests (`advance_time` / `set_time`).
  clock_offset_micros: i64,
  /// Non-consuming snapshot tree with replayable branches.
  snapshots: SnapshotStore,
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
    if !config.genesis && !config.packages.is_empty() {
      return Err(NetworkError::PackagesWithoutGenesis);
    }

    // Fast path: clone a cached post-genesis (+ post-prelude) in-memory snapshot.
    let cache_key = template_key(&config);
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
      #[cfg(feature = "evm")]
      evm_miner,
    } = config;
    if let Some(key) = cache_key
      && let Some(snap) = network_cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .cloned()
    {
      let mut network = snap.to_network();
      network.set_mining(mining);
      return Ok(network);
    }

    let built = build_chains(
      &version,
      &backend,
      genesis,
      spv_proof_window,
      &limits,
      &packages,
      #[cfg(feature = "evm")]
      evm_miner,
    )?;
    let resumed = built.resumed;
    let mut network = Self {
      version,
      settings,
      schedule: None,
      simulated: Duration::ZERO,
      block_time,
      miner,
      limits,
      spv_proof_window,
      chains: built.chains,
      minimal: built.minimal,
      #[cfg(feature = "evm")]
      evm: built.evm,
      nonces: 0,
      clock_offset_micros: 0,
      snapshots: SnapshotStore::default(),
    };
    let reward = network.reward();
    for chain in &mut network.chains {
      if network.version.provider(chain.id()) == Some(ProviderKind::Pact) {
        chain
          .open_block(&network.settings, &network.miner, &reward)
          .map_err(|e| NetworkError::Coinbase(chain.id(), e))?;
      }
    }
    if !resumed {
      if network.block_time == BlockTime::WallClock {
        network.mine()?;
      }
      if !packages.is_empty() {
        network.install(&packages)?;
      }
    }
    if let Some(key) = cache_key
      && let Some(snap) = network.snapshot()
    {
      network_cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key, snap);
    }
    network.set_mining(mining);
    Ok(network)
  }

  /// Captures an independent snapshot of all chains when backed by memory.
  #[must_use]
  pub fn snapshot(&self) -> Option<NetworkSnapshot> {
    let chains = self.chains.iter().map(Chain::snapshot).collect::<Option<Vec<_>>>()?;
    Some(NetworkSnapshot {
      version: self.version.clone(),
      settings: self.settings.clone(),
      block_time: self.block_time,
      mining: self.mining(),
      miner: self.miner.clone(),
      limits: self.limits.clone(),
      spv_proof_window: self.spv_proof_window,
      chains,
      minimal: self.minimal.clone(),
      #[cfg(feature = "evm")]
      evm: self.evm.clone(),
      simulated: self.simulated,
      nonces: self.nonces,
      clock_offset_micros: self.clock_offset_micros,
    })
  }

  /// Forks this in-memory network into an independent copy sharing no mutable
  /// state with the original.
  ///
  /// # Errors
  ///
  /// [`NetworkError::SnapshotsRequireMemory`] when backed by SQLite.
  pub fn fork(&self) -> Result<Self, NetworkError> {
    self
      .snapshot()
      .map(|s| s.to_network())
      .ok_or(NetworkError::SnapshotsRequireMemory)
  }

  /// Restores every chain in place from `snapshot`; returns `false` if the
  /// snapshot has a different number of chains.
  pub fn restore(&mut self, snapshot: &NetworkSnapshot) -> bool {
    if snapshot.chains.len() != self.chains.len() {
      return false;
    }
    for (chain, snap) in self.chains.iter_mut().zip(&snapshot.chains) {
      chain.restore(snap);
    }
    self.minimal.clone_from(&snapshot.minimal);
    #[cfg(feature = "evm")]
    self.evm.clone_from(&snapshot.evm);
    self.simulated = snapshot.simulated;
    self.nonces = snapshot.nonces;
    self.clock_offset_micros = snapshot.clock_offset_micros;
    self.snapshots.clear();
    self.set_mining(self.mining());
    true
  }

  /// Records a non-consuming restore point on an in-memory network. Any
  /// pending unsealed commands are sealed first so the snapshot stands at a
  /// clean block boundary.
  ///
  /// # Errors
  ///
  /// [`NetworkError::SnapshotsRequireMemory`] on SQLite, or mining fails.
  pub fn take_snapshot(&mut self) -> Result<SnapshotId, NetworkError> {
    if !self.chains.iter_mut().all(Chain::is_memory) {
      return Err(NetworkError::SnapshotsRequireMemory);
    }
    if self.chains.iter().any(Chain::has_pending) {
      self.mine()?;
    }
    let height = self.chains.first().map_or(0, Chain::height);
    let open_tx_ids = self.chains.iter_mut().map(Chain::open_tx_id).collect();
    let coinbases = self.chains.iter().map(Chain::coinbase_bytes).collect();
    let mempools = self.chains.iter().map(Chain::mempool_clone).collect();
    let node = SnapshotNode {
      height,
      open_tx_ids,
      coinbases,
      mempools,
      minimal: self.minimal.clone(),
      #[cfg(feature = "evm")]
      evm: self.evm.clone(),
      clock_offset_micros: self.clock_offset_micros,
      simulated: self.simulated,
      nonces: self.nonces,
      parent: None,
      delta: None,
    };
    Ok(self.snapshots.record(node))
  }

  /// Reverts every chain to `id` in O(rewound writes), keeping intermediate
  /// snapshots as replayable branches so a later revert can fast-forward back
  /// into them (`loadFixture`). The snapshot `id` itself is not consumed.
  ///
  /// # Errors
  ///
  /// Unknown snapshot id, non-memory backend, or a database rewind error.
  pub fn revert_snapshot(&mut self, id: SnapshotId) -> Result<(), NetworkError> {
    let plan = self
      .snapshots
      .plan_revert(id)
      .ok_or(NetworkError::UnknownSnapshot(id))?;
    // First rewind from the live tip down to the highest active snapshot above
    // `lca` (or directly to `lca` if none), discarding un-snapshotted work.
    let top_target = plan.to_detach.last().copied().unwrap_or(plan.lca);
    let _ = self.rewind_to_node(top_target)?;

    // Detach every intermediate active snapshot above `lca` from top to bottom,
    // saving the minimal forward delta between adjacent snapshots for replay.
    for i in (0..plan.to_detach.len()).rev() {
      let curr = plan.to_detach[i];
      let prev = if i == 0 { plan.lca } else { plan.to_detach[i - 1] };
      let delta = self.rewind_to_node(prev)?;
      self.snapshots.attach_branch(curr, prev, delta);
    }
    self.snapshots.truncate_active_to(plan.lca);

    // Fast-forward along the kept branch to `id` (if `id` was detached).
    for step_id in plan.to_replay {
      let delta = self
        .snapshots
        .take_replay(step_id)
        .ok_or(NetworkError::UnknownSnapshot(step_id))?;
      self.replay_network_delta(&delta)?;
    }

    self.set_mining(self.mining());
    Ok(())
  }

  /// Forgets `id` (and any detached branches rooted at it). Returns `false` if
  /// `id` was not known.
  pub fn release_snapshot(&mut self, id: SnapshotId) -> bool {
    self.snapshots.release(id)
  }

  fn rewind_to_node(&mut self, id: SnapshotId) -> Result<NetworkDelta, NetworkError> {
    let node = self
      .snapshots
      .get(id)
      .cloned()
      .ok_or(NetworkError::UnknownSnapshot(id))?;
    let mut chain_deltas = Vec::with_capacity(self.chains.len());
    for (i, chain) in self.chains.iter_mut().enumerate() {
      let Some(delta) = chain
        .rewind_to(
          node.height,
          node.open_tx_ids[i],
          node.coinbases[i].clone(),
          node.mempools[i].clone(),
        )
        .map_err(|e| NetworkError::Database(chain.id(), format!("{e:?}")))?
      else {
        return Err(NetworkError::SnapshotsRequireMemory);
      };
      chain_deltas.push(delta);
    }
    let end_minimal = std::mem::replace(&mut self.minimal, node.minimal);
    #[cfg(feature = "evm")]
    let end_evm = std::mem::replace(&mut self.evm, node.evm);
    let end_clock_offset_micros = std::mem::replace(&mut self.clock_offset_micros, node.clock_offset_micros);
    let end_simulated = std::mem::replace(&mut self.simulated, node.simulated);
    let end_nonces = std::mem::replace(&mut self.nonces, node.nonces);
    Ok(NetworkDelta {
      chains: chain_deltas,
      end_minimal,
      #[cfg(feature = "evm")]
      end_evm,
      end_clock_offset_micros,
      end_simulated,
      end_nonces,
    })
  }

  fn replay_network_delta(&mut self, delta: &NetworkDelta) -> Result<(), NetworkError> {
    for (chain, cdelta) in self.chains.iter_mut().zip(&delta.chains) {
      let ok = chain
        .replay_delta(cdelta)
        .map_err(|e| NetworkError::Database(chain.id(), format!("{e:?}")))?;
      if !ok {
        return Err(NetworkError::SnapshotsRequireMemory);
      }
    }
    self.minimal.clone_from(&delta.end_minimal);
    #[cfg(feature = "evm")]
    self.evm.clone_from(&delta.end_evm);
    self.clock_offset_micros = delta.end_clock_offset_micros;
    self.simulated = delta.end_simulated;
    self.nonces = delta.end_nonces;
    Ok(())
  }

  fn max_head_time(&self) -> i64 {
    self
      .chains
      .iter()
      .map(|c| c.head().header.creation_time())
      .max()
      .unwrap_or(0)
  }

  /// Advances the network clock by `seconds` and seals a round so the next
  /// block and `/local` reads observe the new time. Returns the new time in
  /// microseconds since the POSIX epoch.
  ///
  /// # Errors
  ///
  /// Mining the round fails.
  pub fn advance_time(&mut self, seconds: u64) -> Result<i64, NetworkError> {
    let delta = i64::try_from(seconds).unwrap_or(i64::MAX).saturating_mul(1_000_000);
    let target = match self.block_time {
      BlockTime::WallClock => {
        self.clock_offset_micros = self.clock_offset_micros.saturating_add(delta);
        self.now().max(self.max_head_time().saturating_add(delta.max(1)))
      },
      BlockTime::Interval(_) => self.max_head_time().saturating_add(delta.max(1)),
    };
    self.mine_at(Some(target))?;
    Ok(self.max_head_time())
  }

  /// Sets the network clock to `time_micros` (microseconds since the POSIX
  /// epoch) and seals a round. Refuses a time earlier than any chain's latest
  /// block (block times never go backwards).
  ///
  /// # Errors
  ///
  /// [`NetworkError::TimeBeforeHead`] or mining fails.
  pub fn set_time(&mut self, time_micros: i64) -> Result<i64, NetworkError> {
    let head = self.max_head_time();
    if time_micros < head {
      return Err(NetworkError::TimeBeforeHead {
        requested: time_micros,
        head,
      });
    }
    if self.block_time == BlockTime::WallClock {
      self.clock_offset_micros = time_micros.saturating_sub(wall_clock());
    }
    let sealed_time = time_micros.max(head.saturating_add(1));
    self.mine_at(Some(sealed_time))?;
    Ok(self.max_head_time())
  }

  /// Replaces the network's execution settings (e.g., switching between
  /// permissive REPL defaults and full Chainweb fee/namespace semantics).
  pub fn set_settings(&mut self, settings: ExecSettings) {
    self.settings = settings;
  }

  #[must_use]
  pub fn block_gas_limit(&self) -> u64 {
    self.limits.block_gas_limit
  }

  #[must_use]
  pub fn spv_proof_window(&self) -> Option<u64> {
    self.spv_proof_window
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
  fn reward(&self) -> pactbox_num::Decimal {
    let height = self.chains.first().map_or(1, |c| c.height() + 1);
    block_reward(height, u32::try_from(self.chains.len()).unwrap_or(u32::MAX))
  }

  /// The node's clock, in microseconds since the POSIX epoch: the system
  /// clock (plus any test offset), or with blocks at fixed intervals the next
  /// block's time.
  #[must_use]
  pub fn now(&self) -> i64 {
    match self.block_time {
      BlockTime::WallClock => wall_clock().saturating_add(self.clock_offset_micros),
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
    let schemes = pactbox_chainweb_pact::sig_schemes(&self.version, cid);
    let txs = commands
      .iter()
      .map(|c| Transaction::of_command(c, schemes))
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
  /// built is not part of it (`pactbox_chainweb_pact`'s [`LocalCommand`]).
  ///
  /// # Errors
  ///
  /// An unknown chain, or a command that cannot be validated.
  pub fn local(&mut self, cid: ChainId, command: &Command, options: LocalOptions) -> Result<LocalResult, NetworkError> {
    self.chain_or_err(cid)?;
    let schemes = pactbox_chainweb_pact::sig_schemes(&self.version, cid);
    let local = match LocalCommand::check(command, options, schemes) {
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
    self.mine_at(None)
  }

  /// A stored Minimal payload for `cid`, if `cid` is a Minimal chain and holds `hash`.
  #[must_use]
  pub fn minimal_payload(&self, cid: ChainId, hash: &PayloadHash) -> Option<&MinimalPayload> {
    self.minimal.get(&cid)?.get(hash)
  }

  #[cfg(feature = "rest")]
  pub(crate) fn minimal_payloads(&self) -> &BTreeMap<ChainId, BTreeMap<PayloadHash, MinimalPayload>> {
    &self.minimal
  }

  /// Simulated EVM chain state for `cid`, if `cid` is an EVM chain.
  #[cfg(feature = "evm")]
  #[must_use]
  pub fn evm_chain(&self, cid: ChainId) -> Option<&SimEvmChain> {
    self.evm.get(&cid)
  }

  /// Mutable simulated EVM chain state for `cid`, if `cid` is an EVM chain.
  #[cfg(feature = "evm")]
  #[must_use]
  pub fn evm_chain_mut(&mut self, cid: ChainId) -> Option<&mut SimEvmChain> {
    self.evm.get_mut(&cid)
  }

  #[cfg(all(feature = "evm", feature = "rest"))]
  pub(crate) fn evm_chains(&self) -> &BTreeMap<ChainId, SimEvmChain> {
    &self.evm
  }

  /// Dispatches an Ethereum JSON-RPC 2.0 request against EVM chain `cid`.
  /// Under `Mining::OnDemand`, newly queued transactions trigger block
  /// production automatically so dApps see immediate receipts.
  ///
  /// # Errors
  ///
  /// Unknown or non-EVM chain, or on-demand mining failing.
  #[cfg(feature = "evm")]
  pub fn evm_rpc(&mut self, cid: ChainId, request_json: &str) -> Result<String, NetworkError> {
    let (response, pending) = {
      let sim = self
        .evm
        .get_mut(&cid)
        .ok_or_else(|| NetworkError::Provider(cid, "not an EVM chain".to_owned()))?;
      let resp = sim.rpc(request_json);
      (resp, sim.pending_count())
    };
    if pending > 0 && self.schedule.is_some() {
      self.inserted(cid);
      self.produce()?;
    }
    Ok(response)
  }

  /// Generates Chainweb's `FakeEventProof` JSON for an EVM `CrosschainInitialized`
  /// log on `source` targeting `target`.
  ///
  /// # Errors
  ///
  /// Non-EVM chain, missing block/tx/log, or invalid event signature.
  #[cfg(feature = "evm")]
  pub fn evm_event_proof(&self, source: ChainId, target: ChainId, event: XEventId) -> Result<String, SpvEventError> {
    let sim = self
      .evm
      .get(&source)
      .ok_or_else(|| SpvEventError::Engine(format!("chain {source} is not an EVM chain")))?;
    sim.event_proof(target, event)
  }

  fn mine_at(&mut self, explicit_time: Option<i64>) -> Result<(), NetworkError> {
    let heads: Vec<BlockHeader> = self.chains.iter().map(|c| c.head().header.clone()).collect();
    let now = explicit_time.or_else(|| match self.block_time {
      BlockTime::WallClock => Some(wall_clock().saturating_add(self.clock_offset_micros)),
      BlockTime::Interval(_) => None,
    });
    let miner_data = self.miner.to_json().into_bytes();
    let order = self.version.graph.order();
    let mut sealed = Vec::with_capacity(self.chains.len());
    for chain in &self.chains {
      let cid = chain.id();
      let adjacents: Vec<&BlockHeader> = self
        .version
        .graph
        .adjacent(cid)
        .iter()
        .map(|a| &heads[a.index()])
        .collect();
      let parent = &chain.head().header;
      let next_height = parent.height() + 1;
      let time = match (self.block_time, now) {
        (_, Some(t)) => t.max(parent.creation_time().saturating_add(1)),
        (BlockTime::Interval(i), None) => parent.creation_time().saturating_add(i),
        (BlockTime::WallClock, None) => parent.creation_time().saturating_add(1),
      };
      let (hash, block) = match self.version.provider(cid) {
        Some(ProviderKind::Minimal) => {
          let payload = MinimalPayload {
            version: self.version.code,
            chain: cid,
            height: next_height,
            reward: miner_reward(next_height, order).0,
            redeem_chain: ChainId(0),
            redeem_account: Vec::new(),
          };
          let hash = payload.hash();
          self.minimal.entry(cid).or_default().insert(hash, payload);
          (hash, None)
        },
        Some(ProviderKind::Evm { .. }) => {
          #[cfg(feature = "evm")]
          let hash = {
            let sim = self
              .evm
              .get_mut(&cid)
              .ok_or_else(|| NetworkError::Provider(cid, "missing EVM state".to_owned()))?;
            sim
              .seal_block(
                parent.hash(),
                parent.creation_time(),
                miner_reward(next_height, order).0,
              )
              .map_err(|e| NetworkError::Provider(cid, e))?
              .payload_hash
          };
          #[cfg(not(feature = "evm"))]
          let hash = PayloadHash([0; 32]);
          (hash, None)
        },
        Some(ProviderKind::Pact) | None => {
          let block = chain.build(miner_data.clone());
          (block.payload.hash, Some(block))
        },
      };
      let fields = child_fields(
        &self.version,
        parent,
        &adjacents,
        hash,
        time,
        0,
        self.version.fork_number,
      )
      .map_err(|e| NetworkError::Header(cid, e))?;
      sealed.push((fields, block));
    }
    for (chain, (fields, block)) in self.chains.iter_mut().zip(sealed) {
      match block {
        Some(b) => chain.seal(fields, b),
        None => chain.seal_provider(fields),
      }
    }
    let reward = self.reward();
    for chain in &mut self.chains {
      if self.version.provider(chain.id()) == Some(ProviderKind::Pact) {
        // A coinbase that worked for the first block works for every one;
        // were it to fail, the block would pay none.
        let _ = chain.open_block(&self.settings, &self.miner, &reward);
      }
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
    let needed = height + u64::from(distance);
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
fn open_sqlite_db(dir: &std::path::Path, cid: ChainId) -> Result<SqliteDb, NetworkError> {
  std::fs::create_dir_all(dir).map_err(|e| NetworkError::Database(cid, format!("{e}")))?;
  SqliteDb::open(dir.join(format!("chain-{cid}.sqlite")), Pragmas::Wal, Locations::Line)
    .map_err(|e| NetworkError::Database(cid, format!("{e:?}")))
}

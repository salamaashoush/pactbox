//! Multi-chain sessions: the session runs on a network of chains, each
//! with its own database, blocks, height and time, as Chainweb's chains
//! are.
//!
//! The evaluator stays one machine whose database is whichever chain is
//! current; switching chains parks what the machine holds for that chain
//! (modules loaded, capabilities granted, events, the defpact in context,
//! the open transaction) and brings back the other chain's. Settings the
//! REPL keeps for the session (message data, signers, gas, flags) and its
//! own top-level definitions follow every chain.
//!
//! A transaction from `begin-tx` to `commit-tx` is a command on its chain:
//! it gets a request key, which is its transaction hash, and its result is
//! an output of the chain's next block. Blocks, headers and SPV proofs are
//! the network's (`kda-pact-network`), so a continuation redeems a proof in
//! Chainweb's format and fails as Chainweb fails it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use kda_pact_api::{Command, CommandResult, FailureReport, SigCapability};
use kda_pact_crypto::{PactHash, encode_base64url};
use kda_pact_db::{
  DbError, DefPactExec, DefPactState, ExecutionMode, Namespace, PactDb, RowData, StoredModule, TxId, TxLog, WriteType,
};
use kda_pact_network::{
  ChainGraph, ChainId, ChainwebVersion, ExecSettings, ForkHeight, Mining, MiningPolicy, Network, NetworkConfig,
  NetworkError, OutputProof, Tx, prelude,
};
use kda_pact_value::{
  DefPactId, Hash, KeySet, KeySetName, ModuleHash, ModuleName, NamespaceName, PactValue, TableName, Text,
};
use kda_pact_vm::state::{CapState, Loaded, PactEvent};
use kda_pact_vm::{CompileValue, Machine, SpvSupport, TxResult};

/// How a session mines while auto-mining is on: a block on every chain
/// once the transactions open are committed.
const AUTO_MINE: Mining = Mining::OnDemand(MiningPolicy::immediate());

/// The network a multi-chain session runs on.
#[derive(Clone, Debug)]
pub struct ChainsConfig {
  pub graph: ChainGraph,
  /// The `networkId` the session's commands name.
  pub network_id: String,
  /// Start every chain with Kadena's development genesis: the `coin`
  /// contract, the `ns` module and its namespaces, and the funded accounts
  /// `sender00` to `sender09`; then the prelude of mainnet's `kip` and
  /// `util` modules.
  pub genesis: bool,
  /// Run `Chainweb33`, post-quantum signatures, from genesis, which no
  /// network has yet.
  pub post_quantum: bool,
}

impl ChainsConfig {
  #[must_use]
  pub fn new(graph: ChainGraph) -> Self {
    Self {
      graph,
      network_id: "development".to_owned(),
      genesis: false,
      post_quantum: false,
    }
  }

  fn network(&self) -> Result<Network, NetworkError> {
    let version = ChainwebVersion {
      name: self.network_id.clone(),
      ..ChainwebVersion::development_with(self.graph.clone())
    };
    Network::new(NetworkConfig {
      version: if self.post_quantum {
        version.with_chainweb33(ForkHeight::Genesis)
      } else {
        version
      },
      settings: ExecSettings::permissive(),
      genesis: self.genesis,
      mining: AUTO_MINE,
      packages: if self.genesis { prelude() } else { Vec::new() },
      ..NetworkConfig::development()
    })
  }
}

/// A transaction open on a chain: the command it is, and what it reports.
struct OpenTx {
  command: Command,
  /// The machine's gas when it began, in milligas.
  gas_before: u64,
  /// The value of the last top-level form it ran, its result.
  last: Option<PactValue>,
}

/// What the machine holds for a chain while another chain is current.
#[derive(Default)]
struct Parked {
  loaded: Loaded,
  caps: CapState,
  events: Vec<PactEvent>,
  defpact: Option<DefPactExec>,
  tx: Option<(TxId, Option<Text>)>,
}

/// A defpact step that yielded to another chain: where it ran, and the
/// command that ran it, whose output a proof proves.
#[derive(Clone, Copy)]
struct Crossing {
  source: ChainId,
  req_key: PactHash,
  target: ChainId,
}

pub(crate) struct Chains {
  network: Rc<RefCell<Network>>,
  current: Rc<Cell<ChainId>>,
  /// `None` until `env-chain-data` names a chain: until then each
  /// top-level form runs on every chain.
  selected: Option<ChainId>,
  parked: Vec<Parked>,
  open: Vec<Option<OpenTx>>,
  /// The transaction hash outside transactions, which `env-hash` sets.
  hash: Hash,
  crossings: BTreeMap<DefPactId, Crossing>,
  /// The defpact that yielded across chains last.
  last_crossing: Option<DefPactId>,
  /// The load depth of the form running on every chain.
  broadcast: Option<usize>,
}

impl Chains {
  /// A new network for `config`, and the database the session's machine
  /// runs on.
  pub(crate) fn start(config: &ChainsConfig, hash: Hash) -> Result<(Self, Box<dyn PactDb>), NetworkError> {
    let network = config.network()?;
    let order = network.chains().len();
    let network = Rc::new(RefCell::new(network));
    let current = Rc::new(Cell::new(ChainId(0)));
    let db = CurrentChainDb {
      network: Rc::clone(&network),
      current: Rc::clone(&current),
    };
    let chains = Self {
      network,
      current,
      selected: None,
      parked: (0..order).map(|_| Parked::default()).collect(),
      open: (0..order).map(|_| None).collect(),
      hash,
      crossings: BTreeMap::new(),
      last_crossing: None,
      broadcast: None,
    };
    Ok((chains, Box::new(db)))
  }

  pub(crate) fn ids(&self) -> Vec<ChainId> {
    self.network.borrow().version().graph.chains().collect()
  }

  /// Runs `f` against every chain's database in the network.
  pub(crate) fn for_each_db(&self, mut f: impl FnMut(&mut dyn PactDb)) {
    let mut network = self.network.borrow_mut();
    let ids: Vec<ChainId> = network.version().graph.chains().collect();
    for cid in ids {
      if let Some(chain) = network.chain_mut(cid) {
        f(chain.machine_mut().db_mut());
      }
    }
  }

  pub(crate) fn current(&self) -> ChainId {
    self.current.get()
  }

  pub(crate) fn selected(&self) -> Option<ChainId> {
    self.selected
  }

  pub(crate) fn chain_id(&self, text: &str) -> Option<ChainId> {
    let id = text.parse::<ChainId>().ok()?;
    self.network.borrow().version().graph.contains(id).then_some(id)
  }

  pub(crate) fn height(&self) -> u64 {
    self
      .network
      .borrow()
      .chain(self.current())
      .map_or(0, kda_pact_network::Chain::height)
  }

  /// Whether a transaction is open on the current chain.
  pub(crate) fn open_here(&self) -> bool {
    self.open[self.current().index()].is_some()
  }

  pub(crate) fn any_open(&self) -> bool {
    self.open.iter().any(Option::is_some)
  }

  pub(crate) fn set_auto_mine(&mut self, on: bool) {
    self
      .network
      .borrow_mut()
      .set_mining(if on { AUTO_MINE } else { Mining::Manual });
  }

  /// Switches the multi-chain session between real Chainweb execution
  /// settings (table gas model, Chainweb flags, managed `ns.validate`
  /// namespace policy) and permissive REPL defaults.
  pub(crate) fn set_chainweb_mode(&mut self, m: &mut Machine, on: bool) {
    let settings = if on {
      ExecSettings {
        // Keep `Fees::None` on the underlying REPL network so `spv-proof`
        // mining braiding blocks mid-transaction never opens a coinbase tx
        // inside the session's open `begin-tx`.
        fees: kda_pact_network::Fees::None,
        ..ExecSettings::chainweb()
      }
    } else {
      ExecSettings::permissive()
    };
    let mut env = m.tx_env().clone();
    let current = self.current.get();
    env.flags = self
      .network
      .borrow()
      .chain(current)
      .map_or(settings.flags, |c| c.payload_flags(settings.flags));
    env.namespace_policy = settings.namespace_policy.clone();
    env.gas_model = settings.gas_model;
    env.gas_limit = on.then_some(self.network.borrow().block_gas_limit().saturating_mul(1000));
    m.set_tx_env(env);
    self.network.borrow_mut().set_settings(settings);
  }

  /// Starts running a form on every chain, at load depth `depth`, unless a
  /// chain is selected or such a form is already running.
  pub(crate) fn begin_broadcast(&mut self, depth: usize) -> Option<Vec<ChainId>> {
    if self.selected.is_some() || self.broadcast.is_some() {
      return None;
    }
    self.broadcast = Some(depth);
    Some(self.ids())
  }

  pub(crate) fn end_broadcast(&mut self) {
    self.broadcast = None;
  }

  /// Whether a form loaded by one running on every chain is running.
  pub(crate) fn broadcast_below(&self, depth: usize) -> bool {
    self.broadcast.is_some_and(|d| depth > d)
  }

  /// Makes `to` the chain the machine runs on.
  pub(crate) fn switch(&mut self, m: &mut Machine, tx: &mut Option<(TxId, Option<Text>)>, to: ChainId) {
    let from = self.current();
    if from == to {
      return;
    }
    if self.open[from.index()].is_none() {
      self.hash = m.tx_env().hash.clone();
    }
    let state = m.state_mut();
    let out = &mut self.parked[from.index()];
    std::mem::swap(&mut state.loaded, &mut out.loaded);
    std::mem::swap(&mut state.caps, &mut out.caps);
    std::mem::swap(&mut state.events, &mut out.events);
    std::mem::swap(&mut state.defpact, &mut out.defpact);
    std::mem::swap(tx, &mut out.tx);
    let (repl, _) = kda_pact_ir::lower::repl_module();
    let defs: Vec<_> = out
      .loaded
      .defs
      .iter()
      .filter(|(fqn, _)| fqn.module == repl)
      .map(|(f, d)| (f.clone(), d.clone()))
      .collect();
    let names: Vec<_> = out
      .loaded
      .top_level
      .iter()
      .filter(|(_, (fqn, _))| fqn.module == repl)
      .map(|(n, b)| (n.clone(), b.clone()))
      .collect();
    let incoming = &mut self.parked[to.index()];
    std::mem::swap(&mut state.loaded, &mut incoming.loaded);
    std::mem::swap(&mut state.caps, &mut incoming.caps);
    std::mem::swap(&mut state.events, &mut incoming.events);
    std::mem::swap(&mut state.defpact, &mut incoming.defpact);
    std::mem::swap(tx, &mut incoming.tx);
    for (fqn, def) in defs {
      state.loaded.defs.insert(fqn, def);
    }
    state.loaded.top_level.extend(names);
    self.current.set(to);
    self.refresh(m);
  }

  /// Selects the chain later forms run on.
  ///
  /// # Errors
  ///
  /// A transaction is open, on this chain or, with none selected, on any.
  pub(crate) fn select(
    &mut self,
    m: &mut Machine,
    tx: &mut Option<(TxId, Option<Text>)>,
    to: ChainId,
  ) -> Result<(), &'static str> {
    if self.selected == Some(to) {
      return Ok(());
    }
    if self.any_open() {
      return Err("cannot switch chains while a transaction is open");
    }
    self.selected = Some(to);
    self.switch(m, tx, to);
    Ok(())
  }

  /// Sets the machine's chain data, transaction hash and SPV support to
  /// the current chain's: the block it is building and its history.
  pub(crate) fn refresh(&self, m: &mut Machine) {
    let network = self.network.borrow();
    let Some(chain) = network.chain(self.current()) else {
      return;
    };
    let mut env = m.tx_env().clone();
    let sender = env.chain.sender.clone();
    let price = env.chain.gas_price.clone();
    env.chain = chain.chain_data(&sender, env.chain.gas_limit, price);
    env.hash = match &self.open[self.current().index()] {
      Some(open) => Hash(Arc::from(open.command.hash.as_bytes().as_slice())),
      None => self.hash.clone(),
    };
    m.set_tx_env(env);
    m.set_spv(chain.spv());
  }

  /// `begin-tx` on the current chain: the command the transaction is,
  /// built from the session's message data, signers and chain data, whose
  /// hash becomes the transaction's.
  pub(crate) fn begin(&mut self, m: &mut Machine) {
    let cid = self.current();
    if !self.any_open() {
      self.hash = m.tx_env().hash.clone();
    }
    let env = m.tx_env();
    let mut tx = Tx::exec("")
      .data(env.data.clone())
      .sender(env.chain.sender.to_string())
      .gas_limit(env.chain.gas_limit)
      .gas_price(env.chain.gas_price.clone());
    for (key, caps) in &env.signers {
      let caps = caps
        .iter()
        .map(|c| SigCapability {
          name: c.name.clone(),
          args: c.args.clone(),
        })
        .collect();
      tx = tx.signer(key.to_string(), caps);
    }
    let Ok(command) = self.network.borrow_mut().command(cid, &tx) else {
      return;
    };
    self.open[cid.index()] = Some(OpenTx {
      command,
      gas_before: m.gas_used(),
      last: None,
    });
    self.refresh(m);
  }

  /// Records the value of a top-level form, the result of the transaction
  /// open on the current chain if it is the last.
  pub(crate) fn ran(&mut self, value: &CompileValue) {
    let i = self.current().index();
    if let Some(open) = &mut self.open[i] {
      open.last = Some(value.to_pact_value());
    }
  }

  /// `commit-tx` on the current chain, after its writes are committed:
  /// the transaction's result becomes an output of the block being built.
  /// Call it before the machine's transaction state is emptied.
  pub(crate) fn commit(&mut self, m: &mut Machine, logs: Vec<TxLog>, tx_id: Option<TxId>, rendered: &str) {
    let cid = self.current();
    let Some(open) = self.open[cid.index()].take() else {
      return;
    };
    let continuation = m.state().defpact.clone();
    let last = open.last.unwrap_or_else(|| PactValue::String(rendered.into()));
    let tx = TxResult {
      result: Ok(vec![CompileValue::Value(last)]),
      events: m.state().events.clone(),
      logs,
      gas: m.gas_used().saturating_sub(open.gas_before).div_ceil(1000),
      continuation: continuation.clone(),
      tx_id,
    };
    let req_key = open.command.hash;
    let report = FailureReport::Chain {
      gas_limit: m.tx_env().chain.gas_limit,
    };
    let result = CommandResult::from_tx_result(req_key, tx, report);
    let mut network = self.network.borrow_mut();
    if let Some(chain) = network.chain_mut(cid) {
      chain.add_transaction(&open.command, result);
      network.inserted(cid);
    }
    drop(network);
    if let Some(exec) = continuation
      && let Some(provenance) = exec.yield_.as_ref().and_then(|y| y.provenance.as_ref())
      && let Ok(target) = provenance.target_chain.parse::<ChainId>()
    {
      self.last_crossing = Some(exec.id.clone());
      self.crossings.insert(
        exec.id.clone(),
        Crossing {
          source: cid,
          req_key,
          target,
        },
      );
    }
  }

  /// `rollback-tx` on the current chain: the transaction is no command.
  pub(crate) fn rollback(&mut self) {
    let i = self.current().index();
    self.open[i] = None;
  }

  /// After a transaction commits: the transaction hash outside
  /// transactions again, and with no transaction open anywhere, the blocks
  /// the mining schedule wants. After a rollback, [`Chains::refresh`]
  /// alone.
  ///
  /// # Errors
  ///
  /// The block cannot be mined.
  pub(crate) fn after_commit(&mut self, m: &mut Machine) -> Result<(), NetworkError> {
    let mined = if self.any_open() {
      Ok(())
    } else {
      self.network.borrow_mut().produce().map(|_| ())
    };
    self.refresh(m);
    mined
  }

  /// Seals `rounds` blocks on every chain; the height the chains reach.
  ///
  /// # Errors
  ///
  /// A round that cannot be mined; the rounds before it stay.
  pub(crate) fn mine(&mut self, m: &mut Machine, rounds: u64) -> Result<u64, NetworkError> {
    let mined = (0..rounds).try_for_each(|_| self.network.borrow_mut().mine());
    self.refresh(m);
    mined.map(|()| self.height())
  }

  /// The proof that the command `id` names produced its output, for
  /// redemption on `target`: the command whose step last yielded the
  /// defpact `id` across chains, or else the command whose request key is
  /// `id`. First mines as many blocks as `target` needs to reach the
  /// proof's root, as a client waits for a live network to.
  pub(crate) fn proof(&mut self, m: &mut Machine, id: &str, target: ChainId) -> Result<OutputProof, String> {
    let (source, req_key) = if let Some(c) = self.crossings.get(&DefPactId(id.into())) {
      (c.source, c.req_key)
    } else {
      let req_key = PactHash::parse(id).ok_or_else(|| format!("Invalid request key: {id}"))?;
      let network = self.network.borrow();
      let source = network
        .chains()
        .iter()
        .find(|c| c.locate(&req_key).is_some())
        .map(kda_pact_network::Chain::id)
        .ok_or_else(|| format!("Transaction hash not found: {req_key}"))?;
      (source, req_key)
    };
    let proof = self
      .network
      .borrow_mut()
      .mine_spv_proof(source, &req_key, target)
      .map_err(|e| e.to_string());
    self.refresh(m);
    proof
  }

  /// The defpact that yielded across chains last, when it yielded to the
  /// current chain from another.
  pub(crate) fn arriving(&self) -> Option<DefPactId> {
    let id = self.last_crossing.as_ref()?;
    let c = self.crossings.get(id)?;
    (c.target == self.current() && c.source != self.current()).then(|| id.clone())
  }

  /// The cross-chain state a continuation of `id` on the current chain
  /// resumes, when the defpact's last step yielded to this chain from
  /// another: the proof is built from the network and verified as the
  /// chain verifies any.
  pub(crate) fn crossing(&mut self, m: &mut Machine, id: &DefPactId) -> Option<Result<DefPactExec, String>> {
    let cid = self.current();
    let c = *self.crossings.get(id)?;
    if c.target != cid || c.source == cid {
      return None;
    }
    Some(
      self
        .proof(m, &id.0, cid)
        .and_then(|p| self.verify_continuation(&p.to_base64())),
    )
  }

  /// A continuation proof, as `/spv` returns it, verified against the
  /// current chain's history.
  pub(crate) fn verify_continuation(&self, proof: &str) -> Result<DefPactExec, String> {
    let network = self.network.borrow();
    let chain = network
      .chain(self.current())
      .ok_or_else(|| format!("Unknown chain id: {}", self.current()))?;
    chain.spv().verify_continuation(proof).map_err(|e| e.to_string())
  }
}

/// The proof in the JSON object form `verify-spv` takes.
pub(crate) fn proof_object(proof: &OutputProof) -> Option<PactValue> {
  PactValue::from_stable_json(&proof.to_json())
}

/// A continuation proof given as `/spv` returns it, base64url text, or as
/// the object `spv-proof` returns.
pub(crate) fn proof_text(proof: &PactValue) -> Option<String> {
  match proof {
    PactValue::String(s) => Some(s.to_string()),
    PactValue::Object(_) => Some(encode_base64url(proof.to_stable_json().as_bytes())),
    _ => None,
  }
}

/// The database of the session's current chain.
struct CurrentChainDb {
  network: Rc<RefCell<Network>>,
  current: Rc<Cell<ChainId>>,
}

impl CurrentChainDb {
  fn with<T>(&self, f: impl FnOnce(&mut dyn PactDb) -> Result<T, DbError>) -> Result<T, DbError> {
    let mut network = self.network.borrow_mut();
    let cid = self.current.get();
    match network.chain_mut(cid) {
      Some(chain) => f(chain.machine_mut().db_mut()),
      None => Err(DbError::Backend(format!("Unknown chain id: {cid}").into())),
    }
  }
}

impl PactDb for CurrentChainDb {
  fn begin_tx(&mut self, mode: ExecutionMode) -> Result<Option<TxId>, DbError> {
    self.with(|db| db.begin_tx(mode))
  }

  fn commit_tx(&mut self) -> Result<Vec<TxLog>, DbError> {
    self.with(|db| db.commit_tx())
  }

  fn rollback_tx(&mut self) -> Result<(), DbError> {
    self.with(|db| db.rollback_tx())
  }

  fn tx_id(&self) -> TxId {
    self.with(|db| Ok(db.tx_id())).unwrap_or_default()
  }

  fn begin_scope(&mut self) -> Result<(), DbError> {
    self.with(|db| db.begin_scope())
  }

  fn begin_scope_at(&mut self, at: TxId) -> Result<(), DbError> {
    self.with(|db| db.begin_scope_at(at))
  }

  fn discard_scope(&mut self) -> Result<(), DbError> {
    self.with(|db| db.discard_scope())
  }

  fn commit_scope(&mut self) -> Result<(), DbError> {
    self.with(|db| db.commit_scope())
  }

  fn rewind_scope(&mut self, at: TxId) -> Result<(), DbError> {
    self.with(|db| db.rewind_scope(at))
  }

  fn create_user_table(&mut self, table: &TableName) -> Result<(), DbError> {
    self.with(|db| db.create_user_table(table))
  }

  fn read_row(&mut self, table: &TableName, key: &str) -> Result<Option<RowData>, DbError> {
    self.with(|db| db.read_row(table, key))
  }

  fn write_row(&mut self, wt: WriteType, table: &TableName, key: &str, row: RowData) -> Result<(), DbError> {
    self.with(|db| db.write_row(wt, table, key, row))
  }

  fn keys(&mut self, table: &TableName) -> Result<Vec<Text>, DbError> {
    self.with(|db| db.keys(table))
  }

  fn read_keyset(&mut self, name: &KeySetName) -> Result<Option<KeySet>, DbError> {
    self.with(|db| db.read_keyset(name))
  }

  fn write_keyset(&mut self, name: &KeySetName, keyset: KeySet) -> Result<(), DbError> {
    self.with(|db| db.write_keyset(name, keyset))
  }

  fn read_module(&mut self, name: &ModuleName) -> Result<Option<(Arc<StoredModule>, u64)>, DbError> {
    self.with(|db| db.read_module(name))
  }

  fn write_module(&mut self, name: &ModuleName, data: Arc<StoredModule>) -> Result<(), DbError> {
    self.with(|db| db.write_module(name, data))
  }

  fn module_names(&mut self) -> Result<Vec<ModuleName>, DbError> {
    self.with(|db| db.module_names())
  }

  fn read_module_source(&mut self, name: &ModuleName, hash: &ModuleHash) -> Result<Option<Text>, DbError> {
    self.with(|db| db.read_module_source(name, hash))
  }

  fn write_module_source(&mut self, name: &ModuleName, hash: &ModuleHash, code: Text) -> Result<(), DbError> {
    self.with(|db| db.write_module_source(name, hash, code))
  }

  fn read_namespace(&mut self, name: &NamespaceName) -> Result<Option<Namespace>, DbError> {
    self.with(|db| db.read_namespace(name))
  }

  fn write_namespace(&mut self, namespace: Namespace) -> Result<(), DbError> {
    self.with(|db| db.write_namespace(namespace))
  }

  fn read_defpact(&mut self, id: &DefPactId) -> Result<Option<DefPactState>, DbError> {
    self.with(|db| db.read_defpact(id))
  }

  fn write_defpact(&mut self, id: &DefPactId, state: DefPactState) -> Result<(), DbError> {
    self.with(|db| db.write_defpact(id, state))
  }
}

//! Commands as a chain runs them in the block being built or validated:
//! the environment Chainweb gives a payload, its gas paid through `coin`
//! or not at all, the coinbase that opens a block, and genesis
//! transactions.

use std::collections::BTreeMap;

use pactbox_api::{Command, CommandResult, FailureReport, PactRpc, Payload, SigSchemes, Verifier};
use pactbox_chainweb_header::BlockHeader;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, Fork, Forks, InitialGasModel};
use pactbox_crypto::PactHash;
use pactbox_db::ExecutionMode;
use pactbox_num::Decimal;
use pactbox_syntax::Parse;
use pactbox_value::json::Json;
use pactbox_value::{Hash, ModuleName, QualifiedName, Text};
use pactbox_vm::state::{DefPactStep, QualCap};
use pactbox_vm::{
  ChainData, ErrorKind, EvalError, Flag, Flags, GasModel, Machine, NamespacePolicy, PactError, TxEnv, TxResult,
};

use crate::apply::{self, CommandSizes, GasPurchaseFailure, Paying};
use crate::flags::fork_flags;
use crate::miner::Miner;

/// The forks whose flags each of Chainweb's code paths consults: a
/// command's payload, buying and redeeming gas and the coinbase, and a
/// genesis transaction.
///
/// chainweb-node's `post_quantum_2` guards only the payload and `/local`
/// with `Chainweb33`, so before the fork its gas purchase, coinbase and
/// genesis code would see `q:` and `x:` principals that chainweb-node 3.2.1
/// does not. Every path is guarded here, which keeps the history before the
/// fork what 3.2.1 made it.
const PAYLOAD_FORKS: [Fork; 5] = [
  Fork::Chainweb228Pact,
  Fork::Chainweb230Pact,
  Fork::Chainweb231Pact,
  Fork::Chainweb32,
  Fork::Chainweb33,
];
const FEE_FORKS: [Fork; 2] = [Fork::Chainweb230Pact, Fork::Chainweb33];
const GENESIS_FORKS: [Fork; 3] = [Fork::Chainweb230Pact, Fork::Chainweb231Pact, Fork::Chainweb33];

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
        manager: QualifiedName {
          name: "validate".into(),
          module: ModuleName::new("ns", None),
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

/// A command as a chain runs it.
pub struct Submitted<'a> {
  pub req_key: PactHash,
  pub payload: Payload,
  /// The parsed code of an `exec` payload, when the command was verified.
  pub code: Option<&'a Parse>,
  pub sizes: CommandSizes,
}

impl Submitted<'_> {
  /// `command`, whose payload is `payload`, as a chain runs it.
  #[must_use]
  pub fn new(command: &Command, payload: Payload) -> Self {
    let sizes = command_sizes(command, &payload);
    Submitted {
      req_key: command.hash,
      payload,
      code: None,
      sizes,
    }
  }
}

/// The bytes Chainweb charges initial gas for: the payload text, the
/// continuation proof within it, and each signature's JSON, measured on
/// the command's own encoding of them.
#[must_use]
pub fn command_sizes(command: &Command, payload: &Payload) -> CommandSizes {
  let bare = Command {
    sigs: Vec::new(),
    ..command.clone()
  };
  let commas = command.sigs.len().saturating_sub(1);
  let proof = match &payload.rpc {
    PactRpc::Continuation(c) => c.proof.as_ref().map_or(0, String::len),
    PactRpc::Exec(_) => 0,
  };
  CommandSizes {
    payload: command.cmd.len(),
    proof,
    signatures: command.to_json().len() - bare.to_json().len() - commas,
  }
}

/// The block a command runs in: its version and chain, and its parent,
/// whose height, time and hash the command's chain data carries.
#[derive(Clone, Copy)]
pub struct BlockEnv<'a> {
  pub version: &'a ChainwebVersion,
  pub chain: ChainId,
  pub parent: &'a BlockHeader,
}

impl BlockEnv<'_> {
  #[must_use]
  pub fn height(&self) -> u64 {
    self.parent.height() + 1
  }

  #[must_use]
  pub fn forks(&self) -> &Forks {
    &self.version.forks
  }

  /// The fork number the block carries: its parent's.
  #[must_use]
  pub fn fork_number(&self) -> u32 {
    u32::try_from(self.parent.fields().fork_state & 0xffff_ffff).unwrap_or(u32::MAX)
  }

  /// Whether `fork` is in force for this block.
  #[must_use]
  pub fn active(&self, fork: Fork) -> bool {
    self.forks().active(fork, self.chain, self.height(), self.fork_number())
  }

  /// The initial gas model, which Chainweb takes at the parent's height
  /// and fork number.
  #[must_use]
  pub fn initial_gas_model(&self) -> InitialGasModel {
    *self
      .version
      .initial_gas_model
      .at(self.parent.height(), self.fork_number())
  }

  /// The signature schemes the block's commands may use, by name.
  #[must_use]
  pub fn signature_schemes(&self) -> &'static [&'static str] {
    self
      .version
      .signature_schemes_at(self.chain, self.height(), self.fork_number())
  }

  /// How the block's commands read ([`crate::validate::sig_schemes`]).
  #[must_use]
  pub fn sig_schemes(&self) -> SigSchemes {
    crate::validate::sig_schemes(self.version, self.chain)
  }

  /// The verifier plugins the block allows.
  #[must_use]
  pub fn verifier_plugins(&self) -> &'static [&'static str] {
    self.version.verifier_plugins.at(self.height(), self.fork_number())
  }

  /// `base` with the flags of `guarded` for this block.
  #[must_use]
  pub fn flags(&self, base: Flags, guarded: &[Fork]) -> Flags {
    fork_flags(
      self.forks(),
      base,
      guarded,
      self.chain,
      self.height(),
      self.fork_number(),
    )
  }

  /// `base` with the flags of every fork a command's payload consults.
  #[must_use]
  pub fn payload_flags(&self, base: Flags) -> Flags {
    self.flags(base, &PAYLOAD_FORKS)
  }

  /// The chain data of a command in this block: its height, and the
  /// parent's time and hash.
  #[must_use]
  pub fn chain_data(&self, sender: &str, gas_limit: u64, gas_price: Decimal) -> ChainData {
    ChainData {
      chain_id: self.chain.to_string().into(),
      block_height: self.height(),
      block_time: self.parent.creation_time(),
      prev_block_hash: self.parent.hash().to_string().into(),
      sender: sender.into(),
      gas_limit,
      gas_price,
    }
  }

  /// The environment a command's payload runs in.
  #[must_use]
  pub fn payload_env(
    &self,
    settings: &ExecSettings,
    req_key: PactHash,
    payload: &Payload,
    mode: ExecutionMode,
  ) -> TxEnv {
    let meta = &payload.meta;
    let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
    env.mode = mode;
    env.flags = self.payload_flags(settings.flags);
    env.namespace_policy = settings.namespace_policy.clone();
    env.gas_model = settings.gas_model;
    if settings.gas_model == GasModel::Table {
      env.gas_limit = Some(meta.gas_limit.saturating_mul(1000));
    }
    env.chain = self.chain_data(&meta.sender, meta.gas_limit, meta.gas_price.clone());
    env.signers = payload.signers.iter().filter_map(|s| s.msg_sig(env.flags)).collect();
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
}

/// Runs the payload of `sub` once its environment is set.
fn run_payload<'a>(sub: &'a Submitted<'a>) -> impl FnOnce(&mut Machine) -> TxResult + 'a {
  let rpc = &sub.payload.rpc;
  let code = sub.code;
  move |m: &mut Machine| match rpc {
    PactRpc::Exec(e) => match code {
      Some(parsed) => m.exec_parsed(&e.code, parsed),
      None => m.exec(&e.code),
    },
    PactRpc::Continuation(c) => m.continue_pact(
      DefPactStep {
        step: c.step,
        rollback: c.rollback,
        id: c.pact_id.clone(),
        resume: None,
      },
      c.proof.as_deref(),
    ),
  }
}

/// Runs a command transactionally in `block`: with fees, the whole of
/// Chainweb's `applyCmd`. The machine's SPV support is the caller's.
///
/// # Errors
///
/// With fees, a command that cannot pay for its gas, which Chainweb
/// leaves out of a block it builds and refuses in a block it validates.
pub fn apply_command(
  machine: &mut Machine,
  block: &BlockEnv<'_>,
  settings: &ExecSettings,
  miner: &Miner,
  sub: &Submitted<'_>,
) -> Result<CommandResult, GasPurchaseFailure> {
  let env = block.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Transactional);
  let run = run_payload(sub);
  match settings.fees {
    Fees::None => {
      let failure_gas = match settings.gas_model {
        GasModel::Table => sub.payload.meta.gas_limit,
        GasModel::Free => 0,
      };
      machine.set_tx_env(env);
      let tx = run(machine);
      Ok(CommandResult::from_tx_result(
        sub.req_key,
        tx,
        FailureReport::Chain { gas_limit: failure_gas },
      ))
    },
    Fees::Coin => {
      let verifiers = sub.payload.verifiers.as_deref().unwrap_or_default();
      let paying = paying(block, sub, miner, verifiers);
      apply::apply_cmd(machine, env, &paying, run)
    },
  }
}

fn paying<'a>(block: &BlockEnv<'_>, sub: &'a Submitted<'_>, miner: &'a Miner, verifiers: &'a [Verifier]) -> Paying<'a> {
  Paying {
    req_key: sub.req_key,
    rpc: &sub.payload.rpc,
    meta: &sub.payload.meta,
    signers: &sub.payload.signers,
    verifiers,
    sizes: sub.sizes,
    gas_model: block.initial_gas_model(),
    plugins: block.verifier_plugins(),
    miner,
    fee_flags: block.flags(apply::fee_flags(), &FEE_FORKS),
  }
}

/// `/local` without preflight: the payload alone in `block`, its
/// verifiers checked on the whole gas limit; the result carries the
/// public data it ran with when it succeeds.
pub fn apply_local_command(
  machine: &mut Machine,
  block: &BlockEnv<'_>,
  settings: &ExecSettings,
  sub: &Submitted<'_>,
) -> CommandResult {
  let mut env = block.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Local);
  // Chainweb's Pact 5 `applyLocal` unconditionally enables `FlagAllowReadInLocal`.
  env.flags = env.flags.with(Flag::AllowReadInLocal);
  let data = public_data(&env.chain, &sub.payload);
  let verifiers = sub.payload.verifiers.as_deref().unwrap_or_default();
  let mut result = apply::apply_local(
    machine,
    env,
    sub.req_key,
    sub.payload.meta.gas_limit,
    verifiers,
    block.verifier_plugins(),
    run_payload(sub),
  );
  if matches!(result.result, pactbox_api::PactResult::Success(_)) {
    result.meta_data = Some(data);
  }
  result
}

/// Runs `coin.buy-gas` for a command in `block`, as the mempool tries a
/// command before accepting it; the caller keeps nothing it writes.
///
/// # Errors
///
/// A purchase that fails.
pub fn try_buy_gas(
  machine: &mut Machine,
  block: &BlockEnv<'_>,
  settings: &ExecSettings,
  miner: &Miner,
  sub: &Submitted<'_>,
) -> Result<(), GasPurchaseFailure> {
  let env = block.payload_env(settings, sub.req_key, &sub.payload, ExecutionMode::Local);
  apply::buy_gas(machine, env, &paying(block, sub, miner, &[])).map(|_| ())
}

/// Opens `block`: with fees, `coin.coinbase` pays the miner `reward`
/// before any command runs, with the chain data Chainweb gives it (no
/// sender, chain id or gas; the parent's height, time and hash). The
/// coinbase output's bytes, or `None` without fees.
///
/// # Errors
///
/// A coinbase that fails.
pub fn apply_coinbase(
  machine: &mut Machine,
  block: &BlockEnv<'_>,
  settings: &ExecSettings,
  miner: &Miner,
  reward: &Decimal,
) -> Result<Option<Vec<u8>>, Box<PactError>> {
  if settings.fees == Fees::None {
    return Ok(None);
  }
  let parent = block.parent.hash().to_string();
  let mut env = TxEnv::new(Hash(parent.as_bytes().to_vec().into()));
  env.chain = ChainData {
    chain_id: Text::default(),
    sender: Text::default(),
    gas_limit: 0,
    gas_price: Decimal::default(),
    ..block.chain_data("", 0, Decimal::default())
  };
  let flags = block.flags(apply::fee_flags(), &FEE_FORKS);
  let tx = apply::coinbase(machine, env, miner, reward, flags);
  apply::coinbase_output(tx, &parent).map(Some)
}

/// Runs a genesis transaction as Chainweb's `runGenesisPayload` does,
/// with `coin.GENESIS` and `coin.COINBASE` granted, no gas and the simple
/// namespace policy, on `chain`'s genesis block, whose chain data is
/// `chain_data`.
///
/// # Errors
///
/// A transaction that does not run code, or that fails.
pub fn apply_genesis(
  machine: &mut Machine,
  forks: &Forks,
  chain: ChainId,
  command: &Command,
  payload: &Payload,
  chain_data: ChainData,
) -> Result<CommandResult, Box<PactError>> {
  let PactRpc::Exec(exec) = &payload.rpc else {
    return Err(Box::new(unhandled("a genesis transaction runs code")));
  };
  let req_key = command.hash;
  let mut env = TxEnv::new(Hash(req_key.as_bytes().to_vec().into()));
  env.chain = chain_data;
  env.data = exec.data.clone();
  env.flags = fork_flags(
    forks,
    Flags::default().with(Flag::DisableRuntimeRtc),
    &GENESIS_FORKS,
    chain,
    0,
    0,
  );
  env.signers = payload.signers.iter().filter_map(|s| s.msg_sig(env.flags)).collect();
  machine.set_tx_env(env);
  let coin = |name: &str| QualCap {
    name: QualifiedName {
      name: name.into(),
      module: ModuleName::new("coin", None),
    },
    args: Vec::new(),
  };
  let tx_result = machine.exec_granted(&exec.code, [coin("GENESIS"), coin("COINBASE")]);
  let values = tx_result.result?;
  let tx_result = TxResult {
    result: Ok(values),
    ..tx_result
  };
  Ok(CommandResult::from_tx_result(
    req_key,
    tx_result,
    FailureReport::Chain { gas_limit: 0 },
  ))
}

/// An error raised outside evaluation, with no stack and no location.
fn unhandled(message: &str) -> PactError {
  PactError::new(
    ErrorKind::Eval(EvalError::Unhandled(message.into())),
    Vec::new(),
    pactbox_ir::Span::default(),
  )
}

/// `ctxToPublicData` in its stable JSON, the metadata `/local` reports:
/// the command's public metadata and the block it ran against.
#[must_use]
pub fn public_data(chain: &ChainData, payload: &Payload) -> Json {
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

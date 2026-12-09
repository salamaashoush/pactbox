//! A command as Chainweb's Pact 5 `applyCmd` runs it: the sender buys the
//! gas limit's worth of gas through `coin`, the initial gas and any
//! verifier plugins are charged, the payload runs, and the gas left over is
//! redeemed to the miner. A block opens with the miner's coinbase.

use std::fmt;
use std::sync::Arc;

use pactbox_api::{
  CommandResult, ErrorInfo, OnChainError, PactEvent, PactResult, PactRpc, PublicMeta, RequestKey, Scheme,
  SigCapability, Signer, Verifier,
};
use pactbox_chainweb_version::InitialGasModel;
use pactbox_crypto::PactHash;
use pactbox_db::{ExecutionMode, TxLog, hash_tx_logs};
use pactbox_num::{Decimal, Integer};
use pactbox_syntax::ast::{Item, SourceFile};
use pactbox_syntax::{Entry, parse};
use pactbox_value::{Field, Hash, ModuleName, Object, PactValue, QualifiedName};
use pactbox_vm::state::QualCap;
use pactbox_vm::{Flag, Flags, GasModel, Machine, NamespacePolicy, PactError, TxEnv, TxResult};

use crate::miner::Miner;
use crate::verifier;

/// Milligas `coin.buy-gas` may spend.
const BUY_GAS_LIMIT: u64 = 1_500_000;

/// Why a command could not pay for its gas; Chainweb drops such a command
/// from its block. `Display` is `prettyPact5GasPurchaseFailure`.
#[derive(Clone, Debug)]
pub enum GasPurchaseFailure {
  BuyGas(PactHash, String),
  MultipleGasPayers(PactHash),
  RedeemGas(PactHash, String),
  TooBig(PactHash),
}

impl fmt::Display for GasPurchaseFailure {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::BuyGas(rk, e) => write!(f, "\"{rk}\" Failed to buy gas: {e}"),
      Self::MultipleGasPayers(rk) => write!(f, "\"{rk}\" Failed to buy gas: Multiple gas payer capabilities"),
      Self::RedeemGas(rk, e) => write!(f, "\"{rk}\" Failed to redeem gas: {e}"),
      Self::TooBig(rk) => write!(f, "\"{rk}\" Failed to purchas gas: tx too big for gas limit"),
    }
  }
}

/// What a command pays with and for.
pub(crate) struct Paying<'a> {
  pub req_key: PactHash,
  /// The payload, which a gas station may inspect.
  pub rpc: &'a PactRpc,
  pub meta: &'a PublicMeta,
  pub signers: &'a [Signer],
  pub verifiers: &'a [Verifier],
  pub sizes: CommandSizes,
  pub gas_model: InitialGasModel,
  /// The verifier plugins the block allows.
  pub plugins: &'a [&'static str],
  pub miner: &'a Miner,
  /// The flags buying and redeeming gas run with.
  pub fee_flags: Flags,
}

/// What a command's initial gas is charged on: the bytes of its payload
/// text, of the continuation proof within it, and of its signatures' JSON.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CommandSizes {
  pub payload: usize,
  pub proof: usize,
  pub signatures: usize,
}

/// `initialGasOf`: a hundredth of a gas a byte counted, a size penalty of
/// `(cost / 512)^7`, rounded up once, and on `post32GasModel` each
/// signer's scheme's cost. `pre31GasModel` counts the payload without its
/// proof, `post31GasModel` the whole payload, `post32GasModel` the payload
/// and the signatures.
pub(crate) fn initial_gas(model: InitialGasModel, sizes: CommandSizes, signers: &[Signer]) -> u64 {
  let counted = match model {
    InitialGasModel::Pre31 => sizes.payload.saturating_sub(sizes.proof),
    InitialGasModel::Post31 => sizes.payload,
    InitialGasModel::Post32 | InitialGasModel::Post33 => sizes.payload.saturating_add(sizes.signatures),
  };
  let n = Integer::from(i64::try_from(counted).unwrap_or(i64::MAX));
  let denominator = Integer::from(51_200).pow(7);
  let per_hundred = denominator.div_floor(&Integer::from(100)).unwrap_or(Integer::ZERO);
  let numerator = &(&n * &per_hundred) + &n.pow(7);
  let size_cost = (&(&numerator + &denominator) - &Integer::ONE)
    .div_floor(&denominator)
    .and_then(|q| q.to_i64())
    .and_then(|q| u64::try_from(q).ok())
    .unwrap_or(u64::MAX);
  let sigs = signers.iter().fold(0u64, |total, s| {
    total.saturating_add(signature_cost(model, s.scheme.unwrap_or(Scheme::Ed25519)))
  });
  size_cost.saturating_add(sigs)
}

/// A signature's gas in `model`.
fn signature_cost(model: InitialGasModel, scheme: Scheme) -> u64 {
  model.signature_cost(scheme.name())
}

/// `gasSupplyOf`: gas at a price, rounded half to even to twelve places.
pub(crate) fn gas_supply(gas: u64, price: &Decimal) -> Decimal {
  let gas = Decimal::from_integer(Integer::from(i64::try_from(gas).unwrap_or(i64::MAX)));
  gas.mul(price).round_to(12)
}

fn coin(name: &str) -> QualifiedName {
  QualifiedName {
    name: name.into(),
    module: ModuleName::new("coin", None),
  }
}

fn coin_cap(name: &str, args: Vec<PactValue>) -> QualCap {
  QualCap { name: coin(name), args }
}

/// A Pact string literal.
fn literal(s: &str) -> String {
  let mut out = String::with_capacity(s.len() + 2);
  out.push('"');
  for c in s.chars() {
    if c == '"' || c == '\\' {
      out.push('\\');
    }
    out.push(c);
  }
  out.push('"');
  out
}

fn object(fields: Vec<(&str, PactValue)>) -> PactValue {
  PactValue::Object(Arc::new(Object::from_fields(
    fields.into_iter().map(|(k, v)| (Field(k.into()), v)),
  )))
}

fn suffixed(req_key: PactHash, suffix: &[u8]) -> Hash {
  let mut bytes = req_key.as_bytes().to_vec();
  bytes.extend_from_slice(suffix);
  Hash(bytes.into())
}

/// The flags buy-gas, redeem-gas and coinbase run with on the current
/// fork, before those the version's forks add.
pub(crate) fn fee_flags() -> Flags {
  Flags::default().with(Flag::DisableRuntimeRtc)
}

pub(crate) fn qual_cap(c: &SigCapability) -> QualCap {
  QualCap {
    name: c.name.clone(),
    args: c.args.clone(),
  }
}

fn message(e: &PactError) -> String {
  e.on_chain_message()
}

fn pact_events(tx: &mut TxResult) -> Vec<PactEvent> {
  std::mem::take(&mut tx.events)
    .into_iter()
    .map(|e| PactEvent {
      name: e.name.to_string(),
      params: e.args,
      module: e.module,
      module_hash: e.module_hash,
    })
    .collect()
}

/// Runs `code` with `granted` in force, no gas charged and `flags`, as
/// Chainweb runs its own redeem-gas and coinbase terms.
fn run_free(machine: &mut Machine, mut env: TxEnv, code: &str, granted: QualCap, flags: Flags) -> TxResult {
  env.gas_model = GasModel::Free;
  env.gas_limit = None;
  env.flags = flags;
  env.namespace_policy = NamespacePolicy::Simple;
  env.verifiers.clear();
  machine.set_tx_env(env);
  machine.exec_granted(code, [granted])
}

/// `buyGas`: `coin.buy-gas` takes the gas limit's worth from the sender,
/// with `coin.GAS` granted and up to 1,500 gas, on the payload's
/// environment `env`. The gas it used stays on the machine's meter.
pub(crate) fn buy_gas(machine: &mut Machine, env: TxEnv, paying: &Paying<'_>) -> Result<TxResult, GasPurchaseFailure> {
  let rk = paying.req_key;
  let gas_payers: Vec<&SigCapability> = paying
    .signers
    .iter()
    .flat_map(|s| &s.clist)
    .filter(|c| &*c.name.name == "GAS_PAYER")
    .collect();
  let gas_payer = match gas_payers.as_slice() {
    [] => None,
    [cap] => Some(qual_cap(cap)),
    _ => return Err(GasPurchaseFailure::MultipleGasPayers(rk)),
  };
  let supply = gas_supply(paying.meta.gas_limit, &paying.meta.gas_price);
  let sender = &paying.meta.sender;
  let mut buy_env = env;
  buy_env.hash = suffixed(rk, b"-buygas");
  let total = ("total", PactValue::Decimal(supply));
  buy_env.data = match gas_payer {
    None => object(vec![total]),
    Some(_) => object(gas_payer_data(paying.rpc, total)),
  };
  buy_env.signers = paying
    .signers
    .iter()
    .filter_map(|s| {
      let (key, mut caps) = s.msg_sig(paying.fee_flags)?;
      if caps.contains(&coin_cap("GAS", Vec::new())) {
        caps.insert(0, coin_cap("DEBIT", vec![PactValue::String(sender.as_str().into())]));
      }
      Some((key, caps))
    })
    .collect();
  buy_env.verifiers.clear();
  buy_env.gas_model = GasModel::Table;
  buy_env.gas_limit = Some(BUY_GAS_LIMIT);
  buy_env.flags = paying.fee_flags;
  buy_env.namespace_policy = NamespacePolicy::Simple;
  machine.set_tx_env(buy_env);
  let code = format!("(coin.buy-gas {} (read-decimal \"total\"))", literal(sender));
  let granted = [coin_cap("GAS", Vec::new())];
  let bought = match &gas_payer {
    None => machine.exec_granted(&code, granted),
    Some(cap) => machine.exec_within_cap(&code, cap, granted),
  };
  match &bought.result {
    Err(e) => Err(GasPurchaseFailure::BuyGas(rk, message(e))),
    Ok(_) => Ok(bought),
  }
}

/// `enrichedMsgBodyForGasPayer`: what a gas station's capability may
/// inspect of the command it pays for, beside the purchase's own data.
fn gas_payer_data(rpc: &PactRpc, total: (&'static str, PactValue)) -> Vec<(&'static str, PactValue)> {
  match rpc {
    PactRpc::Exec(e) => {
      let parsed = parse(&e.code, Entry::Program);
      let forms = SourceFile::new(&e.code, &parsed)
        .items()
        .map(|item| {
          let node = match item {
            Item::Module(m) => m.0,
            Item::Interface(i) => i.0,
            Item::Use(u) => u.0,
            Item::Defun(d) => d.0,
            Item::Defconst(c) => c.0,
            Item::Expr(x) => x.syntax(),
          };
          PactValue::String(node.text().trim_end().into())
        })
        .collect();
      vec![
        ("exec-code", PactValue::List(forms)),
        ("exec-user-data", e.data.clone()),
        total,
        ("tx-type", PactValue::String("exec".into())),
      ]
    },
    PactRpc::Continuation(c) => vec![
      ("cont-has-proof", PactValue::Bool(c.proof.is_some())),
      ("cont-is-rollback", PactValue::Bool(c.rollback)),
      ("cont-pact-id", PactValue::String(c.pact_id.0.clone())),
      ("cont-step", PactValue::Integer(Integer::from(c.step))),
      ("cont-user-data", c.data.clone()),
      total,
      ("tx-type", PactValue::String("cont".into())),
    ],
  }
}

/// The paid-for part of `applyCmd`: with `charged` milligas already
/// spent on the purchase and the initial gas, the verifiers and then the
/// payload, on what remains of the limit.
fn pay_and_run(
  machine: &mut Machine,
  mut env: TxEnv,
  paying: &Paying<'_>,
  mut charged: u64,
  run: impl FnOnce(&mut Machine) -> TxResult,
) -> Result<TxResult, OnChainError> {
  let limit_milli = paying.meta.gas_limit.saturating_mul(1000);
  if charged <= limit_milli {
    charged +=
      verifier::run(paying.verifiers, paying.plugins, limit_milli - charged).map_err(|e| verifier_error(&e))?;
  }
  env.gas_charged = charged;
  machine.set_tx_env(env);
  let tx = run(machine);
  match tx.result {
    Err(e) => Err(OnChainError::of(&e)),
    Ok(values) => Ok(TxResult {
      result: Ok(values),
      ..tx
    }),
  }
}

/// `applyCmd`. `env` is the payload's environment (its data, signers,
/// verifiers, chain data, flags, namespace policy, mode and gas model);
/// `run` runs the payload once its environment is set.
pub(crate) fn apply_cmd(
  machine: &mut Machine,
  env: TxEnv,
  paying: &Paying<'_>,
  run: impl FnOnce(&mut Machine) -> TxResult,
) -> Result<CommandResult, GasPurchaseFailure> {
  let rk = paying.req_key;
  let limit = paying.meta.gas_limit;
  let price = &paying.meta.gas_price;
  let initial = initial_gas(paying.gas_model, paying.sizes, paying.signers);
  if initial > limit {
    return Err(GasPurchaseFailure::TooBig(rk));
  }
  let mut bought = buy_gas(machine, env.clone(), paying)?;
  let supply = gas_supply(limit, price);
  let sender = &paying.meta.sender;
  let charged = machine.gas_used().saturating_add(initial.saturating_mul(1000));

  let paid = pay_and_run(machine, env, paying, charged, run);
  let used = match &paid {
    Ok(tx) => tx.gas,
    Err(_) => limit,
  };

  let mut redeem_env = TxEnv::new(suffixed(rk, b"-redeemgas"));
  redeem_env.mode = machine.tx_env().mode;
  redeem_env.chain = machine.tx_env().chain.clone();
  redeem_env.signers = paying
    .signers
    .iter()
    .filter_map(|s| s.msg_sig(paying.fee_flags))
    .collect();
  redeem_env.data = object(vec![
    ("fee", PactValue::Decimal(gas_supply(used, price))),
    ("miner-keyset", paying.miner.keyset()),
    ("total", PactValue::Decimal(supply)),
  ]);
  let mut redeemed = run_free(
    machine,
    redeem_env,
    &format!(
      "(coin.redeem-gas {} (read-keyset \"miner-keyset\") {} (read-decimal \"total\"))",
      literal(&paying.miner.account),
      literal(sender)
    ),
    coin_cap("GAS", Vec::new()),
    paying.fee_flags,
  );
  if let Err(e) = &redeemed.result {
    return Err(GasPurchaseFailure::RedeemGas(rk, message(e)));
  }

  let mut logs: Vec<TxLog> = std::mem::take(&mut bought.logs);
  let mut events = pact_events(&mut bought);
  let result = match paid {
    Ok(mut tx) => {
      logs.append(&mut tx.logs);
      events.extend(pact_events(&mut tx));
      logs.append(&mut redeemed.logs);
      events.extend(pact_events(&mut redeemed));
      let value = match tx.result {
        Ok(values) => values
          .last()
          .map_or(PactValue::Unit, pactbox_vm::CompileValue::to_pact_value),
        Err(_) => PactValue::Unit,
      };
      CommandResult {
        req_key: rk.into(),
        tx_id: tx.tx_id.map(|t| t.0),
        result: PactResult::Success(value),
        gas: used,
        logs: Some(hash_tx_logs(&logs)),
        continuation: tx.continuation,
        meta_data: None,
        events,
      }
    },
    Err(error) => {
      logs.append(&mut redeemed.logs);
      events.extend(pact_events(&mut redeemed));
      CommandResult {
        req_key: rk.into(),
        tx_id: None,
        result: PactResult::Failure(error),
        gas: limit,
        logs: Some(hash_tx_logs(&logs)),
        continuation: None,
        meta_data: None,
        events,
      }
    },
  };
  Ok(result)
}

/// `applyLocal`, `/local` without preflight: the verifiers on the whole
/// gas limit, then the payload, buying no gas.
pub(crate) fn apply_local(
  machine: &mut Machine,
  mut env: TxEnv,
  req_key: PactHash,
  gas_limit: u64,
  verifiers: &[Verifier],
  plugins: &[&str],
  run: impl FnOnce(&mut Machine) -> TxResult,
) -> CommandResult {
  let limit_milli = gas_limit.saturating_mul(1000);
  let failed = |error: OnChainError| CommandResult {
    req_key: req_key.into(),
    tx_id: None,
    result: PactResult::Failure(error),
    gas: gas_limit,
    logs: None,
    continuation: None,
    meta_data: None,
    events: Vec::new(),
  };
  let charged = match verifier::run(verifiers, plugins, limit_milli) {
    Ok(milli) => milli,
    Err(text) => return failed(verifier_error(&text)),
  };
  env.mode = ExecutionMode::Local;
  env.gas_charged = charged;
  machine.set_tx_env(env);
  // A local transaction takes no id, yet Chainweb's `/local` reports the
  // id the next transaction on the state it read would take.
  let next = machine.db_mut().tx_id();
  let mut tx = run(machine);
  let events = pact_events(&mut tx);
  match tx.result {
    Err(e) => failed(OnChainError::of(&e)),
    Ok(values) => CommandResult {
      req_key: req_key.into(),
      tx_id: Some(next.0),
      result: PactResult::Success(
        values
          .last()
          .map_or(PactValue::Unit, pactbox_vm::CompileValue::to_pact_value),
      ),
      gas: tx.gas,
      logs: Some(hash_tx_logs(&tx.logs)),
      continuation: tx.continuation,
      meta_data: None,
      events,
    },
  }
}

/// A verifier's failure, which Chainweb reports as its bare text.
fn verifier_error(text: &str) -> OnChainError {
  OnChainError {
    error_type: "EvalError".to_owned(),
    message: text.chars().take(256).collect(),
    info: ErrorInfo { origin: None, line: 0 },
  }
}

/// `applyCoinbase`: `coin.coinbase` pays `reward` to the miner, run with
/// `COINBASE` granted, no gas and no signers. `hash` is the transaction
/// hash Chainweb gives it, the text of the parent block's hash.
pub(crate) fn coinbase(machine: &mut Machine, env: TxEnv, miner: &Miner, reward: &Decimal, flags: Flags) -> TxResult {
  let mut env = env;
  env.data = object(vec![
    ("miner-keyset", miner.keyset()),
    ("reward", PactValue::Decimal(reward.clone())),
  ]);
  env.signers.clear();
  run_free(
    machine,
    env,
    &format!(
      "(coin.coinbase {} (read-keyset \"miner-keyset\") (read-decimal \"reward\"))",
      literal(&miner.account)
    ),
    coin_cap("COINBASE", Vec::new()),
    flags,
  )
}

/// The coinbase's command result, in the JSON a block's payload records.
/// Its request key is the text of the parent block's hash.
pub(crate) fn coinbase_output(mut tx: TxResult, parent_hash_text: &str) -> Result<Vec<u8>, Box<PactError>> {
  let values = std::mem::replace(&mut tx.result, Ok(Vec::new()))?;
  let events = pact_events(&mut tx);
  let result = CommandResult {
    req_key: RequestKey::from_bytes(parent_hash_text.as_bytes()),
    tx_id: tx.tx_id.map(|t| t.0),
    result: PactResult::Success(
      values
        .last()
        .map_or(PactValue::Unit, pactbox_vm::CompileValue::to_pact_value),
    ),
    gas: tx.gas,
    logs: Some(hash_tx_logs(&tx.logs)),
    continuation: tx.continuation,
    meta_data: None,
    events,
  };
  Ok(result.to_json().into_bytes())
}

#[cfg(test)]
mod tests {
  use pactbox_crypto::SlhDsa;

  use super::*;

  #[test]
  fn initial_gas_on_each_model() {
    let signer = Signer {
      scheme: None,
      pub_key: String::new(),
      address: None,
      clist: Vec::new(),
    };
    let post32 = |payload: usize, signers: &[Signer]| {
      initial_gas(
        InitialGasModel::Post32,
        CommandSizes {
          payload,
          ..CommandSizes::default()
        },
        signers,
      )
    };
    assert_eq!(post32(0, &[]), 0);
    assert_eq!(post32(1, &[]), 1);
    // The size penalty is never zero, so a whole hundred bytes round up.
    assert_eq!(post32(100, &[]), 2);
    assert_eq!(post32(99, &[]), 1);
    assert_eq!(post32(450, std::slice::from_ref(&signer)), 26);
    // (51200 / 100 / 512)^7 adds one whole gas at 51,200 bytes.
    assert_eq!(post32(51_200, &[]), 513);
    let sizes = CommandSizes {
      payload: 450,
      proof: 100,
      signatures: 50,
    };
    let one = std::slice::from_ref(&signer);
    assert_eq!(initial_gas(InitialGasModel::Pre31, sizes, one), 4);
    assert_eq!(initial_gas(InitialGasModel::Post31, sizes, one), 5);
    assert_eq!(initial_gas(InitialGasModel::Post32, sizes, one), 27);
    assert_eq!(initial_gas(InitialGasModel::Post33, sizes, one), 27);
  }

  /// `post33GasModel`: `post32GasModel` with a price for each SLH-DSA
  /// scheme; `post32GasModel` charges a scheme it has no price for the
  /// most gas there is.
  #[test]
  fn post33_prices_each_signature_scheme() {
    let with = |scheme| Signer {
      scheme: Some(scheme),
      pub_key: String::new(),
      address: None,
      clist: Vec::new(),
    };
    let none = CommandSizes::default();
    let cases = [
      (Scheme::Ed25519, 21, 21),
      (Scheme::WebAuthn, 526, 526),
      (Scheme::SlhDsa(SlhDsa::Sha128s), 816, u64::MAX),
      (Scheme::SlhDsa(SlhDsa::Sha192s), 1_584, u64::MAX),
      (Scheme::SlhDsa(SlhDsa::Sha256s), 3_992, u64::MAX),
    ];
    for (scheme, post33, post32) in cases {
      let one = [with(scheme)];
      assert_eq!(
        initial_gas(InitialGasModel::Post33, none, &one),
        post33,
        "{}",
        scheme.name()
      );
      assert_eq!(
        initial_gas(InitialGasModel::Post32, none, &one),
        post32,
        "{}",
        scheme.name()
      );
      assert_eq!(initial_gas(InitialGasModel::Post31, none, &one), 0);
    }
    let mixed = [
      with(Scheme::Ed25519),
      with(Scheme::SlhDsa(SlhDsa::Sha128s)),
      with(Scheme::SlhDsa(SlhDsa::Sha256s)),
    ];
    assert_eq!(initial_gas(InitialGasModel::Post33, none, &mixed), 21 + 816 + 3_992);
    let sizes = CommandSizes {
      payload: 450,
      proof: 0,
      signatures: 10_485,
    };
    // A 128s signature's JSON is 10,485 bytes, priced like the payload.
    assert_eq!(initial_gas(InitialGasModel::Post33, sizes, &mixed[1..2]), 816 + 110);
  }

  #[test]
  fn before_the_pact54_fixes_a_signer_signs_as_its_address() {
    let s = Signer {
      scheme: None,
      pub_key: "key".to_owned(),
      address: Some("address".to_owned()),
      clist: Vec::new(),
    };
    assert_eq!(&*s.msg_sig(Flags::default()).unwrap().0, "key");
    assert_eq!(
      &*s.msg_sig(Flags::default().with(Flag::DisablePact54Fix)).unwrap().0,
      "address"
    );
  }

  /// An SLH-DSA signer signs as `q` and its key, the form a keyset holds,
  /// unless `DisableSlhDsaSignatures`.
  #[test]
  fn an_slh_dsa_signer_signs_as_its_keyset_key() {
    let s = Signer {
      scheme: Some(Scheme::SlhDsa(SlhDsa::Sha128s)),
      pub_key: "ab".to_owned(),
      address: None,
      clist: Vec::new(),
    };
    assert_eq!(&*s.msg_sig(Flags::default()).unwrap().0, "qab");
    assert_eq!(
      &*s
        .msg_sig(Flags::default().with(Flag::DisableSlhDsaSignatures))
        .unwrap()
        .0,
      "ab"
    );
  }

  /// An Ed448 signer signs as the Blake2b-256 digest of its 57-byte public key
  /// unless `DisableEd448Signatures`, and malformed Ed448 keys are omitted.
  #[test]
  fn an_ed448_signer_signs_as_its_blake2b_digest() {
    let raw = [0x42u8; 57];
    let pub_hex = pactbox_crypto::encode_base16(&raw);
    let expected = pactbox_crypto::ed448_keyset_key_hex(&raw);
    let s = Signer {
      scheme: Some(Scheme::Ed448),
      pub_key: pub_hex.clone(),
      address: None,
      clist: Vec::new(),
    };
    assert_eq!(&*s.msg_sig(Flags::default()).unwrap().0, expected);
    assert_eq!(
      &*s
        .msg_sig(Flags::default().with(Flag::DisableEd448Signatures))
        .unwrap()
        .0,
      pub_hex
    );
    let bad = Signer {
      scheme: Some(Scheme::Ed448),
      pub_key: "abcd".to_owned(),
      address: None,
      clist: Vec::new(),
    };
    assert!(bad.msg_sig(Flags::default()).is_none());
  }

  #[test]
  fn gas_supply_rounds_to_twelve_places() {
    let price = Decimal::parse("0.00000001").expect("decimal");
    assert_eq!(gas_supply(150_000, &price).to_string(), "0.001500000000");
    let odd = Decimal::parse("0.0000000000005").expect("decimal");
    assert_eq!(gas_supply(1, &odd).to_string(), "0.000000000000");
    assert_eq!(gas_supply(3, &odd).to_string(), "0.000000000002");
  }

  #[test]
  fn literals_escape_quotes() {
    assert_eq!(literal(r#"a"b\c"#), r#""a\"b\\c""#);
  }
}

//! `pact account`: coin accounts on a network through
//! `pactbox-accounts`' flows: details on several chains, creating,
//! transferring (across chains too, resumable), and funding from what the
//! network offers.

use std::process::ExitCode;

use clap::{Args, Subcommand};
use pactbox_accounts::{
  AccountError, Context, ContinuationPayer, CrossChain, CrossChainState, Flow, FundSource, Outcome, Transfer,
  create_account, details, drive, fund, transfer,
};
use pactbox_api::{PactResult, SigData, SigningKey};
use pactbox_chainweb_sync::NodeApi;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, service_api};
use pactbox_network::genesis::ACCOUNTS;
use pactbox_num::Decimal;
use pactbox_project::{LOCAL_PORT, NetworkKind, find_root};
use pactbox_value::{Guard, KeySet, KeySetPredicate, PactValue, Text};

use crate::ui;

#[derive(Subcommand)]
pub(crate) enum AccountCommand {
  /// An account's balance and guard on each chain.
  Balance(BalanceArgs),
  /// Create an account on a chain.
  Create(CreateArgs),
  /// Transfer coin, on one chain or from one chain to another.
  Transfer(TransferArgs),
  /// Fund an account for testing: from the development network's
  /// operator, from testnet06's faucet, or from an account you name.
  Fund(FundArgs),
}

#[derive(Args)]
pub(crate) struct NetworkArgs {
  /// A network in pact.toml, or a Chainweb network id (`development`,
  /// `testnet06`, `mainnet01`).
  #[arg(long, value_name = "NAME", default_value = "development")]
  network: String,

  /// Target a running `pact devnet` instance by name (defaults to `default`
  /// when passed without a value).
  #[arg(long, value_name = "INSTANCE", num_args = 0..=1, default_missing_value = "default")]
  devnet: Option<String>,

  /// The node's root URL, when not the network's own.
  #[arg(long, value_name = "URL")]
  url: Option<String>,

  /// Print the outcome as JSON.
  #[arg(long)]
  json: bool,
}

#[derive(Args)]
pub(crate) struct SignerArgs {
  /// Sign with this keystore key.
  #[arg(long, value_name = "NAME", conflicts_with = "secret_env")]
  key: Option<String>,

  /// Sign with the hex secret key in this environment variable: an Ed25519
  /// seed, or an SLH-DSA secret key, its length telling which.
  #[arg(long, value_name = "VAR")]
  secret_env: Option<String>,
}

#[derive(Args)]
pub(crate) struct BalanceArgs {
  account: String,

  /// The chains to read, comma-separated; every chain of a known network
  /// by default.
  #[arg(long, value_delimiter = ',')]
  chains: Vec<u32>,

  #[command(flatten)]
  network: NetworkArgs,
}

#[derive(Args)]
pub(crate) struct CreateArgs {
  account: String,

  #[arg(long)]
  chain: u32,

  /// The keys of the account's keyset (keys-all), as a keyset holds them
  /// (`q` and hex for SLH-DSA); a k: or q: account's own key by default.
  #[arg(long = "guard-key", value_name = "KEY")]
  guard_keys: Vec<String>,

  /// The account paying gas, signed for by the signer; the network's
  /// operator by default.
  #[arg(long, value_name = "ACCOUNT")]
  payer: Option<String>,

  #[command(flatten)]
  signer: SignerArgs,

  #[command(flatten)]
  network: NetworkArgs,
}

#[derive(Args)]
pub(crate) struct TransferArgs {
  #[arg(required_unless_present = "resume")]
  from: Option<String>,
  #[arg(required_unless_present = "resume")]
  to: Option<String>,
  #[arg(required_unless_present = "resume")]
  amount: Option<String>,

  #[arg(long, required_unless_present = "resume")]
  chain: Option<u32>,

  /// Transfer across chains, to this one.
  #[arg(long)]
  to_chain: Option<u32>,

  /// The keys of the receiver's keyset (keys-all), creating it where it
  /// does not exist; a k: or q: receiver's own key by default.
  #[arg(long = "to-guard-key", value_name = "KEY")]
  to_guard_keys: Vec<String>,

  /// Continue a cross-chain transfer from the state an earlier run printed;
  /// one past the network's SPV proof window, whose coin is burnt, is
  /// refused.
  #[arg(long, value_name = "STATE")]
  resume: Option<String>,

  #[command(flatten)]
  signer: SignerArgs,

  #[command(flatten)]
  network: NetworkArgs,
}

#[derive(Args)]
pub(crate) struct FundArgs {
  account: String,

  /// How much, as a decimal.
  #[arg(default_value = "100.0")]
  amount: String,

  #[arg(long)]
  chain: u32,

  /// The keys of the account's keyset (keys-all), creating it where it
  /// does not exist; a k: or q: account's own key by default.
  #[arg(long = "guard-key", value_name = "KEY")]
  guard_keys: Vec<String>,

  /// Fund from this account, signed for by the signer, rather than from
  /// what the network offers.
  #[arg(long, value_name = "ACCOUNT")]
  from: Option<String>,

  #[command(flatten)]
  signer: SignerArgs,

  #[command(flatten)]
  network: NetworkArgs,
}

enum AccountFailure {
  Message(String),
  Reported,
}

impl From<String> for AccountFailure {
  fn from(message: String) -> Self {
    Self::Message(message)
  }
}

pub(crate) fn run(command: &AccountCommand) -> ExitCode {
  match account(command) {
    Ok(()) => ExitCode::SUCCESS,
    Err(AccountFailure::Reported) => ExitCode::FAILURE,
    Err(AccountFailure::Message(e)) => {
      ui::print_error(&e);
      ExitCode::FAILURE
    },
  }
}

/// The network's id, node and chains, from pact.toml when it names one.
struct Target {
  id: String,
  api: NodeApi,
  chains: Vec<ChainId>,
}

fn target(args: &NetworkArgs) -> Result<Target, String> {
  if let Some(devnet_name) = &args.devnet
    && let Some(active) = crate::devnet::active_devnet(Some(devnet_name))?
  {
    let chains = if active.chains.is_empty() {
      ChainwebVersion::by_name(&active.network_id).map_or_else(|| vec![ChainId(0)], |v| v.graph.chains().collect())
    } else {
      active.chains
    };
    let url = args.url.clone().unwrap_or(active.endpoint);
    return Ok(Target {
      api: NodeApi::new(&url, &active.network_id),
      id: active.network_id,
      chains,
    });
  }
  let project = std::env::current_dir()
    .ok()
    .and_then(|d| find_root(&d))
    .and_then(|root| pactbox_project::ProjectFiles::load(&root).ok());
  let named = project.as_ref().and_then(|p| p.manifest.networks.get(&args.network));
  let (id, url, chains) = match named.map(|n| &n.kind) {
    Some(NetworkKind::Local(l)) => (
      "development".to_owned(),
      format!("http://127.0.0.1:{}", l.port),
      l.chains.chains().collect(),
    ),
    Some(NetworkKind::Remote(r)) => (r.network_id.clone(), r.url.clone(), Vec::new()),
    None => {
      if args.network == "development"
        && args.url.is_none()
        && let Ok(Some(active)) = crate::devnet::active_devnet(None)
      {
        (active.network_id, active.endpoint, active.chains)
      } else {
        let url = match (args.network.as_str(), service_api(&args.network)) {
          (_, Some(url)) => url.to_owned(),
          ("development", None) => format!("http://127.0.0.1:{LOCAL_PORT}"),
          (id, None) => return Err(format!("network {id} has no public host; give --url")),
        };
        (args.network.clone(), url, Vec::new())
      }
    },
  };
  let chains = if chains.is_empty() {
    ChainwebVersion::by_name(&id).map_or_else(|| vec![ChainId(0)], |v| v.graph.chains().collect())
  } else {
    chains
  };
  let url = args.url.clone().unwrap_or(url);
  Ok(Target {
    api: NodeApi::new(&url, &id),
    id,
    chains,
  })
}

fn signer(args: &SignerArgs) -> Result<Option<SigningKey>, String> {
  if let Some(name) = &args.key {
    return crate::key::unlock(name).map(Some);
  }
  let Some(var) = &args.secret_env else {
    return Ok(None);
  };
  let hex = std::env::var(var).map_err(|_| format!("{var} is not set"))?;
  SigningKey::from_any_secret_hex(&hex)
    .map(Some)
    .map_err(|e| format!("{var}: {e}"))
}

fn required(key: Option<SigningKey>) -> Result<SigningKey, String> {
  key.ok_or_else(|| "this needs a signer: --key NAME or --secret-env VAR".to_owned())
}

fn keyset(keys: &[String]) -> Option<PactValue> {
  (!keys.is_empty()).then(|| {
    PactValue::Guard(std::sync::Arc::new(Guard::KeySet(KeySet {
      keys: keys.iter().map(|k| Text::from(k.as_str())).collect(),
      predicate: KeySetPredicate::KeysAll,
    })))
  })
}

fn amount(text: &str) -> Result<Decimal, String> {
  Decimal::read_haskell(text.trim()).ok_or_else(|| format!("{text:?} is not an amount"))
}

fn now_ms() -> u64 {
  std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Drives `flow`; signatures the flow cannot make itself are refused, as
/// every key this command signs with is given to the flow.
fn run_flow(flow: &mut dyn Flow, api: &mut NodeApi) -> Result<Outcome, AccountError> {
  drive(flow, api, &mut |data: &SigData| {
    let missing: Vec<&str> = data
      .sigs
      .iter()
      .filter(|(_, s)| s.is_none())
      .map(|(k, _)| k.as_str())
      .collect();
    Err(format!("no key for {}", missing.join(", ")))
  })
}

fn account(command: &AccountCommand) -> Result<(), AccountFailure> {
  match command {
    AccountCommand::Balance(args) => balance(args).map_err(Into::into),
    AccountCommand::Create(args) => create(args).map_err(Into::into),
    AccountCommand::Transfer(args) => transfer_command(args),
    AccountCommand::Fund(args) => fund_command(args).map_err(Into::into),
  }
}

fn balance_decimal(val: &PactValue) -> Option<Decimal> {
  match val {
    PactValue::Decimal(d) => Some(d.clone()),
    PactValue::Integer(i) => Some(Decimal::from_integer(i.clone())),
    _ => None,
  }
}

fn print_rich_balance(account: &str, found: &[pactbox_accounts::ChainAccount]) {
  let mut table = ui::Table::new(&["Chain", "Balance", "Guard"]).right_align(1).flex(2);
  let mut empty_count = 0usize;
  let mut total = Decimal::default();
  let mut balance_count = 0usize;

  for a in found {
    match &a.details {
      Some(PactValue::Object(o)) => {
        let bal_val = o.iter().find(|(k, _)| &*k.0 == "balance").map(|(_, v)| v);
        let bal_str = bal_val.map_or_else(String::new, PactValue::render_show);
        if let Some(d) = bal_val.and_then(balance_decimal) {
          total = total.add(&d);
          balance_count += 1;
        }
        let guard_str = o
          .iter()
          .find(|(k, _)| &*k.0 == "guard")
          .map_or_else(String::new, |(_, v)| v.render_show());
        table.row([a.chain.to_string(), format!("{bal_str} KDA"), ui::dim(&guard_str)]);
      },
      Some(other) => {
        table.row([a.chain.to_string(), other.render_show(), String::new()]);
      },
      None => empty_count += 1,
    }
  }

  if table.is_empty() {
    let msg = if empty_count == 1 {
      format!("{account} has no account on 1 chain")
    } else {
      format!("{account} has no account on {empty_count} chains")
    };
    crate::outln!("{}", ui::info(&msg));
    return;
  }

  ui::print_header(&format!("Account {account}"));
  table.print();
  if balance_count > 1 {
    crate::outln!(
      "  {} {}",
      ui::dim("Total:"),
      ui::bold(&format!("{} KDA", total.to_pact_string()))
    );
  }
  if empty_count > 0 {
    let msg = if empty_count == 1 {
      "1 other chain has no account".to_owned()
    } else {
      format!("{empty_count} other chains have no account")
    };
    crate::outln!("  {}", ui::info(&ui::dim(&msg)));
  }
}

fn balance(args: &BalanceArgs) -> Result<(), String> {
  let mut t = target(&args.network)?;
  let chains: Vec<ChainId> = if args.chains.is_empty() {
    t.chains.clone()
  } else {
    args.chains.iter().map(|c| ChainId(*c)).collect()
  };
  let cx = Context::new(&t.id);
  let mut flow = details(&cx, &args.account, &chains, now_ms()).map_err(|e| e.to_string())?;
  let Outcome::Accounts(found) = run_flow(&mut flow, &mut t.api).map_err(|e| e.to_string())? else {
    return Err("an outcome balance does not give".to_owned());
  };
  if args.network.json {
    let entries: Vec<String> = found
      .iter()
      .map(|a| {
        format!(
          "{{\"chain\":\"{}\",\"details\":{}}}",
          a.chain,
          a.details
            .as_ref()
            .map_or_else(|| "null".to_owned(), PactValue::to_stable_json)
        )
      })
      .collect();
    crate::outln!("[{}]", entries.join(","));
    return Ok(());
  }
  if ui::is_rich_tty() {
    print_rich_balance(&args.account, &found);
    return Ok(());
  }
  for a in &found {
    match &a.details {
      Some(PactValue::Object(o)) => {
        let field = |name: &str| {
          o.iter()
            .find(|(k, _)| &*k.0 == name)
            .map_or_else(String::new, |(_, v)| v.render_show())
        };
        crate::outln!("chain {}: {}  guard {}", a.chain, field("balance"), field("guard"));
      },
      Some(other) => crate::outln!("chain {}: {}", a.chain, other.render_show()),
      None => crate::outln!("chain {}: no account", a.chain),
    }
  }
  Ok(())
}

/// The operator of the network with its key, which the development
/// genesis holds: it pays when no other payer is given.
pub(crate) fn operator(network: &str) -> Result<Option<(String, SigningKey)>, String> {
  Ok(match FundSource::of(network).map_err(|e| e.to_string())? {
    Some(FundSource::Account { account, public, .. }) => ACCOUNTS
      .iter()
      .find(|a| a.public_key == public)
      .map(|a| (account, SigningKey::ed25519(a.secret_bytes()))),
    _ => None,
  })
}

fn report(action: &str, outcome: &Outcome, json: bool) -> Result<(), String> {
  let results = match outcome {
    Outcome::Result(r) => vec![r],
    Outcome::CrossChain { start, finish } => vec![start, finish],
    Outcome::Accounts(_) => Vec::new(),
  };
  let mut rendered = Vec::with_capacity(results.len());
  for r in &results {
    let value = match &r.result {
      PactResult::Success(v) => v.render_show(),
      PactResult::Failure(e) => return Err(e.message.clone()),
    };
    rendered.push((*r, value));
  }
  if json {
    for (r, _) in &rendered {
      crate::outln!("{}", r.to_json());
    }
    return Ok(());
  }
  if ui::is_rich_tty() {
    match rendered.as_slice() {
      [(r, value)] => {
        crate::outln!("{}  {}  {value}", ui::success(action), ui::dim(&r.req_key.to_text()));
      },
      [(start, start_val), (finish, finish_val)] => {
        crate::outln!("{}", ui::success(action));
        ui::print_kv(
          "Start",
          &format!("{}  {start_val}", ui::dim(&start.req_key.to_text())),
          8,
        );
        ui::print_kv(
          "Finish",
          &format!("{}  {finish_val}", ui::dim(&finish.req_key.to_text())),
          8,
        );
      },
      _ => {
        for (r, value) in &rendered {
          crate::outln!("{}  {}  {value}", ui::success(action), ui::dim(&r.req_key.to_text()));
        }
      },
    }
    return Ok(());
  }
  for (r, value) in &rendered {
    crate::outln!("{}  {value}", r.req_key.to_text());
  }
  Ok(())
}

fn create(args: &CreateArgs) -> Result<(), String> {
  let mut t = target(&args.network)?;
  let cx = Context::new(&t.id);
  let key = signer(&args.signer)?;
  let (payer, key) = match (&args.payer, key) {
    (Some(payer), key) => (payer.clone(), required(key)?),
    (None, Some(key)) => (key.account(), key),
    (None, None) => operator(&t.id)?.ok_or("give the gas payer: --payer ACCOUNT with a signer")?,
  };
  let public = key.signer_key();
  let mut flow = create_account(
    &cx,
    ChainId(args.chain),
    &args.account,
    keyset(&args.guard_keys),
    (&payer, &public),
    vec![key],
    now_ms(),
  )
  .map_err(|e| e.to_string())?;
  let outcome = run_flow(&mut flow, &mut t.api).map_err(|e| e.to_string())?;
  let action = format!("created {} on chain {}", args.account, args.chain);
  report(&action, &outcome, args.network.json)
}

fn transfer_command(args: &TransferArgs) -> Result<(), AccountFailure> {
  let mut t = target(&args.network)?;
  let cx = Context::new(&t.id);
  let key = signer(&args.signer)?;
  let payer = || -> Result<ContinuationPayer, String> {
    if let Some(station) = ContinuationPayer::station(&t.id) {
      return Ok(station);
    }
    let (account, key) =
      operator(&t.id)?.ok_or("this network has no cross-chain gas station; it cannot finish the transfer")?;
    Ok(ContinuationPayer::Account {
      account,
      public: key.signer_key(),
      keys: vec![key],
    })
  };
  if let Some(state) = &args.resume {
    let state = CrossChainState::from_json(state).map_err(|e| e.to_string())?;
    let mut flow = CrossChain::resume(&cx, state, payer()?, now_ms()).map_err(|e| e.to_string())?;
    return cross_chain("resumed cross-chain transfer", &mut flow, &mut t.api, args.network.json);
  }
  let (Some(from), Some(to), Some(text), Some(chain)) = (&args.from, &args.to, &args.amount, args.chain) else {
    return Err("give FROM, TO, AMOUNT and --chain".to_owned().into());
  };
  let key = required(key)?;
  let public = key.signer_key();
  let to_guard = keyset(&args.to_guard_keys);
  let spec = Transfer {
    from,
    public: &public,
    to,
    to_guard: to_guard.clone(),
    amount: amount(text)?,
  };
  match args.to_chain {
    Some(target_chain) if target_chain != chain => {
      let to_guard = Some(pactbox_accounts::guard_for(to, to_guard).map_err(|e| e.to_string())?);
      let spec = Transfer { to_guard, ..spec };
      let mut flow = CrossChain::start(
        &cx,
        ChainId(chain),
        ChainId(target_chain),
        spec,
        payer()?,
        vec![key],
        now_ms(),
      )
      .map_err(|e| e.to_string())?;
      let action = format!("transferred {text} KDA from {from} (chain {chain}) to {to} (chain {target_chain})");
      cross_chain(&action, &mut flow, &mut t.api, args.network.json)
    },
    _ => {
      let mut flow = transfer(&cx, ChainId(chain), spec, vec![key], now_ms()).map_err(|e| e.to_string())?;
      let outcome = run_flow(&mut flow, &mut t.api).map_err(|e| e.to_string())?;
      let action = format!("transferred {text} KDA from {from} to {to} on chain {chain}");
      report(&action, &outcome, args.network.json).map_err(Into::into)
    },
  }
}

/// Runs a cross-chain transfer, and on failure prints the state to resume
/// it from, unless it is past resuming.
fn cross_chain(action: &str, flow: &mut CrossChain, api: &mut NodeApi, json: bool) -> Result<(), AccountFailure> {
  match run_flow(flow, api) {
    Ok(outcome) => report(action, &outcome, json).map_err(Into::into),
    Err(e @ AccountError::Expired(_)) => Err(AccountFailure::Message(e.to_string())),
    Err(e) => {
      let cmd = format!("pact account transfer --resume '{}'", flow.state().to_json());
      if ui::is_rich_tty() {
        ui::print_error_with_try(&e.to_string(), &[("resume", &cmd)]);
        Err(AccountFailure::Reported)
      } else {
        eprintln!("resume with: {cmd}");
        Err(AccountFailure::Message(e.to_string()))
      }
    },
  }
}

fn fund_command(args: &FundArgs) -> Result<(), String> {
  let mut t = target(&args.network)?;
  let cx = Context::new(&t.id);
  let key = signer(&args.signer)?;
  let (source, keys) = match (&args.from, key) {
    (Some(from), key) => {
      let key = required(key)?;
      (
        FundSource::Account {
          account: from.clone(),
          public: key.signer_key(),
          keys: Vec::new(),
        },
        Some(key),
      )
    },
    (None, _) => match operator(&t.id)? {
      Some((account, key)) => (
        FundSource::Account {
          account,
          public: key.signer_key(),
          keys: vec![key],
        },
        None,
      ),
      None => (
        FundSource::of(&t.id)
          .map_err(|e| e.to_string())?
          .ok_or_else(|| format!("network {} offers no funds; fund from an account with --from", t.id))?,
        None,
      ),
    },
  };
  let mut flow = fund(
    &cx,
    ChainId(args.chain),
    source,
    &args.account,
    keyset(&args.guard_keys),
    amount(&args.amount)?,
    now_ms(),
  )
  .map_err(|e| e.to_string())?;
  let outcome = drive(&mut flow, &mut t.api, &mut |data: &SigData| {
    let mut data = data.clone();
    match &keys {
      Some(key) => {
        data.add_sig(key);
        Ok(data)
      },
      None => Err("no key to sign with".to_owned()),
    }
  })
  .map_err(|e| e.to_string())?;
  let action = format!(
    "funded {} with {} KDA on chain {}",
    args.account, args.amount, args.chain
  );
  report(&action, &outcome, args.network.json)
}

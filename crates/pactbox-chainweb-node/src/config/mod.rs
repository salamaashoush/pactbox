//! chainweb-node's configuration: its YAML (or JSON) configuration files,
//! read in the order given and each laid over the last, then its command
//! line flags over them, and `--print-config`, which prints the result in
//! chainweb-node's layout.
//!
//! The configuration is chainweb-node's whole tree, starting from what
//! chainweb-node 3.2.1 prints with no options (`defaults.yaml`). A key the
//! tree does not have is reported and left out. Of the keys it has, the
//! node acts on those listed in [`SUPPORTED`]; any other must keep
//! chainweb-node's default, and a configuration that changes one is
//! refused, naming it, since the node would not do what it says. Lists
//! chainweb-node accumulates across files (known peers, miners, log
//! filter rules) are appended to; everything else is replaced.
//!
//! The tree has keys of this node's own beside chainweb-node's ([`OWN`]):
//! when the in-node miner produces blocks, the indexer
//! (`chainweb.indexer`), and `chainweb.localTimeout`, which chainweb-node
//! adds after 3.2.1. `--print-config` prints them, and `GET /config`,
//! which answers in chainweb-node 3.2.1's format, leaves them out.

mod cli;
mod log;
mod providers;
mod ranges;

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::time::Duration;

use pactbox_api::{emit_yaml, parse_yaml};
use pactbox_chainweb_mempool::Limits;
use pactbox_chainweb_pact::{Miner, MiningPolicy};
use pactbox_chainweb_store::ForkPruning;
use pactbox_chainweb_sync::PeerInfo;
use pactbox_chainweb_version::ChainwebVersion;
use pactbox_num::Decimal;
use pactbox_value::json::Json;

use crate::provider::{PactChainConfig, PayloadProviders};

pub use cli::Overrides;
pub use log::{Color, Format, Handle, Level, Logging, Rule};
pub use providers::{PactEntry, PayloadProvidersConfig, ProviderEntry, known_chains};
pub use ranges::Ranges;

const DEFAULTS: &str = include_str!("defaults.yaml");

/// The keys the node acts on, by path.
pub const SUPPORTED: &[&str] = &[
  "chainweb.chainwebVersion",
  "chainweb.cuts.pruneChainDatabase",
  "chainweb.enableLocalTimeout",
  "chainweb.localTimeout",
  "chainweb.headerStream",
  "chainweb.mining.coordination.enabled",
  "chainweb.mining.coordination.limit",
  "chainweb.mining.coordination.miners",
  "chainweb.mining.coordination.payloadRefreshDelay",
  "chainweb.mining.coordination.targetForkOverride",
  "chainweb.mining.coordination.updateStreamLimit",
  "chainweb.mining.coordination.updateStreamTimeout",
  "chainweb.mining.nodeMining.enabled",
  "chainweb.mining.nodeMining.miner",
  "chainweb.mining.nodeMining.batchPeriod",
  "chainweb.mining.nodeMining.confirmations",
  "chainweb.mining.nodeMining.confirmationPeriod",
  "chainweb.mining.nodeMining.idlePeriod",
  "chainweb.mining.nodeMining.cooldown",
  "chainweb.reintroTxs",
  "chainweb.p2p.ignoreBootstrapNodes",
  "chainweb.p2p.maxPeerCount",
  "chainweb.p2p.maxSessionCount",
  "chainweb.p2p.sessionTimeout",
  "chainweb.p2p.peers",
  "chainweb.p2p.peer.hostaddress.hostname",
  "chainweb.p2p.peer.hostaddress.port",
  "chainweb.p2p.peer.interface",
  "chainweb.throttling.global",
  "chainweb.throttling.mempool",
  "chainweb.throttling.putPeer",
  "chainweb.mempoolP2p.enabled",
  "chainweb.mempoolP2p.configuration.maxSessionCount",
  "chainweb.mempoolP2p.configuration.pollInterval",
  "chainweb.mempoolP2p.configuration.sessionTimeout",
  "chainweb.gasLimitOfBlock",
  "chainweb.minGasPrice",
  "chainweb.reorgLimit",
  "chainweb.serviceApi.port",
  "chainweb.serviceApi.interface",
  "chainweb.backup.api.enabled",
  "chainweb.backup.directory",
  "chainweb.indexer.enabled",
  "chainweb.indexer.database",
  "chainweb.indexer.floor",
  "chainweb.indexer.rest",
  "chainweb.payloadProviders",
  "databaseDirectory",
  "logging.backend.color",
  "logging.backend.format",
  "logging.backend.handle",
  "logging.logger.log_level",
  "logging.filter.rules",
  "logging.filter.default",
];

/// Lists a later file adds to rather than replaces.
const ACCUMULATED: &[&str] = &[
  "chainweb.p2p.peers",
  "chainweb.mining.coordination.miners",
  "logging.filter.rules",
];

/// The node's configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
  pub version: String,
  pub database_directory: Option<PathBuf>,
  pub prune: ForkPruning,
  pub mining: Mining,
  /// Serve the header and block update streams.
  pub header_stream: bool,
  pub reintroduce: bool,
  pub p2p: P2p,
  pub throttling: Throttling,
  pub mempool_p2p: MempoolP2p,
  pub block_gas_limit: u64,
  pub min_gas_price: Decimal,
  pub reorg_limit: u64,
  pub local_timeout: LocalTimeout,
  pub service: Service,
  pub backup: Backup,
  pub indexer: Indexer,
  pub payload_providers: PayloadProvidersConfig,
  pub logging: Logging,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mining {
  pub enabled: bool,
  pub miners: Vec<Miner>,
  /// Work handed out and not solved, beyond which requests are refused.
  pub limit: usize,
  pub update_stream_limit: usize,
  pub update_stream_timeout: Duration,
  pub payload_refresh_delay: Duration,
  pub target_fork_override: bool,
  pub node: NodeMining,
}

/// chainweb-node's in-node mining, for testing networks: blocks for a
/// miner of its own, produced in the node as `policy` schedules them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeMining {
  pub enabled: bool,
  pub miner: Miner,
  pub policy: MiningPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct P2p {
  /// The host peers reach the node at; `None` for chainweb-node's
  /// `0.0.0.0`, which asks the peers.
  pub hostname: Option<String>,
  pub port: u16,
  pub interface: IpAddr,
  pub max_session_count: usize,
  pub max_peer_count: usize,
  pub session_timeout: Duration,
  pub peers: Vec<PeerInfo>,
  pub ignore_bootstrap_nodes: bool,
}

/// Requests a second, as Chainweb's throttles count them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Throttling {
  pub global: u32,
  pub put_peer: u32,
  pub mempool: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MempoolP2p {
  pub enabled: bool,
  pub max_session_count: usize,
  pub session_timeout: Duration,
  pub poll_interval: Duration,
}

/// The time limit on a `/local` call: off unless enabled, then
/// `micros`, which chainweb-node reads as an `Int64` and passes to
/// `timeout`, so a negative limit never stops a call and zero stops every
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTimeout {
  pub enabled: bool,
  pub micros: i64,
}

impl LocalTimeout {
  fn of(at: &At<'_>) -> Result<Self, String> {
    Ok(Self {
      enabled: at.bool("chainweb.enableLocalTimeout")?,
      micros: at.integer(LOCAL_TIMEOUT)?,
    })
  }

  /// The limit the node applies, if any.
  #[must_use]
  pub fn limit(&self) -> Option<Duration> {
    self.enabled.then(|| self.duration()).flatten()
  }

  /// The limit a chain enabling the timeout applies.
  #[must_use]
  pub fn duration(&self) -> Option<Duration> {
    u64::try_from(self.micros).ok().map(Duration::from_micros)
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Service {
  pub port: u16,
  pub interface: IpAddr,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
  pub api: bool,
  /// Where backups go; by default `backups` in the database directory.
  pub directory: Option<PathBuf>,
}

/// The indexer, which serves the Kadena GraphQL API and, when asked,
/// chainweb-data's endpoints on the service port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Indexer {
  pub enabled: bool,
  /// The index; by default `index.sqlite` in the database directory.
  pub database: Option<PathBuf>,
  /// The lowest height indexed; by default the `pact5` fork's.
  pub floor: Option<u64>,
  /// Serve chainweb-data's endpoints too.
  pub rest: bool,
}

/// A configuration that was read, and what reading it reported.
#[derive(Clone, Debug)]
pub struct Loaded {
  pub config: Config,
  /// The whole tree, in chainweb-node's layout.
  tree: Json,
  /// Keys chainweb-node does not have, which were left out.
  pub unknown: Vec<String>,
}

/// What chainweb-node's `GET /config` puts back to its defaults: the P2P
/// certificate and key, the miners, and the backup settings.
const HIDDEN: &[&str] = &[
  "chainweb.p2p.peer.certificateChain",
  "chainweb.p2p.peer.certificateChainFile",
  "chainweb.p2p.peer.key",
  "chainweb.p2p.peer.keyFile",
  "chainweb.mining.coordination.miners",
  "chainweb.mining.nodeMining.miner",
  "chainweb.backup",
];

/// The in-node miner's schedule, under `chainweb.mining.nodeMining`,
/// periods in microseconds as chainweb-node's `payloadRefreshDelay`.
const POLICY: [&str; 5] = [
  "chainweb.mining.nodeMining.batchPeriod",
  "chainweb.mining.nodeMining.confirmations",
  "chainweb.mining.nodeMining.confirmationPeriod",
  "chainweb.mining.nodeMining.idlePeriod",
  "chainweb.mining.nodeMining.cooldown",
];

/// The indexer.
const INDEXER: [&str; 4] = [
  "chainweb.indexer.enabled",
  "chainweb.indexer.database",
  "chainweb.indexer.floor",
  "chainweb.indexer.rest",
];

/// A `/local` call's time limit in microseconds, used once
/// `chainweb.enableLocalTimeout` is set; chainweb-node 3.2.1 has it fixed
/// at two seconds.
const LOCAL_TIMEOUT: &str = "chainweb.localTimeout";

/// `chainweb.payloadProviders` (Chainweb Revolution branch).
const PAYLOAD_PROVIDERS: &str = "chainweb.payloadProviders";

/// The keys of this node's own: the in-node miner's schedule, the
/// indexer, the local timeout, and the Revolution payload providers.
pub const OWN: &[&str] = &[
  POLICY[0],
  POLICY[1],
  POLICY[2],
  POLICY[3],
  POLICY[4],
  INDEXER[0],
  INDEXER[1],
  INDEXER[2],
  INDEXER[3],
  LOCAL_TIMEOUT,
  PAYLOAD_PROVIDERS,
];

/// The tree the node starts from: chainweb-node's, with the node's own
/// keys at their defaults.
fn defaults() -> Json {
  let mut tree = parse_yaml(DEFAULTS).unwrap_or(Json::Null);
  write_policy(&mut tree, &MiningPolicy::devnet());
  set(&mut tree, "chainweb.indexer", Json::Object(BTreeMap::new()));
  let [enabled, database, floor, rest] = INDEXER;
  set(&mut tree, enabled, Json::Bool(false));
  set(&mut tree, database, Json::Null);
  set(&mut tree, floor, Json::Null);
  set(&mut tree, rest, Json::Bool(false));
  set(&mut tree, LOCAL_TIMEOUT, number(&2_000_000));
  set(&mut tree, PAYLOAD_PROVIDERS, Json::Object(BTreeMap::new()));
  tree
}

fn write_policy(tree: &mut Json, policy: &MiningPolicy) {
  let micros = |d: Duration| number(&d.as_micros());
  let [batch, confirmations, confirmation_period, idle, cooldown] = POLICY;
  set(tree, batch, micros(policy.batch_period));
  set(tree, confirmations, number(&policy.confirmations));
  set(tree, confirmation_period, micros(policy.confirmation_period));
  set(tree, idle, micros(policy.idle_period));
  set(tree, cooldown, micros(policy.cooldown));
}

fn join(path: &[String]) -> String {
  path.join(".")
}

fn get<'a>(tree: &'a Json, path: &str) -> Option<&'a Json> {
  path.split('.').try_fold(tree, |at, key| at.get(key))
}

fn remove(tree: &mut Json, path: &str) {
  let Some((parent, key)) = path.rsplit_once('.') else {
    return;
  };
  if let Some(Json::Object(o)) = parent.split('.').try_fold(tree, |at, key| match at {
    Json::Object(o) => o.get_mut(key),
    _ => None,
  }) {
    o.remove(key);
  }
}

fn set(tree: &mut Json, path: &str, value: Json) {
  let mut at = tree;
  for key in path.split('.') {
    let Json::Object(o) = at else {
      return;
    };
    at = o.entry(key.to_owned()).or_insert(Json::Null);
  }
  *at = value;
}

/// Lays `from` over `into` where `defaults` has keys, recording the keys
/// it does not have.
fn merge(into: &mut Json, from: &Json, defaults: &Json, path: &mut Vec<String>, unknown: &mut Vec<String>) {
  let (Json::Object(into), Json::Object(from), Json::Object(defaults)) = (into, from, defaults) else {
    return;
  };
  for (key, value) in from {
    path.push(key.clone());
    match (defaults.get(key), into.get_mut(key)) {
      (None, _) | (_, None) => unknown.push(join(path)),
      (Some(d @ Json::Object(o)), Some(slot)) if !o.is_empty() && matches!(value, Json::Object(_)) => {
        merge(slot, value, d, path, unknown);
      },
      (Some(_), Some(slot)) if join(path) == PAYLOAD_PROVIDERS && matches!(value, Json::Object(_)) => {
        PayloadProvidersConfig::merge_json(slot, value);
      },
      (Some(_), Some(slot)) => match (ACCUMULATED.contains(&join(path).as_str()), slot, value) {
        (true, Json::Array(old), Json::Array(new)) => {
          let mut joined = new.clone();
          joined.append(old);
          *old = joined;
        },
        (_, slot, value) => *slot = value.clone(),
      },
    }
    path.pop();
  }
}

/// The keys under `tree` that differ from `defaults` and the node does
/// not act on.
fn unsupported(tree: &Json, defaults: &Json, path: &mut Vec<String>, found: &mut Vec<String>) {
  let here = join(path);
  if SUPPORTED.contains(&here.as_str()) {
    return;
  }
  match (tree, defaults) {
    (Json::Object(t), Json::Object(d)) if !d.is_empty() => {
      for (key, value) in t {
        if let Some(default) = d.get(key) {
          path.push(key.clone());
          unsupported(value, default, path, found);
          path.pop();
        }
      }
    },
    _ if !same(tree, defaults) => found.push(here),
    _ => {},
  }
}

/// Numbers as aeson writes a `Scientific`, where the YAML has Haskell's
/// `show` of a `Double` (`50.0` becomes `50`).
fn aeson_numbers(json: &mut Json) {
  match json {
    Json::Number(n) => {
      if let Some(d) = Decimal::read_haskell(n) {
        let mut text = String::new();
        pactbox_value::json::number(&mut text, &d);
        *n = text;
      }
    },
    Json::Array(items) => items.iter_mut().for_each(aeson_numbers),
    Json::Object(members) => members.values_mut().for_each(aeson_numbers),
    Json::Null | Json::Bool(_) | Json::String(_) => {},
  }
}

/// Equal as configuration values: numbers by their value.
fn same(a: &Json, b: &Json) -> bool {
  match (a, b) {
    (Json::Number(x), Json::Number(y)) => {
      x == y
        || matches!((Decimal::read_haskell(x), Decimal::read_haskell(y)), (Some(x), Some(y)) if x.normalize() == y.normalize())
    },
    (Json::Array(x), Json::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b)),
    (Json::Object(x), Json::Object(y)) => {
      x.len() == y.len() && x.iter().zip(y).all(|((k, a), (l, b))| k == l && same(a, b))
    },
    _ => a == b,
  }
}

impl Loaded {
  /// chainweb-node's defaults with `files`' texts laid over them in turn.
  ///
  /// # Errors
  ///
  /// A file that is not YAML, a value of the wrong type, or a key the node
  /// does not act on set to other than chainweb-node's default.
  pub fn read(files: &[(String, String)]) -> Result<Self, String> {
    let defaults = defaults();
    let mut tree = defaults.clone();
    let mut unknown = Vec::new();
    for (name, text) in files {
      let file = parse_yaml(text).map_err(|e| format!("{name}: {e}"))?;
      if !matches!(file, Json::Object(_)) {
        return Err(format!("{name}: a configuration is an object"));
      }
      merge(&mut tree, &file, &defaults, &mut Vec::new(), &mut unknown);
    }
    let mut found = Vec::new();
    unsupported(&tree, &defaults, &mut Vec::new(), &mut found);
    if !found.is_empty() {
      return Err(format!(
        "not supported other than at chainweb-node's default: {}",
        found.join(", ")
      ));
    }
    let config = Config::of(&tree)?;
    Ok(Self { config, tree, unknown })
  }

  /// The files `overrides` names laid over chainweb-node's defaults, then
  /// its flags.
  ///
  /// # Errors
  ///
  /// A file that cannot be read, or as [`Loaded::read`] and
  /// [`Overrides::apply`].
  pub fn load(overrides: &Overrides) -> Result<Self, String> {
    let files = overrides
      .config_files
      .iter()
      .map(|f| {
        std::fs::read_to_string(f)
          .map(|text| (f.display().to_string(), text))
          .map_err(|e| format!("{}: {e}", f.display()))
      })
      .collect::<Result<Vec<_>, _>>()?;
    let mut loaded = Self::read(&files)?;
    overrides.apply(&mut loaded.config)?;
    Ok(loaded)
  }

  /// The configuration in chainweb-node's layout, as YAML.
  #[must_use]
  pub fn print(&self) -> String {
    emit_yaml(&self.effective())
  }

  /// The configuration as the P2P API's `GET /config` answers it:
  /// chainweb-node's `chainweb` section as JSON, numbers as aeson writes
  /// them, with what chainweb-node hides set as it sets it.
  #[must_use]
  pub fn published(&self) -> String {
    let mut tree = self.effective();
    let defaults = defaults();
    for path in HIDDEN {
      if let Some(default) = get(&defaults, path) {
        set(&mut tree, path, default.clone());
      }
    }
    set(&mut tree, "chainweb.serviceApi.port", Json::Number("0".to_owned()));
    set(
      &mut tree,
      "chainweb.serviceApi.interface",
      Json::String("invalid".to_owned()),
    );
    for path in OWN {
      remove(&mut tree, path);
      if let Some((parent, _)) = path.rsplit_once('.')
        && matches!(get(&tree, parent), Some(Json::Object(o)) if o.is_empty())
      {
        remove(&mut tree, parent);
      }
    }
    let mut chainweb = get(&tree, "chainweb").cloned().unwrap_or(Json::Null);
    aeson_numbers(&mut chainweb);
    chainweb.encode()
  }

  fn effective(&self) -> Json {
    let mut tree = self.tree.clone();
    self.config.write(&mut tree);
    tree
  }
}

/// Reads a typed value at a path of the tree.
struct At<'a> {
  tree: &'a Json,
}

impl At<'_> {
  fn json(&self, path: &str) -> Result<&Json, String> {
    get(self.tree, path).ok_or_else(|| format!("{path}: missing"))
  }

  fn bool(&self, path: &str) -> Result<bool, String> {
    match self.json(path)? {
      Json::Bool(b) => Ok(*b),
      _ => Err(format!("{path}: expected a boolean")),
    }
  }

  fn text(&self, path: &str) -> Result<String, String> {
    self
      .json(path)?
      .as_str()
      .map(str::to_owned)
      .ok_or_else(|| format!("{path}: expected a string"))
  }

  fn optional_text(&self, path: &str) -> Result<Option<String>, String> {
    match self.json(path)? {
      Json::Null => Ok(None),
      Json::String(s) => Ok(Some(s.clone())),
      _ => Err(format!("{path}: expected a string or null")),
    }
  }

  fn decimal(&self, path: &str) -> Result<Decimal, String> {
    match self.json(path)? {
      Json::Number(n) => Decimal::read_haskell(n).ok_or_else(|| format!("{path}: {n} is not a number")),
      _ => Err(format!("{path}: expected a number")),
    }
  }

  fn natural(&self, path: &str) -> Result<u64, String> {
    let d = self.decimal(path)?.normalize();
    if d.places() != 0 {
      return Err(format!("{path}: expected a whole number"));
    }
    d.mantissa()
      .to_i64()
      .and_then(|n| u64::try_from(n).ok())
      .ok_or_else(|| format!("{path}: out of range"))
  }

  fn integer(&self, path: &str) -> Result<i64, String> {
    let d = self.decimal(path)?.normalize();
    if d.places() != 0 {
      return Err(format!("{path}: expected a whole number"));
    }
    d.mantissa().to_i64().ok_or_else(|| format!("{path}: out of range"))
  }

  fn count<T: TryFrom<u64>>(&self, path: &str) -> Result<T, String> {
    T::try_from(self.natural(path)?).map_err(|_| format!("{path}: out of range"))
  }
}

/// A host preference as Chainweb's `interface` reads it: `*`, `*4` and
/// `!4` all IPv4 interfaces, `*6` and `!6` all IPv6 ones, `localhost`, or
/// an address.
///
/// # Errors
///
/// A host name, which the node does not resolve.
pub fn interface(text: &str) -> Result<IpAddr, String> {
  match text {
    "*" | "*4" | "!4" => Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
    "*6" | "!6" => Ok(IpAddr::V6(Ipv6Addr::UNSPECIFIED)),
    "localhost" => Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)),
    _ => text
      .parse()
      .map_err(|_| format!("interface {text}: a host name is not supported, only an address or *")),
  }
}

fn interface_text(ip: IpAddr) -> String {
  match ip {
    IpAddr::V4(v4) if v4.is_unspecified() => "*".to_owned(),
    IpAddr::V6(v6) if v6.is_unspecified() => "*6".to_owned(),
    ip => ip.to_string(),
  }
}

fn miner_of(json: &Json, path: &str) -> Result<Miner, String> {
  let text = |key: &str| {
    json
      .get(key)
      .and_then(Json::as_str)
      .map(str::to_owned)
      .ok_or_else(|| format!("{path}.{key}: expected a string"))
  };
  let keys = json
    .get("public-keys")
    .and_then(Json::as_array)
    .ok_or_else(|| format!("{path}.public-keys: expected a list"))?
    .iter()
    .map(|k| k.as_str().map(str::to_owned))
    .collect::<Option<Vec<_>>>()
    .ok_or_else(|| format!("{path}.public-keys: expected strings"))?;
  let mut miner = Miner::new(text("account")?, keys);
  miner.predicate = text("predicate")?;
  Ok(miner)
}

fn miner_json(m: &Miner) -> Json {
  Json::Object(
    [
      ("account".to_owned(), Json::String(m.account.clone())),
      ("predicate".to_owned(), Json::String(m.predicate.clone())),
      (
        "public-keys".to_owned(),
        Json::Array(m.public_keys.iter().cloned().map(Json::String).collect()),
      ),
    ]
    .into_iter()
    .collect(),
  )
}

fn number(n: &dyn std::fmt::Display) -> Json {
  Json::Number(n.to_string())
}

fn seconds(d: Duration) -> Json {
  number(&d.as_secs())
}

impl Config {
  /// What a Pact chain runs with where its `payloadProviders` entry is
  /// silent: the top-level keys of the same names.
  #[must_use]
  pub fn pact_defaults(&self) -> PactChainConfig {
    PactChainConfig {
      limits: Limits {
        block_gas_limit: self.block_gas_limit,
        min_gas_price: self.min_gas_price.clone(),
      },
      reintroduce: self.reintroduce,
      mempool_p2p: self.mempool_p2p.enabled,
      local_timeout: self.local_timeout.limit(),
    }
  }

  /// Every chain's provider on `version` as this configuration says.
  #[must_use]
  pub fn providers(&self, version: &ChainwebVersion) -> PayloadProviders {
    self
      .payload_providers
      .to_runtime(version, &self.pact_defaults(), self.local_timeout.duration())
  }
}

impl Config {
  /// chainweb-node's defaults.
  #[must_use]
  pub fn chainweb() -> Self {
    let defaults = defaults();
    Self::of(&defaults).unwrap_or_else(|e| unreachable!("chainweb-node's defaults read: {e}"))
  }

  fn of(tree: &Json) -> Result<Self, String> {
    let at = At { tree };
    let prune = match at.json("chainweb.cuts.pruneChainDatabase")? {
      Json::Bool(true) => ForkPruning::Headers,
      Json::Bool(false) => ForkPruning::None,
      Json::String(s) => s.parse()?,
      _ => return Err("chainweb.cuts.pruneChainDatabase: expected a string".to_owned()),
    };
    let miners = at
      .json("chainweb.mining.coordination.miners")?
      .as_array()
      .ok_or("chainweb.mining.coordination.miners: expected a list")?
      .iter()
      .enumerate()
      .map(|(i, m)| miner_of(m, &format!("chainweb.mining.coordination.miners[{i}]")))
      .collect::<Result<Vec<_>, _>>()?;
    let peers = at
      .json("chainweb.p2p.peers")?
      .as_array()
      .ok_or("chainweb.p2p.peers: expected a list")?
      .iter()
      .enumerate()
      .map(|(i, p)| PeerInfo::from_json(p).ok_or_else(|| format!("chainweb.p2p.peers[{i}]: not a peer info")))
      .collect::<Result<Vec<_>, _>>()?;
    let hostname = at.text("chainweb.p2p.peer.hostaddress.hostname")?;
    let rate = |path: &str| at.count::<u32>(path);
    Ok(Self {
      version: at.text("chainweb.chainwebVersion")?,
      database_directory: at.optional_text("databaseDirectory")?.map(PathBuf::from),
      prune,
      mining: Mining {
        enabled: at.bool("chainweb.mining.coordination.enabled")?,
        miners,
        limit: at.count("chainweb.mining.coordination.limit")?,
        update_stream_limit: at.count("chainweb.mining.coordination.updateStreamLimit")?,
        update_stream_timeout: Duration::from_secs(at.natural("chainweb.mining.coordination.updateStreamTimeout")?),
        payload_refresh_delay: Duration::from_micros(at.natural("chainweb.mining.coordination.payloadRefreshDelay")?),
        target_fork_override: at.bool("chainweb.mining.coordination.targetForkOverride")?,
        node: NodeMining {
          enabled: at.bool("chainweb.mining.nodeMining.enabled")?,
          miner: miner_of(
            at.json("chainweb.mining.nodeMining.miner")?,
            "chainweb.mining.nodeMining.miner",
          )?,
          policy: MiningPolicy {
            batch_period: Duration::from_micros(at.natural("chainweb.mining.nodeMining.batchPeriod")?),
            confirmations: at.natural("chainweb.mining.nodeMining.confirmations")?,
            confirmation_period: Duration::from_micros(at.natural("chainweb.mining.nodeMining.confirmationPeriod")?),
            idle_period: Duration::from_micros(at.natural("chainweb.mining.nodeMining.idlePeriod")?),
            cooldown: Duration::from_micros(at.natural("chainweb.mining.nodeMining.cooldown")?),
          },
        },
      },
      header_stream: at.bool("chainweb.headerStream")?,
      reintroduce: at.bool("chainweb.reintroTxs")?,
      p2p: P2p {
        hostname: (hostname != "0.0.0.0").then_some(hostname),
        port: at.count("chainweb.p2p.peer.hostaddress.port")?,
        interface: interface(&at.text("chainweb.p2p.peer.interface")?)?,
        max_session_count: at.count("chainweb.p2p.maxSessionCount")?,
        max_peer_count: at.count("chainweb.p2p.maxPeerCount")?,
        session_timeout: Duration::from_secs(at.natural("chainweb.p2p.sessionTimeout")?),
        peers,
        ignore_bootstrap_nodes: at.bool("chainweb.p2p.ignoreBootstrapNodes")?,
      },
      throttling: Throttling {
        global: rate("chainweb.throttling.global")?,
        put_peer: rate("chainweb.throttling.putPeer")?,
        mempool: rate("chainweb.throttling.mempool")?,
      },
      mempool_p2p: MempoolP2p {
        enabled: at.bool("chainweb.mempoolP2p.enabled")?,
        max_session_count: at.count("chainweb.mempoolP2p.configuration.maxSessionCount")?,
        session_timeout: Duration::from_secs(at.natural("chainweb.mempoolP2p.configuration.sessionTimeout")?),
        poll_interval: Duration::from_secs(at.natural("chainweb.mempoolP2p.configuration.pollInterval")?),
      },
      block_gas_limit: at.natural("chainweb.gasLimitOfBlock")?,
      min_gas_price: at.decimal("chainweb.minGasPrice")?,
      reorg_limit: at.natural("chainweb.reorgLimit")?,
      local_timeout: LocalTimeout::of(&at)?,
      service: Service {
        port: at.count("chainweb.serviceApi.port")?,
        interface: interface(&at.text("chainweb.serviceApi.interface")?)?,
      },
      backup: Backup {
        api: at.bool("chainweb.backup.api.enabled")?,
        directory: at.optional_text("chainweb.backup.directory")?.map(PathBuf::from),
      },
      indexer: Indexer {
        enabled: at.bool("chainweb.indexer.enabled")?,
        database: at.optional_text("chainweb.indexer.database")?.map(PathBuf::from),
        floor: match at.json("chainweb.indexer.floor")? {
          Json::Null => None,
          _ => Some(at.natural("chainweb.indexer.floor")?),
        },
        rest: at.bool("chainweb.indexer.rest")?,
      },
      payload_providers: PayloadProvidersConfig::parse(at.json(PAYLOAD_PROVIDERS)?)?,
      logging: Logging::of(tree)?,
    })
  }

  /// Writes the supported keys into `tree`.
  fn write(&self, tree: &mut Json) {
    let path_text = |p: &Option<PathBuf>| p.as_ref().map_or(Json::Null, |p| Json::String(p.display().to_string()));
    let mut put = |path: &str, value: Json| set(tree, path, value);
    put("chainweb.chainwebVersion", Json::String(self.version.clone()));
    put("databaseDirectory", path_text(&self.database_directory));
    put("chainweb.cuts.pruneChainDatabase", Json::String(self.prune.to_string()));
    let m = &self.mining;
    put("chainweb.mining.coordination.enabled", Json::Bool(m.enabled));
    put(
      "chainweb.mining.coordination.miners",
      Json::Array(m.miners.iter().map(miner_json).collect()),
    );
    put("chainweb.mining.coordination.limit", number(&m.limit));
    put(
      "chainweb.mining.coordination.updateStreamLimit",
      number(&m.update_stream_limit),
    );
    put(
      "chainweb.mining.coordination.updateStreamTimeout",
      seconds(m.update_stream_timeout),
    );
    put(
      "chainweb.mining.coordination.payloadRefreshDelay",
      number(&m.payload_refresh_delay.as_micros()),
    );
    put(
      "chainweb.mining.coordination.targetForkOverride",
      Json::Bool(m.target_fork_override),
    );
    put("chainweb.mining.nodeMining.enabled", Json::Bool(m.node.enabled));
    put("chainweb.mining.nodeMining.miner", miner_json(&m.node.miner));
    put("chainweb.headerStream", Json::Bool(self.header_stream));
    put("chainweb.reintroTxs", Json::Bool(self.reintroduce));
    let p = &self.p2p;
    put(
      "chainweb.p2p.peer.hostaddress.hostname",
      Json::String(p.hostname.clone().unwrap_or_else(|| "0.0.0.0".to_owned())),
    );
    put("chainweb.p2p.peer.hostaddress.port", number(&p.port));
    put("chainweb.p2p.peer.interface", Json::String(interface_text(p.interface)));
    put("chainweb.p2p.maxSessionCount", number(&p.max_session_count));
    put("chainweb.p2p.maxPeerCount", number(&p.max_peer_count));
    put("chainweb.p2p.sessionTimeout", seconds(p.session_timeout));
    put(
      "chainweb.p2p.peers",
      Json::Array(p.peers.iter().filter_map(|i| Json::parse(&i.to_json())).collect()),
    );
    put(
      "chainweb.p2p.ignoreBootstrapNodes",
      Json::Bool(p.ignore_bootstrap_nodes),
    );
    let t = &self.throttling;
    put("chainweb.throttling.global", Json::Number(format!("{}.0", t.global)));
    put("chainweb.throttling.mempool", Json::Number(format!("{}.0", t.mempool)));
    put("chainweb.throttling.putPeer", number(&t.put_peer));
    let mp = &self.mempool_p2p;
    put("chainweb.mempoolP2p.enabled", Json::Bool(mp.enabled));
    put(
      "chainweb.mempoolP2p.configuration.maxSessionCount",
      number(&mp.max_session_count),
    );
    put(
      "chainweb.mempoolP2p.configuration.sessionTimeout",
      seconds(mp.session_timeout),
    );
    put(
      "chainweb.mempoolP2p.configuration.pollInterval",
      seconds(mp.poll_interval),
    );
    put("chainweb.gasLimitOfBlock", number(&self.block_gas_limit));
    let mut price = String::new();
    pactbox_value::json::number(&mut price, &self.min_gas_price);
    put("chainweb.minGasPrice", Json::Number(price));
    put("chainweb.reorgLimit", number(&self.reorg_limit));
    put("chainweb.enableLocalTimeout", Json::Bool(self.local_timeout.enabled));
    put(LOCAL_TIMEOUT, number(&self.local_timeout.micros));
    put("chainweb.serviceApi.port", number(&self.service.port));
    put(
      "chainweb.serviceApi.interface",
      Json::String(interface_text(self.service.interface)),
    );
    put("chainweb.backup.api.enabled", Json::Bool(self.backup.api));
    put("chainweb.backup.directory", path_text(&self.backup.directory));
    put("chainweb.indexer.enabled", Json::Bool(self.indexer.enabled));
    put("chainweb.indexer.database", path_text(&self.indexer.database));
    put(
      "chainweb.indexer.floor",
      self.indexer.floor.as_ref().map_or(Json::Null, |f| number(f)),
    );
    put("chainweb.indexer.rest", Json::Bool(self.indexer.rest));
    self.logging.write(&mut put);
    if self.payload_providers.is_default() {
      remove(tree, PAYLOAD_PROVIDERS);
    } else {
      set(tree, PAYLOAD_PROVIDERS, self.payload_providers.to_json());
    }
    write_policy(tree, &self.mining.node.policy);
  }
}

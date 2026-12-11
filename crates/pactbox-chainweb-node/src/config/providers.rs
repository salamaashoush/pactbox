//! `chainweb.payloadProviders`: which provider runs each chain and how.
//!
//! Two shapes are read, so a configuration for either upstream release
//! works unchanged:
//!
//! - the Revolution branch's (`bad4d1ae`): `default` for the Minimal
//!   provider and `chain-<c>` entries (`type: pact` or `type: evm`), a
//!   later file's entry merged field by field into an earlier one;
//! - PR #52's ranges: `'*'`, `0-19`, `20-`, `-19`, `5` or unions such as
//!   `0-11,13-`, each `{type: pact|evm|minimal, ...}` parsed against the
//!   provider's defaults, a later file's entries replacing an earlier
//!   one's on the chains they name, and within one object the first
//!   matching key in key order winning, as upstream reads them.
//!
//! A `chain-<c>` entry wins over a range naming the same chain. `null`
//! under either kind of key leaves a chain without a provider, whatever
//! its kind. With no entry, a Pact chain runs Pact with the top-level
//! `chainweb` keys of the same names (3.2.1's), a Minimal chain runs the
//! Minimal provider, and an EVM chain, which needs an engine, runs none.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::str::FromStr;

use pactbox_chainweb_evm::{Address, JwtSecret, ValidationPolicy};
use pactbox_chainweb_provider::MinimalConfig;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_num::Decimal;
use pactbox_value::json::Json;

use super::ranges::Ranges;
use crate::provider::{EvmChainConfig, PactChainConfig, PayloadProviders};

/// A Pact provider entry under upstream's keys; a key left out takes the
/// node's top-level value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PactEntry {
  pub reintro_txs: Option<bool>,
  pub mempool_p2p: Option<bool>,
  pub gas_limit_of_block: Option<u64>,
  pub min_gas_price: Option<Decimal>,
  pub enable_local_timeout: Option<bool>,
}

impl PactEntry {
  /// The chain's configuration, the node's own where the entry is silent.
  #[must_use]
  pub fn over(&self, node: &PactChainConfig, local_timeout: Option<std::time::Duration>) -> PactChainConfig {
    let mut c = node.clone();
    if let Some(v) = self.reintro_txs {
      c.reintroduce = v;
    }
    if let Some(v) = self.mempool_p2p {
      c.mempool_p2p = v;
    }
    if let Some(v) = self.gas_limit_of_block {
      c.limits.block_gas_limit = v;
    }
    if let Some(v) = &self.min_gas_price {
      c.limits.min_gas_price = v.clone();
    }
    if let Some(v) = self.enable_local_timeout {
      c.local_timeout = if v { local_timeout } else { None };
    }
    c
  }
}

/// One entry of `payloadProviders`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProviderEntry {
  Pact(PactEntry),
  Minimal(MinimalConfig),
  Evm(EvmChainConfig),
  /// `null`: no provider.
  Disabled,
}

impl ProviderEntry {
  fn name(&self) -> &'static str {
    match self {
      Self::Pact(_) => "Pact",
      Self::Minimal(_) => "Minimal",
      Self::Evm(_) => "EVM",
      Self::Disabled => "none",
    }
  }

  fn fits(&self, kind: Option<ProviderKind>) -> bool {
    matches!(
      (self, kind),
      (Self::Disabled, _)
        | (Self::Pact(_), Some(ProviderKind::Pact))
        | (Self::Minimal(_), Some(ProviderKind::Minimal))
        | (Self::Evm(_), Some(ProviderKind::Evm { .. }))
    )
  }
}

/// chainweb-node's `show` of a version's provider type, which its
/// validation message prints.
fn expected(kind: Option<ProviderKind>) -> String {
  match kind {
    Some(ProviderKind::Pact) => "PactProvider".to_owned(),
    Some(ProviderKind::Minimal) => "MinimalProvider".to_owned(),
    Some(ProviderKind::Evm { chain_id }) => format!("EvmProvider {chain_id}"),
    None => "no provider".to_owned(),
  }
}

/// `chainweb.payloadProviders` configuration subtree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PayloadProvidersConfig {
  /// `default`: the Minimal provider of a Minimal chain no entry names.
  pub minimal: MinimalConfig,
  /// `chain-<c>` EVM entries.
  pub evm: BTreeMap<ChainId, EvmChainConfig>,
  /// `chain-<c>` Pact entries.
  pub pact: BTreeMap<ChainId, PactEntry>,
  /// Range-keyed entries in key order.
  pub ranges: Vec<(Ranges, ProviderEntry)>,
  /// Chains left without a provider: `chain-<c>: null` and
  /// `--disable-chain-<c>`.
  pub disabled: BTreeSet<ChainId>,
}

impl PayloadProvidersConfig {
  #[must_use]
  pub fn is_default(&self) -> bool {
    self.minimal == MinimalConfig::default()
      && self.evm.is_empty()
      && self.pact.is_empty()
      && self.ranges.is_empty()
      && self.disabled.is_empty()
  }

  /// The entry naming `chain`, if any.
  #[must_use]
  pub fn entry(&self, chain: ChainId) -> Option<ProviderEntry> {
    if self.disabled.contains(&chain) {
      return Some(ProviderEntry::Disabled);
    }
    if let Some(p) = self.pact.get(&chain) {
      return Some(ProviderEntry::Pact(p.clone()));
    }
    if let Some(e) = self.evm.get(&chain) {
      return Some(ProviderEntry::Evm(e.clone()));
    }
    self
      .ranges
      .iter()
      .find(|(r, _)| r.contains(chain))
      .map(|(_, e)| e.clone())
  }

  /// Each chain of `version` and its provider: every chain the version
  /// defines runs, Pact chains with `pact` where their entry is silent,
  /// except EVM chains with no engine configured and Pact chains with no
  /// genesis payload to start from and no entry of their own.
  #[must_use]
  pub fn to_runtime(
    &self,
    version: &ChainwebVersion,
    pact: &PactChainConfig,
    local_timeout: Option<std::time::Duration>,
  ) -> PayloadProviders {
    let mut out = PayloadProviders {
      minimal: self.minimal.clone(),
      ..PayloadProviders::default()
    };
    let mut pact_chains = BTreeMap::new();
    for chain in version.graph.chains() {
      match self.entry(chain) {
        Some(ProviderEntry::Disabled) => {
          out.disabled.insert(chain);
        },
        Some(ProviderEntry::Pact(e)) => {
          pact_chains.insert(chain, e.over(pact, local_timeout));
        },
        Some(ProviderEntry::Minimal(m)) => {
          out.minimal_chains.insert(chain, m);
        },
        Some(ProviderEntry::Evm(e)) => {
          out.evm.insert(chain, e);
        },
        None => {
          if version.provider(chain) == Some(ProviderKind::Pact)
            && pactbox_chainweb_genesis::genesis_payload_json(version, chain).is_some()
          {
            pact_chains.insert(chain, pact.clone());
          }
        },
      }
    }
    out.pact = Some(pact_chains);
    out
  }

  /// The EVM chains of `version` whose engine fetches block bodies from
  /// its own peers: an external engine, as upstream relies on, or
  /// embedded reth with devp2p.
  #[must_use]
  pub fn evm_backfill(&self, version: &ChainwebVersion) -> BTreeSet<ChainId> {
    version
      .graph
      .chains()
      .filter(
        |&c| matches!(self.entry(c), Some(ProviderEntry::Evm(e)) if e.engine_uri.is_some() || e.devp2p_port.is_some()),
      )
      .collect()
  }

  /// Checks every configured provider against `version`'s provider of the
  /// chain, as chainweb-node does.
  ///
  /// # Errors
  ///
  /// An entry of another kind than the version's provider of a chain it
  /// names, or a `chain-<c>` entry for a chain the version does not have.
  pub fn validate(&self, version: &ChainwebVersion) -> Result<(), String> {
    let wrong = |chain: ChainId, entry: &ProviderEntry| {
      format!(
        "Wrong payload provider type configuration for chain {chain}. Expected {} but found {}",
        expected(version.provider(chain)),
        entry.name()
      )
    };
    for (&chain, e) in &self.evm {
      let entry = ProviderEntry::Evm(e.clone());
      if !version.graph.contains(chain) || !entry.fits(version.provider(chain)) {
        return Err(wrong(chain, &entry));
      }
    }
    for (&chain, p) in &self.pact {
      let entry = ProviderEntry::Pact(p.clone());
      if !version.graph.contains(chain) || !entry.fits(version.provider(chain)) {
        return Err(wrong(chain, &entry));
      }
    }
    for chain in version.graph.chains() {
      if let Some(entry) = self.entry(chain)
        && !entry.fits(version.provider(chain))
      {
        return Err(wrong(chain, &entry));
      }
    }
    let overlap = self
      .ranges
      .iter()
      .enumerate()
      .any(|(i, (a, _))| self.ranges[i + 1..].iter().any(|(b, _)| a.minus(b) != *a));
    if overlap {
      tracing::warn!(target: "config", "Overlapping Payload providers ranges: not fatal. Check config again though");
    }
    Ok(())
  }

  /// Parses the `chainweb.payloadProviders` JSON object.
  ///
  /// # Errors
  ///
  /// Invalid chain keys, unknown provider types, or malformed field values.
  pub(super) fn parse(json: &Json) -> Result<Self, String> {
    let Json::Object(map) = json else {
      return Err("chainweb.payloadProviders: expected an object".to_owned());
    };
    let mut out = Self::default();
    for (key, value) in map {
      if key == "default" {
        parse_minimal(&mut out.minimal, value)?;
        continue;
      }
      if !key.starts_with("chain-") {
        let ranges = Ranges::parse(key).map_err(|_| format!("failed to parse chain key: \"{key}\""))?;
        out.ranges.push((ranges, parse_range_entry(value, key)?));
        continue;
      }
      let chain = parse_chain_key(key)?;
      if matches!(value, Json::Null) {
        out.evm.remove(&chain);
        out.pact.remove(&chain);
        out.disabled.insert(chain);
        continue;
      }
      let Json::Object(entry) = value else {
        return Err(format!("chainweb.payloadProviders.{key}: expected an object or null"));
      };
      let kind = entry
        .get("type")
        .and_then(Json::as_str)
        .ok_or_else(|| format!("chainweb.payloadProviders.{key}.type: expected a string"))?;
      match kind {
        "evm" => {
          let mut cfg = out.evm.get(&chain).cloned().unwrap_or_default();
          parse_evm_entry(&mut cfg, entry, key)?;
          out.evm.insert(chain, cfg);
        },
        "pact" => {
          out.pact.insert(chain, parse_pact_entry(entry, key)?);
        },
        other => {
          return Err(format!("unknown payload provider type: \"{other}\""));
        },
      }
    }
    Ok(out)
  }

  /// Writes `chainweb.payloadProviders` into `tree` when non-default.
  pub(super) fn to_json(&self) -> Json {
    let mut map = BTreeMap::new();
    map.insert("default".to_owned(), minimal_json(&self.minimal, false));
    for (chain, cfg) in &self.evm {
      map.insert(format!("chain-{}", chain.0), evm_json(cfg));
    }
    for (chain, entry) in &self.pact {
      map.insert(format!("chain-{}", chain.0), pact_json(entry));
    }
    for chain in &self.disabled {
      map.insert(format!("chain-{}", chain.0), Json::Null);
    }
    for (ranges, entry) in &self.ranges {
      let value = match entry {
        ProviderEntry::Pact(p) => pact_json(p),
        ProviderEntry::Minimal(m) => minimal_json(m, true),
        ProviderEntry::Evm(e) => evm_json(e),
        ProviderEntry::Disabled => Json::Null,
      };
      map.entry(ranges.to_string()).or_insert(value);
    }
    Json::Object(map)
  }

  /// Lays a later file's `payloadProviders` over an earlier one's: a
  /// `chain-<c>` object merges into the earlier one field by field, a
  /// range-keyed entry replaces the earlier entries on the chains it
  /// names, and `null` leaves a chain without a provider.
  pub(super) fn merge_json(into: &mut Json, from: &Json) {
    let (Json::Object(into), Json::Object(from)) = (into, from) else {
      return;
    };
    let covered = from
      .keys()
      .filter(|k| is_range_key(k))
      .filter_map(|k| Ranges::parse(k).ok())
      .fold(Ranges::default(), |all, r| all.union(&r));
    if !covered.is_empty() {
      let earlier: Vec<String> = into.keys().filter(|k| *k != "default").cloned().collect();
      for key in earlier {
        if is_range_key(&key) {
          let Ok(ranges) = Ranges::parse(&key) else { continue };
          let Some(value) = into.remove(&key) else { continue };
          let left = ranges.minus(&covered);
          if !left.is_empty() {
            into.entry(left.to_string()).or_insert(value);
          }
        } else if parse_chain_key(&key).is_ok_and(|c| covered.contains(c)) {
          into.remove(&key);
        }
      }
    }
    for (key, value) in from {
      if matches!(value, Json::Null) {
        into.insert(key.clone(), Json::Null);
        continue;
      }
      match (into.get_mut(key), value) {
        (Some(Json::Object(dst)), Json::Object(src)) if !is_range_key(key) => {
          for (k, v) in src {
            dst.insert(k.clone(), v.clone());
          }
        },
        _ => {
          into.insert(key.clone(), value.clone());
        },
      }
    }
  }

  /// Masks sensitive fields of `chainweb.payloadProviders` as chainweb-node's
  /// `GET /config` does: a Minimal provider's `redeemAccount`, EVM
  /// `engineJwtSecret` (as 64 zeros), and EVM `minerAddress` (`null`).
  pub fn mask_json(json: &mut Json) {
    let Json::Object(map) = json else { return };
    for (key, value) in map.iter_mut() {
      let Json::Object(entry) = value else { continue };
      let kind = entry.get("type").and_then(Json::as_str).map(str::to_owned);
      if key == "default" || kind.as_deref() == Some("minimal") {
        if entry.contains_key("redeemAccount") {
          entry.insert("redeemAccount".to_owned(), Json::String(String::new()));
        }
      } else if kind.as_deref() == Some("evm") {
        if entry.contains_key("engineJwtSecret") {
          entry.insert("engineJwtSecret".to_owned(), Json::String(JwtSecret::ZERO.to_hex()));
        }
        if entry.contains_key("minerAddress") {
          entry.insert("minerAddress".to_owned(), Json::Null);
        }
      }
    }
  }
}

/// The chains of every known network, each of which has a
/// `--disable-chain-<c>` flag, as chainweb-node has one from its lowest to
/// its highest known chain.
#[must_use]
pub fn known_chains() -> std::ops::RangeInclusive<u32> {
  let highest = [
    "mainnet01",
    "testnet04",
    "testnet06",
    "development",
    "recap-development",
    "evm-development",
    "evm-testnet",
  ]
  .into_iter()
  .filter_map(ChainwebVersion::by_name)
  .flat_map(|v| v.graph.chains().map(|c| c.0).collect::<Vec<_>>())
  .max()
  .unwrap_or(0);
  0..=highest
}

fn is_range_key(key: &str) -> bool {
  key != "default" && !key.starts_with("chain-")
}

fn parse_range_entry(value: &Json, key: &str) -> Result<ProviderEntry, String> {
  let Json::Object(entry) = value else {
    return match value {
      Json::Null => Ok(ProviderEntry::Disabled),
      _ => Err(format!("chainweb.payloadProviders.{key}: expected an object or null")),
    };
  };
  match entry.get("type").and_then(Json::as_str) {
    Some("pact") => Ok(ProviderEntry::Pact(parse_pact_entry(entry, key)?)),
    Some("evm") => {
      let mut cfg = EvmChainConfig::default();
      parse_evm_entry(&mut cfg, entry, key)?;
      Ok(ProviderEntry::Evm(cfg))
    },
    Some("minimal") => {
      let mut cfg = MinimalConfig::default();
      parse_minimal(&mut cfg, value)?;
      Ok(ProviderEntry::Minimal(cfg))
    },
    Some(_) => Err("Unknown provider type".to_owned()),
    None => Err(format!("chainweb.payloadProviders.{key}.type: expected a string")),
  }
}

/// The keys of upstream's Pact provider entry the node does not act on,
/// each accepted at upstream's default only.
const PACT_DEFAULTS: &[(&str, &str)] = &[
  ("logGas", "false"),
  ("preInsertCheckTimeout", "1000000"),
  ("allowReadsInLocal", "false"),
  ("fullHistoricPactState", "true"),
  ("miner", "null"),
  ("databaseDirectory", "null"),
  ("genesisPayload", "null"),
];

fn parse_pact_entry(entry: &BTreeMap<String, Json>, key: &str) -> Result<PactEntry, String> {
  let at = |field: &str| format!("chainweb.payloadProviders.{key}.{field}");
  let boolean = |field: &str| match entry.get(field) {
    None => Ok(None),
    Some(Json::Bool(b)) => Ok(Some(*b)),
    Some(_) => Err(format!("{}: expected a boolean", at(field))),
  };
  let mut out = PactEntry {
    reintro_txs: boolean("reintroTxs")?,
    enable_local_timeout: boolean("enableLocalTimeout")?,
    ..PactEntry::default()
  };
  if let Some(n) = entry.get("gasLimitOfBlock") {
    let limit = match n {
      Json::Number(text) => Decimal::read_haskell(text)
        .map(|d| d.normalize())
        .filter(|d| d.places() == 0)
        .and_then(|d| d.mantissa().to_i64())
        .and_then(|v| u64::try_from(v).ok()),
      _ => None,
    };
    out.gas_limit_of_block = Some(limit.ok_or_else(|| format!("{}: expected a whole number", at("gasLimitOfBlock")))?);
  }
  if let Some(n) = entry.get("minGasPrice") {
    let price = match n {
      Json::Number(text) => Decimal::read_haskell(text),
      _ => None,
    };
    out.min_gas_price = Some(price.ok_or_else(|| format!("{}: expected a number", at("minGasPrice")))?);
  }
  if let Some(m) = entry.get("mempoolP2p") {
    let Json::Object(m) = m else {
      return Err(format!("{}: expected an object", at("mempoolP2p")));
    };
    out.mempool_p2p = match m.get("enabled") {
      None => None,
      Some(Json::Bool(b)) => Some(*b),
      Some(_) => return Err(format!("{}: expected a boolean", at("mempoolP2p.enabled"))),
    };
    if let Some(c) = m.get("configuration") {
      for (field, default) in [
        ("maxSessionCount", "6"),
        ("sessionTimeout", "300"),
        ("pollInterval", "30"),
      ] {
        if let Some(v) = c.get(field)
          && v.to_text() != default
        {
          return Err(format!(
            "{}: the node's mempool sessions are set by chainweb.mempoolP2p.configuration",
            at(&format!("mempoolP2p.configuration.{field}"))
          ));
        }
      }
    }
  }
  for (field, default) in PACT_DEFAULTS {
    if let Some(v) = entry.get(*field)
      && v.to_text() != *default
    {
      return Err(format!("{}: not supported by this node", at(field)));
    }
  }
  Ok(out)
}

fn pact_json(entry: &PactEntry) -> Json {
  let mut map = BTreeMap::new();
  map.insert("type".to_owned(), Json::String("pact".to_owned()));
  if let Some(v) = entry.reintro_txs {
    map.insert("reintroTxs".to_owned(), Json::Bool(v));
  }
  if let Some(v) = entry.mempool_p2p {
    let mut m = BTreeMap::new();
    m.insert("enabled".to_owned(), Json::Bool(v));
    map.insert("mempoolP2p".to_owned(), Json::Object(m));
  }
  if let Some(v) = entry.gas_limit_of_block {
    map.insert("gasLimitOfBlock".to_owned(), Json::Number(v.to_string()));
  }
  if let Some(v) = &entry.min_gas_price {
    let mut text = String::new();
    pactbox_value::json::number(&mut text, v);
    map.insert("minGasPrice".to_owned(), Json::Number(text));
  }
  if let Some(v) = entry.enable_local_timeout {
    map.insert("enableLocalTimeout".to_owned(), Json::Bool(v));
  }
  Json::Object(map)
}

fn minimal_json(minimal: &MinimalConfig, typed: bool) -> Json {
  let mut def = BTreeMap::new();
  def.insert(
    "redeemAccount".to_owned(),
    Json::String(encode_base64url(&minimal.redeem_account)),
  );
  def.insert(
    "redeemChain".to_owned(),
    Json::Number(minimal.redeem_chain.0.to_string()),
  );
  if typed {
    def.insert("type".to_owned(), Json::String("minimal".to_owned()));
  }
  Json::Object(def)
}

fn evm_json(cfg: &EvmChainConfig) -> Json {
  let mut entry = BTreeMap::new();
  entry.insert("type".to_owned(), Json::String("evm".to_owned()));
  entry.insert(
    "engineUri".to_owned(),
    cfg.engine_uri.as_ref().map_or(Json::Null, |u| Json::String(u.clone())),
  );
  entry.insert("engineJwtSecret".to_owned(), Json::String(cfg.jwt_secret.to_hex()));
  entry.insert(
    "minerAddress".to_owned(),
    cfg
      .miner_address
      .map_or(Json::Null, |a| Json::String(format!("{a:#x}"))),
  );
  if cfg.validation == ValidationPolicy::UpstreamCompat {
    entry.insert("validation".to_owned(), Json::String("compat".to_owned()));
  }
  if let Some(addr) = cfg.http_rpc {
    entry.insert("httpRpc".to_owned(), Json::String(addr.to_string()));
  }
  if let Some(port) = cfg.devp2p_port {
    entry.insert("devp2pPort".to_owned(), Json::Number(port.to_string()));
  }
  if !cfg.bootnodes.is_empty() {
    entry.insert(
      "bootnodes".to_owned(),
      Json::Array(cfg.bootnodes.iter().cloned().map(Json::String).collect()),
    );
  }
  Json::Object(entry)
}

fn parse_chain_key(key: &str) -> Result<ChainId, String> {
  let Some(rest) = key.strip_prefix("chain-") else {
    return Err(format!("failed to parse chain key: \"{key}\""));
  };
  let id: u32 = rest
    .parse()
    .map_err(|_| format!("failed to parse chain value: \"{rest}\""))?;
  Ok(ChainId(id))
}

fn parse_minimal(minimal: &mut MinimalConfig, json: &Json) -> Result<(), String> {
  let Json::Object(obj) = json else {
    return Err("chainweb.payloadProviders.default: expected an object".to_owned());
  };
  if let Some(chain) = obj.get("redeemChain") {
    let Json::Number(n) = chain else {
      return Err("chainweb.payloadProviders.default.redeemChain: expected a number".to_owned());
    };
    let d = Decimal::read_haskell(n)
      .map(|d| d.normalize())
      .filter(|d| d.places() == 0)
      .and_then(|d| d.mantissa().to_i64())
      .and_then(|v| u32::try_from(v).ok())
      .ok_or_else(|| format!("chainweb.payloadProviders.default.redeemChain: invalid chain id {n}"))?;
    minimal.redeem_chain = ChainId(d);
  }
  if let Some(account) = obj.get("redeemAccount") {
    let text = account
      .as_str()
      .ok_or("chainweb.payloadProviders.default.redeemAccount: expected a base64url string")?;
    minimal.redeem_account =
      decode_base64url(text.as_bytes()).map_err(|e| format!("chainweb.payloadProviders.default.redeemAccount: {e}"))?;
  }
  Ok(())
}

fn parse_evm_entry(cfg: &mut EvmChainConfig, entry: &BTreeMap<String, Json>, key: &str) -> Result<(), String> {
  if let Some(uri) = entry.get("engineUri") {
    match uri {
      Json::Null => cfg.engine_uri = None,
      Json::String(s) => cfg.engine_uri = Some(s.clone()),
      _ => {
        return Err(format!(
          "chainweb.payloadProviders.{key}.engineUri: expected string or null"
        ));
      },
    }
  }
  if let Some(secret) = entry.get("engineJwtSecret") {
    let s = secret
      .as_str()
      .ok_or_else(|| format!("chainweb.payloadProviders.{key}.engineJwtSecret: expected 64-char hex string"))?;
    cfg.jwt_secret =
      JwtSecret::parse(s).map_err(|e| format!("chainweb.payloadProviders.{key}.engineJwtSecret: {e}"))?;
  }
  if let Some(miner) = entry.get("minerAddress") {
    match miner {
      Json::Null => cfg.miner_address = None,
      Json::String(s) => {
        let addr =
          Address::from_str(s).map_err(|e| format!("chainweb.payloadProviders.{key}.minerAddress `{s}`: {e}"))?;
        cfg.miner_address = Some(addr);
      },
      _ => {
        return Err(format!(
          "chainweb.payloadProviders.{key}.minerAddress: expected hex address or null"
        ));
      },
    }
  }
  if let Some(val) = entry.get("validation") {
    let s = val
      .as_str()
      .ok_or_else(|| format!("chainweb.payloadProviders.{key}.validation: expected \"strict\" or \"compat\""))?;
    cfg.validation = match s {
      "strict" => ValidationPolicy::Strict,
      "compat" => ValidationPolicy::UpstreamCompat,
      other => {
        return Err(format!(
          "chainweb.payloadProviders.{key}.validation: unknown policy \"{other}\" (expected \"strict\" or \"compat\")"
        ));
      },
    };
  }
  if let Some(rpc) = entry.get("httpRpc") {
    match rpc {
      Json::Null => cfg.http_rpc = None,
      Json::String(s) => {
        let addr =
          SocketAddr::from_str(s).map_err(|e| format!("chainweb.payloadProviders.{key}.httpRpc `{s}`: {e}"))?;
        cfg.http_rpc = Some(addr);
      },
      _ => {
        return Err(format!(
          "chainweb.payloadProviders.{key}.httpRpc: expected socket address string or null"
        ));
      },
    }
  }
  if let Some(port) = entry.get("devp2pPort") {
    match port {
      Json::Null => cfg.devp2p_port = None,
      Json::Number(n) => {
        let p = n
          .parse::<u16>()
          .map_err(|e| format!("chainweb.payloadProviders.{key}.devp2pPort `{n}`: {e}"))?;
        cfg.devp2p_port = Some(p);
      },
      _ => {
        return Err(format!(
          "chainweb.payloadProviders.{key}.devp2pPort: expected port number or null"
        ));
      },
    }
  }
  if let Some(nodes) = entry.get("bootnodes") {
    let Json::Array(items) = nodes else {
      return Err(format!(
        "chainweb.payloadProviders.{key}.bootnodes: expected an array of enode strings"
      ));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
      let s = item
        .as_str()
        .ok_or_else(|| format!("chainweb.payloadProviders.{key}.bootnodes: expected strings"))?;
      out.push(s.to_owned());
    }
    cfg.bootnodes = out;
  }
  Ok(())
}

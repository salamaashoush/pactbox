//! Chainweb Revolution `chainweb.payloadProviders` configuration:
//! `default` (Minimal provider redeem target) and per-chain `chain-<c>`
//! entries (`type: evm`, `engineUri`, `engineJwtSecret`, `minerAddress`),
//! matching `bad4d1ae`'s schema and masking rules.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::str::FromStr;

use pactbox_chainweb_evm::{Address, JwtSecret, ValidationPolicy};
use pactbox_chainweb_provider::MinimalConfig;
use pactbox_chainweb_version::{ChainId, ChainwebVersion, ProviderKind};
use pactbox_crypto::{decode_base64url, encode_base64url};
use pactbox_num::Decimal;
use pactbox_value::json::Json;

use crate::provider::{EvmChainConfig, PayloadProviders};

/// `chainweb.payloadProviders` configuration subtree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PayloadProvidersConfig {
  pub minimal: MinimalConfig,
  pub evm: BTreeMap<ChainId, EvmChainConfig>,
}

impl PayloadProvidersConfig {
  #[must_use]
  pub fn is_default(&self) -> bool {
    self.minimal == MinimalConfig::default() && self.evm.is_empty()
  }

  /// Converts to runtime [`PayloadProviders`].
  #[must_use]
  pub fn to_runtime(&self) -> PayloadProviders {
    PayloadProviders {
      minimal: self.minimal.clone(),
      evm: self.evm.clone(),
      engines: BTreeMap::new(),
    }
  }

  /// The EVM chains whose engine fetches block bodies from its own peers:
  /// an external engine, as upstream relies on, or embedded reth with
  /// devp2p.
  #[must_use]
  pub fn evm_backfill(&self) -> BTreeSet<ChainId> {
    self
      .evm
      .iter()
      .filter(|(_, c)| c.engine_uri.is_some() || c.devp2p_port.is_some())
      .map(|(c, _)| *c)
      .collect()
  }

  /// Checks every configured provider against `version`'s chain provider map.
  ///
  /// # Errors
  ///
  /// A chain configured as EVM that is not an EVM chain on `version`.
  pub fn validate(&self, version: &ChainwebVersion) -> Result<(), String> {
    for &chain in self.evm.keys() {
      match version.provider(chain) {
        Some(ProviderKind::Evm { .. }) => {},
        other => {
          return Err(format!(
            "Wrong payload provider type configuration for chain {chain}. Expected {other:?} but found EVM"
          ));
        },
      }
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
      let chain = parse_chain_key(key)?;
      if matches!(value, Json::Null) {
        out.evm.remove(&chain);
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
        "pact" => {},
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
    let mut def = BTreeMap::new();
    def.insert(
      "redeemAccount".to_owned(),
      Json::String(encode_base64url(&self.minimal.redeem_account)),
    );
    def.insert(
      "redeemChain".to_owned(),
      Json::Number(self.minimal.redeem_chain.0.to_string()),
    );
    map.insert("default".to_owned(), Json::Object(def));
    for (chain, cfg) in &self.evm {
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
      map.insert(format!("chain-{}", chain.0), Json::Object(entry));
    }
    Json::Object(map)
  }

  /// Merges a later file's `payloadProviders` object over an earlier one,
  /// merging per-chain objects and letting `null` disable a chain.
  pub(super) fn merge_json(into: &mut Json, from: &Json) {
    let (Json::Object(into), Json::Object(from)) = (into, from) else {
      return;
    };
    for (key, value) in from {
      if matches!(value, Json::Null) {
        into.insert(key.clone(), Json::Null);
        continue;
      }
      match (into.get_mut(key), value) {
        (Some(Json::Object(dst)), Json::Object(src)) => {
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
  /// `GET /config` does: `default.redeemAccount`, EVM `engineJwtSecret` (as
  /// 64 zeros), and EVM `minerAddress` (`null`).
  pub fn mask_json(json: &mut Json) {
    let Json::Object(map) = json else { return };
    for (key, value) in map.iter_mut() {
      let Json::Object(entry) = value else { continue };
      if key == "default" {
        if entry.contains_key("redeemAccount") {
          entry.insert("redeemAccount".to_owned(), Json::String(String::new()));
        }
      } else if entry.get("type").and_then(Json::as_str) == Some("evm") {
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

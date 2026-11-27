//! The development wallet: keys sealed in the keystore's records, opened
//! with a passphrase, and quicksign answered for the commands those keys
//! sign. The network gate is here, on the payload being signed, not in a
//! page that drives the wallet: mainnet is never signed for, another
//! network only once its owner turned it on, and a development account's
//! key only on the local network.

use std::collections::BTreeSet;

use kda_pact_api::{KeyFile, PactRpc, Payload, SigData};
use kda_pact_crypto::{KdfParams, PactHash, random_bytes};
use kda_pact_num::{Decimal, Integer};
use kda_pact_project::KeyRecord;
use kda_pact_value::PactValue;
use serde_json::{Value, json};

use crate::js::{BindingError, ErrorTag, Js, Result};
use crate::toolchain::json as js_json;
use crate::toolchain::playground::inspected;

/// The network no development wallet signs for.
const MAINNET: &str = "mainnet01";

struct Held {
  name: String,
  key: KeyFile,
  /// A development account's published key, which signs on the local
  /// network only.
  dev: bool,
}

/// A wallet of development keys, kept by the worker or process that holds
/// it open: dropping it forgets every opened key.
pub struct DevWallet {
  local: String,
  /// Networks besides the local one the owner turned on.
  allowed: BTreeSet<String>,
  keys: Vec<Held>,
}

fn wallet_err(message: impl Into<String>) -> BindingError {
  BindingError::new(ErrorTag::WalletError, message)
}

impl DevWallet {
  /// A locked wallet for the local network with the id `local` (default
  /// `"development"`).
  ///
  /// # Errors
  ///
  /// A `local` argument that is neither a string nor omitted.
  pub fn new(local: &Js) -> Result<Self> {
    let local = if local.is_nullish() {
      "development".to_owned()
    } else {
      local.text("local")?.to_owned()
    };
    Ok(Self {
      local,
      allowed: BTreeSet::new(),
      keys: Vec::new(),
    })
  }

  /// Turns signing for `network` on or off. Mainnet cannot be turned on.
  ///
  /// # Errors
  ///
  /// `WalletError` for `mainnet01`, or `ValueError` for bad arguments.
  pub fn allow_network(&mut self, network: &Js, on: &Js) -> Result<Js> {
    let network = network.text("network")?;
    let on = on.boolean("on")?;
    if network == MAINNET {
      return Err(wallet_err("the development wallet never signs for mainnet01"));
    }
    if on {
      self.allowed.insert(network.to_owned());
    } else {
      self.allowed.remove(network);
    }
    Ok(Js::Undefined)
  }

  /// Holds the local network's development accounts (`name`, `public`,
  /// `secret`), which are published and so not sealed.
  ///
  /// # Errors
  ///
  /// An account whose secret is not 32 bytes of hex.
  pub fn hold_dev_accounts(&mut self, accounts: &Js) -> Result<Js> {
    let list: Vec<Value> = match accounts {
      Js::String(text) => serde_json::from_str(text).map_err(|e| wallet_err(e.to_string()))?,
      Js::Array(items) => items.iter().map(js_json::to_value).collect(),
      _ => return Err(BindingError::value("accounts: expected an array")),
    };
    for account in list {
      let name = account["name"].as_str().unwrap_or_default().to_owned();
      let secret: [u8; 32] = account["secret"]
        .as_str()
        .and_then(|s| kda_pact_crypto::decode_base16(s.as_bytes()).ok())
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| wallet_err(format!("{name}: a secret key is 32 bytes of hex")))?;
      let key = KeyFile {
        public: kda_pact_crypto::ed25519_public_key(&secret),
        secret,
      };
      if self.keys.iter().any(|k| k.key.public == key.public) {
        continue;
      }
      self.keys.push(Held { name, key, dev: true });
    }
    Ok(self.held())
  }

  /// Opens a sealed record with its passphrase and holds its key until the
  /// wallet is dropped.
  ///
  /// # Errors
  ///
  /// A malformed record or a wrong passphrase.
  pub fn unlock(&mut self, record: &Js, passphrase: &Js) -> Result<Js> {
    let record = record.text("record")?;
    let passphrase = passphrase.text("passphrase")?;
    let record = KeyRecord::parse(record).ok_or_else(|| wallet_err("not a pact keystore record of version 1"))?;
    let key = record.open(passphrase).map_err(|e| wallet_err(e.to_string()))?;
    let public = key.public_hex();
    self.keys.retain(|k| k.key.public_hex() != public);
    self.keys.push(Held {
      name: record.name.clone(),
      key,
      dev: false,
    });
    Ok(Js::object([
      ("name", Js::String(record.name)),
      ("public", Js::String(public)),
    ]))
  }

  /// The keys held: `name`, `public` and whether each is a development
  /// account's.
  #[must_use]
  pub fn held(&mut self) -> Js {
    Js::Array(
      self
        .keys
        .iter()
        .map(|k| {
          Js::object([
            ("name", Js::String(k.name.clone())),
            ("public", Js::String(k.key.public_hex())),
            ("dev", Js::Bool(k.dev)),
          ])
        })
        .collect(),
    )
  }

  /// What a quicksign `request` asks of this wallet, one entry per
  /// command: what the payload says and the `verdict` (`refused`, `silent`,
  /// or `ask`).
  ///
  /// # Errors
  ///
  /// Text that is not a quicksign request.
  pub fn review(&mut self, request: &Js) -> Result<Js> {
    let request = request.text("request")?;
    let asked = asked_from_request(request).map_err(wallet_err)?;
    Ok(Js::Array(
      asked
        .iter()
        .map(|data| js_json::from_value(&self.review_one(data)))
        .collect(),
    ))
  }

  /// Quicksign's answer to `request`, as JSON text: each command signed by
  /// the keys this wallet holds where `approved` (one boolean per command)
  /// says so and the gate allows it, `failure` with the reason where not,
  /// and `noSig` where it holds none of the command's keys.
  ///
  /// # Errors
  ///
  /// Non-string `request` or non-array `approved`.
  pub fn sign(&mut self, request: &Js, approved: &Js) -> Result<Js> {
    let request = request.text("request")?;
    let approved: Vec<bool> = match approved {
      Js::String(text) => serde_json::from_str(text).unwrap_or_default(),
      Js::Array(items) => items
        .iter()
        .enumerate()
        .map(|(i, v)| v.boolean(&format!("approved.{i}")))
        .collect::<Result<_>>()?,
      v if v.is_nullish() => Vec::new(),
      _ => return Err(BindingError::value("approved: expected an array of booleans")),
    };
    let text = match asked_from_request(request) {
      Ok(asked) => json!({
        "responses": asked
          .iter()
          .enumerate()
          .map(|(i, data)| self.sign_one(data, approved.get(i).copied().unwrap_or(false)))
          .collect::<Vec<_>>(),
      })
      .to_string(),
      Err(e) => json!({ "error": { "type": "reject", "msg": e } }).to_string(),
    };
    Ok(Js::String(text))
  }
}

/// A new key sealed under `passphrase` as `name`: the keystore record's
/// text, which `pact`'s keystore reads as it is. `secret` is the key as
/// hex, or empty for a new random one.
///
/// # Errors
///
/// A secret that is not 32 bytes of hex, an invalid name, or no randomness.
pub fn seal_key(name: &Js, secret: &Js, passphrase: &Js) -> Result<Js> {
  let name = name.text("name")?;
  let secret = if secret.is_nullish() {
    ""
  } else {
    secret.text("secret")?
  };
  let passphrase = passphrase.text("passphrase")?;
  seal_with(name, secret, passphrase, KdfParams::RECOMMENDED)
    .map(Js::String)
    .map_err(wallet_err)
}

/// A keystore record's name and public key, read without its passphrase.
///
/// # Errors
///
/// Text that is not a keystore record of version 1.
pub fn key_record(record: &Js) -> Result<Js> {
  let record = record.text("record")?;
  KeyRecord::parse(record)
    .map(|r| Js::object([("name", Js::String(r.name)), ("public", Js::String(r.public))]))
    .ok_or_else(|| wallet_err("not a pact keystore record of version 1"))
}

/// [`seal_key`] at a chosen cost, for tests that cannot spend 64 MiB.
///
/// # Errors
///
/// A secret that is not 32 bytes of hex, an invalid name, or no
/// randomness.
pub fn seal_with(name: &str, secret: &str, passphrase: &str, params: KdfParams) -> std::result::Result<String, String> {
  let secret: [u8; 32] = if secret.is_empty() {
    random_bytes().map_err(|e| e.to_string())?
  } else {
    kda_pact_crypto::decode_base16(secret.as_bytes())
      .ok()
      .and_then(|b| b.try_into().ok())
      .ok_or("a secret key is 32 bytes of hex")?
  };
  KeyRecord::seal(name, &secret, passphrase, params)
    .map(|r| r.encode())
    .map_err(|e| e.to_string())
}

/// The commands of a quicksign request (`commandSigDatas`, or
/// Chainweaver's `cmdSigDatas`), each with its hash computed from its text.
pub(crate) fn asked_from_request(request: &str) -> std::result::Result<Vec<SigData>, String> {
  let json: Value = serde_json::from_str(request).map_err(|e| e.to_string())?;
  let list = json
    .get("commandSigDatas")
    .or_else(|| json.get("cmdSigDatas"))
    .and_then(Value::as_array)
    .ok_or("not a quicksign request")?;
  if list.is_empty() {
    return Err("no commands to sign".to_owned());
  }
  list
    .iter()
    .map(|item| {
      let cmd = item["cmd"].as_str().ok_or("a command without its text")?.to_owned();
      let sigs = item["sigs"]
        .as_array()
        .ok_or("a command without its signers")?
        .iter()
        .map(|s| {
          let key = s["pubKey"].as_str().ok_or("a signer without its key")?.to_owned();
          Ok((key, s["sig"].as_str().map(str::to_owned)))
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
      Ok(SigData {
        hash: PactHash::of(cmd.as_bytes()),
        sigs,
        cmd: Some(cmd),
      })
    })
    .collect()
}

impl DevWallet {
  fn holding(&self, public: &str) -> Option<&Held> {
    self.keys.iter().find(|k| k.key.public_hex() == public)
  }

  /// Why this wallet may not sign `payload` with the keys it would use,
  /// or `None` when it may.
  fn refusal(&self, payload: &Payload, using: &[&Held]) -> Option<String> {
    let network = payload.network_id.as_deref().unwrap_or_default();
    if network == MAINNET {
      return Some("the development wallet never signs for mainnet01".to_owned());
    }
    if network.is_empty() {
      return Some("the command names no network".to_owned());
    }
    if network != self.local && !self.allowed.contains(network) {
      return Some(format!(
        "signing for {network} is off: turn it on in the wallet's settings"
      ));
    }
    if network != self.local
      && let Some(dev) = using.iter().find(|k| k.dev)
    {
      return Some(format!(
        "{} is a development account, whose key signs on the local network only",
        dev.name
      ));
    }
    None
  }

  fn review_one(&self, data: &SigData) -> Value {
    let cmd = data.cmd.as_deref().unwrap_or_default();
    let payload = match Payload::from_json(cmd) {
      Ok(p) => p,
      Err(e) => return json!({ "verdict": { "refused": format!("not a command: {e}") } }),
    };
    let using: Vec<&Held> = data.sigs.iter().filter_map(|(k, _)| self.holding(k)).collect();
    let verdict = if using.is_empty() {
      json!({ "refused": "this wallet holds none of the command's keys" })
    } else if let Some(reason) = self.refusal(&payload, &using) {
      json!({ "refused": reason })
    } else if payload.network_id.as_deref() == Some(&self.local) && using.iter().all(|k| k.dev) {
      json!("silent")
    } else {
      json!("ask")
    };
    let mut described = describe(&payload);
    described["hash"] = Value::from(data.hash.to_text());
    described["signers"] = Value::from(
      payload
        .signers
        .iter()
        .map(|s| {
          json!({
            "public": s.pub_key,
            "held": self.holding(&s.pub_key).map(|k| k.name.clone()),
            "caps": s.clist.iter().map(|c| json!({
              "name": c.name.to_string(),
              "args": c.args.iter().map(PactValue::render_show).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "unrestricted": s.clist.is_empty(),
          })
        })
        .collect::<Vec<_>>(),
    );
    described["verdict"] = verdict;
    described
  }

  fn sign_one(&self, data: &SigData, approved: bool) -> Value {
    let cmd = data.cmd.as_deref().unwrap_or_default();
    let failure = |msg: String| json!({ "outcome": { "result": "failure", "msg": msg } });
    let payload = match Payload::from_json(cmd) {
      Ok(p) => p,
      Err(e) => return failure(format!("not a command: {e}")),
    };
    let using: Vec<&Held> = data.sigs.iter().filter_map(|(k, _)| self.holding(k)).collect();
    if using.is_empty() {
      return json!({ "outcome": { "result": "noSig" } });
    }
    if let Some(reason) = self.refusal(&payload, &using) {
      return failure(reason);
    }
    if !approved {
      return failure("declined in the development wallet".to_owned());
    }
    // Each signature is placed only once it verifies, as any wallet's is.
    let mut signed = data.clone();
    for held in &using {
      if let Err(e) = signed.add_signature(&held.key.public_hex(), &held.key.sign(&data.hash)) {
        return failure(e);
      }
    }
    json!({
      "commandSigData": {
        "cmd": cmd,
        "sigs": signed.sigs.iter().map(|(k, s)| json!({ "pubKey": k, "sig": s })).collect::<Vec<_>>(),
      },
      "outcome": { "result": "success", "hash": data.hash.to_text() },
    })
  }
}

/// What a payload says, for a person deciding whether to sign it.
fn describe(payload: &Payload) -> Value {
  let meta = &payload.meta;
  let fee =
    Decimal::from_integer(Integer::from(i64::try_from(meta.gas_limit).unwrap_or(i64::MAX))).mul(&meta.gas_price);
  let (code, data) = match &payload.rpc {
    PactRpc::Exec(e) => (e.code.clone(), &e.data),
    PactRpc::Continuation(c) => (
      format!(
        "continue {} at step {}{}",
        c.pact_id.0,
        c.step,
        if c.rollback { ", rolling back" } else { "" }
      ),
      &c.data,
    ),
  };
  json!({
    "network": payload.network_id,
    "chain": meta.chain_id,
    "sender": meta.sender,
    "gasLimit": meta.gas_limit,
    "gasPrice": meta.gas_price.to_string(),
    "maxFee": fee.to_string(),
    "code": code,
    "data": inspected(data),
    "nonce": payload.nonce,
    "creationTime": meta.creation_time.to_string(),
    "ttl": meta.ttl.to_string(),
  })
}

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
use wasm_bindgen::prelude::wasm_bindgen;

use crate::{answer, inspected};

/// The network no development wallet signs for.
const MAINNET: &str = "mainnet01";

struct Held {
  name: String,
  key: KeyFile,
  /// A development account's published key, which signs on the local
  /// network only.
  dev: bool,
}

/// A wallet of development keys, kept by the worker that holds it open:
/// dropping it (terminating the worker) forgets every opened key.
#[wasm_bindgen]
pub struct DevWallet {
  local: String,
  /// Networks besides the local one the owner turned on.
  allowed: BTreeSet<String>,
  keys: Vec<Held>,
}

#[wasm_bindgen]
impl DevWallet {
  /// A locked wallet for the local network with the id `local`.
  #[wasm_bindgen(constructor)]
  #[must_use]
  pub fn new(local: &str) -> Self {
    Self {
      local: local.to_owned(),
      allowed: BTreeSet::new(),
      keys: Vec::new(),
    }
  }

  /// Turns signing for `network` on or off. Mainnet cannot be turned on:
  /// `{"error": ...}` says so; otherwise `null`.
  #[wasm_bindgen(js_name = allowNetwork)]
  pub fn allow_network(&mut self, network: &str, on: bool) -> String {
    answer(self.set_allowed(network, on).map(|()| "null".to_owned()))
  }

  /// Holds the local network's development accounts (JSON `name`,
  /// `public`, `secret`), which are published and so not sealed.
  #[wasm_bindgen(js_name = holdDevAccounts)]
  pub fn hold_dev_accounts(&mut self, accounts: &str) -> String {
    answer(self.hold_dev(accounts).map(|()| self.held()))
  }

  /// Opens a sealed record with its passphrase and holds its key until the
  /// wallet is dropped: JSON `name` and `public`, or `{"error": ...}`.
  pub fn unlock(&mut self, record: &str, passphrase: &str) -> String {
    answer(self.open(record, passphrase))
  }

  /// The keys held: JSON `name`, `public` and whether each is a
  /// development account's.
  #[must_use]
  pub fn held(&self) -> String {
    Value::from(
      self
        .keys
        .iter()
        .map(|k| json!({ "name": k.name, "public": k.key.public_hex(), "dev": k.dev }))
        .collect::<Vec<_>>(),
    )
    .to_string()
  }

  /// What a quicksign `request` asks of this wallet, one entry per
  /// command: what the payload says (network, chain, sender, gas and the
  /// fee ceiling, the code or continuation, the data as values, each
  /// signer with its capabilities and whether this wallet holds its key),
  /// and the `verdict`: `refused` with the reason, `silent` for a
  /// development account signing on the local network, else `ask`.
  #[must_use]
  pub fn review(&self, request: &str) -> String {
    answer(
      asked_from_request(request)
        .map(|asked| Value::from(asked.iter().map(|data| self.review_one(data)).collect::<Vec<_>>()).to_string()),
    )
  }

  /// Quicksign's answer to `request`: each command signed by the keys this
  /// wallet holds where `approved` (JSON, one boolean per command) says
  /// so and the gate allows it, `failure` with the reason where not, and
  /// `noSig` where it holds none of the command's keys.
  #[must_use]
  pub fn sign(&self, request: &str, approved: &str) -> String {
    let approved: Vec<bool> = serde_json::from_str(approved).unwrap_or_default();
    match asked_from_request(request) {
      Ok(asked) => json!({
        "responses": asked
          .iter()
          .enumerate()
          .map(|(i, data)| self.sign_one(data, approved.get(i).copied().unwrap_or(false)))
          .collect::<Vec<_>>(),
      })
      .to_string(),
      Err(e) => json!({ "error": { "type": "reject", "msg": e } }).to_string(),
    }
  }
}

/// A new key sealed under `passphrase` as `name`: the keystore record's
/// text, which `pact`'s keystore reads as it is, or `{"error": ...}`.
/// `secret` is the key as hex, or empty for a new random one.
#[wasm_bindgen(js_name = sealKey)]
#[must_use]
pub fn seal_key(name: &str, secret: &str, passphrase: &str) -> String {
  answer(seal_with(name, secret, passphrase, KdfParams::RECOMMENDED))
}

/// A keystore record's name and public key, read without its passphrase:
/// JSON, or `{"error": ...}` for text that is not a record.
#[wasm_bindgen(js_name = keyRecord)]
#[must_use]
pub fn key_record(record: &str) -> String {
  answer(
    KeyRecord::parse(record)
      .map(|r| json!({ "name": r.name, "public": r.public }).to_string())
      .ok_or_else(|| "not a pact keystore record of version 1".to_owned()),
  )
}

/// [`seal_key`] at a chosen cost, for tests that cannot spend 64 MiB.
///
/// # Errors
///
/// A secret that is not 32 bytes of hex, an invalid name, or no
/// randomness.
pub fn seal_with(name: &str, secret: &str, passphrase: &str, params: KdfParams) -> Result<String, String> {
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
pub(crate) fn asked_from_request(request: &str) -> Result<Vec<SigData>, String> {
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
        .collect::<Result<Vec<_>, String>>()?;
      Ok(SigData {
        hash: PactHash::of(cmd.as_bytes()),
        sigs,
        cmd: Some(cmd),
      })
    })
    .collect()
}

impl DevWallet {
  fn set_allowed(&mut self, network: &str, on: bool) -> Result<(), String> {
    if network == MAINNET {
      return Err("the development wallet never signs for mainnet01".to_owned());
    }
    if on {
      self.allowed.insert(network.to_owned());
    } else {
      self.allowed.remove(network);
    }
    Ok(())
  }

  fn hold_dev(&mut self, accounts: &str) -> Result<(), String> {
    let list: Vec<Value> = serde_json::from_str(accounts).map_err(|e| e.to_string())?;
    for account in list {
      let name = account["name"].as_str().unwrap_or_default().to_owned();
      let secret: [u8; 32] = account["secret"]
        .as_str()
        .and_then(|s| kda_pact_crypto::decode_base16(s.as_bytes()).ok())
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| format!("{name}: a secret key is 32 bytes of hex"))?;
      let key = KeyFile {
        public: kda_pact_crypto::ed25519_public_key(&secret),
        secret,
      };
      if self.keys.iter().any(|k| k.key.public == key.public) {
        continue;
      }
      self.keys.push(Held { name, key, dev: true });
    }
    Ok(())
  }

  fn open(&mut self, record: &str, passphrase: &str) -> Result<String, String> {
    let record = KeyRecord::parse(record).ok_or("not a pact keystore record of version 1")?;
    let key = record.open(passphrase).map_err(|e| e.to_string())?;
    let public = key.public_hex();
    self.keys.retain(|k| k.key.public_hex() != public);
    self.keys.push(Held {
      name: record.name.clone(),
      key,
      dev: false,
    });
    Ok(json!({ "name": record.name, "public": public }).to_string())
  }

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

//! The development wallet: keys sealed in the keystore's records, opened
//! with a passphrase, and quicksign answered for the commands those keys
//! sign. The network gate is here, on the payload being signed, not in a
//! page that drives the wallet: mainnet is never signed for, another
//! network only once its owner turned it on, and a development account's
//! key only on the local network.
//!
//! No compiler, VM, or toolchain crate is used here: only `kda-pact-api`,
//! `kda-pact-crypto`, `kda-pact-num`, and `kda-pact-value`.

use std::collections::BTreeSet;

use kda_pact_api::{KeyRecord, PactRpc, Payload, Scheme, SigData, SigningKey};
use kda_pact_crypto::{KdfParams, PactHash};
use kda_pact_num::{Decimal, Integer};
use kda_pact_value::json::Json;
use kda_pact_value::{Guard, PactValue};

use crate::dts::Shape::{self, Alias, Interface};
use crate::js::{BindingError, ErrorTag, Js, Result};

/// The network no development wallet signs for.
const MAINNET: &str = "mainnet01";

struct Held {
  name: String,
  key: SigningKey,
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
    if local.is_empty() {
      return Err(wallet_err("local network id must not be empty"));
    }
    if local == MAINNET {
      return Err(wallet_err("the development wallet never signs for mainnet01"));
    }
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
  /// `secret`, `scheme`), which are published and so not sealed. A secret's
  /// length tells its scheme where none is named.
  ///
  /// # Errors
  ///
  /// An account whose secret is not hex of a scheme's secret length.
  pub fn hold_dev_accounts(&mut self, accounts: &Js) -> Result<Js> {
    let list: Vec<(String, String, Option<String>)> = match accounts {
      Js::String(text) => {
        let Some(Json::Array(ref items)) = Json::parse(text) else {
          return Err(wallet_err("accounts: expected a JSON array"));
        };
        items
          .iter()
          .map(|item| {
            let field = |k: &str| item.get(k).and_then(Json::as_str).map(str::to_owned);
            (
              field("name").unwrap_or_default(),
              field("secret").unwrap_or_default(),
              field("scheme"),
            )
          })
          .collect()
      },
      Js::Array(items) => items
        .iter()
        .map(|item| {
          let field = |k: &str| item.get(k).as_str().map(str::to_owned);
          (
            field("name").unwrap_or_default(),
            field("secret").unwrap_or_default(),
            field("scheme"),
          )
        })
        .collect(),
      _ => return Err(BindingError::value("accounts: expected an array")),
    };
    for (name, secret_hex, scheme) in list {
      let key = match scheme {
        Some(scheme) => kda_pact_api::signing_scheme(&scheme).and_then(|s| SigningKey::from_secret_hex(s, &secret_hex)),
        None => SigningKey::from_any_secret_hex(&secret_hex),
      }
      .map_err(|e| wallet_err(format!("{name}: {e}")))?;
      if self.keys.iter().any(|k| k.key.public_hex() == key.public_hex()) {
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
    let key = record.open_key(passphrase).map_err(|e| wallet_err(e.to_string()))?;
    let public = key.public_hex();
    self.keys.retain(|k| k.key.public_hex() != public);
    let info = record_info(&record);
    self.keys.push(Held {
      name: record.name,
      key,
      dev: false,
    });
    Ok(info)
  }

  /// The keys held: `name`, `public`, `scheme`, the key as a keyset holds
  /// it and its account, and whether each is a development account's.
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
            ("scheme", Js::string(k.key.scheme().name())),
            ("keysetKey", Js::String(k.key.keyset_key())),
            ("account", Js::String(k.key.account())),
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
    Ok(Js::Array(asked.iter().map(|data| self.review_one(data)).collect()))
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
    let approvals: Vec<Approval> = match approved {
      Js::String(text) => match Json::parse(text) {
        Some(Json::Array(ref items)) => items.iter().map(approval_from_json).collect(),
        _ => Vec::new(),
      },
      Js::Array(items) => items
        .iter()
        .enumerate()
        .map(|(i, v)| approval_from_js(v, i))
        .collect::<Result<_>>()?,
      v if v.is_nullish() => Vec::new(),
      _ => {
        return Err(BindingError::value(
          "approved: expected an array of booleans or key lists",
        ));
      },
    };
    let text = match asked_from_request(request) {
      Ok(asked) => Json::object([(
        "responses",
        Json::Array(
          asked
            .iter()
            .enumerate()
            .map(|(i, data)| {
              let choice = approvals.get(i).unwrap_or(&Approval::Deny);
              self.sign_one(data, choice)
            })
            .collect(),
        ),
      )])
      .encode(),
      Err(e) => Json::object([(
        "error",
        Json::object([("type", Json::String("reject".to_owned())), ("msg", Json::String(e))]),
      )])
      .encode(),
    };
    Ok(Js::String(text))
  }
}

/// A new key sealed under `passphrase` as `name`: the keystore record's
/// text, which `pact`'s keystore reads as it is. `secret` is the key as
/// hex, whose length tells its scheme, or empty for a new random key of
/// `scheme` (Ed25519 unless given).
///
/// # Errors
///
/// A secret that is not hex of a scheme's secret length or not of the
/// scheme named, an invalid name, or no randomness.
pub fn seal_key(name: &Js, secret: &Js, passphrase: &Js, scheme: &Js) -> Result<Js> {
  let name = name.text("name")?;
  let secret = if secret.is_nullish() {
    ""
  } else {
    secret.text("secret")?
  };
  let passphrase = passphrase.text("passphrase")?;
  let scheme = match scheme.as_str() {
    Some(s) => Some(kda_pact_api::signing_scheme(s).map_err(wallet_err)?),
    None if scheme.is_nullish() => None,
    None => return Err(BindingError::value("scheme: expected a scheme name")),
  };
  seal_with(name, secret, scheme, passphrase, KdfParams::RECOMMENDED)
    .map(Js::String)
    .map_err(wallet_err)
}

/// A keystore record's name, public key and scheme, read without its
/// passphrase.
///
/// # Errors
///
/// Text that is not a keystore record of version 1.
pub fn key_record(record: &Js) -> Result<Js> {
  let record = record.text("record")?;
  KeyRecord::parse(record)
    .map(|r| record_info(&r))
    .ok_or_else(|| wallet_err("not a pact keystore record of version 1"))
}

fn record_info(record: &KeyRecord) -> Js {
  let keyset_key = kda_pact_api::Signer::keyset_key_of(record.scheme, &record.public);
  Js::object([
    ("name", Js::String(record.name.clone())),
    ("public", Js::String(record.public.clone())),
    ("scheme", Js::string(record.scheme.name())),
    ("keysetKey", Js::String(keyset_key)),
    (
      "account",
      Js::String(kda_pact_api::Signer::account_of(record.scheme, &record.public)),
    ),
  ])
}

/// [`seal_key`] at a chosen cost, for tests that cannot spend 64 MiB.
///
/// # Errors
///
/// A secret that is not hex of a scheme's secret length or not of
/// `scheme`, an invalid name, or no randomness.
pub fn seal_with(
  name: &str,
  secret: &str,
  scheme: Option<Scheme>,
  passphrase: &str,
  params: KdfParams,
) -> std::result::Result<String, String> {
  let key = match (secret.is_empty(), scheme) {
    (true, scheme) => SigningKey::generate(scheme.unwrap_or(Scheme::Ed25519))?,
    (false, None) => SigningKey::from_any_secret_hex(secret)?,
    (false, Some(scheme)) => SigningKey::from_secret_hex(scheme, secret)?,
  };
  KeyRecord::seal(name, &key, passphrase, params)
    .map(|r| r.encode())
    .map_err(|e| e.to_string())
}

/// The commands of a quicksign request (`commandSigDatas`, or
/// Chainweaver's `cmdSigDatas`), each with its hash computed from its text.
pub(crate) fn asked_from_request(request: &str) -> std::result::Result<Vec<SigData>, String> {
  let json = Json::parse(request).ok_or("not valid JSON")?;
  let list = json
    .get("commandSigDatas")
    .or_else(|| json.get("cmdSigDatas"))
    .and_then(|v| match v {
      Json::Array(items) => Some(items),
      _ => None,
    })
    .ok_or("not a quicksign request")?;
  if list.is_empty() {
    return Err("no commands to sign".to_owned());
  }
  list
    .iter()
    .map(|item| {
      let cmd = item
        .get("cmd")
        .and_then(Json::as_str)
        .ok_or("a command without its text")?
        .to_owned();
      let Some(Json::Array(sigs_arr)) = item.get("sigs") else {
        return Err("a command without its signers".to_owned());
      };
      let sigs = sigs_arr
        .iter()
        .map(|s| {
          let key = s
            .get("pubKey")
            .and_then(Json::as_str)
            .ok_or("a signer without its key")?
            .to_owned();
          let sig = s.get("sig").and_then(Json::as_str).map(str::to_owned);
          Ok((key, sig))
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

enum Approval {
  Deny,
  All,
  Keys(BTreeSet<String>),
}

fn approval_from_json(value: &Json) -> Approval {
  match value {
    Json::Bool(true) => Approval::All,
    Json::Array(items) => {
      let keys: BTreeSet<String> = items.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
      if keys.is_empty() {
        Approval::Deny
      } else {
        Approval::Keys(keys)
      }
    },
    _ => Approval::Deny,
  }
}

fn approval_from_js(value: &Js, index: usize) -> Result<Approval> {
  match value {
    Js::Bool(true) => Ok(Approval::All),
    Js::Bool(false) | Js::Null | Js::Undefined => Ok(Approval::Deny),
    Js::Array(items) => {
      let mut keys = BTreeSet::new();
      for (j, item) in items.iter().enumerate() {
        keys.insert(item.text(&format!("approved.{index}.{j}"))?.to_owned());
      }
      if keys.is_empty() {
        Ok(Approval::Deny)
      } else {
        Ok(Approval::Keys(keys))
      }
    },
    _ => Err(BindingError::value(format!(
      "approved.{index}: expected a boolean or array of public keys"
    ))),
  }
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

  fn review_one(&self, data: &SigData) -> Js {
    let cmd = data.cmd.as_deref().unwrap_or_default();
    let payload = match Payload::from_client_json(cmd) {
      Ok(p) => p,
      Err(e) => {
        return Js::object([(
          "verdict",
          Js::object([("refused", Js::String(format!("not a command: {e}")))]),
        )]);
      },
    };
    let using: Vec<&Held> = data.sigs.iter().filter_map(|(k, _)| self.holding(k)).collect();
    let verdict = if using.is_empty() {
      Js::object([("refused", Js::string("this wallet holds none of the command's keys"))])
    } else if let Some(reason) = self.refusal(&payload, &using) {
      Js::object([("refused", Js::String(reason))])
    } else if payload.network_id.as_deref() == Some(&self.local) && using.iter().all(|k| k.dev) {
      Js::string("silent")
    } else {
      Js::string("ask")
    };
    let meta = &payload.meta;
    let fee =
      Decimal::from_integer(Integer::from(i64::try_from(meta.gas_limit).unwrap_or(i64::MAX))).mul(&meta.gas_price);
    let (code, msg_data) = match &payload.rpc {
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
    let signers = Js::Array(
      payload
        .signers
        .iter()
        .map(|s| {
          Js::object([
            ("public", Js::String(s.pub_key.clone())),
            ("scheme", Js::string(s.scheme.unwrap_or(Scheme::Ed25519).name())),
            (
              "held",
              Js::optional_string(self.holding(&s.pub_key).map(|k| k.name.clone())),
            ),
            (
              "caps",
              Js::Array(
                s.clist
                  .iter()
                  .map(|c| {
                    Js::object([
                      ("name", Js::String(c.name.to_string())),
                      (
                        "args",
                        Js::Array(c.args.iter().map(|a| Js::String(a.render_show())).collect()),
                      ),
                    ])
                  })
                  .collect(),
              ),
            ),
            ("unrestricted", Js::Bool(s.clist.is_empty())),
          ])
        })
        .collect(),
    );
    Js::object([
      ("network", Js::optional_string(payload.network_id.clone())),
      ("chain", Js::String(meta.chain_id.clone())),
      ("sender", Js::String(meta.sender.clone())),
      ("gasLimit", Js::count(meta.gas_limit)),
      ("gasPrice", Js::String(meta.gas_price.to_string())),
      ("maxFee", Js::String(fee.to_string())),
      ("code", Js::String(code)),
      ("data", inspected_js(msg_data)),
      ("nonce", Js::String(payload.nonce.clone())),
      ("creationTime", Js::String(meta.creation_time.to_string())),
      ("ttl", Js::String(meta.ttl.to_string())),
      ("hash", Js::String(data.hash.to_text())),
      ("signers", signers),
      ("verdict", verdict),
    ])
  }

  fn sign_one(&self, data: &SigData, approved: &Approval) -> Json {
    let cmd = data.cmd.as_deref().unwrap_or_default();
    let failure = |msg: String| {
      Json::object([(
        "outcome",
        Json::object([
          ("result", Json::String("failure".to_owned())),
          ("msg", Json::String(msg)),
        ]),
      )])
    };
    let payload = match Payload::from_client_json(cmd) {
      Ok(p) => p,
      Err(e) => return failure(format!("not a command: {e}")),
    };
    let using: Vec<&Held> = match approved {
      Approval::Deny => data.sigs.iter().filter_map(|(k, _)| self.holding(k)).collect(),
      Approval::All => data.sigs.iter().filter_map(|(k, _)| self.holding(k)).collect(),
      Approval::Keys(allowed) => data
        .sigs
        .iter()
        .filter(|(k, _)| allowed.contains(k))
        .filter_map(|(k, _)| self.holding(k))
        .collect(),
    };
    if using.is_empty() {
      return Json::object([("outcome", Json::object([("result", Json::String("noSig".to_owned()))]))]);
    }
    if let Some(reason) = self.refusal(&payload, &using) {
      return failure(reason);
    }
    if matches!(approved, Approval::Deny) {
      return failure("declined in the development wallet".to_owned());
    }
    // Each signature is placed only once it verifies, as any wallet's is.
    let mut signed = data.clone();
    for held in &using {
      if let Err(e) = crate::runtime::keys::sign_data(&mut signed, &held.key) {
        return failure(e.message);
      }
    }
    Json::object([
      (
        "commandSigData",
        Json::object([
          ("cmd", Json::String(cmd.to_owned())),
          (
            "sigs",
            Json::Array(
              signed
                .sigs
                .iter()
                .map(|(k, s)| {
                  Json::object([
                    ("pubKey", Json::String(k.clone())),
                    ("sig", s.as_ref().map_or(Json::Null, |sig| Json::String(sig.clone()))),
                  ])
                })
                .collect(),
            ),
          ),
        ]),
      ),
      (
        "outcome",
        Json::object([
          ("result", Json::String("success".to_owned())),
          ("hash", Json::String(data.hash.to_text())),
        ]),
      ),
    ])
  }
}

/// A value as a value inspector draws it: its kind, and an object's or a
/// guard's fields in order. Integers and decimals are their digits.
fn inspected_js(value: &PactValue) -> Js {
  match value {
    PactValue::String(s) => Js::object([("kind", Js::string("string")), ("value", Js::String(s.to_string()))]),
    PactValue::Integer(i) => Js::object([("kind", Js::string("integer")), ("value", Js::String(i.to_string()))]),
    PactValue::Decimal(_) => Js::object([
      ("kind", Js::string("decimal")),
      ("value", Js::String(value.render_show())),
    ]),
    PactValue::Bool(b) => Js::object([("kind", Js::string("boolean")), ("value", Js::Bool(*b))]),
    PactValue::Unit => Js::object([("kind", Js::string("null"))]),
    PactValue::Time(t) => Js::object([("kind", Js::string("time")), ("value", Js::String(t.to_iso_string()))]),
    PactValue::List(items) => Js::object([
      ("kind", Js::string("list")),
      ("items", Js::Array(items.iter().map(inspected_js).collect())),
    ]),
    PactValue::Object(object) => Js::object([
      ("kind", Js::string("object")),
      (
        "entries",
        Js::Array(
          object
            .iter()
            .map(|(k, v)| Js::object([("key", Js::String(k.0.to_string())), ("value", inspected_js(v))]))
            .collect(),
        ),
      ),
    ]),
    PactValue::Guard(guard) => {
      let tag = match guard.as_ref() {
        Guard::KeySet(_) => "KeySet",
        Guard::KeySetRef(_) => "KeySetRef",
        Guard::User(_) => "UserGuard",
        Guard::Capability(_) => "CapabilityGuard",
        Guard::Module(_) => "ModuleGuard",
        Guard::DefPact(_) => "DefPactGuard",
      };
      let parsed = Json::parse(&value.to_stable_json()).unwrap_or(Json::Null);
      let mut shown = inspected_json_js(&parsed);
      if let Js::Object(ref mut fields) = shown {
        fields.push(("tag".to_owned(), Js::string(tag)));
      }
      shown
    },
    PactValue::ModRef(_) => Js::object([
      ("kind", Js::string("other")),
      ("text", Js::String(value.render_show())),
      ("type", Js::string("module reference")),
    ]),
    PactValue::CapToken(_) => Js::object([
      ("kind", Js::string("other")),
      ("text", Js::String(value.render_show())),
      ("type", Js::string("capability")),
    ]),
    PactValue::Table(_) => Js::object([
      ("kind", Js::string("other")),
      ("text", Js::String(value.render_show())),
      ("type", Js::string("table")),
    ]),
  }
}

fn inspected_json_js(json: &Json) -> Js {
  match json {
    Json::String(s) => Js::object([("kind", Js::string("string")), ("value", Js::String(s.clone()))]),
    Json::Number(n) if !n.contains('.') && !n.contains('e') && !n.contains('E') => {
      Js::object([("kind", Js::string("integer")), ("value", Js::String(n.clone()))])
    },
    Json::Number(n) => Js::object([("kind", Js::string("decimal")), ("value", Js::String(n.clone()))]),
    Json::Bool(b) => Js::object([("kind", Js::string("boolean")), ("value", Js::Bool(*b))]),
    Json::Null => Js::object([("kind", Js::string("null"))]),
    Json::Array(items) => Js::object([
      ("kind", Js::string("list")),
      ("items", Js::Array(items.iter().map(inspected_json_js).collect())),
    ]),
    Json::Object(fields) => Js::object([
      ("kind", Js::string("object")),
      (
        "entries",
        Js::Array(
          fields
            .iter()
            .map(|(k, v)| Js::object([("key", Js::String(k.clone())), ("value", inspected_json_js(v))]))
            .collect(),
        ),
      ),
    ]),
  }
}

/// Every member of the development wallet surface, for the wasm adapter
/// macro `$m` and [`crate::dts::wallet`] to expand.
#[macro_export]
macro_rules! for_each_wallet {
  ($m:ident) => {
    $m! {
      functions {
        /// Seals a key (`secret` hex, whose length tells its scheme, or empty for a new random key
        /// of `scheme`, Ed25519 unless given) in the keystore record format.
        seal_key "sealKey" (name "string", secret "string", passphrase "string", scheme "SigningScheme | undefined") -> "string";
        /// Reads a keystore record's name, public key and scheme without its passphrase.
        key_record "keyRecord" (record "string") -> "KeyRecordInfo";
      }
      classes {
        /// A development wallet holding local dev accounts and opened keystore records,
        /// enforcing its network gate in Rust.
        DevWallet "DevWallet" constructor (local "string") {
          methods {
            allow_network "allowNetwork" (network "string", on "boolean") -> "void";
            hold_dev_accounts "holdDevAccounts" (accounts "readonly DevAccount[]") -> "readonly HeldKey[]";
            unlock "unlock" (record "string", passphrase "string") -> "KeyRecordInfo";
            held "held" () -> "readonly HeldKey[]";
            review "review" (request "string") -> "readonly Review[]";
            sign "sign" (request "string", approved "readonly (boolean | readonly string[])[]") -> "string";
          }
          factories {}
        }
      }
    }
  };
}

/// The shapes of the development wallet surface's values.
pub const SHAPES: &[Shape] = &[
  crate::runtime::SIGNING_SCHEME,
  crate::runtime::SIGNATURE_SCHEME,
  Interface {
    name: "KeyRecordInfo",
    doc: "A keystore record's clear fields, read without its passphrase, its key as a keyset holds it and its account.",
    fields: &[
      ("name", "string", false),
      ("public", "string", false),
      ("scheme", "SigningScheme", false),
      ("keysetKey", "string", false),
      ("account", "string", false),
    ],
  },
  Interface {
    name: "DevAccount",
    doc: "A published development account for a local network; its secret's length tells its scheme where none is named, and `keysetKey` is its key as a keyset holds it.",
    fields: &[
      ("name", "string", false),
      ("account", "string", false),
      ("public", "string", false),
      ("secret", "string", false),
      ("scheme", "SigningScheme", true),
      ("keysetKey", "string", true),
    ],
  },
  Interface {
    name: "HeldKey",
    doc: "A key currently held open in the development wallet: its public key in hex, scheme, key as a keyset holds it and principal account.",
    fields: &[
      ("name", "string", false),
      ("public", "string", false),
      ("scheme", "SigningScheme", false),
      ("keysetKey", "string", false),
      ("account", "string", false),
      ("dev", "boolean", false),
    ],
  },
  Alias {
    name: "RawInspected",
    doc: "A Pact value structured for a value inspector.",
    ty: "{ readonly kind: \"string\" | \"decimal\" | \"time\" | \"integer\"; readonly value: string } | { readonly kind: \"boolean\"; readonly value: boolean } | { readonly kind: \"null\" } | { readonly kind: \"list\"; readonly items: readonly RawInspected[] } | { readonly kind: \"object\"; readonly entries: readonly { readonly key: string; readonly value: RawInspected }[]; readonly tag?: string } | { readonly kind: \"other\"; readonly text: string; readonly type?: string }",
  },
  Interface {
    name: "Review",
    doc: "What one command of a signing request asks, as Rust reads its payload.",
    fields: &[
      ("network", "string | null", false),
      ("chain", "string", false),
      ("sender", "string", false),
      ("gasLimit", "number", false),
      ("gasPrice", "string", false),
      ("maxFee", "string", false),
      ("code", "string", false),
      ("data", "RawInspected", false),
      ("nonce", "string", false),
      ("creationTime", "string", false),
      ("ttl", "string", false),
      ("hash", "string", false),
      (
        "signers",
        "readonly { readonly public: string; readonly scheme: SignatureScheme; readonly held: string | null; readonly caps: readonly { readonly name: string; readonly args: readonly string[] }[]; readonly unrestricted: boolean }[]",
        false,
      ),
      ("verdict", "\"silent\" | \"ask\" | { readonly refused: string }", false),
    ],
  },
];

//! A single sealed key record (`docs/plans/project-and-deploy.md` section 4.3):
//! the JSON format `pact`'s keystore files and the development wallet share.
//! The secret is sealed with XChaCha20-Poly1305 under an Argon2id key derived
//! from the NFKC-normalised passphrase; the name, scheme and public key sit
//! in clear as associated data.

use std::fmt;

use kda_pact_crypto::{
  KdfParams, SealError, argon2id, decode_base64url, ed25519_public_key, encode_base16, encode_base64url, open,
  random_bytes, seal,
};
use kda_pact_value::json::Json;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::KeyFile;

const VERSION: &str = "1";
const SCHEME: &str = "ED25519";

#[derive(Debug)]
pub enum KeyRecordError {
  Name(String),
  Format(String),
  Seal(SealError),
}

impl fmt::Display for KeyRecordError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Name(n) => write!(
        f,
        "`{n}` cannot name a key: start with a letter, then use letters, digits, `-` or `_`"
      ),
      Self::Format(message) => write!(f, "{message}"),
      Self::Seal(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for KeyRecordError {}

/// Whether `name` is a valid key name: ASCII letter followed by ASCII letters,
/// digits, `-` or `_`.
#[must_use]
pub fn valid_key_name(name: &str) -> bool {
  let mut chars = name.chars();
  chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The passphrase as the KDF takes it: NFKC-normalised, so that the same
/// passphrase typed as composed or decomposed Unicode opens the same file.
fn normalized(passphrase: &str) -> Zeroizing<String> {
  Zeroizing::new(passphrase.nfkc().collect())
}

/// What the cipher authenticates besides the secret: the file's clear
/// fields, so none can be edited to claim another key.
fn associated(name: &str, public: &str) -> Vec<u8> {
  format!("{VERSION}\0{name}\0{SCHEME}\0{public}").into_bytes()
}

/// One sealed key: the keystore's file for it, and the record the
/// browser's development wallet keeps, the same text either way. The name,
/// scheme and public key are in clear and authenticated with the secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRecord {
  pub name: String,
  pub public: String,
  params: KdfParams,
  salt: Vec<u8>,
  nonce: [u8; 24],
  ciphertext: Vec<u8>,
}

impl KeyRecord {
  /// `secret` sealed under `passphrase` as the key `name`.
  ///
  /// # Errors
  ///
  /// An invalid name, or no randomness.
  pub fn seal(name: &str, secret: &[u8; 32], passphrase: &str, params: KdfParams) -> Result<Self, KeyRecordError> {
    if !valid_key_name(name) {
      return Err(KeyRecordError::Name(name.to_owned()));
    }
    let public = encode_base16(&ed25519_public_key(secret));
    let salt: [u8; 16] = random_bytes().map_err(KeyRecordError::Seal)?;
    let nonce: [u8; 24] = random_bytes().map_err(KeyRecordError::Seal)?;
    let norm = normalized(passphrase);
    let key = Zeroizing::new(argon2id(norm.as_bytes(), &salt, params).map_err(KeyRecordError::Seal)?);
    let ciphertext = seal(&key, &nonce, &associated(name, &public), secret).map_err(KeyRecordError::Seal)?;
    Ok(Self {
      name: name.to_owned(),
      public,
      params,
      salt: salt.to_vec(),
      nonce,
      ciphertext,
    })
  }

  /// The record's text, as the keystore writes it.
  #[must_use]
  pub fn encode(&self) -> String {
    let text = |s: &str| Json::String(s.to_owned());
    let number = |n: u32| Json::Number(n.to_string());
    Json::object([
      ("version", Json::Number(VERSION.to_owned())),
      ("name", text(&self.name)),
      ("scheme", text(SCHEME)),
      ("public", text(&self.public)),
      (
        "kdf",
        Json::object([
          ("name", text("argon2id")),
          ("m", number(self.params.memory_kib)),
          ("t", number(self.params.passes)),
          ("p", number(self.params.lanes)),
          ("salt", text(&encode_base64url(&self.salt))),
        ]),
      ),
      (
        "cipher",
        Json::object([
          ("name", text("xchacha20-poly1305")),
          ("nonce", text(&encode_base64url(&self.nonce))),
        ]),
      ),
      ("ciphertext", text(&encode_base64url(&self.ciphertext))),
    ])
    .encode()
  }

  /// A record from its text; `None` for anything that is not a key of
  /// this version and scheme.
  #[must_use]
  pub fn parse(text: &str) -> Option<Self> {
    let json = Json::parse(text)?;
    let text = |j: &Json, key: &str| j.get(key).and_then(Json::as_str).map(str::to_owned);
    let number = |j: &Json, key: &str| match j.get(key) {
      Some(Json::Number(n)) => n.parse::<u32>().ok(),
      _ => None,
    };
    let bytes = |j: &Json, key: &str| decode_base64url(text(j, key)?.as_bytes()).ok();
    if !matches!(json.get("version"), Some(Json::Number(v)) if v == VERSION)
      || text(&json, "scheme").as_deref() != Some(SCHEME)
    {
      return None;
    }
    let kdf = json.get("kdf")?;
    let cipher = json.get("cipher")?;
    if text(kdf, "name").as_deref() != Some("argon2id") || text(cipher, "name").as_deref() != Some("xchacha20-poly1305")
    {
      return None;
    }
    let name = text(&json, "name")?;
    if !valid_key_name(&name) {
      return None;
    }
    let params = KdfParams {
      memory_kib: number(kdf, "m")?,
      passes: number(kdf, "t")?,
      lanes: number(kdf, "p")?,
    };
    params.validate().ok()?;
    let salt = bytes(kdf, "salt")?;
    if !(KdfParams::MIN_SALT_LEN..=KdfParams::MAX_SALT_LEN).contains(&salt.len()) {
      return None;
    }
    Some(Self {
      name,
      public: text(&json, "public")?,
      params,
      salt,
      nonce: bytes(cipher, "nonce")?.try_into().ok()?,
      ciphertext: bytes(&json, "ciphertext")?,
    })
  }

  /// The key itself, with its passphrase.
  ///
  /// # Errors
  ///
  /// A wrong passphrase, or a record that was changed.
  pub fn open(&self, passphrase: &str) -> Result<KeyFile, KeyRecordError> {
    let norm = normalized(passphrase);
    let key = Zeroizing::new(argon2id(norm.as_bytes(), &self.salt, self.params).map_err(KeyRecordError::Seal)?);
    let secret = Zeroizing::new(
      open(
        &key,
        &self.nonce,
        &associated(&self.name, &self.public),
        &self.ciphertext,
      )
      .map_err(KeyRecordError::Seal)?,
    );
    let secret: [u8; 32] = secret
      .as_slice()
      .try_into()
      .map_err(|_| KeyRecordError::Format("the sealed secret is not 32 bytes".to_owned()))?;
    let public = ed25519_public_key(&secret);
    if encode_base16(&public) != self.public {
      return Err(KeyRecordError::Format(
        "the secret does not match the public key".to_owned(),
      ));
    }
    Ok(KeyFile { public, secret })
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  const CHEAP: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };

  #[test]
  fn seal_encode_parse_and_open_round_trip() {
    let secret = [9u8; 32];
    let record = KeyRecord::seal("deployer", &secret, "caf\u{e9}", CHEAP).unwrap();
    let parsed = KeyRecord::parse(&record.encode()).unwrap();
    assert_eq!(parsed, record);
    let opened = parsed.open("cafe\u{301}").unwrap();
    assert_eq!(opened.secret, secret);
    let dbg = format!("{opened:?}");
    assert!(!dbg.contains("09090909"), "Debug must redact secret: {dbg}");
    assert!(matches!(
      parsed.open("wrong"),
      Err(KeyRecordError::Seal(SealError::Open))
    ));
    assert!(matches!(
      KeyRecord::seal("1bad", &secret, "pass", CHEAP),
      Err(KeyRecordError::Name(_))
    ));
  }

  #[test]
  fn parse_rejects_excessive_kdf_parameters() {
    let secret = [9u8; 32];
    let record = KeyRecord::seal("deployer", &secret, "pass", CHEAP).unwrap();
    let malicious = record.encode().replace("\"m\":64", "\"m\":2000000");
    assert!(KeyRecord::parse(&malicious).is_none());
  }
}

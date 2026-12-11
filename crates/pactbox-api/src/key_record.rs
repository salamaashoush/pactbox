//! A single sealed key record (`docs/plans/project-and-deploy.md` section 4.3):
//! the JSON format `pact`'s keystore files and the development wallet share.
//! The secret is sealed with XChaCha20-Poly1305 under an Argon2id key derived
//! from the NFKC-normalised passphrase; the name, scheme and public key sit
//! in clear as associated data. A record holds an ed25519 key (its 32-byte
//! seed) or an SLH-DSA key (FIPS 205's secret key encoding), and names its
//! scheme as commands do.

use std::fmt;

use pactbox_crypto::{
  Ed448Keypair, KdfParams, SealError, argon2id, decode_base64url, ed448_public_key, ed25519_public_key, encode_base16,
  encode_base64url, open, random_bytes, seal,
};
use pactbox_value::json::Json;
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::command::{Scheme, SigSchemes};
use crate::{KeyFile, SigningKey};

const VERSION: &str = "1";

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
fn associated(name: &str, scheme: Scheme, public: &str) -> Vec<u8> {
  format!("{VERSION}\0{name}\0{}\0{public}", scheme.name()).into_bytes()
}

/// One sealed key: the keystore's file for it, and the record the
/// browser's development wallet keeps, the same text either way. The name,
/// scheme and public key are in clear and authenticated with the secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRecord {
  pub name: String,
  /// [`Scheme::Ed25519`] or one of [`Scheme::SlhDsa`].
  pub scheme: Scheme,
  /// The public key in lower-case hex, as a command's signer names it.
  pub public: String,
  params: KdfParams,
  salt: Vec<u8>,
  nonce: [u8; 24],
  ciphertext: Vec<u8>,
}

impl KeyRecord {
  /// `key` sealed under `passphrase` as the key `name`: an Ed25519 key's
  /// 32-byte seed, or an SLH-DSA key's secret key encoding, `4n` bytes.
  ///
  /// # Errors
  ///
  /// An invalid name, or no randomness.
  pub fn seal(name: &str, key: &SigningKey, passphrase: &str, params: KdfParams) -> Result<Self, KeyRecordError> {
    let (scheme, public, secret) = (key.scheme(), key.public_hex(), key.secret_bytes());
    if !valid_key_name(name) {
      return Err(KeyRecordError::Name(name.to_owned()));
    }
    let salt: [u8; 16] = random_bytes().map_err(KeyRecordError::Seal)?;
    let nonce: [u8; 24] = random_bytes().map_err(KeyRecordError::Seal)?;
    let norm = normalized(passphrase);
    let sealing = Zeroizing::new(argon2id(norm.as_bytes(), &salt, params).map_err(KeyRecordError::Seal)?);
    let ciphertext =
      seal(&sealing, &nonce, &associated(name, scheme, &public), secret).map_err(KeyRecordError::Seal)?;
    Ok(Self {
      name: name.to_owned(),
      scheme,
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
      ("scheme", text(self.scheme.name())),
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
    if !matches!(json.get("version"), Some(Json::Number(v)) if v == VERSION) {
      return None;
    }
    let scheme = Scheme::from_name(&text(&json, "scheme")?, SigSchemes::PostQuantum)?;
    if scheme == Scheme::WebAuthn {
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
      scheme,
      public: text(&json, "public")?,
      params,
      salt,
      nonce: bytes(cipher, "nonce")?.try_into().ok()?,
      ciphertext: bytes(&json, "ciphertext")?,
    })
  }

  /// The ed25519 key itself, with its passphrase.
  ///
  /// # Errors
  ///
  /// A wrong passphrase, a record that was changed, or a key of another
  /// scheme.
  pub fn open(&self, passphrase: &str) -> Result<KeyFile, KeyRecordError> {
    match self.open_key(passphrase)? {
      SigningKey::Ed25519(key) => Ok(key),
      SigningKey::Ed448(_) => Err(KeyRecordError::Format(format!(
        "`{}` is an {} key, not an ED25519 one",
        self.name,
        self.scheme.name()
      ))),
      #[cfg(feature = "slh-dsa-signing")]
      SigningKey::SlhDsa(_) => Err(KeyRecordError::Format(format!(
        "`{}` is an {} key, not an ED25519 one",
        self.name,
        self.scheme.name()
      ))),
    }
  }

  /// The key itself, of whichever scheme, with its passphrase.
  ///
  /// # Errors
  ///
  /// A wrong passphrase, or a record that was changed.
  pub fn open_key(&self, passphrase: &str) -> Result<SigningKey, KeyRecordError> {
    let norm = normalized(passphrase);
    let key = Zeroizing::new(argon2id(norm.as_bytes(), &self.salt, self.params).map_err(KeyRecordError::Seal)?);
    let secret = Zeroizing::new(
      open(
        &key,
        &self.nonce,
        &associated(&self.name, self.scheme, &self.public),
        &self.ciphertext,
      )
      .map_err(KeyRecordError::Seal)?,
    );
    if self.scheme == Scheme::Ed448 {
      let secret: [u8; 57] = secret
        .as_slice()
        .try_into()
        .map_err(|_| KeyRecordError::Format("the sealed secret is not 57 bytes".to_owned()))?;
      let public = ed448_public_key(&secret);
      if encode_base16(&public) != self.public {
        return Err(KeyRecordError::Format(
          "the secret does not match the public key".to_owned(),
        ));
      }
      return Ok(SigningKey::Ed448(Box::new(Ed448Keypair { public, secret })));
    }
    #[cfg(not(feature = "slh-dsa-signing"))]
    if let Scheme::SlhDsa(params) = self.scheme {
      return Err(KeyRecordError::Format(format!(
        "`{}` is an {} key, which this build does not sign with",
        self.name,
        params.name()
      )));
    }
    #[cfg(feature = "slh-dsa-signing")]
    if let Scheme::SlhDsa(params) = self.scheme {
      let key = pactbox_crypto::SlhDsaKeypair::from_authenticated_secret_key(params, &secret)
        .ok_or_else(|| KeyRecordError::Format(format!("the sealed secret is not an {} secret key", params.name())))?;
      if key.public_key_hex() != self.public {
        return Err(KeyRecordError::Format(
          "the secret does not match the public key".to_owned(),
        ));
      }
      return Ok(SigningKey::SlhDsa(key));
    }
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
    Ok(SigningKey::Ed25519(KeyFile { public, secret }))
  }
}

#[cfg(test)]
mod tests {
  #[cfg(feature = "slh-dsa-signing")]
  use pactbox_crypto::SlhDsa;

  use super::*;

  const CHEAP: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };

  #[test]
  fn seal_encode_parse_and_open_round_trip() {
    let secret = [9u8; 32];
    let record = KeyRecord::seal("deployer", &SigningKey::ed25519(secret), "caf\u{e9}", CHEAP).unwrap();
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
      KeyRecord::seal("1bad", &SigningKey::ed25519(secret), "pass", CHEAP),
      Err(KeyRecordError::Name(_))
    ));
  }

  #[cfg(feature = "slh-dsa-signing")]
  #[test]
  fn slh_dsa_keys_seal_with_their_scheme() {
    for params in SlhDsa::ALL {
      let key = params.keypair_from_seeds(&vec![4u8; 3 * params.n()], 2);
      let record = KeyRecord::seal("pq", &SigningKey::SlhDsa(key.clone()), "pass", CHEAP).unwrap();
      let text = record.encode();
      assert!(text.contains(&format!("\"scheme\":\"{}\"", params.name())), "{text}");
      let parsed = KeyRecord::parse(&text).unwrap();
      assert_eq!(parsed.scheme, Scheme::SlhDsa(params));
      assert_eq!(parsed.public, key.public_key_hex());
      match parsed.open_key("pass").unwrap() {
        SigningKey::SlhDsa(opened) => assert_eq!(opened.secret_key(), key.secret_key()),
        SigningKey::Ed25519(_) | SigningKey::Ed448(_) => panic!("an SLH-DSA key"),
      }
      assert!(matches!(parsed.open("pass"), Err(KeyRecordError::Format(_))));
      // The scheme is authenticated with the secret.
      let other = SlhDsa::ALL.into_iter().find(|p| *p != params).unwrap();
      let forged = KeyRecord::parse(&text.replace(params.name(), other.name())).unwrap();
      assert!(matches!(
        forged.open_key("pass"),
        Err(KeyRecordError::Seal(SealError::Open))
      ));
    }
    let webauthn = KeyRecord::seal("k", &SigningKey::ed25519([1u8; 32]), "p", CHEAP)
      .unwrap()
      .encode()
      .replace("ED25519", "WebAuthn");
    assert!(KeyRecord::parse(&webauthn).is_none());
  }

  #[test]
  fn parse_rejects_excessive_kdf_parameters() {
    let secret = [9u8; 32];
    let record = KeyRecord::seal("deployer", &SigningKey::ed25519(secret), "pass", CHEAP).unwrap();
    let malicious = record.encode().replace("\"m\":64", "\"m\":2000000");
    assert!(KeyRecord::parse(&malicious).is_none());
  }
}

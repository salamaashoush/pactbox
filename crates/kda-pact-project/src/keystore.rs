//! The keystore (`docs/plans/project-and-deploy.md` section 4.3): one JSON
//! file per key in a directory outside any project, the secret sealed with
//! a key Argon2id derives from a passphrase, the public key in clear so
//! plans and dry runs never need the passphrase.

use std::fmt;
use std::path::{Path, PathBuf};

use kda_pact_api::KeyFile;
use kda_pact_crypto::{
  KdfParams, SealError, argon2id, decode_base64url, ed25519_public_key, encode_base16, encode_base64url, open,
  random_bytes, seal,
};
use kda_pact_value::json::Json;
use unicode_normalization::UnicodeNormalization;

const VERSION: &str = "1";
const SCHEME: &str = "ED25519";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredKey {
  pub name: String,
  pub public: String,
}

#[derive(Debug)]
pub enum KeystoreError {
  Io { path: PathBuf, error: std::io::Error },
  Name(String),
  Exists(String),
  Missing(String),
  Format { path: PathBuf, message: String },
  Seal(SealError),
}

impl fmt::Display for KeystoreError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
      Self::Name(n) => write!(
        f,
        "`{n}` cannot name a key: start with a letter, then use letters, digits, `-` or `_`"
      ),
      Self::Exists(n) => write!(f, "the keystore already has a key `{n}`"),
      Self::Missing(n) => write!(f, "the keystore has no key `{n}`"),
      Self::Format { path, message } => write!(f, "{}: {message}", path.display()),
      Self::Seal(e) => write!(f, "{e}"),
    }
  }
}

impl std::error::Error for KeystoreError {}

pub struct Keystore {
  dir: PathBuf,
  params: KdfParams,
}

/// The passphrase as the KDF takes it: NFKC-normalised, so that the same
/// passphrase typed as composed or decomposed Unicode opens the same file.
fn normalized(passphrase: &str) -> String {
  passphrase.nfkc().collect()
}

/// What the cipher authenticates besides the secret: the file's clear
/// fields, so none can be edited to claim another key.
fn associated(name: &str, public: &str) -> Vec<u8> {
  format!("{VERSION}\0{name}\0{SCHEME}\0{public}").into_bytes()
}

fn valid_name(name: &str) -> bool {
  let mut chars = name.chars();
  chars.next().is_some_and(|c| c.is_ascii_alphabetic())
    && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Keystore {
  /// The keystore in `dir`, sealing with RFC 9106's recommended Argon2id
  /// cost.
  #[must_use]
  pub fn new(dir: PathBuf) -> Self {
    Self::with_params(dir, KdfParams::RECOMMENDED)
  }

  /// The user's keystore directory: `keys` in `$PACT_HOME` when it is set,
  /// else `pact/keys` in the platform's config directory.
  #[cfg(feature = "node")]
  #[must_use]
  pub fn default_dir() -> Option<PathBuf> {
    match std::env::var_os("PACT_HOME") {
      Some(home) => Some(PathBuf::from(home).join("keys")),
      None => dirs::config_dir().map(|d| d.join("pact").join("keys")),
    }
  }

  /// A keystore sealing new keys at another cost; a key opens with the
  /// cost written in its file whatever this is.
  #[must_use]
  pub fn with_params(dir: PathBuf, params: KdfParams) -> Self {
    Self { dir, params }
  }

  fn path(&self, name: &str) -> Result<PathBuf, KeystoreError> {
    if valid_name(name) {
      Ok(self.dir.join(format!("{name}.json")))
    } else {
      Err(KeystoreError::Name(name.to_owned()))
    }
  }

  /// Seals `secret` under `passphrase` as the key `name`.
  ///
  /// # Errors
  ///
  /// An invalid or taken name, no randomness, or the file not written.
  pub fn create(&self, name: &str, secret: &[u8; 32], passphrase: &str) -> Result<StoredKey, KeystoreError> {
    let path = self.path(name)?;
    if path.exists() {
      return Err(KeystoreError::Exists(name.to_owned()));
    }
    let record = KeyRecord::seal(name, secret, passphrase, self.params)?;
    write_private(&self.dir, &path, &(record.encode() + "\n"))?;
    Ok(StoredKey {
      name: name.to_owned(),
      public: record.public,
    })
  }

  /// Every key, by name.
  ///
  /// # Errors
  ///
  /// The directory or a key file unreadable.
  pub fn list(&self) -> Result<Vec<StoredKey>, KeystoreError> {
    let entries = match std::fs::read_dir(&self.dir) {
      Ok(e) => e,
      Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
      Err(error) => {
        return Err(KeystoreError::Io {
          path: self.dir.clone(),
          error,
        });
      },
    };
    let mut out = Vec::new();
    for entry in entries {
      let path = entry
        .map_err(|error| KeystoreError::Io {
          path: self.dir.clone(),
          error,
        })?
        .path();
      if let Some(name) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_suffix(".json"))
        .filter(|n| valid_name(n))
      {
        out.push(StoredKey {
          name: name.to_owned(),
          public: self.public(name)?,
        });
      }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
  }

  /// The key's public key, read without the passphrase.
  ///
  /// # Errors
  ///
  /// No such key, or a file that is not a key.
  pub fn public(&self, name: &str) -> Result<String, KeystoreError> {
    let (_, file) = self.read(name)?;
    Ok(file.public)
  }

  /// The key itself, with its passphrase.
  ///
  /// # Errors
  ///
  /// No such key, a wrong passphrase, or a file that was changed.
  pub fn unlock(&self, name: &str, passphrase: &str) -> Result<KeyFile, KeystoreError> {
    let (path, record) = self.read(name)?;
    record.open(passphrase).map_err(|e| match e {
      KeystoreError::Format { message, .. } => KeystoreError::Format { path, message },
      other => other,
    })
  }

  /// Deletes the key's file.
  ///
  /// # Errors
  ///
  /// No such key, or the file not removed.
  pub fn remove(&self, name: &str) -> Result<(), KeystoreError> {
    let path = self.path(name)?;
    std::fs::remove_file(&path).map_err(|error| {
      if error.kind() == std::io::ErrorKind::NotFound {
        KeystoreError::Missing(name.to_owned())
      } else {
        KeystoreError::Io { path, error }
      }
    })
  }

  fn read(&self, name: &str) -> Result<(PathBuf, KeyRecord), KeystoreError> {
    let path = self.path(name)?;
    let text = std::fs::read_to_string(&path).map_err(|error| {
      if error.kind() == std::io::ErrorKind::NotFound {
        KeystoreError::Missing(name.to_owned())
      } else {
        KeystoreError::Io {
          path: path.clone(),
          error,
        }
      }
    })?;
    let record = KeyRecord::parse(&text)
      .filter(|r| r.name == name)
      .ok_or_else(|| KeystoreError::Format {
        path: path.clone(),
        message: "not a pact keystore file of version 1".to_owned(),
      })?;
    Ok((path, record))
  }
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
  pub fn seal(name: &str, secret: &[u8; 32], passphrase: &str, params: KdfParams) -> Result<Self, KeystoreError> {
    if !valid_name(name) {
      return Err(KeystoreError::Name(name.to_owned()));
    }
    let public = encode_base16(&ed25519_public_key(secret));
    let salt: [u8; 16] = random_bytes().map_err(KeystoreError::Seal)?;
    let nonce: [u8; 24] = random_bytes().map_err(KeystoreError::Seal)?;
    let key = argon2id(normalized(passphrase).as_bytes(), &salt, params).map_err(KeystoreError::Seal)?;
    let ciphertext = seal(&key, &nonce, &associated(name, &public), secret);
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
    if !valid_name(&name) {
      return None;
    }
    Some(Self {
      name,
      public: text(&json, "public")?,
      params: KdfParams {
        memory_kib: number(kdf, "m")?,
        passes: number(kdf, "t")?,
        lanes: number(kdf, "p")?,
      },
      salt: bytes(kdf, "salt")?,
      nonce: bytes(cipher, "nonce")?.try_into().ok()?,
      ciphertext: bytes(&json, "ciphertext")?,
    })
  }

  /// The key itself, with its passphrase.
  ///
  /// # Errors
  ///
  /// A wrong passphrase, or a record that was changed.
  pub fn open(&self, passphrase: &str) -> Result<KeyFile, KeystoreError> {
    let format = |message: &str| KeystoreError::Format {
      path: PathBuf::new(),
      message: message.to_owned(),
    };
    let key = argon2id(normalized(passphrase).as_bytes(), &self.salt, self.params).map_err(KeystoreError::Seal)?;
    let secret = open(
      &key,
      &self.nonce,
      &associated(&self.name, &self.public),
      &self.ciphertext,
    )
    .map_err(KeystoreError::Seal)?;
    let secret: [u8; 32] = secret
      .try_into()
      .map_err(|_| format("the sealed secret is not 32 bytes"))?;
    let public = ed25519_public_key(&secret);
    if encode_base16(&public) != self.public {
      return Err(format("the secret does not match the public key"));
    }
    Ok(KeyFile { public, secret })
  }
}

/// Writes `text` to `path` so that no reader sees half a file and only the
/// owner can read it: a temporary file of mode 0600, flushed, renamed.
fn write_private(dir: &Path, path: &Path, text: &str) -> Result<(), KeystoreError> {
  use std::io::Write as _;
  let io = |path: &Path| {
    let path = path.to_path_buf();
    move |error| KeystoreError::Io { path, error }
  };
  std::fs::create_dir_all(dir).map_err(io(dir))?;
  let tmp = path.with_extension("json.tmp");
  let mut options = std::fs::OpenOptions::new();
  options.write(true).create_new(true);
  #[cfg(unix)]
  std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
  let mut file = options.open(&tmp).map_err(io(&tmp))?;
  file
    .write_all(text.as_bytes())
    .and_then(|()| file.sync_all())
    .map_err(io(&tmp))?;
  std::fs::rename(&tmp, path).map_err(io(path))
}

#[cfg(test)]
mod tests {
  use super::*;

  const CHEAP: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };

  fn store(name: &str) -> Keystore {
    let dir = std::env::temp_dir().join(format!("kda-pact-keystore-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Keystore::with_params(dir, CHEAP)
  }

  #[test]
  fn a_key_opens_with_its_passphrase_only() {
    let ks = store("open");
    let secret = [9u8; 32];
    let stored = ks.create("deployer", &secret, "caf\u{e9}").unwrap();
    assert_eq!(stored.public, encode_base16(&ed25519_public_key(&secret)));
    assert_eq!(ks.public("deployer").unwrap(), stored.public);
    // The same passphrase with a decomposed é.
    assert_eq!(ks.unlock("deployer", "cafe\u{301}").unwrap().secret, secret);
    assert!(matches!(
      ks.unlock("deployer", "cafe"),
      Err(KeystoreError::Seal(SealError::Open))
    ));
    assert!(matches!(
      ks.create("deployer", &secret, "x"),
      Err(KeystoreError::Exists(_))
    ));
    assert_eq!(ks.list().unwrap(), [stored]);
    ks.remove("deployer").unwrap();
    assert!(matches!(ks.public("deployer"), Err(KeystoreError::Missing(_))));
  }

  #[test]
  fn a_record_is_the_keystore_file_and_opens_on_its_own() {
    let ks = store("record");
    let stored = ks.create("deployer", &[7u8; 32], "pass").unwrap();
    let text = std::fs::read_to_string(ks.path("deployer").unwrap()).unwrap();
    let record = KeyRecord::parse(&text).unwrap();
    assert_eq!(record.encode() + "\n", text);
    assert_eq!(record.public, stored.public);
    assert_eq!(record.open("pass").unwrap().secret, [7u8; 32]);
    assert!(matches!(
      record.open("other"),
      Err(KeystoreError::Seal(SealError::Open))
    ));
    // A record sealed away from any keystore is one the keystore reads.
    let sealed = KeyRecord::seal("imported", &[6u8; 32], "pass", CHEAP).unwrap();
    std::fs::write(ks.path("imported").unwrap(), sealed.encode()).unwrap();
    assert_eq!(ks.unlock("imported", "pass").unwrap().secret, [6u8; 32]);
    // A file renamed is not the key it names.
    std::fs::write(ks.path("renamed").unwrap(), sealed.encode()).unwrap();
    assert!(matches!(
      ks.unlock("renamed", "pass"),
      Err(KeystoreError::Format { .. })
    ));
    assert!(KeyRecord::seal("1bad", &[6u8; 32], "pass", CHEAP).is_err());
  }

  #[test]
  fn a_file_claiming_another_public_key_does_not_open() {
    let ks = store("forged");
    ks.create("deployer", &[9u8; 32], "pass").unwrap();
    let path = ks.path("deployer").unwrap();
    let other = encode_base16(&ed25519_public_key(&[8u8; 32]));
    let text = std::fs::read_to_string(&path).unwrap();
    let public = ks.public("deployer").unwrap();
    std::fs::write(&path, text.replace(&public, &other)).unwrap();
    assert!(matches!(
      ks.unlock("deployer", "pass"),
      Err(KeystoreError::Seal(SealError::Open))
    ));
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt as _;
      ks.create("second", &[1u8; 32], "pass").unwrap();
      let mode = std::fs::metadata(ks.path("second").unwrap())
        .unwrap()
        .permissions()
        .mode();
      assert_eq!(mode & 0o777, 0o600);
    }
  }
}

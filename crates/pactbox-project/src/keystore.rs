//! The keystore (`docs/plans/project-and-deploy.md` section 4.3): one JSON
//! file per key in a directory outside any project, the secret sealed with
//! a key Argon2id derives from a passphrase, the public key in clear so
//! plans and dry runs never need the passphrase.

use std::fmt;
use std::path::{Path, PathBuf};

use pactbox_api::{KeyRecord, KeyRecordError, Scheme, SigningKey, valid_key_name};
use pactbox_crypto::{KdfParams, SealError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredKey {
  pub name: String,
  /// The public key in hex, as a command's signer names it.
  pub public: String,
  pub scheme: Scheme,
}

impl StoredKey {
  /// The public key as a keyset holds it: `q` and hex for SLH-DSA, 64-hex
  /// Blake2b-256 digest for Ed448.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    pactbox_api::Signer::keyset_key_of(self.scheme, &self.public)
  }

  /// The standalone signer key string that [`pactbox_api::Signer::for_keyset_key`]
  /// parses back into this key's signer.
  #[must_use]
  pub fn signer_key(&self) -> String {
    pactbox_api::Signer::signer_key_of(self.scheme, &self.public)
  }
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

impl From<KeyRecordError> for KeystoreError {
  fn from(error: KeyRecordError) -> Self {
    match error {
      KeyRecordError::Name(n) => Self::Name(n),
      KeyRecordError::Format(message) => Self::Format {
        path: PathBuf::new(),
        message,
      },
      KeyRecordError::Seal(e) => Self::Seal(e),
    }
  }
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
    if valid_key_name(name) {
      Ok(self.dir.join(format!("{name}.json")))
    } else {
      Err(KeystoreError::Name(name.to_owned()))
    }
  }

  /// Seals `key` under `passphrase` as the key `name`.
  ///
  /// # Errors
  ///
  /// An invalid or taken name, no randomness, or the file not written.
  pub fn create(&self, name: &str, key: &SigningKey, passphrase: &str) -> Result<StoredKey, KeystoreError> {
    let path = self.path(name)?;
    if path.exists() {
      return Err(KeystoreError::Exists(name.to_owned()));
    }
    let record = KeyRecord::seal(name, key, passphrase, self.params)?;
    write_private(&self.dir, &path, &(record.encode() + "\n"))?;
    Ok(StoredKey {
      name: name.to_owned(),
      public: record.public,
      scheme: record.scheme,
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
        .filter(|n| valid_key_name(n))
      {
        out.push(self.public(name)?);
      }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
  }

  /// The key's public key and scheme, read without the passphrase.
  ///
  /// # Errors
  ///
  /// No such key, or a file that is not a key.
  pub fn public(&self, name: &str) -> Result<StoredKey, KeystoreError> {
    let (_, file) = self.read(name)?;
    Ok(StoredKey {
      name: file.name,
      public: file.public,
      scheme: file.scheme,
    })
  }

  /// The key itself, with its passphrase.
  ///
  /// # Errors
  ///
  /// No such key, a wrong passphrase, or a file that was changed.
  pub fn unlock(&self, name: &str, passphrase: &str) -> Result<SigningKey, KeystoreError> {
    let (path, record) = self.read(name)?;
    record.open_key(passphrase).map_err(|e| match e {
      KeyRecordError::Format(message) => KeystoreError::Format { path, message },
      other => KeystoreError::from(other),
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
  use pactbox_crypto::{ed25519_public_key, encode_base16};

  use super::*;

  const CHEAP: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };

  fn store(name: &str) -> Keystore {
    let dir = std::env::temp_dir().join(format!("pactbox-keystore-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    Keystore::with_params(dir, CHEAP)
  }

  #[test]
  fn a_key_opens_with_its_passphrase_only() {
    let ks = store("open");
    let secret = [9u8; 32];
    let stored = ks
      .create("deployer", &SigningKey::ed25519(secret), "caf\u{e9}")
      .unwrap();
    assert_eq!(stored.public, encode_base16(&ed25519_public_key(&secret)));
    assert_eq!(ks.public("deployer").unwrap(), stored);
    // The same passphrase with a decomposed é.
    assert_eq!(
      ks.unlock("deployer", "cafe\u{301}").unwrap(),
      SigningKey::ed25519(secret)
    );
    assert!(matches!(
      ks.unlock("deployer", "cafe"),
      Err(KeystoreError::Seal(SealError::Open))
    ));
    assert!(matches!(
      ks.create("deployer", &SigningKey::ed25519(secret), "x"),
      Err(KeystoreError::Exists(_))
    ));
    assert_eq!(ks.list().unwrap(), [stored]);
    ks.remove("deployer").unwrap();
    assert!(matches!(ks.public("deployer"), Err(KeystoreError::Missing(_))));
  }

  #[test]
  fn a_record_is_the_keystore_file_and_opens_on_its_own() {
    let ks = store("record");
    let stored = ks.create("deployer", &SigningKey::ed25519([7u8; 32]), "pass").unwrap();
    let text = std::fs::read_to_string(ks.path("deployer").unwrap()).unwrap();
    let record = KeyRecord::parse(&text).unwrap();
    assert_eq!(record.encode() + "\n", text);
    assert_eq!(record.public, stored.public);
    assert_eq!(record.open("pass").unwrap().secret, [7u8; 32]);
    assert!(matches!(
      record.open("other"),
      Err(KeyRecordError::Seal(SealError::Open))
    ));
    // A record sealed away from any keystore is one the keystore reads.
    let sealed = KeyRecord::seal("imported", &SigningKey::ed25519([6u8; 32]), "pass", CHEAP).unwrap();
    std::fs::write(ks.path("imported").unwrap(), sealed.encode()).unwrap();
    assert_eq!(ks.unlock("imported", "pass").unwrap(), SigningKey::ed25519([6u8; 32]));
    // A file renamed is not the key it names.
    std::fs::write(ks.path("renamed").unwrap(), sealed.encode()).unwrap();
    assert!(matches!(
      ks.unlock("renamed", "pass"),
      Err(KeystoreError::Format { .. })
    ));
    assert!(KeyRecord::seal("1bad", &SigningKey::ed25519([6u8; 32]), "pass", CHEAP).is_err());
  }

  #[test]
  fn a_file_claiming_another_public_key_does_not_open() {
    let ks = store("forged");
    ks.create("deployer", &SigningKey::ed25519([9u8; 32]), "pass").unwrap();
    let path = ks.path("deployer").unwrap();
    let other = encode_base16(&ed25519_public_key(&[8u8; 32]));
    let text = std::fs::read_to_string(&path).unwrap();
    let public = ks.public("deployer").unwrap().public;
    std::fs::write(&path, text.replace(&public, &other)).unwrap();
    assert!(matches!(
      ks.unlock("deployer", "pass"),
      Err(KeystoreError::Seal(SealError::Open))
    ));
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt as _;
      ks.create("second", &SigningKey::ed25519([1u8; 32]), "pass").unwrap();
      let mode = std::fs::metadata(ks.path("second").unwrap())
        .unwrap()
        .permissions()
        .mode();
      assert_eq!(mode & 0o777, 0o600);
    }
  }

  #[test]
  fn an_slh_dsa_key_keeps_its_scheme_through_the_keystore() {
    let ks = store("slh-dsa");
    let params = pactbox_crypto::SlhDsa::Sha128s;
    let key = SigningKey::SlhDsa(params.keypair_from_seeds(&[5u8; 48], 2));
    let stored = ks.create("pq", &key, "pass").unwrap();
    assert_eq!(stored.scheme, Scheme::SlhDsa(params));
    assert_eq!(stored.keyset_key(), format!("q{}", key.public_hex()));
    assert_eq!(ks.list().unwrap(), [stored]);
    assert_eq!(ks.unlock("pq", "pass").unwrap(), key);
  }
}

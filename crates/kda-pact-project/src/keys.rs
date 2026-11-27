//! Key material for a network's signers: public keys for planning and dry
//! runs, secret keys for signing, from the sources `pact.toml` names
//! (`docs/plans/project-and-deploy.md` section 4). Nothing here writes a
//! secret anywhere.

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_api::KeyFile;
use kda_pact_crypto::{PactHash, blake2b_256, decode_base16, ed25519_public_key, encode_base16};
use kda_pact_network::genesis::ACCOUNTS;

use crate::manifest::{Network, NetworkKind, SignerSource};

/// A development account: a genesis account, or one of the project's own,
/// whose key derives from the project's and the account's names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevAccount {
  /// `sender00`, or `k:<public>` for a project account.
  pub account: String,
  /// The name the manifest gives it.
  pub name: String,
  pub public: String,
  pub secret: String,
}

impl DevAccount {
  #[must_use]
  pub fn genesis(name: &str) -> Option<Self> {
    ACCOUNTS.iter().find(|a| a.name == name).map(|a| Self {
      account: a.name.to_owned(),
      name: a.name.to_owned(),
      public: a.public_key.to_owned(),
      secret: a.secret_key.to_owned(),
    })
  }

  /// A project account. The key is as public as the genesis accounts'
  /// (anyone who knows the project's name can derive it), which is what
  /// lets every start of `pact dev`, every test and the dev wallet agree on
  /// it without storing it; remote networks refuse development signers.
  #[must_use]
  pub fn project(project: &str, name: &str) -> Self {
    let seed = blake2b_256(format!("pact dev account\0{project}\0{name}").as_bytes());
    let public = encode_base16(&ed25519_public_key(&seed));
    Self {
      account: format!("k:{public}"),
      name: name.to_owned(),
      public,
      secret: encode_base16(&seed),
    }
  }

  #[must_use]
  pub fn key(&self) -> Key {
    Key {
      public: self.public.clone(),
      secret: key_file(&self.secret),
      external: None,
    }
  }
}

/// `sender00` to `sender09`, then the network's own accounts.
#[must_use]
pub fn dev_accounts(project: &str, network: &Network) -> Vec<DevAccount> {
  let NetworkKind::Local(local) = &network.kind else {
    return Vec::new();
  };
  ACCOUNTS
    .iter()
    .filter_map(|a| DevAccount::genesis(a.name))
    .chain(local.accounts.iter().map(|a| DevAccount::project(project, a)))
    .collect()
}

#[derive(Clone, Debug)]
pub struct Key {
  pub public: String,
  /// Absent where only the public key is known: enough to plan and to dry
  /// run, not to sign.
  pub secret: Option<KeyFile>,
  /// The signer program that holds the secret instead.
  pub external: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyError {
  /// The environment variable a signer names is not set.
  Unset {
    signer: String,
    var: String,
  },
  /// It is set to something other than a hex Ed25519 secret key.
  Malformed {
    signer: String,
    var: String,
  },
  /// The secret's public key is not the one the manifest gives.
  Mismatch {
    signer: String,
    expected: String,
    found: String,
  },
  /// The keystore could not give the key.
  Keystore {
    signer: String,
    message: String,
  },
  UnknownDevAccount {
    signer: String,
    account: String,
  },
}

impl fmt::Display for KeyError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Unset { signer, var } => write!(f, "signer `{signer}`: set {var} to its secret key"),
      Self::Malformed { signer, var } => write!(f, "signer `{signer}`: {var} is not a hex Ed25519 secret key"),
      Self::Mismatch {
        signer,
        expected,
        found,
      } => write!(
        f,
        "signer `{signer}`: the secret key's public key is {found}, not {expected}"
      ),
      Self::Keystore { signer, message } => write!(f, "signer `{signer}`: {message}"),
      Self::UnknownDevAccount { signer, account } => {
        write!(f, "signer `{signer}`: no development account `{account}`")
      },
    }
  }
}

impl std::error::Error for KeyError {}

/// The keys of a network's signers, by signer name.
#[derive(Clone, Debug, Default)]
pub struct KeyRing {
  pub signers: BTreeMap<String, Key>,
}

impl KeyRing {
  /// Reads every signer of `network`. A signer's secret is required unless
  /// `publics_only`, as for a dry run, where a public key from the manifest
  /// suffices, and with `offline`, as for signing offline, where an unset
  /// environment variable leaves that public key to sign offline. `env`
  /// reads an environment variable; `keystore` gives a keystore key by
  /// name, only its public key when `publics_only`.
  ///
  /// # Errors
  ///
  /// The first signer whose key cannot be had.
  pub fn load(
    project: &str,
    network: &Network,
    publics_only: bool,
    offline: bool,
    env: &dyn Fn(&str) -> Option<String>,
    keystore: &dyn Fn(&str, bool) -> Result<Key, String>,
  ) -> Result<Self, KeyError> {
    let local_accounts: &[String] = match &network.kind {
      NetworkKind::Local(l) => &l.accounts,
      NetworkKind::Remote(_) => &[],
    };
    let mut signers = BTreeMap::new();
    for (name, source) in &network.signers {
      let signer = || name.clone();
      let key = match source {
        SignerSource::Dev(account) => DevAccount::genesis(account)
          .or_else(|| {
            local_accounts
              .contains(account)
              .then(|| DevAccount::project(project, account))
          })
          .ok_or_else(|| KeyError::UnknownDevAccount {
            signer: signer(),
            account: account.clone(),
          })?
          .key(),
        SignerSource::Env { var, public } => match env(var) {
          Some(value) => {
            let secret = key_file(value.trim()).ok_or_else(|| KeyError::Malformed {
              signer: signer(),
              var: var.clone(),
            })?;
            let found = secret.public_hex();
            if let Some(expected) = public
              && *expected != found
            {
              return Err(KeyError::Mismatch {
                signer: signer(),
                expected: expected.clone(),
                found,
              });
            }
            Key {
              public: found,
              secret: Some(secret),
              external: None,
            }
          },
          None => match public {
            Some(public) if publics_only || offline => Key {
              public: public.clone(),
              secret: None,
              external: None,
            },
            _ => {
              return Err(KeyError::Unset {
                signer: signer(),
                var: var.clone(),
              });
            },
          },
        },
        SignerSource::External { program, public } => Key {
          public: public.clone(),
          secret: None,
          external: Some(program.clone()),
        },
        SignerSource::Keystore(key) => keystore(key, publics_only).map_err(|message| KeyError::Keystore {
          signer: signer(),
          message,
        })?,
      };
      signers.insert(name.clone(), key);
    }
    Ok(Self { signers })
  }

  #[must_use]
  pub fn public(&self, signer: &str) -> Option<&str> {
    self.signers.get(signer).map(|k| k.public.as_str())
  }

  /// Each wanted key with its signature of `hash` where this process holds
  /// the secret, `None` where it does not. A key never signs a hash it did
  /// not compute, so the hash is checked against the payload first.
  ///
  /// # Errors
  ///
  /// The hash is not the payload's.
  pub fn sign_held(
    &self,
    hash: &PactHash,
    payload: &str,
    wanted: &[String],
  ) -> Result<Vec<(String, Option<String>)>, String> {
    if PactHash::of(payload.as_bytes()) != *hash {
      return Err("the hash to sign is not the payload's".to_owned());
    }
    Ok(
      wanted
        .iter()
        .map(|public| (public.clone(), self.secret(public).map(|k| k.sign(hash))))
        .collect(),
    )
  }

  /// The signer program holding a public key's secret.
  #[must_use]
  pub fn external(&self, public: &str) -> Option<&str> {
    self
      .signers
      .values()
      .find(|k| k.public == public)
      .and_then(|k| k.external.as_deref())
  }

  /// The secret for a public key, from any signer holding it.
  #[must_use]
  pub fn secret(&self, public: &str) -> Option<&KeyFile> {
    self
      .signers
      .values()
      .find(|k| k.public == public)
      .and_then(|k| k.secret.as_ref())
  }

  pub fn insert(&mut self, name: String, key: Key) {
    self.signers.insert(name, key);
  }
}

fn key_file(secret_hex: &str) -> Option<KeyFile> {
  let secret: [u8; 32] = decode_base16(secret_hex.as_bytes()).ok()?.try_into().ok()?;
  Some(KeyFile {
    public: ed25519_public_key(&secret),
    secret,
  })
}

//! Key material for a network's signers: public keys for planning and dry
//! runs, secret keys for signing, from the sources `pact.toml` names
//! (`docs/plans/project-and-deploy.md` section 4). Nothing here writes a
//! secret anywhere.

use std::collections::BTreeMap;
use std::fmt;

use pactbox_api::{Scheme, SigningKey};
use pactbox_crypto::{PactHash, blake2b_256};
use pactbox_network::genesis::ACCOUNTS;

use crate::manifest::{LocalAccount, Network, NetworkKind, SignerSource};

/// A development account: a genesis account, or one of the project's own,
/// whose key derives from the project's and the account's names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevAccount {
  /// `sender00`, or `k:<public>` (`q:<public>` for SLH-DSA) for a project
  /// account.
  pub account: String,
  /// The name the manifest gives it.
  pub name: String,
  /// The public key in hex, as a command's signer names it.
  pub public: String,
  /// The secret key in hex: an Ed25519 seed, or an SLH-DSA key's secret
  /// key encoding.
  pub secret: String,
  pub scheme: Scheme,
}

impl DevAccount {
  #[must_use]
  pub fn genesis(name: &str) -> Option<Self> {
    ACCOUNTS.iter().find(|a| a.name == name).map(|a| Self {
      account: a.name.to_owned(),
      name: a.name.to_owned(),
      public: a.public_key.to_owned(),
      secret: a.secret_key.to_owned(),
      scheme: Scheme::Ed25519,
    })
  }

  /// A project account. The key is as public as the genesis accounts'
  /// (anyone who knows the project's name can derive it), which is what
  /// lets every start of `pact dev`, every test and the dev wallet agree on
  /// it without storing it; remote networks refuse development signers.
  /// An SLH-DSA key's three seeds are three such hashes, numbered.
  #[must_use]
  pub fn project(project: &str, account: &LocalAccount) -> Self {
    let name = &account.name;
    let key = match account.scheme {
      Scheme::Ed448 => {
        let mut seed = [0u8; 57];
        let h0 = blake2b_256(format!("pact dev account\0ED448\0{project}\0{name}\00").as_bytes());
        let h1 = blake2b_256(format!("pact dev account\0ED448\0{project}\0{name}\01").as_bytes());
        seed[..32].copy_from_slice(&h0);
        seed[32..57].copy_from_slice(&h1[..25]);
        SigningKey::ed448(seed)
      },
      Scheme::SlhDsa(params) => {
        let seeds: Vec<u8> = (0u8..3)
          .flat_map(|i| blake2b_256(format!("pact dev account\0{}\0{project}\0{name}\0{i}", params.name()).as_bytes()))
          .collect();
        SigningKey::SlhDsa(params.derive_keypair(&seeds[..3 * params.n()]))
      },
      _ => SigningKey::ed25519(blake2b_256(format!("pact dev account\0{project}\0{name}").as_bytes())),
    };
    Self {
      account: key.account(),
      name: name.clone(),
      public: key.public_hex(),
      secret: key.secret_hex().to_string(),
      scheme: key.scheme(),
    }
  }

  /// The public key as a keyset holds it: `q` and hex for SLH-DSA, 64-hex
  /// Blake2b-256 digest for Ed448, or 64-hex for Ed25519.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    pactbox_api::Signer::keyset_key_of(self.scheme, &self.public)
  }

  /// The standalone signer key that [`pactbox_api::Signer::for_keyset_key`]
  /// parses back losslessly: `q` and hex for SLH-DSA, 114-hex for Ed448,
  /// or 64-hex for Ed25519.
  #[must_use]
  pub fn signer_key(&self) -> String {
    pactbox_api::Signer::signer_key_of(self.scheme, &self.public)
  }

  #[must_use]
  pub fn key(&self) -> Key {
    Key {
      public: self.signer_key(),
      secret: SigningKey::from_secret_hex(self.scheme, &self.secret).ok(),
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
  /// The public key as a keyset holds it: hex for Ed25519, `q` and hex
  /// for SLH-DSA ([`pactbox_api::Signer::for_keyset_key`] reads it back).
  pub public: String,
  /// Absent where only the public key is known: enough to plan and to dry
  /// run, not to sign.
  pub secret: Option<SigningKey>,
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
  /// It is set to something other than a hex secret key.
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
      Self::Malformed { signer, var } => write!(
        f,
        "signer `{signer}`: {var} is not a hex secret key: 32 bytes for Ed25519, 57 for Ed448, or 64, 96 or 128 for SLH-DSA"
      ),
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

/// Each wanted key with its signature where this process holds the
/// secret, `None` where it does not; or why it signed nothing.
pub type HeldSignatures = Result<Vec<(String, Option<String>)>, String>;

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
    let local_accounts: &[LocalAccount] = match &network.kind {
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
              .iter()
              .find(|a| a.name == *account)
              .map(|a| DevAccount::project(project, a))
          })
          .ok_or_else(|| KeyError::UnknownDevAccount {
            signer: signer(),
            account: account.clone(),
          })?
          .key(),
        SignerSource::Env { var, public } => match env(var) {
          Some(value) => {
            let secret = SigningKey::from_any_secret_hex(&value).map_err(|_| KeyError::Malformed {
              signer: signer(),
              var: var.clone(),
            })?;
            let found = secret.signer_key();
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
  /// not compute, so the hash is checked against the payload first. Keys
  /// are as keysets hold them, as [`Key::public`].
  ///
  /// # Errors
  ///
  /// The hash is not the payload's.
  pub fn sign_held(&self, hash: &PactHash, payload: &str, wanted: &[String]) -> HeldSignatures {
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

  /// [`Self::sign_held`] for each of a batch's `(hash, payload, wanted)`,
  /// side by side. An SLH-DSA signature spreads over every core already;
  /// several at once still overlap the parts each signs alone, about a
  /// tenth faster for a deploy step across ten or twenty chains. A
  /// WebAssembly build, which has no threads, signs them in turn.
  #[must_use]
  pub fn sign_held_each(&self, items: &[(&PactHash, &str, &[String])]) -> Vec<HeldSignatures> {
    if cfg!(target_family = "wasm") || items.len() < 2 {
      return items
        .iter()
        .map(|(hash, payload, wanted)| self.sign_held(hash, payload, wanted))
        .collect();
    }
    std::thread::scope(|scope| {
      let signing: Vec<_> = items
        .iter()
        .map(|(hash, payload, wanted)| scope.spawn(move || self.sign_held(hash, payload, wanted)))
        .collect();
      signing
        .into_iter()
        .map(|thread| {
          thread
            .join()
            .unwrap_or_else(|_| Err("a signing thread panicked".to_owned()))
        })
        .collect()
    })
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
  pub fn secret(&self, public: &str) -> Option<&SigningKey> {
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

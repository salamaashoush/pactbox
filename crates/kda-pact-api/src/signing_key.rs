//! A key that signs commands: an Ed25519 key or an SLH-DSA key pair, the
//! two schemes a keystore record holds. The scheme travels with the key,
//! so a signer, its account and its signature all follow from it.

use std::fmt;

use kda_pact_crypto::{PactHash, SlhDsa, decode_base16, ed25519_public_key, encode_base16, random_bytes};
use zeroize::Zeroizing;

use crate::KeyFile;
use crate::command::{Scheme, SigCapability, Signer, UserSig};

/// A key that signs commands.
#[derive(Clone, PartialEq, Eq)]
pub enum SigningKey {
  Ed25519(KeyFile),
  #[cfg(feature = "slh-dsa-signing")]
  SlhDsa(kda_pact_crypto::SlhDsaKeypair),
}

impl fmt::Debug for SigningKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ed25519(key) => key.fmt(f),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.fmt(f),
    }
  }
}

impl From<KeyFile> for SigningKey {
  fn from(key: KeyFile) -> Self {
    Self::Ed25519(key)
  }
}

#[cfg(feature = "slh-dsa-signing")]
impl From<kda_pact_crypto::SlhDsaKeypair> for SigningKey {
  fn from(key: kda_pact_crypto::SlhDsaKeypair) -> Self {
    Self::SlhDsa(key)
  }
}

impl SigningKey {
  /// The Ed25519 key whose seed is `secret`.
  #[must_use]
  pub fn ed25519(secret: [u8; 32]) -> Self {
    Self::Ed25519(KeyFile {
      public: ed25519_public_key(&secret),
      secret,
    })
  }

  /// A key of `scheme` from its secret in hex: an Ed25519 seed (32 bytes),
  /// or FIPS 205's secret key encoding (`4n` bytes) for SLH-DSA.
  ///
  /// # Errors
  ///
  /// Text that is not hex of the scheme's secret length, or WebAuthn, whose
  /// keys live in an authenticator.
  pub fn from_secret_hex(scheme: Scheme, hex: &str) -> Result<Self, String> {
    let bytes = Zeroizing::new(decode_base16(hex.trim().as_bytes()).map_err(|_| secret_length(scheme))?);
    match scheme {
      Scheme::Ed25519 => {
        let secret: [u8; 32] = bytes.as_slice().try_into().map_err(|_| secret_length(scheme))?;
        Ok(Self::ed25519(secret))
      },
      #[cfg(feature = "slh-dsa-signing")]
      Scheme::SlhDsa(params) => kda_pact_crypto::SlhDsaKeypair::from_secret_key(params, &bytes)
        .map(Self::SlhDsa)
        .ok_or_else(|| secret_length(scheme)),
      #[cfg(not(feature = "slh-dsa-signing"))]
      Scheme::SlhDsa(params) => Err(no_slh_dsa_signing(params)),
      Scheme::WebAuthn => Err(webauthn_refused()),
    }
  }

  /// The key whose secret `hex` is, its scheme told by its length: an
  /// Ed25519 seed is 32 bytes, an SLH-DSA secret key 64, 96 or 128 (its
  /// parameter set's `4n`).
  ///
  /// # Errors
  ///
  /// Text that is not hex of one of those lengths.
  pub fn from_any_secret_hex(hex: &str) -> Result<Self, String> {
    let len = hex.trim().len() / 2;
    let scheme = SlhDsa::ALL
      .into_iter()
      .find(|p| p.secret_key_len() == len)
      .map_or(Scheme::Ed25519, Scheme::SlhDsa);
    Self::from_secret_hex(scheme, hex).map_err(|_| {
      "a secret key is hex: 32 bytes for ED25519, 64, 96 or 128 for SLH-DSA-SHA2-128s, -192s or -256s".to_owned()
    })
  }

  /// Reads a key file: `pact keygen`'s `public` and `secret` in hex, with
  /// `scheme` for any key but an Ed25519 one, the public key the
  /// secret's.
  ///
  /// # Errors
  ///
  /// Malformed YAML, a missing or malformed key or scheme, or a public key
  /// that is not the secret's.
  pub fn from_yaml(text: &str) -> Result<Self, String> {
    let json = crate::parse_yaml(text).map_err(|e| e.to_string())?;
    let scheme = match json.get("scheme").and_then(kda_pact_value::json::Json::as_str) {
      None | Some("ED25519") => return KeyFile::from_yaml(text).map(Self::Ed25519),
      Some(name) => signing_scheme(name)?,
    };
    let field = |name: &str| {
      json
        .get(name)
        .and_then(kda_pact_value::json::Json::as_str)
        .ok_or_else(|| format!("Error parsing {name} key"))
    };
    let key = Self::from_secret_hex(scheme, field("secret")?)?;
    if key.public_hex() != field("public")? {
      return Err("Expected PublicKey does not match the PublicKey derived from the PrivateKey".to_owned());
    }
    Ok(key)
  }

  /// The key file [`Self::from_yaml`] reads: `public` and `secret`, and
  /// `scheme` unless Ed25519, whose file is the reference's `pact -g`
  /// output.
  #[must_use]
  pub fn to_yaml(&self) -> Zeroizing<String> {
    let scheme = match self {
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => format!("scheme: {}\n", key.scheme().name()),
      Self::Ed25519(_) => String::new(),
    };
    let text = format!(
      "public: {}\nsecret: {}\n{scheme}",
      self.public_hex(),
      *self.secret_hex()
    );
    Zeroizing::new(text)
  }

  /// A new random key of `scheme`.
  ///
  /// # Errors
  ///
  /// No randomness, or WebAuthn.
  pub fn generate(scheme: Scheme) -> Result<Self, String> {
    match scheme {
      Scheme::Ed25519 => {
        let secret = Zeroizing::new(random_bytes::<32>().map_err(|e| e.to_string())?);
        Ok(Self::ed25519(*secret))
      },
      #[cfg(feature = "slh-dsa-signing")]
      Scheme::SlhDsa(params) => params.generate().map(Self::SlhDsa).map_err(|e| e.to_string()),
      #[cfg(not(feature = "slh-dsa-signing"))]
      Scheme::SlhDsa(params) => Err(no_slh_dsa_signing(params)),
      Scheme::WebAuthn => Err(webauthn_refused()),
    }
  }

  #[must_use]
  pub fn scheme(&self) -> Scheme {
    match self {
      Self::Ed25519(_) => Scheme::Ed25519,
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => Scheme::SlhDsa(key.scheme()),
    }
  }

  /// The public key as a command's signer names it: lower-case hex.
  #[must_use]
  pub fn public_hex(&self) -> String {
    match self {
      Self::Ed25519(key) => key.public_hex(),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.public_key_hex(),
    }
  }

  /// The secret in hex, as [`Self::from_secret_hex`] reads it.
  #[must_use]
  pub fn secret_hex(&self) -> Zeroizing<String> {
    Zeroizing::new(match self {
      Self::Ed25519(key) => encode_base16(&key.secret),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => encode_base16(key.secret_key()),
    })
  }

  /// The secret as a keystore record seals it.
  #[must_use]
  pub fn secret_bytes(&self) -> &[u8] {
    match self {
      Self::Ed25519(key) => &key.secret,
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.secret_key(),
    }
  }

  /// The key as a keyset holds it: hex, or `q` and hex for SLH-DSA.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    match self {
      Self::Ed25519(key) => key.public_hex(),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.keyset_key(),
    }
  }

  /// The principal account of this key alone under `keys-all`: `k:` for
  /// Ed25519, `q:` for SLH-DSA.
  #[must_use]
  pub fn account(&self) -> String {
    Signer::account_of(self.scheme(), &self.public_hex())
  }

  /// This key as a command's signer, scoped to `clist` unless empty.
  #[must_use]
  pub fn signer(&self, clist: Vec<SigCapability>) -> Signer {
    Signer::for_keyset_key(&self.keyset_key(), clist)
  }

  /// The signature of a command hash as a command carries it: hex for
  /// Ed25519; for SLH-DSA, KIP-0041's signature in unpadded base64url,
  /// FIPS 205's deterministic variant, which needs no randomness and so
  /// cannot fail.
  #[must_use]
  pub fn sign(&self, hash: &PactHash) -> String {
    match self {
      Self::Ed25519(key) => key.sign(hash),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => kda_pact_crypto::encode_base64url(&key.sign_chainweb_deterministic(hash)),
    }
  }

  /// [`Self::sign`] as the signature a command carries.
  #[must_use]
  pub fn user_sig(&self, hash: &PactHash) -> UserSig {
    match self {
      Self::Ed25519(_) => UserSig::Ed25519(self.sign(hash)),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(_) => UserSig::SlhDsa(self.sign(hash)),
    }
  }
}

/// The scheme named `name` that a signing key can have: `ED25519` or an
/// SLH-DSA parameter set.
///
/// # Errors
///
/// Any other name, with the names there are.
pub fn signing_scheme(name: &str) -> Result<Scheme, String> {
  match name {
    "ED25519" => Ok(Scheme::Ed25519),
    _ => SlhDsa::from_name(name).map(Scheme::SlhDsa).ok_or_else(|| {
      format!(
        "`{name}` is not a signing scheme: ED25519, {}",
        SlhDsa::ALL.map(SlhDsa::name).join(", ")
      )
    }),
  }
}

fn secret_length(scheme: Scheme) -> String {
  match scheme {
    Scheme::SlhDsa(params) => format!(
      "an {} secret key is {} bytes of hex",
      params.name(),
      params.secret_key_len()
    ),
    _ => "an ED25519 secret key is 32 bytes of hex".to_owned(),
  }
}

/// Why a build without SLH-DSA signing has no key of `params`.
#[cfg(not(feature = "slh-dsa-signing"))]
fn no_slh_dsa_signing(params: SlhDsa) -> String {
  format!(
    "{} keys sign only where SLH-DSA signing is built in; this build verifies SLH-DSA signatures only",
    params.name()
  )
}

fn webauthn_refused() -> String {
  "a WebAuthn key lives in its authenticator and cannot sign here".to_owned()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::command::SigSchemes;
  use crate::verify::verify_user_sig;

  #[cfg(feature = "slh-dsa-signing")]
  fn slh_dsa_keys() -> Vec<SigningKey> {
    SlhDsa::ALL
      .map(|p| SigningKey::SlhDsa(p.keypair_from_seeds(&vec![5u8; 3 * p.n()], 2)))
      .into()
  }

  #[cfg(not(feature = "slh-dsa-signing"))]
  fn slh_dsa_keys() -> Vec<SigningKey> {
    Vec::new()
  }

  #[test]
  fn each_scheme_signs_what_its_signer_verifies() {
    let hash = PactHash::of(b"payload");
    let keys: Vec<SigningKey> = std::iter::once(SigningKey::ed25519([0xab; 32]))
      .chain(slh_dsa_keys())
      .collect();
    for key in keys {
      let signer = key.signer(Vec::new());
      assert_eq!(signer.scheme, (key.scheme() != Scheme::Ed25519).then_some(key.scheme()));
      assert_eq!(signer.pub_key, key.public_hex());
      assert_eq!(signer.keyset_key(), key.keyset_key());
      let sig = key.sign(&hash);
      let parsed = UserSig::parse_post_quantum(&sig).unwrap();
      verify_user_sig(&hash, &parsed, &signer, SigSchemes::PostQuantum).unwrap();
      let again = SigningKey::from_secret_hex(key.scheme(), &key.secret_hex()).unwrap();
      assert_eq!(again, key);
      assert_eq!(SigningKey::from_yaml(&key.to_yaml()).unwrap(), key);
      assert_eq!(SigningKey::from_any_secret_hex(&key.secret_hex()).unwrap(), key);
      assert_eq!(key.sign(&hash), sig, "deterministic");
      match key.scheme() {
        Scheme::Ed25519 => assert_eq!(key.account(), format!("k:{}", key.public_hex())),
        _ => assert_eq!(key.account(), format!("q:{}", key.public_hex())),
      }
    }
  }

  #[test]
  fn secrets_of_the_wrong_length_are_refused_naming_the_scheme() {
    #[cfg(feature = "slh-dsa-signing")]
    {
      let err = SigningKey::from_secret_hex(Scheme::SlhDsa(SlhDsa::Sha128s), &"ab".repeat(32)).unwrap_err();
      assert_eq!(err, "an SLH-DSA-SHA2-128s secret key is 64 bytes of hex");
    }
    let err = SigningKey::from_secret_hex(Scheme::Ed25519, "zz").unwrap_err();
    assert_eq!(err, "an ED25519 secret key is 32 bytes of hex");
    assert!(signing_scheme("WebAuthn").is_err());
    assert_eq!(
      signing_scheme("SLH-DSA-SHA2-192s").unwrap(),
      Scheme::SlhDsa(SlhDsa::Sha192s)
    );
  }
}

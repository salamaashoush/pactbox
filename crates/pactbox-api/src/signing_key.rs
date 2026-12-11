//! A key that signs commands: an Ed25519 key or an SLH-DSA key pair, the
//! two schemes a keystore record holds. The scheme travels with the key,
//! so a signer, its account and its signature all follow from it.

use std::fmt;

use pactbox_crypto::{
  Ed448Keypair, PactHash, SlhDsa, decode_base16, ed448_keyset_key_hex, ed448_public_key, ed448_sign,
  ed25519_public_key, ed25519_seed_of_keypair, encode_base16, random_bytes,
};
use zeroize::Zeroizing;

use crate::KeyFile;
use crate::command::{Scheme, SigCapability, Signer, UserSig};

/// A key that signs commands.
#[derive(Clone)]
pub enum SigningKey {
  Ed25519(KeyFile),
  Ed448(Box<Ed448Keypair>),
  #[cfg(feature = "slh-dsa-signing")]
  SlhDsa(pactbox_crypto::SlhDsaKeypair),
}

impl PartialEq for SigningKey {
  fn eq(&self, other: &Self) -> bool {
    self.scheme() == other.scheme() && pactbox_crypto::secrets_equal(self.secret_bytes(), other.secret_bytes())
  }
}

impl Eq for SigningKey {}

impl fmt::Debug for SigningKey {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ed25519(key) => key.fmt(f),
      Self::Ed448(key) => key.fmt(f),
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

impl From<Ed448Keypair> for SigningKey {
  fn from(key: Ed448Keypair) -> Self {
    Self::Ed448(Box::new(key))
  }
}

#[cfg(feature = "slh-dsa-signing")]
impl From<pactbox_crypto::SlhDsaKeypair> for SigningKey {
  fn from(key: pactbox_crypto::SlhDsaKeypair) -> Self {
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

  /// The Ed448 key whose seed is `secret`.
  #[must_use]
  pub fn ed448(secret: [u8; 57]) -> Self {
    Self::Ed448(Box::new(Ed448Keypair {
      public: ed448_public_key(&secret),
      secret,
    }))
  }

  /// A key of `scheme` from its secret in hex: an Ed25519 seed (32 bytes,
  /// or 64 followed by its public key), an Ed448 seed (57 bytes), or FIPS
  /// 205's secret key encoding (`4n` bytes) for SLH-DSA, whose `PK.root`
  /// is checked against its seeds.
  ///
  /// # Errors
  ///
  /// Text that is not hex of the scheme's secret length, an Ed25519 seed
  /// followed by another key's public key, an SLH-DSA secret whose
  /// `PK.root` is not its seeds', or WebAuthn, whose keys live in an
  /// authenticator.
  pub fn from_secret_hex(scheme: Scheme, hex: &str) -> Result<Self, String> {
    let bytes = Zeroizing::new(decode_base16(hex.trim().as_bytes()).map_err(|_| secret_length(scheme))?);
    match scheme {
      Scheme::Ed25519 => {
        if let Ok(pair) = <&[u8; 64]>::try_from(bytes.as_slice()) {
          return ed25519_seed_of_keypair(pair)
            .map(Self::ed25519)
            .ok_or_else(|| ED25519_PAIR_MISMATCH.to_owned());
        }
        let secret: [u8; 32] = bytes.as_slice().try_into().map_err(|_| secret_length(scheme))?;
        Ok(Self::ed25519(secret))
      },
      Scheme::Ed448 => {
        let secret: [u8; 57] = bytes.as_slice().try_into().map_err(|_| secret_length(scheme))?;
        Ok(Self::ed448(secret))
      },
      #[cfg(feature = "slh-dsa-signing")]
      Scheme::SlhDsa(params) => match pactbox_crypto::SlhDsaKeypair::from_secret_key(params, &bytes) {
        Ok(key) => Ok(Self::SlhDsa(key)),
        Err(pactbox_crypto::SlhDsaSecretKeyError::Length) => Err(secret_length(scheme)),
        Err(pactbox_crypto::SlhDsaSecretKeyError::Root) => Err(wrong_root(params)),
      },
      #[cfg(not(feature = "slh-dsa-signing"))]
      Scheme::SlhDsa(params) => Err(no_slh_dsa_signing(params)),
      Scheme::WebAuthn => Err(webauthn_refused()),
    }
  }

  /// The key whose secret `hex` is, its scheme told by its length: an
  /// Ed25519 seed is 32 bytes, an Ed448 seed is 57 bytes, and an SLH-DSA
  /// secret key 64, 96 or 128 (its parameter set's `4n`). 64 bytes are
  /// also an Ed25519 seed followed by its public key, as wallets export
  /// one; that form is recognised by its second half being the public key
  /// of its first, and an SLH-DSA-SHA2-128s key by its `PK.root`.
  ///
  /// # Errors
  ///
  /// Text that is not hex of one of those lengths, 64 bytes that are
  /// neither form, or an SLH-DSA secret whose `PK.root` is not its seeds'.
  pub fn from_any_secret_hex(hex: &str) -> Result<Self, String> {
    const LENGTHS: &str = "a secret key is hex: 32 bytes for ED25519 (or 64, the seed then its public key), 57 for ED448, \
       or 64, 96 or 128 for SLH-DSA-SHA2-128s, -192s or -256s";
    let trimmed = hex.trim();
    let bytes = Zeroizing::new(decode_base16(trimmed.as_bytes()).map_err(|_| LENGTHS.to_owned())?);
    if let Ok(pair) = <&[u8; 64]>::try_from(bytes.as_slice()) {
      if let Some(seed) = ed25519_seed_of_keypair(pair) {
        return Ok(Self::ed25519(seed));
      }
      return Self::from_secret_hex(Scheme::SlhDsa(SlhDsa::Sha128s), trimmed).map_err(|slh| {
        format!(
          "a 64-byte secret key is an ED25519 seed then its public key, or an SLH-DSA-SHA2-128s secret key, \
           and this is neither: {ED25519_PAIR_MISMATCH}, and {slh}"
        )
      });
    }
    let scheme = match bytes.len() {
      32 => Scheme::Ed25519,
      57 => Scheme::Ed448,
      len => match SlhDsa::ALL.into_iter().find(|p| p.secret_key_len() == len) {
        Some(params) => Scheme::SlhDsa(params),
        None => return Err(LENGTHS.to_owned()),
      },
    };
    Self::from_secret_hex(scheme, trimmed)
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
    let scheme = match json.get("scheme").and_then(pactbox_value::json::Json::as_str) {
      None | Some("ED25519") => return KeyFile::from_yaml(text).map(Self::Ed25519),
      Some(name) => signing_scheme(name)?,
    };
    let field = |name: &str| match json.get(name) {
      Some(pactbox_value::json::Json::String(s) | pactbox_value::json::Json::Number(s)) => Ok(s.as_str()),
      _ => Err(format!("Error parsing {name} key")),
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
      Self::Ed448(_) => "scheme: ED448\n".to_owned(),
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
      Scheme::Ed448 => {
        let secret = Zeroizing::new(random_bytes::<57>().map_err(|e| e.to_string())?);
        Ok(Self::ed448(*secret))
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
      Self::Ed448(_) => Scheme::Ed448,
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => Scheme::SlhDsa(key.scheme()),
    }
  }

  /// The public key as a command's signer names it: lower-case hex.
  #[must_use]
  pub fn public_hex(&self) -> String {
    match self {
      Self::Ed25519(key) => key.public_hex(),
      Self::Ed448(key) => encode_base16(&key.public),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.public_key_hex(),
    }
  }

  /// The secret in hex, as [`Self::from_secret_hex`] reads it.
  #[must_use]
  pub fn secret_hex(&self) -> Zeroizing<String> {
    Zeroizing::new(match self {
      Self::Ed25519(key) => encode_base16(&key.secret),
      Self::Ed448(key) => encode_base16(&key.secret),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => encode_base16(key.secret_key()),
    })
  }

  /// The secret as a keystore record seals it.
  #[must_use]
  pub fn secret_bytes(&self) -> &[u8] {
    match self {
      Self::Ed25519(key) => &key.secret,
      Self::Ed448(key) => &key.secret,
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.secret_key(),
    }
  }

  /// The key as a keyset holds it: 64-hex public key for Ed25519, 64-hex
  /// Blake2b-256 digest of the 57-byte public key for Ed448, or `q` and hex
  /// for SLH-DSA.
  #[must_use]
  pub fn keyset_key(&self) -> String {
    match self {
      Self::Ed25519(key) => key.public_hex(),
      Self::Ed448(key) => ed448_keyset_key_hex(&key.public),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(key) => key.keyset_key(),
    }
  }

  /// The standalone signer key string that [`Signer::for_keyset_key`] reads
  /// back into this key's [`Signer`]: 64-hex for Ed25519, 114-hex for Ed448,
  /// or `q` and hex for SLH-DSA.
  #[must_use]
  pub fn signer_key(&self) -> String {
    Signer::signer_key_of(self.scheme(), &self.public_hex())
  }

  /// The principal account of this key alone under `keys-all`: `k:` for
  /// Ed25519 and Ed448, `q:` for SLH-DSA.
  #[must_use]
  pub fn account(&self) -> String {
    Signer::account_of(self.scheme(), &self.public_hex())
  }

  /// This key as a command's signer, scoped to `clist` unless empty.
  #[must_use]
  pub fn signer(&self, clist: Vec<SigCapability>) -> Signer {
    let scheme = match self.scheme() {
      Scheme::Ed25519 => None,
      other => Some(other),
    };
    Signer {
      scheme,
      pub_key: self.public_hex(),
      address: None,
      clist,
    }
  }

  /// The signature of a command hash as a command carries it: hex for
  /// Ed25519 (64 bytes) and Ed448 (114 bytes); for SLH-DSA, KIP-0041's
  /// signature in unpadded base64url.
  #[must_use]
  pub fn sign(&self, hash: &PactHash) -> String {
    match self {
      Self::Ed25519(key) => key.sign(hash),
      Self::Ed448(key) => encode_base16(&ed448_sign(&key.secret, hash.as_bytes())),
      #[cfg(feature = "slh-dsa-signing")]
      // FIPS 205's hedged variant is the default; its deterministic one,
      // equally approved and never stronger, is the fallback only when the
      // operating system's random source fails.
      Self::SlhDsa(key) => pactbox_crypto::encode_base64url(
        &key
          .sign_chainweb(hash, pactbox_crypto::SlhDsaRandomness::Hedged)
          .unwrap_or_else(|_| key.sign_chainweb_deterministic(hash)),
      ),
    }
  }

  /// [`Self::sign`] as the signature a command carries.
  #[must_use]
  pub fn user_sig(&self, hash: &PactHash) -> UserSig {
    match self {
      Self::Ed25519(_) => UserSig::Ed25519(self.sign(hash)),
      Self::Ed448(_) => UserSig::Ed448(self.sign(hash)),
      #[cfg(feature = "slh-dsa-signing")]
      Self::SlhDsa(_) => UserSig::SlhDsa(self.sign(hash)),
    }
  }
}

/// The scheme named `name` that a signing key can have: `ED25519`, `ED448`,
/// or an SLH-DSA parameter set.
///
/// # Errors
///
/// Any other name, with the names there are.
pub fn signing_scheme(name: &str) -> Result<Scheme, String> {
  match name {
    "ED25519" => Ok(Scheme::Ed25519),
    "ED448" => Ok(Scheme::Ed448),
    _ => SlhDsa::from_name(name).map(Scheme::SlhDsa).ok_or_else(|| {
      format!(
        "`{name}` is not a signing scheme: ED25519, ED448, {}",
        SlhDsa::ALL.map(SlhDsa::name).join(", ")
      )
    }),
  }
}

const ED25519_PAIR_MISMATCH: &str = "its second half is not the ED25519 public key of its first";

fn secret_length(scheme: Scheme) -> String {
  match scheme {
    Scheme::Ed448 => "an ED448 secret key is 57 bytes of hex".to_owned(),
    Scheme::SlhDsa(params) => format!(
      "an {} secret key is {} bytes of hex",
      params.name(),
      params.secret_key_len()
    ),
    _ => "an ED25519 secret key is 32 bytes of hex, or 64: the seed then its public key".to_owned(),
  }
}

#[cfg(feature = "slh-dsa-signing")]
fn wrong_root(params: SlhDsa) -> String {
  format!(
    "this {} secret key's PK.root is not the root its SK.seed and PK.seed make: \
     it would sign nothing that verifies, so the key is corrupt or not an {} key",
    params.name(),
    params.name()
  )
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
      let again = key.sign(&hash);
      if matches!(key.scheme(), Scheme::SlhDsa(_)) {
        assert_ne!(again, sig, "SLH-DSA signs hedged");
        let parsed = UserSig::parse_post_quantum(&again).unwrap();
        verify_user_sig(&hash, &parsed, &signer, SigSchemes::PostQuantum).unwrap();
      } else {
        assert_eq!(again, sig, "RFC 8032 signatures are deterministic");
      }
      match key.scheme() {
        Scheme::Ed25519 => assert_eq!(key.account(), format!("k:{}", key.public_hex())),
        _ => assert_eq!(key.account(), format!("q:{}", key.public_hex())),
      }
    }
  }

  #[cfg(feature = "slh-dsa-signing")]
  #[test]
  fn slh_dsa_secrets_whose_root_is_not_their_seeds_are_refused() {
    for key in slh_dsa_keys() {
      let mut hex = key.secret_hex().to_string();
      let last = if hex.ends_with('0') { "1" } else { "0" };
      hex.replace_range(hex.len() - 1.., last);
      let err = SigningKey::from_secret_hex(key.scheme(), &hex).unwrap_err();
      let name = key.scheme().name();
      assert_eq!(
        err,
        format!(
          "this {name} secret key's PK.root is not the root its SK.seed and PK.seed make: \
           it would sign nothing that verifies, so the key is corrupt or not an {name} key"
        )
      );
    }
  }

  // RFC 8032 section 7.1, test 1.
  const ED25519_SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
  const ED25519_PUBLIC: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

  #[test]
  fn a_64_byte_ed25519_export_is_read_as_its_seed() {
    let export = format!("{ED25519_SEED}{ED25519_PUBLIC}");
    for key in [
      SigningKey::from_any_secret_hex(&export).unwrap(),
      SigningKey::from_any_secret_hex(&export.to_uppercase()).unwrap(),
      SigningKey::from_secret_hex(Scheme::Ed25519, &export).unwrap(),
    ] {
      assert_eq!(key.scheme(), Scheme::Ed25519);
      assert_eq!(key.public_hex(), ED25519_PUBLIC);
      assert_eq!(*key.secret_hex(), ED25519_SEED);
      assert_eq!(key.account(), format!("k:{ED25519_PUBLIC}"));
    }
    let other = format!("{ED25519_SEED}{}", "ab".repeat(32));
    assert_eq!(
      SigningKey::from_secret_hex(Scheme::Ed25519, &other).unwrap_err(),
      "its second half is not the ED25519 public key of its first"
    );
  }

  #[test]
  fn a_64_byte_secret_of_neither_form_is_refused_naming_both() {
    let err = SigningKey::from_any_secret_hex(&format!("{ED25519_SEED}{}", "ab".repeat(32))).unwrap_err();
    assert!(
      err.starts_with(
        "a 64-byte secret key is an ED25519 seed then its public key, or an SLH-DSA-SHA2-128s secret key, \
         and this is neither: its second half is not the ED25519 public key of its first, and "
      ),
      "{err}"
    );
    #[cfg(feature = "slh-dsa-signing")]
    assert!(
      err.contains("SLH-DSA-SHA2-128s secret key's PK.root is not the root"),
      "{err}"
    );
  }

  #[cfg(feature = "slh-dsa-signing")]
  #[test]
  fn secrets_told_by_length_keep_the_root_check() {
    for key in slh_dsa_keys() {
      let mut secret = decode_base16(key.secret_hex().as_bytes()).unwrap();
      assert_eq!(SigningKey::from_any_secret_hex(&encode_base16(&secret)).unwrap(), key);
      let last = secret.len() - 1;
      secret[last] ^= 1;
      let err = SigningKey::from_any_secret_hex(&encode_base16(&secret)).unwrap_err();
      assert!(
        err.contains("PK.root is not the root its SK.seed and PK.seed make"),
        "{err}"
      );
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
    assert_eq!(
      err,
      "an ED25519 secret key is 32 bytes of hex, or 64: the seed then its public key"
    );
    assert!(signing_scheme("WebAuthn").is_err());
    assert_eq!(
      signing_scheme("SLH-DSA-SHA2-192s").unwrap(),
      Scheme::SlhDsa(SlhDsa::Sha192s)
    );
  }
}

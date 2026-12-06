//! Signing keys across the boundary: an Ed25519 key or an SLH-DSA key, its
//! scheme carried with it. A key is its secret in hex, whose length tells
//! the scheme, or `{secretKey, scheme}`.
//!
//! SLH-DSA signing keys are behind `slh-dsa-signing`, which every package
//! that signs turns on; `@pact-toolbox/wasm` leaves it off so that no
//! SLH-DSA signing code is linked into it: it verifies SLH-DSA signatures
//! and refuses SLH-DSA keys.

use kda_pact_api::{Scheme, SigData, SigningKey, signing_scheme};

use crate::js::{BindingError, ErrorTag, Js, Result};

/// A key from JavaScript: hex text, its scheme told by its length, or
/// `{secretKey, scheme?}`.
pub(crate) fn signing_key(value: &Js, path: &str) -> Result<SigningKey> {
  let (secret, scheme) = match value {
    Js::String(text) => (text.as_str(), None),
    Js::Object(_) => (
      value.get("secretKey").text(&format!("{path}.secretKey"))?,
      value.optional_text("scheme", path)?,
    ),
    _ => {
      return Err(BindingError::value(format!(
        "{path}: expected a hex secret key or {{secretKey, scheme}}"
      )));
    },
  };
  #[cfg(not(feature = "slh-dsa-signing"))]
  {
    let slh_dsa = match scheme {
      Some(name) => name.starts_with("SLH-DSA"),
      None => matches!(secret.trim().len(), 128 | 192 | 256),
    };
    if slh_dsa {
      return Err(not_here());
    }
  }
  let key = match scheme {
    None => SigningKey::from_any_secret_hex(secret),
    Some(name) => SigningKey::from_secret_hex(scheme_named(name, path)?, secret),
  };
  key.map_err(|e| BindingError::value(format!("{path}: {e}")))
}

/// A scheme a key can have, by name: `ED25519` or an SLH-DSA parameter set.
pub(crate) fn scheme_named(name: &str, path: &str) -> Result<Scheme> {
  signing_scheme(name).map_err(|e| BindingError::value(format!("{path}: {e}")))
}

/// `{publicKey, secretKey, scheme, keysetKey, account}`.
pub(crate) fn key_pair_js(key: &SigningKey) -> Js {
  Js::object([
    ("publicKey", Js::String(key.public_hex())),
    ("secretKey", Js::String(key.secret_hex().to_string())),
    ("scheme", Js::string(key.scheme().name())),
    ("keysetKey", Js::String(key.keyset_key())),
    ("account", Js::String(key.account())),
  ])
}

#[cfg(not(feature = "slh-dsa-signing"))]
fn not_here() -> BindingError {
  BindingError::new(
    ErrorTag::SignatureError,
    "this package verifies SLH-DSA signatures but does not make them: sign with @pact-toolbox/node, \
     @pact-toolbox/toolchain or the development wallet",
  )
}

/// A new random key of `scheme`.
pub(crate) fn generate(scheme: Scheme) -> Result<SigningKey> {
  #[cfg(not(feature = "slh-dsa-signing"))]
  if scheme != Scheme::Ed25519 {
    return Err(not_here());
  }
  SigningKey::generate(scheme).map_err(BindingError::value)
}

/// Signs `data` with `key` for every entry of its public key, each
/// signature placed only once it verifies against its signer, so a key of
/// the wrong scheme for its signer is refused.
pub(crate) fn sign_data(data: &mut SigData, key: &SigningKey) -> Result<()> {
  let public = key.public_hex();
  if !data.sigs.iter().any(|(k, _)| *k == public) {
    return Err(BindingError::new(
      ErrorTag::SignatureError,
      format!("{public} is not a signer of this command"),
    ));
  }
  let sig = key.sign(&data.hash);
  data
    .add_signature(&public, &sig)
    .map_err(|e| BindingError::new(ErrorTag::SignatureError, e).with("publicKey", Js::String(public)))
}

/// # Errors
///
/// A scheme that is not a signing scheme, no randomness, or SLH-DSA where this package does not sign.
pub fn keygen(scheme: &Js) -> Result<Js> {
  let scheme = match scheme.as_str() {
    None if scheme.is_nullish() => Scheme::Ed25519,
    None => return Err(BindingError::value("scheme: expected a scheme name")),
    Some(name) => scheme_named(name, "scheme")?,
  };
  Ok(key_pair_js(&generate(scheme)?))
}

/// # Errors
///
/// A secret that is not hex of a scheme's secret length.
pub fn public_key(secret: &Js) -> Result<Js> {
  Ok(Js::String(signing_key(secret, "secret")?.public_hex()))
}

/// # Errors
///
/// A secret that is not hex of a scheme's secret length.
pub fn key_pair(secret: &Js) -> Result<Js> {
  Ok(key_pair_js(&signing_key(secret, "secret")?))
}

/// # Errors
///
/// A key that is not one, that signs for no signer of the command or not under its scheme, or SLH-DSA where this package does not sign.
pub fn sign_with_key(command: &Js, key: &Js) -> Result<Js> {
  let key = signing_key(key, "key")?;
  let mut data = super::command::read_command(command, "command")?;
  sign_data(&mut data, &key)?;
  Ok(super::command::command_js(&data))
}

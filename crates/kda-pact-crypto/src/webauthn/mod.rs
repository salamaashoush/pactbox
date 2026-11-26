mod cose;
mod der;

use std::fmt;

use num_bigint::{BigInt, Sign};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use sha2::{Digest, Sha256};

pub use cose::{EcCurve, EcdsaKey, WebAuthnPublicKey, parse_webauthn_public_key};

use crate::base64::{Base64Error, decode_base64, decode_base64url};
use crate::{PactHash, verify_ed25519};

/// The three fields of a WebAuthn signature as Pact receives them:
/// `clientDataJSON` in base64url, the other two in padded standard base64.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebAuthnSignature<'a> {
  pub client_data_json: &'a str,
  pub authenticator_data: &'a str,
  pub signature: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebAuthnError {
  Signature(Base64Error),
  ClientData(Base64Error),
  AuthenticatorData(Base64Error),
  Ed25519SignatureSize,
  Ed25519Invalid,
  EcdsaEncoding,
  EcdsaInvalid,
  /// The caller's reading of `challenge` from the client data failed.
  Challenge(String),
  HashMismatch,
}

impl fmt::Display for WebAuthnError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    const CHECK: &str = "webauthn signature check: ";
    match self {
      Self::Signature(e) => write!(f, "signature: {e}"),
      Self::ClientData(e) => write!(f, "clientData: {e}"),
      Self::AuthenticatorData(e) => write!(f, "authData: {e}"),
      Self::Ed25519SignatureSize => {
        write!(
          f,
          "{CHECK}Failed to create Ed25519 signature: CryptoError_SecretKeyStructureInvalid"
        )
      },
      Self::Ed25519Invalid => write!(f, "{CHECK}EdDSA Signature invalid"),
      Self::EcdsaEncoding => write!(f, "{CHECK}Failed to decode ECDSA DER value"),
      Self::EcdsaInvalid => write!(f, "{CHECK}ECDSA Signature invalid"),
      Self::Challenge(e) => write!(f, "challenge: {e}"),
      Self::HashMismatch => f.write_str("Hash mismatch, signature signs for the wrong transaction"),
    }
  }
}

impl std::error::Error for WebAuthnError {}

/// Verifies a WebAuthn assertion over a transaction hash: the authenticator
/// signed `authenticatorData || sha256(clientDataJSON)`, and the client
/// data's `challenge` must be the hash's text form.
///
/// `challenge_of` reads the `challenge` string out of the decoded client
/// data JSON (an object with a string field `challenge`; other fields are
/// ignored). It runs only after the signature itself checks out, which is
/// the order the reference reports failures in.
///
/// # Errors
///
/// The first failing step, in the reference's order.
pub fn verify_webauthn(
  hash: &PactHash,
  key: &WebAuthnPublicKey,
  signature: &WebAuthnSignature<'_>,
  challenge_of: impl FnOnce(&[u8]) -> Result<String, String>,
) -> Result<(), WebAuthnError> {
  let sig = decode_base64(signature.signature.as_bytes()).map_err(WebAuthnError::Signature)?;
  let client_data = decode_base64url(signature.client_data_json.as_bytes()).map_err(WebAuthnError::ClientData)?;
  let mut payload = decode_base64(signature.authenticator_data.as_bytes()).map_err(WebAuthnError::AuthenticatorData)?;
  payload.extend_from_slice(&Sha256::digest(&client_data));

  match key {
    WebAuthnPublicKey::Ed25519(public) => {
      let sig: &[u8; 64] = sig
        .as_slice()
        .try_into()
        .map_err(|_| WebAuthnError::Ed25519SignatureSize)?;
      if !verify_ed25519(public, &payload, sig) {
        return Err(WebAuthnError::Ed25519Invalid);
      }
    },
    WebAuthnPublicKey::EcdsaSha256(key) => {
      let (r, s) = der::parse_signature(&sig).ok_or(WebAuthnError::EcdsaEncoding)?;
      if !verify_ecdsa_sha256(key, &payload, &r, &s) {
        return Err(WebAuthnError::EcdsaInvalid);
      }
    },
  }

  let challenge = challenge_of(&client_data).map_err(WebAuthnError::Challenge)?;
  if challenge != hash.to_text() {
    return Err(WebAuthnError::HashMismatch);
  }
  Ok(())
}

fn verify_ecdsa_sha256(key: &EcdsaKey, message: &[u8], r: &BigInt, s: &BigInt) -> bool {
  let digest = Sha256::digest(message);
  match key.curve {
    EcCurve::P256 => {
      let Ok(key) = p256::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return false;
      };
      let Some((r, s)) = scalars::<32>(r, s) else {
        return false;
      };
      let Ok(sig) = p256::ecdsa::Signature::from_scalars(r, s) else {
        return false;
      };
      key.verify_prehash(&digest, &sig).is_ok()
    },
    EcCurve::P384 => {
      let Ok(key) = p384::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return false;
      };
      let Some((r, s)) = scalars::<48>(r, s) else {
        return false;
      };
      let Ok(sig) = p384::ecdsa::Signature::from_scalars(r, s) else {
        return false;
      };
      key.verify_prehash(&digest, &sig).is_ok()
    },
    EcCurve::P521 => {
      let Ok(key) = p521::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return false;
      };
      let Some((r, s)) = scalars::<66>(r, s) else {
        return false;
      };
      let field = |b: [u8; 66]| {
        let mut f = p521::FieldBytes::default();
        f.copy_from_slice(&b);
        f
      };
      let Ok(sig) = p521::ecdsa::Signature::from_scalars(field(r), field(s)) else {
        return false;
      };
      // The digest is shorter than P-521's field; left-padding it keeps its
      // value, which is how the reference converts it to an integer, and
      // gets past the half-field minimum the ecdsa crate enforces.
      let mut prehash = [0u8; 66];
      prehash[66 - 32..].copy_from_slice(&digest);
      key.verify_prehash(&prehash, &sig).is_ok()
    },
  }
}

/// Fixed-width big-endian scalars, or `None` for values the reference
/// rejects outright (zero, negative, or too wide). Values at or above the
/// group order are rejected by `from_scalars`.
fn scalars<const N: usize>(r: &BigInt, s: &BigInt) -> Option<([u8; N], [u8; N])> {
  let fixed = |n: &BigInt| -> Option<[u8; N]> {
    if n.sign() != Sign::Plus {
      return None;
    }
    let bytes = n.magnitude().to_bytes_be();
    let mut out = [0u8; N];
    out.get_mut(N.checked_sub(bytes.len())?..)?.copy_from_slice(&bytes);
    Some(out)
  };
  Some((fixed(r)?, fixed(s)?))
}

/// Whether `key` is an ed25519 public key in Pact's keyset form: exactly
/// 64 lower-case hex digits.
#[must_use]
pub fn is_ed25519_key_format(key: &str) -> bool {
  key.len() == 64 && key.bytes().all(is_lower_hex)
}

/// Parses a keyset key of the form `WEBAUTHN-<lower-case hex of a COSE key>`.
/// Bytes after the COSE map are accepted and ignored, as in the reference.
#[must_use]
pub fn parse_webauthn_key_text(key: &str) -> Option<WebAuthnPublicKey> {
  let hex = key.strip_prefix("WEBAUTHN-")?;
  if !hex.bytes().all(is_lower_hex) {
    return None;
  }
  parse_webauthn_public_key(&crate::decode_base16(hex.as_bytes()).ok()?)
}

/// Whether a keyset may hold `key` when key formats are enforced.
#[must_use]
pub fn is_valid_key_format(key: &str) -> bool {
  is_ed25519_key_format(key) || parse_webauthn_key_text(key).is_some()
}

fn is_lower_hex(b: u8) -> bool {
  b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

#[cfg(test)]
mod tests;

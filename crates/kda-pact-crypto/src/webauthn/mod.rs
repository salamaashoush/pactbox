mod cose;
mod der;

use std::fmt;

use num_bigint::{BigInt, Sign};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use sha2::{Digest, Sha256};

pub use cose::{EcCurve, EcdsaKey, WebAuthnPublicKey, encode_webauthn_ed25519_key, parse_webauthn_public_key};

use crate::base64::{Base64Error, decode_base64, decode_base64url, encode_base64, encode_base64url_padded};
use crate::{PactHash, ed25519_sign, verify_ed25519};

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
  /// A key on a curve this build does not verify (`webauthn-p384-p521`).
  UnsupportedCurve(EcCurve),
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
      Self::UnsupportedCurve(c) => write!(f, "{CHECK}{} signatures are not verified by this build", c.name()),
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
      if !verify_ecdsa_sha256(key, &payload, &r, &s)? {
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

/// A WebAuthn assertion with owned fields, encoded as a client sends them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAuthnAssertion {
  pub client_data_json: String,
  pub authenticator_data: String,
  pub signature: String,
}

impl WebAuthnAssertion {
  #[must_use]
  pub fn as_signature(&self) -> WebAuthnSignature<'_> {
    WebAuthnSignature {
      client_data_json: &self.client_data_json,
      authenticator_data: &self.authenticator_data,
      signature: &self.signature,
    }
  }
}

/// The assertion an authenticator holding the Ed25519 key `secret` makes
/// over a transaction hash, as the reference's test signer makes it: client
/// data `{"challenge":"<hash>"}` in padded base64url, and the signature of
/// `authenticator_data || sha256(client data)`.
#[must_use]
pub fn sign_webauthn_ed25519(secret: &[u8; 32], authenticator_data: &[u8], hash: &PactHash) -> WebAuthnAssertion {
  let client_data = format!("{{\"challenge\":\"{}\"}}", hash.to_text());
  let mut payload = authenticator_data.to_vec();
  payload.extend_from_slice(&Sha256::digest(client_data.as_bytes()));
  WebAuthnAssertion {
    client_data_json: encode_base64url_padded(client_data.as_bytes()),
    authenticator_data: encode_base64(authenticator_data),
    signature: encode_base64(&ed25519_sign(secret, &payload)),
  }
}

/// The COSE key and assertion of an authenticator holding the ECDSA key
/// `secret` on P-384 or P-521 with SHA-256 (COSE algorithm ES256), as Pact
/// accepts them, for tests of builds that verify those curves; `None` for
/// P-256 or a `secret` that is not a scalar of the curve.
#[cfg(feature = "webauthn-p384-p521")]
#[must_use]
pub fn sign_webauthn_ecdsa(
  curve: EcCurve,
  secret: &[u8],
  authenticator_data: &[u8],
  hash: &PactHash,
) -> Option<(Vec<u8>, WebAuthnAssertion)> {
  use p384::ecdsa::signature::hazmat::{PrehashSigner, RandomizedPrehashSigner};

  let client_data = format!("{{\"challenge\":\"{}\"}}", hash.to_text());
  let mut payload = authenticator_data.to_vec();
  payload.extend_from_slice(&Sha256::digest(client_data.as_bytes()));
  let digest = Sha256::digest(&payload);
  let (crv, point, r, s) = match curve {
    EcCurve::P384 => {
      let key = p384::ecdsa::SigningKey::from_slice(secret).ok()?;
      let sig: p384::ecdsa::Signature = key.sign_prehash(&digest).ok()?;
      let point = key.verifying_key().to_sec1_point(false);
      let (r, s) = sig.split_bytes();
      (2, point.as_bytes().to_vec(), r.to_vec(), s.to_vec())
    },
    EcCurve::P521 => {
      let key = p521::ecdsa::SigningKey::from_slice(secret).ok()?;
      let mut prehash = [0u8; 66];
      prehash[66 - 32..].copy_from_slice(&digest);
      let mut nonces = Nonces(Sha256::digest([secret, &prehash[..]].concat()).into());
      let sig: p521::ecdsa::Signature = key.sign_prehash_with_rng(&mut nonces, &prehash).ok()?;
      let point = p521::ecdsa::VerifyingKey::from(&key).to_sec1_point(false);
      let (r, s) = sig.split_bytes();
      (3, point.as_bytes().to_vec(), r.to_vec(), s.to_vec())
    },
    EcCurve::P256 => return None,
  };
  let size = (point.len() - 1) / 2;
  let length = u8::try_from(size).ok()?;
  let mut cose = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, crv, 0x21, 0x58, length];
  cose.extend_from_slice(&point[1..=size]);
  cose.extend_from_slice(&[0x22, 0x58, length]);
  cose.extend_from_slice(&point[size + 1..]);
  let integer = |b: &[u8]| {
    let b = &b[b.iter().take_while(|x| **x == 0).count()..];
    let mut out = if b.first().is_some_and(|x| x & 0x80 != 0) {
      vec![0]
    } else {
      Vec::new()
    };
    out.extend_from_slice(b);
    out
  };
  let (r, s) = (integer(&r), integer(&s));
  let mut body = vec![0x02, u8::try_from(r.len()).ok()?];
  body.extend_from_slice(&r);
  body.extend_from_slice(&[0x02, u8::try_from(s.len()).ok()?]);
  body.extend_from_slice(&s);
  let mut der = vec![0x30];
  if body.len() >= 0x80 {
    der.push(0x81);
  }
  der.push(u8::try_from(body.len()).ok()?);
  der.extend_from_slice(&body);
  Some((
    cose,
    WebAuthnAssertion {
      client_data_json: encode_base64url_padded(client_data.as_bytes()),
      authenticator_data: encode_base64(authenticator_data),
      signature: encode_base64(&der),
    },
  ))
}

/// Nonce bytes drawn from a hash chain, so that the test signer needs no
/// system randomness.
#[cfg(feature = "webauthn-p384-p521")]
struct Nonces([u8; 32]);

#[cfg(feature = "webauthn-p384-p521")]
impl p521::elliptic_curve::rand_core::TryRng for Nonces {
  type Error = std::convert::Infallible;

  fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
    let mut b = [0; 4];
    self.try_fill_bytes(&mut b)?;
    Ok(u32::from_le_bytes(b))
  }

  fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
    let mut b = [0; 8];
    self.try_fill_bytes(&mut b)?;
    Ok(u64::from_le_bytes(b))
  }

  fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), Self::Error> {
    for chunk in dest.chunks_mut(32) {
      self.0 = Sha256::digest(self.0).into();
      chunk.copy_from_slice(&self.0[..chunk.len()]);
    }
    Ok(())
  }
}

#[cfg(feature = "webauthn-p384-p521")]
impl p521::elliptic_curve::rand_core::TryCryptoRng for Nonces {}

fn verify_ecdsa_sha256(key: &EcdsaKey, message: &[u8], r: &BigInt, s: &BigInt) -> Result<bool, WebAuthnError> {
  let digest = Sha256::digest(message);
  Ok(match key.curve {
    EcCurve::P256 => {
      let Ok(key) = p256::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return Ok(false);
      };
      let Some((r, s)) = scalars::<32>(r, s) else {
        return Ok(false);
      };
      let Ok(sig) = p256::ecdsa::Signature::from_scalars(r, s) else {
        return Ok(false);
      };
      key.verify_prehash(&digest, &sig).is_ok()
    },
    #[cfg(feature = "webauthn-p384-p521")]
    EcCurve::P384 => {
      let Ok(key) = p384::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return Ok(false);
      };
      let Some((r, s)) = scalars::<48>(r, s) else {
        return Ok(false);
      };
      let Ok(sig) = p384::ecdsa::Signature::from_scalars(r, s) else {
        return Ok(false);
      };
      key.verify_prehash(&digest, &sig).is_ok()
    },
    #[cfg(feature = "webauthn-p384-p521")]
    EcCurve::P521 => {
      let Ok(key) = p521::ecdsa::VerifyingKey::from_sec1_bytes(&key.sec1) else {
        return Ok(false);
      };
      let Some((r, s)) = scalars::<66>(r, s) else {
        return Ok(false);
      };
      let field = |b: [u8; 66]| {
        let mut f = p521::FieldBytes::default();
        f.copy_from_slice(&b);
        f
      };
      let Ok(sig) = p521::ecdsa::Signature::from_scalars(field(r), field(s)) else {
        return Ok(false);
      };
      // The digest is shorter than P-521's field; left-padding it keeps its
      // value, which is how the reference converts it to an integer, and
      // gets past the half-field minimum the ecdsa crate enforces.
      let mut prehash = [0u8; 66];
      prehash[66 - 32..].copy_from_slice(&digest);
      key.verify_prehash(&prehash, &sig).is_ok()
    },
    #[cfg(not(feature = "webauthn-p384-p521"))]
    curve @ (EcCurve::P384 | EcCurve::P521) => return Err(WebAuthnError::UnsupportedCurve(curve)),
  })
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

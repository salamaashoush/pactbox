//! Sealing secrets at rest: a key derived from a passphrase with Argon2id
//! (RFC 9106) and the secret encrypted with XChaCha20-Poly1305, whose
//! 192-bit random nonce makes a collision negligible and whose tag also
//! authenticates associated data, so a sealed file's clear fields cannot
//! be swapped.

use std::fmt;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

/// Argon2id's cost: memory in KiB, passes, and lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
  pub memory_kib: u32,
  pub passes: u32,
  pub lanes: u32,
}

impl KdfParams {
  /// RFC 9106's second recommended setting: 64 MiB, three passes, four
  /// lanes.
  pub const RECOMMENDED: Self = Self {
    memory_kib: 65_536,
    passes: 3,
    lanes: 4,
  };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SealError {
  /// Parameters Argon2id refuses.
  Params(String),
  /// The passphrase is wrong, or the sealed bytes or their associated
  /// data were changed.
  Open,
  Random(String),
}

impl fmt::Display for SealError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Params(e) => write!(f, "invalid key derivation parameters: {e}"),
      Self::Open => f.write_str("wrong passphrase, or the file was changed"),
      Self::Random(e) => write!(f, "no randomness: {e}"),
    }
  }
}

impl std::error::Error for SealError {}

/// The 32-byte key Argon2id derives from `passphrase` and `salt`.
///
/// # Errors
///
/// Parameters Argon2id refuses (too little memory for the lanes, a salt
/// under eight bytes).
pub fn argon2id(passphrase: &[u8], salt: &[u8], params: KdfParams) -> Result<[u8; 32], SealError> {
  let params = Params::new(params.memory_kib, params.passes, params.lanes, Some(32))
    .map_err(|e| SealError::Params(e.to_string()))?;
  let mut key = [0u8; 32];
  Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
    .hash_password_into(passphrase, salt, &mut key)
    .map_err(|e| SealError::Params(e.to_string()))?;
  Ok(key)
}

/// `plaintext` encrypted under `key`, with `aad` authenticated alongside.
#[must_use]
pub fn seal(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
  let cipher = XChaCha20Poly1305::new(key.into());
  cipher
    .encrypt(&XNonce::from(*nonce), Payload { msg: plaintext, aad })
    .unwrap_or_default()
}

/// The plaintext [`seal`] encrypted.
///
/// # Errors
///
/// The key, the ciphertext or the associated data is not what sealed it.
pub fn open(key: &[u8; 32], nonce: &[u8; 24], aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, SealError> {
  let cipher = XChaCha20Poly1305::new(key.into());
  cipher
    .decrypt(&XNonce::from(*nonce), Payload { msg: ciphertext, aad })
    .map_err(|_| SealError::Open)
}

/// `N` bytes from the operating system's (or the browser's) randomness.
///
/// # Errors
///
/// No randomness is available.
pub fn random_bytes<const N: usize>() -> Result<[u8; N], SealError> {
  let mut out = [0u8; N];
  getrandom::fill(&mut out).map_err(|e| SealError::Random(e.to_string()))?;
  Ok(out)
}

#[cfg(test)]
mod tests {
  use super::*;

  const CHEAP: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
  };

  #[test]
  fn sealed_bytes_open_only_with_their_key_and_data() {
    let key = argon2id(b"passphrase", b"saltsalt", CHEAP).unwrap();
    let nonce = [7u8; 24];
    let sealed = seal(&key, &nonce, b"name", b"secret");
    assert_eq!(open(&key, &nonce, b"name", &sealed), Ok(b"secret".to_vec()));
    assert_eq!(open(&key, &nonce, b"other", &sealed), Err(SealError::Open));
    let wrong = argon2id(b"passphrasf", b"saltsalt", CHEAP).unwrap();
    assert_eq!(open(&wrong, &nonce, b"name", &sealed), Err(SealError::Open));
  }

  /// OpenSSL 4.1's `openssl kdf ... ARGON2ID` for the same input.
  #[test]
  fn argon2id_matches_openssl() {
    let key = argon2id(b"password", b"somesalt", CHEAP).unwrap();
    assert_eq!(
      crate::encode_base16(&key),
      "729c7a54441bc13559bdca71348c4e554599e719c08a952601ed5c83618c1bbd"
    );
  }

  /// draft-irtf-cfrg-xchacha-03, appendix A.3.1.
  #[test]
  fn xchacha20_poly1305_matches_the_draft() {
    let key: [u8; 32] = core::array::from_fn(|i| 0x80 + u8::try_from(i).unwrap());
    let nonce: [u8; 24] = core::array::from_fn(|i| 0x40 + u8::try_from(i).unwrap());
    let aad = crate::decode_base16(b"50515253c0c1c2c3c4c5c6c7").unwrap();
    let text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    let sealed = crate::encode_base16(&seal(&key, &nonce, &aad, text));
    assert!(
      sealed.starts_with("bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb"),
      "{sealed}"
    );
    assert!(sealed.ends_with("c0875924c1c7987947deafd8780acf49"), "{sealed}");
  }
}

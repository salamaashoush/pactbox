use sha3::{Digest, Keccak256, Sha3_256};

use crate::base64::{Base64Error, decode_base64url, encode_base64url};

/// Keccak-256 with the original padding, as Ethereum uses it.
#[must_use]
pub fn keccak256(bytes: &[u8]) -> [u8; 32] {
  Keccak256::digest(bytes).into()
}

/// SHA3-256, the standard's padding.
#[must_use]
pub fn sha3_256(bytes: &[u8]) -> [u8; 32] {
  Sha3_256::digest(bytes).into()
}

/// The `hash-keccak256` native: decodes each chunk as base64url, hashes
/// their concatenation, and returns the digest as unpadded base64url.
///
/// # Errors
///
/// The first chunk that fails to decode. Pact renders it as
/// `Base64URL decode failed: <error>`.
pub fn hash_keccak256<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> Result<String, Base64Error> {
  let mut hasher = Keccak256::new();
  for chunk in chunks {
    hasher.update(decode_base64url(chunk)?);
  }
  Ok(encode_base64url(&hasher.finalize()))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn native(chunks: &[&str]) -> Result<String, String> {
    hash_keccak256(chunks.iter().map(|c| c.as_bytes())).map_err(|e| e.to_string())
  }

  #[test]
  fn ethereum_vectors() {
    assert_eq!(
      crate::encode_base16(&keccak256(b"")),
      "c5d2460186f7233c927e7db2dcc703c0e500b653ca82273b7bfad8045d85a470"
    );
  }

  // Expected values are what `(hash-keccak256 [...])` prints in pact 5.4.1.
  #[test]
  fn matches_reference_native() {
    assert_eq!(native(&[]), Ok("xdJGAYb3IzySfn2y3McDwOUAtlPKgic7e_rYBF2FpHA".into()));
    assert_eq!(
      native(&["YWJj"]),
      Ok("TgNleupFqU_H1HuoJsjWZ8DR5uM6ZKA27ET1j6EtbEU".into())
    );
    assert_eq!(
      native(&["YQ==", "YmM"]),
      Ok("TgNleupFqU_H1HuoJsjWZ8DR5uM6ZKA27ET1j6EtbEU".into())
    );
    assert_eq!(
      native(&["YR"]),
      Err("non-canonical encoding detected at offset: 1".into())
    );
    assert_eq!(native(&["Y"]), Err("Base64-encoded bytestring has invalid size".into()));
    assert_eq!(
      native(&["YQ="]),
      Err("Base64-encoded bytestring has invalid padding".into())
    );
    assert_eq!(
      native(&["YQ==", "Y"]),
      Err("Base64-encoded bytestring has invalid size".into())
    );
    assert_eq!(native(&["*=Q="]), Err("invalid padding at offset: 1".into()));
    assert_eq!(native(&["YQ=A"]), Err("invalid character at offset: 3".into()));
    assert_eq!(native(&["Y+Q"]), Err("invalid character at offset: 1".into()));
    assert_eq!(native(&["\u{e9}"]), Err("invalid character at offset: 0".into()));
    let bad_char = format!("{}*{}", "A".repeat(200), "A".repeat(55));
    assert_eq!(native(&[&bad_char]), Err("invalid character at offset: 200".into()));
    let misplaced_pad = format!("{}={}", "A".repeat(200), "A".repeat(55));
    assert_eq!(native(&[&misplaced_pad]), Err("invalid padding at offset: 200".into()));
    let trailing_bits = format!("{}B", "A".repeat(130));
    assert_eq!(
      native(&[&trailing_bits]),
      Err("non-canonical encoding detected at offset: 130".into())
    );
  }
}

use sha2::{Digest, Sha256, Sha512_256};

/// SHA-256 of `bytes`: a Chainweb peer id is this hash of its certificate.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
  Sha256::digest(bytes).into()
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key`, used for Engine API
/// HS256 JWT bearer tokens.
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
  const BLOCK: usize = 64;
  let mut k = [0u8; BLOCK];
  if key.len() > BLOCK {
    k[..32].copy_from_slice(&sha256(key));
  } else {
    k[..key.len()].copy_from_slice(key);
  }
  let mut ipad = [0x36u8; BLOCK];
  let mut opad = [0x5cu8; BLOCK];
  for i in 0..BLOCK {
    ipad[i] ^= k[i];
    opad[i] ^= k[i];
  }
  let mut inner = Sha256::new();
  inner.update(ipad);
  inner.update(message);
  let inner_digest = inner.finalize();

  let mut outer = Sha256::new();
  outer.update(opad);
  outer.update(inner_digest);
  outer.finalize().into()
}

/// SHA-512/256 (`SHA512t_256`) of the concatenation of `parts`, the hash
/// of Chainweb's Merkle trees.
#[must_use]
pub fn sha512_256(parts: &[&[u8]]) -> [u8; 32] {
  let mut hasher = Sha512_256::new();
  for part in parts {
    hasher.update(part);
  }
  hasher.finalize().into()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::encode_base16;

  #[test]
  fn fips_180_4_vectors() {
    assert_eq!(
      encode_base16(&sha512_256(&[b"abc"])),
      "53048e2681941ef99b2e29b76b4c7dabe4c2d0c634fc6d46e0e2f13107e7af23"
    );
    assert_eq!(
      encode_base16(&sha512_256(&[b"a", b"", b"bc"])),
      encode_base16(&sha512_256(&[b"abc"]))
    );
    assert_eq!(
      encode_base16(&sha512_256(&[])),
      "c672b8d1ef56ed28ab87c3622c5114069bdd3ad7b8f9737498d0c01ecef0967a"
    );
    assert_eq!(
      encode_base16(&sha256(b"abc")),
      "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
  }

  #[test]
  fn rfc_4231_hmac_sha256_vectors() {
    // Test case 1
    assert_eq!(
      encode_base16(&hmac_sha256(&[0x0b; 20], b"Hi There")),
      "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    // Test case 2
    assert_eq!(
      encode_base16(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
      "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    // Test case 6 (key longer than block size)
    assert_eq!(
      encode_base16(&hmac_sha256(
        &[0xaa; 131],
        b"Test Using Larger Than Block-Size Key - Hash Key First"
      )),
      "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
  }
}

use sha2::{Digest, Sha512_256};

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
  }
}

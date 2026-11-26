//! Deterministic ed25519 keys, so every run signs the same commands.

use kda_pact_crypto::{blake2b_256, ed25519_public_key, ed25519_sign, encode_base16};

#[derive(Clone, Debug)]
pub struct Key {
  secret: [u8; 32],
  public: String,
}

impl Key {
  /// The key whose secret is the Blake2b-256 of `label`.
  #[must_use]
  pub fn derive(label: &str) -> Self {
    let secret = blake2b_256(format!("kda-pact-bench {label}").as_bytes());
    Self {
      public: encode_base16(&ed25519_public_key(&secret)),
      secret,
    }
  }

  /// Lower-case hex of the public key, as keysets and signers name it.
  #[must_use]
  pub fn public(&self) -> &str {
    &self.public
  }

  /// Lower-case hex of the signature of `message`.
  #[must_use]
  pub fn sign(&self, message: &[u8]) -> String {
    encode_base16(&ed25519_sign(&self.secret, message))
  }
}

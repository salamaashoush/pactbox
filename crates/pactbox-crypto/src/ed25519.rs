use std::cell::RefCell;

use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::scalar::Scalar;
use sha2::{Digest, Sha512};
use zeroize::Zeroize;

/// Verifies an ed25519 signature the way Pact's crypton 1.x (ed25519-donna)
/// does: `S` need only have its top three bits clear rather than be reduced
/// below the group order, the public key may be any encoding that
/// decompresses (including non-canonical and small-order points), and the
/// check is the cofactorless `R == [S]B - [k]A` on `R`'s encoding.
///
/// Transactions sign their 32-byte [`crate::PactHash`].
#[must_use]
pub fn verify_ed25519(public_key: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> bool {
  let (r, s) = signature.split_at(32);
  if s[31] & 0xe0 != 0 {
    return false;
  }
  let Some(a) = decompress_key(public_key) else {
    return false;
  };
  let k = Scalar::from_bytes_mod_order_wide(
    &Sha512::new()
      .chain_update(r)
      .chain_update(public_key)
      .chain_update(message)
      .finalize()
      .into(),
  );
  let mut s_bytes = [0; 32];
  s_bytes.copy_from_slice(s);
  // [S]B only depends on S modulo the group order, so reducing an
  // unreduced S here accepts exactly what donna accepts.
  let s = Scalar::from_bytes_mod_order(s_bytes);
  let check = EdwardsPoint::vartime_double_scalar_mul_basepoint(&k, &-a, &s);
  check.compress().as_bytes() == r
}

/// Decompressed public keys, most recent per slot: a key costs a field
/// square root to decompress, a tenth of a verification, and signers
/// repeat. A slot is chosen by the key's first byte, uniformly distributed
/// for real keys; colliding keys only evict each other.
const KEY_SLOTS: usize = 256;

type KeySlot = Option<([u8; 32], EdwardsPoint)>;

thread_local! {
  static KEYS: RefCell<Box<[KeySlot]>> = RefCell::new(vec![None; KEY_SLOTS].into_boxed_slice());
}

fn decompress_key(public_key: &[u8; 32]) -> Option<EdwardsPoint> {
  KEYS.with_borrow_mut(|keys| {
    let slot = &mut keys[usize::from(public_key[0]) % KEY_SLOTS];
    if let Some((key, point)) = slot
      && key == public_key
    {
      return Some(*point);
    }
    let point = CompressedEdwardsY(*public_key).decompress()?;
    *slot = Some((*public_key, point));
    Some(point)
  })
}

/// An ed25519 key pair; the secret is the RFC 8032 32-byte seed.
#[derive(Clone)]
pub struct Ed25519Keypair {
  pub secret: [u8; 32],
  pub public: [u8; 32],
}

impl std::fmt::Debug for Ed25519Keypair {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("Ed25519Keypair")
      .field("public", &crate::encode_base16(&self.public))
      .finish_non_exhaustive()
  }
}

impl Drop for Ed25519Keypair {
  fn drop(&mut self) {
    self.secret.zeroize();
  }
}

/// The expanded secret: the clamped scalar and the nonce prefix.
fn expand(secret: &[u8; 32]) -> (Scalar, [u8; 32]) {
  let mut h: [u8; 64] = Sha512::digest(secret).into();
  let mut scalar = [0; 32];
  scalar.copy_from_slice(&h[..32]);
  scalar[0] &= 0b1111_1000;
  scalar[31] &= 0b0111_1111;
  scalar[31] |= 0b0100_0000;
  let mut prefix = [0; 32];
  prefix.copy_from_slice(&h[32..]);
  let clamped = Scalar::from_bytes_mod_order(scalar);
  h.zeroize();
  scalar.zeroize();
  (clamped, prefix)
}

#[must_use]
pub fn ed25519_public_key(secret: &[u8; 32]) -> [u8; 32] {
  let (mut a, mut prefix) = expand(secret);
  let out = EdwardsPoint::mul_base(&a).compress().to_bytes();
  a.zeroize();
  prefix.zeroize();
  out
}

/// The seed of a 64-byte Ed25519 secret written as `seed || public key`
/// (the secret key form of `NaCl` and libsodium, which wallets export), if its
/// second half is the public key of its first.
#[must_use]
pub fn ed25519_seed_of_keypair(secret: &[u8; 64]) -> Option<[u8; 32]> {
  let [seed, public] = secret.as_chunks::<32>().0 else {
    return None;
  };
  (ed25519_public_key(seed) == *public).then_some(*seed)
}

/// RFC 8032 signing.
#[must_use]
pub fn ed25519_sign(secret: &[u8; 32], message: &[u8]) -> [u8; 64] {
  let (mut a, mut prefix) = expand(secret);
  let public = EdwardsPoint::mul_base(&a).compress();
  let mut r_hash: [u8; 64] = Sha512::new()
    .chain_update(prefix)
    .chain_update(message)
    .finalize()
    .into();
  let mut r = Scalar::from_bytes_mod_order_wide(&r_hash);
  r_hash.zeroize();
  let big_r = EdwardsPoint::mul_base(&r).compress();
  let k = Scalar::from_bytes_mod_order_wide(
    &Sha512::new()
      .chain_update(big_r.as_bytes())
      .chain_update(public.as_bytes())
      .chain_update(message)
      .finalize()
      .into(),
  );
  let s = r + k * a;
  a.zeroize();
  prefix.zeroize();
  r.zeroize();
  let mut out = [0; 64];
  out[..32].copy_from_slice(big_r.as_bytes());
  out[32..].copy_from_slice(s.as_bytes());
  out
}

/// A fresh key pair from the operating system's random source.
///
/// # Errors
/// When the operating system cannot supply randomness.
pub fn generate_ed25519_keypair() -> Result<Ed25519Keypair, getrandom::Error> {
  let mut secret = [0; 32];
  getrandom::fill(&mut secret)?;
  Ok(Ed25519Keypair {
    public: ed25519_public_key(&secret),
    secret,
  })
}

#[cfg(test)]
mod tests {
  use num_bigint::BigUint;

  use super::*;
  use crate::decode_base16;

  fn hex<const N: usize>(s: &str) -> [u8; N] {
    decode_base16(s.as_bytes()).unwrap().try_into().unwrap()
  }

  // RFC 8032 section 7.1, test 2.
  const PUBLIC: &str = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
  const SIGNATURE: &str = "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
                           085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00";

  const SECRET: &str = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb";

  #[test]
  fn derives_and_signs_like_rfc8032() {
    let secret = hex::<32>(SECRET);
    assert_eq!(ed25519_public_key(&secret), hex::<32>(PUBLIC));
    assert_eq!(ed25519_sign(&secret, &[0x72]), hex::<64>(SIGNATURE));
    let pair = generate_ed25519_keypair().unwrap();
    assert!(verify_ed25519(
      &pair.public,
      b"msg",
      &ed25519_sign(&pair.secret, b"msg")
    ));
  }

  #[test]
  fn reads_the_seed_of_a_seed_and_public_key() {
    let mut pair = [0u8; 64];
    pair[..32].copy_from_slice(&hex::<32>(SECRET));
    pair[32..].copy_from_slice(&hex::<32>(PUBLIC));
    assert_eq!(ed25519_seed_of_keypair(&pair), Some(hex::<32>(SECRET)));
    pair[63] ^= 1;
    assert_eq!(ed25519_seed_of_keypair(&pair), None);
  }

  #[test]
  fn verifies_rfc8032_vector() {
    let (pk, sig) = (hex::<32>(PUBLIC), hex::<64>(SIGNATURE));
    assert!(verify_ed25519(&pk, &[0x72], &sig));
    assert!(!verify_ed25519(&pk, &[0x73], &sig));
    let mut bad = sig;
    bad[0] ^= 1;
    assert!(!verify_ed25519(&pk, &[0x72], &bad));
  }

  #[test]
  fn accepts_unreduced_s_with_clear_top_bits() {
    let (pk, sig) = (hex::<32>(PUBLIC), hex::<64>(SIGNATURE));
    let order = BigUint::parse_bytes(b"1000000000000000000000000000000014def9dea2f79cd65812631a5cf5d3ed", 16).unwrap();
    let s = BigUint::from_bytes_le(&sig[32..]) + order;
    let mut malleated = sig;
    malleated[32..].copy_from_slice(&s.to_bytes_le());
    assert_eq!(malleated[63] & 0xe0, 0);
    assert!(verify_ed25519(&pk, &[0x72], &malleated));
    malleated[63] |= 0x20;
    assert!(!verify_ed25519(&pk, &[0x72], &malleated));
  }

  #[test]
  fn rejects_keys_that_do_not_decompress() {
    let mut pk = [0u8; 32];
    pk[0] = 2;
    assert!(CompressedEdwardsY(pk).decompress().is_none());
    assert!(!verify_ed25519(&pk, &[0x72], &hex::<64>(SIGNATURE)));
  }
}

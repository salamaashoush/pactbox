//! ECDSA over secp256k1 with the acceptance rules Chainweb's verifier
//! plugins inherit from their libraries: verification as crypton's
//! `verifyDigest` (r and s in `[1, n)`, high s accepted, the digest used
//! as the prehash), and public key recovery as kadena-ethereum-bridge's
//! `ecdsaRecoverPublicKey` (r and s reduced mod n, Ethereum's V values).

use std::fmt;

use k256::elliptic_curve::PrimeField;
use k256::elliptic_curve::group::Group;
use k256::elliptic_curve::ops::Reduce;
use k256::elliptic_curve::point::DecompressPoint;
use k256::elliptic_curve::sec1::ToEncodedPoint;
use k256::elliptic_curve::subtle::Choice;
use k256::{AffinePoint, FieldBytes, ProjectivePoint, Scalar, U256};
use num_bigint::BigUint;

/// Inputs the libraries refuse by throwing rather than by answering
/// false or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Secp256k1Error {
  /// A compressed public key whose prefix or x-coordinate is not one.
  InvalidPublicKey,
  /// A V byte that is none of 27 to 30 or 37 to 40.
  InvalidRecoveryId(u8),
  /// An r of zero modulo the group order, which has no inverse.
  ZeroR,
}

impl fmt::Display for Secp256k1Error {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidPublicKey => f.write_str("invalid secp256k1 public key"),
      Self::InvalidRecoveryId(v) => write!(f, "Invalid V value for signature: {v}"),
      Self::ZeroR => f.write_str("r is zero modulo the group order"),
    }
  }
}

impl std::error::Error for Secp256k1Error {}

/// The group order.
const N: [u8; 32] = [
  0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xba, 0xae, 0xdc,
  0xe6, 0xaf, 0x48, 0xa0, 0x3b, 0xbf, 0xd2, 0x5e, 0x8c, 0xd0, 0x36, 0x41, 0x41,
];

/// The field's prime.
const P: [u8; 32] = [
  0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
  0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xfc, 0x2f,
];

fn reduce(bytes: &[u8; 32]) -> Scalar {
  <Scalar as Reduce<U256>>::reduce_bytes(&FieldBytes::from(*bytes))
}

/// A canonical scalar in `[1, n)`, or none.
fn in_range(bytes: &[u8; 32]) -> Option<Scalar> {
  Option::<Scalar>::from(Scalar::from_repr(FieldBytes::from(*bytes))).filter(|s| !bool::from(s.is_zero()))
}

fn point_from_x(x: &[u8; 32], odd_y: bool) -> Option<AffinePoint> {
  AffinePoint::decompress(&FieldBytes::from(*x), Choice::from(u8::from(odd_y))).into()
}

/// A 33-byte compressed public key as a point on the curve.
///
/// # Errors
///
/// A prefix other than 2 or 3, or an x-coordinate off the curve.
pub fn secp256k1_decompress(key: &[u8; 33]) -> Result<[u8; 65], Secp256k1Error> {
  let (&prefix, x) = key.split_first().ok_or(Secp256k1Error::InvalidPublicKey)?;
  let x: &[u8; 32] = x.try_into().map_err(|_| Secp256k1Error::InvalidPublicKey)?;
  if prefix != 2 && prefix != 3 {
    return Err(Secp256k1Error::InvalidPublicKey);
  }
  let point = point_from_x(x, prefix == 3).ok_or(Secp256k1Error::InvalidPublicKey)?;
  uncompressed(&ProjectivePoint::from(point)).ok_or(Secp256k1Error::InvalidPublicKey)
}

fn uncompressed(p: &ProjectivePoint) -> Option<[u8; 65]> {
  if bool::from(p.is_identity()) {
    return None;
  }
  p.to_affine().to_encoded_point(false).as_bytes().try_into().ok()
}

/// Whether `signature` (r then s, big endian) is the compressed public
/// key's signature of `digest`. An r or s outside `[1, n)` fails to
/// verify; a high s verifies.
///
/// # Errors
///
/// A public key that does not decompress.
pub fn secp256k1_verify(key: &[u8; 33], digest: &[u8; 32], signature: &[u8; 64]) -> Result<bool, Secp256k1Error> {
  let key = secp256k1_decompress(key)?;
  let key_x: [u8; 32] = key[1..33].try_into().map_err(|_| Secp256k1Error::InvalidPublicKey)?;
  let public = point_from_x(&key_x, key[64] & 1 == 1).ok_or(Secp256k1Error::InvalidPublicKey)?;
  let (r_bytes, s_bytes) = signature.split_at(32);
  let (Ok(r_bytes), Ok(s_bytes)) = (<[u8; 32]>::try_from(r_bytes), <[u8; 32]>::try_from(s_bytes)) else {
    return Ok(false);
  };
  let (Some(sig_r), Some(sig_s)) = (in_range(&r_bytes), in_range(&s_bytes)) else {
    return Ok(false);
  };
  let Some(s_inv) = Option::<Scalar>::from(sig_s.invert()) else {
    return Ok(false);
  };
  let hashed = reduce(digest);
  let point = ProjectivePoint::GENERATOR * (hashed * s_inv) + ProjectivePoint::from(public) * (sig_r * s_inv);
  if bool::from(point.is_identity()) {
    return Ok(false);
  }
  let encoded = point.to_affine().to_encoded_point(false);
  let Some(point_x) = encoded.x() else {
    return Ok(false);
  };
  let point_x: [u8; 32] = (*point_x).into();
  Ok(reduce(&point_x) == sig_r)
}

/// Ethereum's `ecrecover`: the uncompressed public key whose signature of
/// `digest` `signature` (r, s, then V) is, if any. V of 27 or 37 means an
/// even y and 28 or 38 an odd one; 29, 30, 39 and 40 the same with the
/// x-coordinate `r + n`.
///
/// # Errors
///
/// Any other V, or an r of zero modulo n.
pub fn secp256k1_recover(digest: &[u8; 32], signature: &[u8; 65]) -> Result<Option<[u8; 65]>, Secp256k1Error> {
  let recovery = signature[64];
  let (odd_y, second) = match recovery {
    27 | 37 => (false, false),
    28 | 38 => (true, false),
    29 | 39 => (false, true),
    30 | 40 => (true, true),
    other => return Err(Secp256k1Error::InvalidRecoveryId(other)),
  };
  let r_bytes: [u8; 32] = signature[..32].try_into().map_err(|_| Secp256k1Error::ZeroR)?;
  let s_bytes: [u8; 32] = signature[32..64].try_into().map_err(|_| Secp256k1Error::ZeroR)?;
  let sig_r = reduce(&r_bytes);
  let sig_s = reduce(&s_bytes);
  let hashed = reduce(digest);
  let Some(r_inv) = Option::<Scalar>::from(sig_r.invert()) else {
    return Err(Secp256k1Error::ZeroR);
  };
  let mut point_x = BigUint::from_bytes_be(&sig_r.to_bytes());
  if second {
    point_x = (point_x + BigUint::from_bytes_be(&N)) % BigUint::from_bytes_be(&P);
  }
  let mut x_bytes = [0u8; 32];
  let raw = point_x.to_bytes_be();
  x_bytes[32 - raw.len()..].copy_from_slice(&raw);
  let Some(big_r) = point_from_x(&x_bytes, odd_y) else {
    return Ok(None);
  };
  let key = (ProjectivePoint::from(big_r) * sig_s - ProjectivePoint::GENERATOR * hashed) * r_inv;
  Ok(uncompressed(&key))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{decode_base16, keccak256};

  fn hex<const L: usize>(s: &str) -> [u8; L] {
    decode_base16(s.trim_start_matches("0x").as_bytes())
      .expect("hex")
      .try_into()
      .expect("length")
  }

  /// Chainweb's `signed_list` test vector: SHA3-256 over two 32-byte
  /// parts, signed by the compressed key.
  #[test]
  fn verifies_chainwebs_signed_list_vector() {
    let mut parts = hex::<32>("faf3fd67e908cd840298a6f3523631716d4c8df06d69c9a32415f59eaa56825d").to_vec();
    parts.extend(hex::<32>(
      "e8a6bc590ed71a70e2507ad842a237cf55bbb751abb38fca61c0c83c4b07bd5f",
    ));
    let digest = crate::sha3_256(&parts);
    let key = hex::<33>("02fd7923740a775c95ce17e9bb7239ff9096689f70db9263a7efb9a9ad08e9fed7");
    let sig = hex::<64>(
      "db96110667579fd876c6b74d8fd848d29d0fb22f114c912202661010a27ef5087b3c9e33fc9af83e1f025e7d180612c7fc0c5f847a61e348dd35309855b29a44",
    );
    assert_eq!(secp256k1_verify(&key, &digest, &sig), Ok(true));
    let mut bad = sig;
    bad[63] ^= 1;
    assert_eq!(secp256k1_verify(&key, &digest, &bad), Ok(false));
    let mut zero = sig;
    zero[..32].fill(0);
    assert_eq!(secp256k1_verify(&key, &digest, &zero), Ok(false));
    assert_eq!(
      secp256k1_verify(&[5; 33], &digest, &sig),
      Err(Secp256k1Error::InvalidPublicKey)
    );
  }

  /// Chainweb's Hyperlane announcement vector: the validator
  /// `0x6c414e7a15088023e28af44ad0e1d593671e4b15` signed the storage
  /// location `storagelocation` for the mailbox `kb-mailbox` on domain 626.
  #[test]
  fn recovers_chainwebs_announcement_signer() {
    let mut domain = 626u32.to_be_bytes().to_vec();
    domain.extend_from_slice(b"kb-mailbox");
    domain.extend_from_slice(b"HYPERLANE_ANNOUNCEMENT");
    let mut inner = keccak256(&domain).to_vec();
    inner.extend_from_slice(b"storagelocation");
    let mut eth = b"\x19Ethereum Signed Message:\n32".to_vec();
    eth.extend_from_slice(&keccak256(&inner));
    let digest = keccak256(&eth);
    let sig: [u8; 65] = crate::decode_base64url(
      b"U7oftiGhn7rpWJydP6t0FKStdcRd223a8uSTqKjs8K8nJW7U84tzBOgPZTtGKnncwiu8l1185vB38c7-Ov7avBw",
    )
    .expect("base64url")
    .try_into()
    .expect("65 bytes");
    let key = secp256k1_recover(&digest, &sig).expect("a valid V").expect("a key");
    let address = &keccak256(&key[1..])[12..];
    assert_eq!(
      crate::encode_base16(address),
      "6c414e7a15088023e28af44ad0e1d593671e4b15"
    );
    let mut bad_v = sig;
    bad_v[64] = 26;
    assert_eq!(
      secp256k1_recover(&digest, &bad_v),
      Err(Secp256k1Error::InvalidRecoveryId(26))
    );
    let mut zero_r = sig;
    zero_r[..32].copy_from_slice(&N);
    assert_eq!(secp256k1_recover(&digest, &zero_r), Err(Secp256k1Error::ZeroR));
  }
}

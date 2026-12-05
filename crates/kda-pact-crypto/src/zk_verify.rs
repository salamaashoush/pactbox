//! Pure-`ark-bn254` Groth16 BN254 proof verification and the canonical
//! compressed encodings of keys and proofs, which `kda-pact-zk-kadena`
//! produces and checks proofs against natively.
//!
//! Verification uses `Bn254::multi_pairing` directly on compressed BN254
//! points deserialized with [`CanonicalDeserialize::deserialize_compressed`],
//! which enforces both curve membership and prime-order subgroup checks on
//! every G1 and G2 point, and only from the bytes each point compresses to.

use std::fmt;
use std::sync::LazyLock;

use ark_bn254::{Bn254, Fq12, Fr, G1Affine, G1Projective, G2Affine};
use ark_ec::pairing::Pairing;
use ark_ec::{AffineRepr, CurveGroup};
use ark_ff::{One, PrimeField};
use ark_serialize::{CanonicalDeserialize, CanonicalSerialize};
use num_bigint::{BigInt, BigUint, Sign};

use crate::bn254::biguint;
use crate::hash::PactHash;

/// Compressed BN254 G1 point size in bytes.
const G1_COMPRESSED_SIZE: usize = 32;
/// Compressed BN254 G2 point size in bytes.
const G2_COMPRESSED_SIZE: usize = 64;
/// Serialized Groth16 BN254 proof size in bytes (`A: G1`, `B: G2`, `C: G1`).
const GROTH16_PROOF_SIZE: usize = G1_COMPRESSED_SIZE + G2_COMPRESSED_SIZE + G1_COMPRESSED_SIZE;
/// Fixed header size of a serialized verifying key (`alpha1`, `beta2`,
/// `gamma2`, `delta2`, and little-endian `u32` `ic_len`).
const VK_HEADER_SIZE: usize = G1_COMPRESSED_SIZE + 3 * G2_COMPRESSED_SIZE + 4;

static BN254_FR_MODULUS: LazyLock<BigUint> = LazyLock::new(|| biguint(Fr::MODULUS));

/// Errors returned when decoding or validating Groth16 BN254 verification inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZkVerifyError {
  /// A verifying key or proof byte slice is malformed, truncated, has trailing
  /// bytes, or contains a point not on the curve or outside the prime-order subgroup.
  InvalidEncoding,
  /// A required non-identity point (`alpha1`, `beta2`, `gamma2`, `delta2`,
  /// `a`, `b`, or `c`) is the point at infinity.
  PointAtInfinity,
  /// A public input is negative or `>= BN254_FR` (non-canonical scalar field element).
  NonCanonicalPublicInput { index: usize },
  /// `vk.ic.len()` does not equal `public_inputs.len() + 1`.
  PublicInputCountMismatch { expected: usize, actual: usize },
}

impl fmt::Display for ZkVerifyError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidEncoding => f.write_str("invalid Groth16 BN254 encoding"),
      Self::PointAtInfinity => f.write_str("unexpected point at infinity in Groth16 BN254 inputs"),
      Self::NonCanonicalPublicInput { index } => {
        write!(
          f,
          "public input at index {index} is outside canonical BN254 scalar field"
        )
      },
      Self::PublicInputCountMismatch { expected, actual } => {
        write!(f, "public input count mismatch: expected {expected}, got {actual}")
      },
    }
  }
}

impl std::error::Error for ZkVerifyError {}

/// A Groth16 BN254 verifying key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Groth16VerifyingKey {
  pub alpha1: G1Affine,
  pub beta2: G2Affine,
  pub gamma2: G2Affine,
  pub delta2: G2Affine,
  pub ic: Vec<G1Affine>,
}

impl Groth16VerifyingKey {
  /// Serializes the verifying key in canonical compressed layout:
  /// `alpha1 (32) || beta2 (64) || gamma2 (64) || delta2 (64) || ic_len (u32 LE) || ic[0..] (32 each)`.
  ///
  /// # Errors
  ///
  /// Returns [`ZkVerifyError::InvalidEncoding`] if `ic` is empty or exceeds `u32::MAX` entries,
  /// or if point compression fails.
  pub fn to_bytes(&self) -> Result<Vec<u8>, ZkVerifyError> {
    if self.ic.is_empty() {
      return Err(ZkVerifyError::InvalidEncoding);
    }
    let ic_len = u32::try_from(self.ic.len()).map_err(|_| ZkVerifyError::InvalidEncoding)?;
    let total = VK_HEADER_SIZE
      .checked_add(
        self
          .ic
          .len()
          .checked_mul(G1_COMPRESSED_SIZE)
          .ok_or(ZkVerifyError::InvalidEncoding)?,
      )
      .ok_or(ZkVerifyError::InvalidEncoding)?;
    let mut out = Vec::with_capacity(total);
    self
      .alpha1
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    self
      .beta2
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    self
      .gamma2
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    self
      .delta2
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    out.extend_from_slice(&ic_len.to_le_bytes());
    for point in &self.ic {
      point
        .serialize_compressed(&mut out)
        .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    }
    Ok(out)
  }

  /// Deserializes and validates a verifying key from compressed bytes.
  ///
  /// Enforces curve membership and prime-order subgroup checks on every point,
  /// rejects trailing bytes, and rejects the point at infinity for `alpha1`,
  /// `beta2`, `gamma2`, and `delta2`.
  ///
  /// # Errors
  ///
  /// Returns [`ZkVerifyError::InvalidEncoding`] on malformed bytes or invalid
  /// curve/subgroup points, or [`ZkVerifyError::PointAtInfinity`] if any of
  /// `alpha1`, `beta2`, `gamma2`, or `delta2` is the identity point.
  pub fn from_bytes(bytes: &[u8]) -> Result<Self, ZkVerifyError> {
    Self::from_bytes_inner(bytes, None)
  }

  /// Deserializes and validates a verifying key from compressed bytes, checking
  /// `ic_len == expected_inputs + 1` **before** decompressing any elliptic-curve
  /// points so mismatched keys never waste CPU on curve/subgroup checks.
  ///
  /// # Errors
  ///
  /// Returns [`ZkVerifyError::InvalidEncoding`] on malformed bytes or invalid
  /// curve/subgroup points, [`ZkVerifyError::PublicInputCountMismatch`] if
  /// `ic_len != expected_inputs + 1`, or [`ZkVerifyError::PointAtInfinity`] if
  /// any of `alpha1`, `beta2`, `gamma2`, or `delta2` is the identity point.
  pub fn from_bytes_for_inputs(bytes: &[u8], expected_inputs: usize) -> Result<Self, ZkVerifyError> {
    Self::from_bytes_inner(bytes, Some(expected_inputs))
  }

  fn from_bytes_inner(bytes: &[u8], expected_inputs: Option<usize>) -> Result<Self, ZkVerifyError> {
    if bytes.len() < VK_HEADER_SIZE {
      return Err(ZkVerifyError::InvalidEncoding);
    }
    let ic_len_bytes: [u8; 4] = bytes[VK_HEADER_SIZE - 4..VK_HEADER_SIZE]
      .try_into()
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    let ic_len = usize::try_from(u32::from_le_bytes(ic_len_bytes)).map_err(|_| ZkVerifyError::InvalidEncoding)?;
    if ic_len == 0 {
      return Err(ZkVerifyError::InvalidEncoding);
    }
    let expected_len = ic_len
      .checked_mul(G1_COMPRESSED_SIZE)
      .and_then(|n| n.checked_add(VK_HEADER_SIZE))
      .ok_or(ZkVerifyError::InvalidEncoding)?;
    if bytes.len() != expected_len {
      return Err(ZkVerifyError::InvalidEncoding);
    }
    if let Some(actual) = expected_inputs {
      let expected = ic_len - 1;
      if actual != expected {
        return Err(ZkVerifyError::PublicInputCountMismatch { expected, actual });
      }
    }

    let g2 = |at: usize| canonical_point::<G2Affine>(&bytes[at..at + G2_COMPRESSED_SIZE]);
    let alpha1 = canonical_point::<G1Affine>(&bytes[..G1_COMPRESSED_SIZE])?;
    let beta2 = g2(G1_COMPRESSED_SIZE)?;
    let gamma2 = g2(G1_COMPRESSED_SIZE + G2_COMPRESSED_SIZE)?;
    let delta2 = g2(G1_COMPRESSED_SIZE + 2 * G2_COMPRESSED_SIZE)?;
    if alpha1.is_zero() || beta2.is_zero() || gamma2.is_zero() || delta2.is_zero() {
      return Err(ZkVerifyError::PointAtInfinity);
    }
    let ic = bytes[VK_HEADER_SIZE..]
      .as_chunks::<G1_COMPRESSED_SIZE>()
      .0
      .iter()
      .map(|point| canonical_point::<G1Affine>(point))
      .collect::<Result<Vec<_>, _>>()?;

    Ok(Self {
      alpha1,
      beta2,
      gamma2,
      delta2,
      ic,
    })
  }
}

/// A Groth16 BN254 proof `(A, B, C)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Groth16Proof {
  pub a: G1Affine,
  pub b: G2Affine,
  pub c: G1Affine,
}

impl Groth16Proof {
  /// Serializes the proof in canonical compressed layout:
  /// `a (32) || b (64) || c (32)` (128 bytes total).
  ///
  /// # Errors
  ///
  /// Returns [`ZkVerifyError::InvalidEncoding`] if point compression fails.
  pub fn to_bytes(self) -> Result<Vec<u8>, ZkVerifyError> {
    let mut out = Vec::with_capacity(GROTH16_PROOF_SIZE);
    self
      .a
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    self
      .b
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    self
      .c
      .serialize_compressed(&mut out)
      .map_err(|_| ZkVerifyError::InvalidEncoding)?;
    Ok(out)
  }

  /// Deserializes and validates a proof from 128 compressed bytes.
  ///
  /// Enforces curve membership and prime-order subgroup checks on `a`, `b`,
  /// and `c`, rejects trailing bytes, and rejects the point at infinity.
  ///
  /// # Errors
  ///
  /// Returns [`ZkVerifyError::InvalidEncoding`] on malformed bytes or invalid
  /// curve/subgroup points, or [`ZkVerifyError::PointAtInfinity`] if any of
  /// `a`, `b`, or `c` is the identity point.
  pub fn from_bytes(bytes: &[u8]) -> Result<Self, ZkVerifyError> {
    if bytes.len() != GROTH16_PROOF_SIZE {
      return Err(ZkVerifyError::InvalidEncoding);
    }
    let a = canonical_point::<G1Affine>(&bytes[..G1_COMPRESSED_SIZE])?;
    let b = canonical_point::<G2Affine>(&bytes[G1_COMPRESSED_SIZE..G1_COMPRESSED_SIZE + G2_COMPRESSED_SIZE])?;
    let c = canonical_point::<G1Affine>(&bytes[G1_COMPRESSED_SIZE + G2_COMPRESSED_SIZE..])?;
    if a.is_zero() || b.is_zero() || c.is_zero() {
      return Err(ZkVerifyError::PointAtInfinity);
    }

    Ok(Self { a, b, c })
  }
}

/// A compressed point on the curve and in the prime-order subgroup, whose
/// bytes are the ones it compresses to: arkworks reads the point at
/// infinity from its flag alone, whatever the x bytes beside it, so one
/// point would otherwise have many encodings and one key many hashes.
fn canonical_point<P: CanonicalDeserialize + CanonicalSerialize>(bytes: &[u8]) -> Result<P, ZkVerifyError> {
  let point = P::deserialize_compressed(bytes).map_err(|_| ZkVerifyError::InvalidEncoding)?;
  let mut again = Vec::with_capacity(bytes.len());
  point
    .serialize_compressed(&mut again)
    .map_err(|_| ZkVerifyError::InvalidEncoding)?;
  if again != bytes {
    return Err(ZkVerifyError::InvalidEncoding);
  }
  Ok(point)
}

/// Returns the canonical Pact hash (unpadded base64url Blake2b-256) of a
/// serialized verifying key.
#[must_use]
pub fn vk_hash(vk_bytes: &[u8]) -> String {
  PactHash::of(vk_bytes).to_text()
}

/// Converts a `BigInt` public input to a BN254 scalar field element, enforcing
/// canonical range `0 <= x < BN254_FR` to prevent `input + r` aliasing.
fn canonical_public_input(x: &BigInt, index: usize) -> Result<Fr, ZkVerifyError> {
  if x.sign() == Sign::Minus {
    return Err(ZkVerifyError::NonCanonicalPublicInput { index });
  }
  let mag = x.magnitude();
  if mag >= &*BN254_FR_MODULUS {
    return Err(ZkVerifyError::NonCanonicalPublicInput { index });
  }
  Ok(Fr::from_le_bytes_mod_order(&mag.to_bytes_le()))
}

/// Verifies a Groth16 BN254 proof against a verifying key and public inputs.
///
/// Checks:
/// 1. Valid compressed curve and prime-order subgroup points for the verifying
///    key and proof, rejecting point at infinity on `alpha1`, `beta2`,
///    `gamma2`, `delta2`, `a`, `b`, and `c`.
/// 2. `vk.ic.len() == public_inputs.len() + 1`.
/// 3. Canonical scalar range `0 <= x < BN254_FR` for every public input.
/// 4. Pairing equation `e(A, B) * e(-alpha1, beta2) * e(-vk_x, gamma2) * e(-C, delta2) == 1`.
///
/// # Errors
///
/// Returns [`ZkVerifyError`] if decoding fails, a required point is at
/// infinity, the public input count mismatches `vk.ic`, or any public input
/// is non-canonical.
pub fn verify_groth16_bn254(
  vk_bytes: &[u8],
  proof_bytes: &[u8],
  public_inputs: &[BigInt],
) -> Result<bool, ZkVerifyError> {
  let vk = Groth16VerifyingKey::from_bytes_for_inputs(vk_bytes, public_inputs.len())?;
  let proof = Groth16Proof::from_bytes(proof_bytes)?;
  verify_groth16_bn254_parsed(&vk, &proof, public_inputs)
}

fn is_valid_g1(point: G1Affine) -> bool {
  point.is_on_curve() && point.is_in_correct_subgroup_assuming_on_curve()
}

fn is_valid_g2(point: G2Affine) -> bool {
  point.is_on_curve() && point.is_in_correct_subgroup_assuming_on_curve()
}

/// Verifies a pre-decoded Groth16 BN254 verifying key and proof against
/// canonical public inputs.
///
/// Enforces non-infinity on required points, curve membership and prime-order
/// subgroup membership on every G1/G2 point (defending callers that construct
/// structs without going through compressed deserialization), exact public
/// input count, and canonical scalar range `0 <= x < BN254_FR`.
///
/// # Errors
///
/// Returns [`ZkVerifyError`] if a required point is at infinity, any point is
/// off-curve or outside the prime-order subgroup, the public input count
/// mismatches `vk.ic`, or any public input is non-canonical.
fn verify_groth16_bn254_parsed(
  vk: &Groth16VerifyingKey,
  proof: &Groth16Proof,
  public_inputs: &[BigInt],
) -> Result<bool, ZkVerifyError> {
  if vk.alpha1.is_zero()
    || vk.beta2.is_zero()
    || vk.gamma2.is_zero()
    || vk.delta2.is_zero()
    || proof.a.is_zero()
    || proof.b.is_zero()
    || proof.c.is_zero()
  {
    return Err(ZkVerifyError::PointAtInfinity);
  }

  let expected_inputs = vk.ic.len().checked_sub(1).ok_or(ZkVerifyError::InvalidEncoding)?;
  if public_inputs.len() != expected_inputs {
    return Err(ZkVerifyError::PublicInputCountMismatch {
      expected: expected_inputs,
      actual: public_inputs.len(),
    });
  }

  if !is_valid_g1(vk.alpha1)
    || !is_valid_g2(vk.beta2)
    || !is_valid_g2(vk.gamma2)
    || !is_valid_g2(vk.delta2)
    || !is_valid_g1(proof.a)
    || !is_valid_g2(proof.b)
    || !is_valid_g1(proof.c)
    || !vk.ic.iter().copied().all(is_valid_g1)
  {
    return Err(ZkVerifyError::InvalidEncoding);
  }

  let mut vk_x = G1Projective::from(vk.ic[0]);
  for (index, (input, ic_point)) in public_inputs.iter().zip(&vk.ic[1..]).enumerate() {
    let scalar = canonical_public_input(input, index)?;
    vk_x += *ic_point * scalar;
  }
  let vk_x = vk_x.into_affine();

  let pairing = Bn254::multi_pairing(
    [proof.a, -vk.alpha1, -vk_x, -proof.c],
    [proof.b, vk.beta2, vk.gamma2, vk.delta2],
  );
  Ok(pairing.0 == Fq12::one())
}

#[cfg(test)]
mod tests {
  use ark_ec::CurveGroup;
  use ark_ff::Field;

  use super::*;

  /// Generates an algebraically valid Groth16 BN254 `(vk, proof)` for
  /// `public_inputs` using deterministic trapdoor scalars `(alpha, beta, gamma, delta)`.
  fn generate_trapdoor_proof(public_inputs: &[u64]) -> (Groth16VerifyingKey, Groth16Proof, Vec<BigInt>) {
    let g1 = G1Projective::from(G1Affine::generator());
    let g2 = G2Affine::generator().into_group();

    let alpha = Fr::from(7u64);
    let beta = Fr::from(11u64);
    let gamma = Fr::from(13u64);
    let delta = Fr::from(17u64);

    let Some(gamma_inv) = gamma.inverse() else {
      panic!("gamma is non-zero");
    };
    let Some(delta_inv) = delta.inverse() else {
      panic!("delta is non-zero");
    };

    // Deterministic non-zero IC coefficients u_0, u_1, ..., u_l.
    let u_coeffs: Vec<Fr> = (0..=public_inputs.len())
      .map(|i| Fr::from(u64::try_from(i).unwrap_or(0) * 19 + 23))
      .collect();
    let ic: Vec<G1Affine> = u_coeffs.iter().map(|u| (g1 * (*u * gamma_inv)).into_affine()).collect();

    let mut ic_eval = u_coeffs[0];
    for (&x, u) in public_inputs.iter().zip(&u_coeffs[1..]) {
      ic_eval += *u * Fr::from(x);
    }

    let a_scalar = alpha + Fr::from(29u64) * delta;
    let b_scalar = beta + Fr::from(31u64) * delta;
    let c_scalar = (a_scalar * b_scalar - alpha * beta - ic_eval) * delta_inv;

    let vk = Groth16VerifyingKey {
      alpha1: (g1 * alpha).into_affine(),
      beta2: (g2 * beta).into_affine(),
      gamma2: (g2 * gamma).into_affine(),
      delta2: (g2 * delta).into_affine(),
      ic,
    };
    let proof = Groth16Proof {
      a: (g1 * a_scalar).into_affine(),
      b: (g2 * b_scalar).into_affine(),
      c: (g1 * c_scalar).into_affine(),
    };
    let inputs = public_inputs.iter().map(|&x| BigInt::from(x)).collect();
    (vk, proof, inputs)
  }

  #[test]
  fn verifies_valid_groth16_bn254_proof() {
    let (vk, proof, inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };
    let Ok(proof_bytes) = proof.to_bytes() else {
      panic!("proof serialization failed");
    };

    assert_eq!(verify_groth16_bn254(&vk_bytes, &proof_bytes, &inputs), Ok(true));
    assert_eq!(vk_hash(&vk_bytes), PactHash::of(&vk_bytes).to_text());

    let large_inputs: Vec<u64> = (1..=30).collect();
    let (large_vk, large_proof, large_big) = generate_trapdoor_proof(&large_inputs);
    let Ok(large_vk_bytes) = large_vk.to_bytes() else {
      panic!("large vk serialization failed");
    };
    let Ok(large_proof_bytes) = large_proof.to_bytes() else {
      panic!("large proof serialization failed");
    };
    assert_eq!(
      verify_groth16_bn254(&large_vk_bytes, &large_proof_bytes, &large_big),
      Ok(true)
    );
  }

  #[test]
  fn rejects_tampered_public_input() {
    let (vk, proof, mut inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };
    let Ok(proof_bytes) = proof.to_bytes() else {
      panic!("proof serialization failed");
    };

    inputs[1] = BigInt::from(1338u64);
    assert_eq!(verify_groth16_bn254(&vk_bytes, &proof_bytes, &inputs), Ok(false));
  }

  #[test]
  fn rejects_public_input_modulus_aliasing_and_negative() {
    let (vk, proof, inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };
    let Ok(proof_bytes) = proof.to_bytes() else {
      panic!("proof serialization failed");
    };

    // input + BN254_FR would alias modulo r if unvalidated!
    let modulus = BigInt::from(BN254_FR_MODULUS.clone());
    let aliased = vec![&inputs[0] + &modulus, inputs[1].clone()];
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &proof_bytes, &aliased),
      Err(ZkVerifyError::NonCanonicalPublicInput { index: 0 })
    );

    // Exact modulus itself must also be rejected.
    let exact_modulus = vec![inputs[0].clone(), modulus];
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &proof_bytes, &exact_modulus),
      Err(ZkVerifyError::NonCanonicalPublicInput { index: 1 })
    );

    // Negative input must be rejected.
    let negative = vec![BigInt::from(-1i64), inputs[1].clone()];
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &proof_bytes, &negative),
      Err(ZkVerifyError::NonCanonicalPublicInput { index: 0 })
    );
  }

  #[test]
  fn rejects_ic_length_mismatch_and_point_at_infinity() {
    let (vk, proof, inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };
    let Ok(proof_bytes) = proof.to_bytes() else {
      panic!("proof serialization failed");
    };

    // Too few / too many public inputs.
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &proof_bytes, &inputs[..1]),
      Err(ZkVerifyError::PublicInputCountMismatch { expected: 2, actual: 1 })
    );
    let mut too_many = inputs.clone();
    too_many.push(BigInt::from(0u64));
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &proof_bytes, &too_many),
      Err(ZkVerifyError::PublicInputCountMismatch { expected: 2, actual: 3 })
    );

    // Proof points at infinity rejected on deserialization.
    let infinity_g1_proof = Groth16Proof {
      a: G1Affine::zero(),
      ..proof
    };
    let Ok(infinity_g1_bytes) = infinity_g1_proof.to_bytes() else {
      panic!("zero-a proof serialization failed");
    };
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &infinity_g1_bytes, &inputs),
      Err(ZkVerifyError::PointAtInfinity)
    );

    let infinity_g2_proof = Groth16Proof {
      b: G2Affine::zero(),
      ..proof
    };
    let Ok(infinity_g2_bytes) = infinity_g2_proof.to_bytes() else {
      panic!("zero-b proof serialization failed");
    };
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &infinity_g2_bytes, &inputs),
      Err(ZkVerifyError::PointAtInfinity)
    );

    // VK points at infinity rejected on deserialization.
    let bad_vk = Groth16VerifyingKey {
      alpha1: G1Affine::zero(),
      ..vk.clone()
    };
    let Ok(bad_vk_bytes) = bad_vk.to_bytes() else {
      panic!("bad vk serialization failed");
    };
    assert_eq!(
      verify_groth16_bn254(&bad_vk_bytes, &proof_bytes, &inputs),
      Err(ZkVerifyError::PointAtInfinity)
    );

    // Trailing bytes rejected.
    let mut trailing = proof_bytes.clone();
    trailing.push(0);
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &trailing, &inputs),
      Err(ZkVerifyError::InvalidEncoding)
    );
  }

  #[test]
  fn rejects_g2_non_subgroup_and_off_curve_points_in_parsed_and_serialized() {
    use ark_bn254::{Fq, Fq2};

    let (vk, proof, inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };

    // Find a deterministic G2 point on the BN254 twist curve E'(Fq2) that is NOT
    // in the prime-order subgroup (BN254 G2 has large cofactor h2 > 1).
    let mut bad_g2: Option<G2Affine> = None;
    for k in 1u64..1000 {
      let x = Fq2::new(Fq::from(k), Fq::from(1u64));
      if let Some(pt) = G2Affine::get_point_from_x_unchecked(x, false)
        && pt.is_on_curve()
        && !pt.is_in_correct_subgroup_assuming_on_curve()
      {
        bad_g2 = Some(pt);
        break;
      }
    }
    let Some(non_subgroup_g2) = bad_g2 else {
      panic!("failed to construct non-subgroup G2 twist point");
    };

    // 1. Direct parsed verification MUST reject non-subgroup G2 proof point.
    let bad_proof = Groth16Proof {
      b: non_subgroup_g2,
      ..proof
    };
    assert_eq!(
      verify_groth16_bn254_parsed(&vk, &bad_proof, &inputs),
      Err(ZkVerifyError::InvalidEncoding)
    );

    // 2. Compressed serialized verification MUST also reject non-subgroup G2 point.
    let Ok(bad_proof_bytes) = bad_proof.to_bytes() else {
      panic!("non-subgroup proof compression failed");
    };
    assert_eq!(
      verify_groth16_bn254(&vk_bytes, &bad_proof_bytes, &inputs),
      Err(ZkVerifyError::InvalidEncoding)
    );

    // 3. Direct parsed verification MUST reject non-subgroup G2 in VK (`delta2`).
    let bad_vk = Groth16VerifyingKey {
      delta2: non_subgroup_g2,
      ..vk.clone()
    };
    assert_eq!(
      verify_groth16_bn254_parsed(&bad_vk, &proof, &inputs),
      Err(ZkVerifyError::InvalidEncoding)
    );

    // 4. Direct parsed verification MUST reject off-curve G1 point (`(1, 1)` is not on y^2 = x^3 + 3).
    let off_curve_g1 = G1Affine::new_unchecked(Fq::from(1u64), Fq::from(1u64));
    assert!(!off_curve_g1.is_on_curve());
    let off_curve_proof = Groth16Proof {
      a: off_curve_g1,
      ..proof
    };
    assert_eq!(
      verify_groth16_bn254_parsed(&vk, &off_curve_proof, &inputs),
      Err(ZkVerifyError::InvalidEncoding)
    );
  }

  #[test]
  fn accepts_only_the_bytes_a_point_compresses_to() {
    use ark_bn254::Fq;

    let (vk, proof, inputs) = generate_trapdoor_proof(&[42, 1337]);
    let Ok(vk_bytes) = vk.to_bytes() else {
      panic!("vk serialization failed");
    };
    let Ok(proof_bytes) = proof.to_bytes() else {
      panic!("proof serialization failed");
    };
    let with_proof = |f: &dyn Fn(&mut [u8])| {
      let mut bytes = proof_bytes.clone();
      f(&mut bytes);
      verify_groth16_bn254(&vk_bytes, &bytes, &inputs)
    };
    let invalid = Err(ZkVerifyError::InvalidEncoding);

    // A canonical infinity is all zero but its flag; any x beside the flag is another encoding.
    assert_eq!(
      with_proof(&|b| {
        b[..32].fill(0);
        b[31] = 0x40;
      }),
      Err(ZkVerifyError::PointAtInfinity)
    );
    assert_eq!(
      with_proof(&|b| {
        b[..32].fill(0);
        b[0] = 1;
        b[31] = 0x40;
      }),
      invalid
    );
    // Both flag bits set.
    assert_eq!(with_proof(&|b| b[31] |= 0xc0), invalid);
    // An x of 2^254 - 1, past the base field's modulus.
    assert_eq!(
      with_proof(&|b| {
        b[..32].fill(0xff);
        b[31] = 0x3f;
      }),
      invalid
    );
    // An x with no point on the curve.
    let Some(x) = (1u64..100).find(|&k| G1Affine::get_point_from_x_unchecked(Fq::from(k), false).is_none()) else {
      panic!("an x off the curve");
    };
    assert_eq!(
      with_proof(&|b| {
        b[..32].fill(0);
        b[..8].copy_from_slice(&x.to_le_bytes());
      }),
      invalid
    );
    // The other y for A is another point, not another encoding.
    assert_eq!(with_proof(&|b| b[31] ^= 0x80), Ok(false));

    // A key point at infinity is canonical only with a zero x.
    let ic0 = VK_HEADER_SIZE;
    let mut zero_ic = vk_bytes.clone();
    zero_ic[ic0..ic0 + 32].fill(0);
    zero_ic[ic0 + 31] = 0x40;
    assert!(Groth16VerifyingKey::from_bytes(&zero_ic).is_ok_and(|k| k.ic[0].is_zero()));
    let mut junk_ic = zero_ic.clone();
    junk_ic[ic0] = 7;
    assert_eq!(
      Groth16VerifyingKey::from_bytes(&junk_ic),
      Err(ZkVerifyError::InvalidEncoding)
    );
    assert_ne!(vk_hash(&zero_ic), vk_hash(&junk_ic));
    assert_eq!(
      Groth16VerifyingKey::from_bytes(&vk_bytes[..vk_bytes.len() - 1]),
      Err(ZkVerifyError::InvalidEncoding)
    );
  }

  #[test]
  fn from_bytes_for_inputs_checks_ic_len_before_decompressing_points() {
    // Construct a buffer with exact length for ic_len = 5 (4 public inputs),
    // filled with invalid point bytes (0xFF). Checking against 2 inputs must
    // short-circuit with PublicInputCountMismatch BEFORE point decompression.
    let ic_len: u32 = 5;
    let total_len = VK_HEADER_SIZE + (ic_len as usize) * G1_COMPRESSED_SIZE;
    let mut bogus_vk = vec![0xFFu8; total_len];
    bogus_vk[VK_HEADER_SIZE - 4..VK_HEADER_SIZE].copy_from_slice(&ic_len.to_le_bytes());

    assert_eq!(
      Groth16VerifyingKey::from_bytes_for_inputs(&bogus_vk, 2),
      Err(ZkVerifyError::PublicInputCountMismatch { expected: 4, actual: 2 })
    );
    // When expected_inputs matches ic_len - 1, decompression runs and rejects the bogus points.
    assert_eq!(
      Groth16VerifyingKey::from_bytes_for_inputs(&bogus_vk, 4),
      Err(ZkVerifyError::InvalidEncoding)
    );
  }
}

//! Real BN254 Groth16 setup, proving, and verification bridge from
//! [`kda_pact_zk_ir::R1csSystem`] to `ark-groth16` and
//! [`kda_pact_crypto::zk_verify`].

use std::fmt;

use ark_bn254::{Bn254, Fq, Fr, G1Affine, G2Affine};
use ark_ec::AffineRepr;
use ark_ff::PrimeField;
use ark_groth16::{Groth16, Proof as ArkProof, ProvingKey as ArkProvingKey, VerifyingKey as ArkVerifyingKey};
use ark_relations::r1cs::{ConstraintSynthesizer, ConstraintSystemRef, LinearCombination, SynthesisError, Variable};
use ark_serialize::{CanonicalDeserialize, CanonicalSerialize};
use ark_snark::SNARK;
use ark_std::rand::{CryptoRng, RngCore};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kda_pact_crypto::zk_verify::{
  Groth16Proof, Groth16VerifyingKey, ZkVerifyError, verify_groth16_bn254, vk_hash as compute_vk_hash,
};
use kda_pact_num::Integer;
use kda_pact_zk_ir::{FieldKind, R1csSystem, WireId, ZkIrError, check_r1cs_satisfied};
use serde::{Deserialize, Serialize};

/// Errors produced by BN254 Groth16 setup, proving, serialization, or
/// verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZkKadenaError {
  /// The supplied R1CS targets a prime field other than BN254 `Fr`.
  UnsupportedField(FieldKind),
  /// Underlying `kda-pact-zk-ir` witness or constraint validation failed.
  ZkIr(ZkIrError),
  /// Underlying `kda-pact-crypto::zk_verify` validation or decoding failed.
  Verify(ZkVerifyError),
  /// R1CS wire index is out of bounds or duplicated in `public_wires`.
  InvalidR1cs(String),
  /// A decimal coefficient in an R1CS linear combination failed to parse.
  InvalidCoefficient(String),
  /// `ark-groth16` circuit setup failed.
  SetupFailed(String),
  /// `ark-groth16` proof generation failed.
  ProveFailed(String),
  /// Compressed key or proof serialization/deserialization failed.
  Serialization(String),
  /// Verifier codegen parameters (verifying key, IC length, or identifiers) are invalid.
  InvalidVerifierConfig(String),
}

impl fmt::Display for ZkKadenaError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::UnsupportedField(field) => {
        write!(f, "Kadena BN254 Groth16 backend requires `bn254-fr`, got `{field}`")
      },
      Self::ZkIr(err) => write!(f, "ZK IR error: {err}"),
      Self::Verify(err) => write!(f, "Groth16 verification error: {err}"),
      Self::InvalidR1cs(msg) => write!(f, "invalid R1CS system: {msg}"),
      Self::InvalidCoefficient(coeff) => write!(f, "invalid R1CS field coefficient `{coeff}`"),
      Self::SetupFailed(msg) => write!(f, "Groth16 setup failed: {msg}"),
      Self::ProveFailed(msg) => write!(f, "Groth16 proving failed: {msg}"),
      Self::Serialization(msg) => write!(f, "Groth16 serialization error: {msg}"),
      Self::InvalidVerifierConfig(msg) => write!(f, "invalid Pact verifier configuration: {msg}"),
    }
  }
}

impl std::error::Error for ZkKadenaError {}

impl From<ZkIrError> for ZkKadenaError {
  fn from(err: ZkIrError) -> Self {
    Self::ZkIr(err)
  }
}

impl From<ZkVerifyError> for ZkKadenaError {
  fn from(err: ZkVerifyError) -> Self {
    Self::Verify(err)
  }
}

/// Compressed `ark-groth16` BN254 proving key bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProvingKeyBytes(Vec<u8>);

impl ProvingKeyBytes {
  /// Wraps raw compressed proving key bytes.
  #[must_use]
  pub const fn from_bytes(bytes: Vec<u8>) -> Self {
    Self(bytes)
  }

  /// Returns a slice of the compressed proving key bytes.
  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  /// Consumes this wrapper and returns the underlying bytes.
  #[must_use]
  pub fn into_bytes(self) -> Vec<u8> {
    self.0
  }
}

/// Canonical compressed verifying key bytes compatible with
/// [`kda_pact_crypto::zk_verify::Groth16VerifyingKey`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VerifyingKeyBytes(Vec<u8>);

impl VerifyingKeyBytes {
  /// Wraps raw canonical verifying key bytes.
  #[must_use]
  pub const fn from_bytes(bytes: Vec<u8>) -> Self {
    Self(bytes)
  }

  /// Returns a slice of the canonical verifying key bytes.
  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  /// Consumes this wrapper and returns the underlying bytes.
  #[must_use]
  pub fn into_bytes(self) -> Vec<u8> {
    self.0
  }

  /// Returns the canonical Pact hash (unpadded base64url Blake2b-256) of this
  /// verifying key.
  #[must_use]
  pub fn vk_hash(&self) -> String {
    compute_vk_hash(&self.0)
  }
}

/// Canonical 128-byte compressed Groth16 BN254 proof bytes compatible with
/// [`kda_pact_crypto::zk_verify::Groth16Proof`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Groth16ProofBytes(Vec<u8>);

impl Groth16ProofBytes {
  /// Wraps raw 128-byte compressed proof bytes.
  #[must_use]
  pub const fn from_bytes(bytes: Vec<u8>) -> Self {
    Self(bytes)
  }

  /// Returns a slice of the compressed proof bytes.
  #[must_use]
  pub fn as_bytes(&self) -> &[u8] {
    &self.0
  }

  /// Consumes this wrapper and returns the underlying bytes.
  #[must_use]
  pub fn into_bytes(self) -> Vec<u8> {
    self.0
  }

  /// Encodes the compressed proof bytes as unpadded base64url.
  #[must_use]
  pub fn to_base64url(&self) -> String {
    URL_SAFE_NO_PAD.encode(&self.0)
  }
}

/// Unpacked canonical decimal affine coordinates for a BN254 `G1` point
/// (`0 <= x, y < BN254_FQ`, with `(0, 0)` representing infinity).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct G1Coords {
  pub x: String,
  pub y: String,
}

impl G1Coords {
  /// Extracts canonical decimal affine coordinates from an `ark_bn254::G1Affine`.
  #[must_use]
  pub fn from_affine(point: G1Affine) -> Self {
    match point.xy() {
      Some((x, y)) => Self {
        x: fq_to_dec(x),
        y: fq_to_dec(y),
      },
      None => Self {
        x: "0".to_owned(),
        y: "0".to_owned(),
      },
    }
  }

  /// Formats this point as a Pact object literal `{ 'x: ..., 'y: ... }`.
  #[must_use]
  pub fn to_pact_literal(&self) -> String {
    format!("{{ 'x: {}, 'y: {} }}", self.x, self.y)
  }
}

/// Unpacked canonical decimal affine coordinates for a BN254 `G2` point in
/// Pact's `[c0, c1]` polynomial basis (`c0 + c1 * u`, matching `ark_bn254::Fq2`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct G2Coords {
  pub x: [String; 2],
  pub y: [String; 2],
}

impl G2Coords {
  /// Extracts canonical `[c0, c1]` decimal affine coordinates from an
  /// `ark_bn254::G2Affine`.
  #[must_use]
  pub fn from_affine(point: G2Affine) -> Self {
    match point.xy() {
      Some((x, y)) => Self {
        x: [fq_to_dec(x.c0), fq_to_dec(x.c1)],
        y: [fq_to_dec(y.c0), fq_to_dec(y.c1)],
      },
      None => Self {
        x: ["0".to_owned(), "0".to_owned()],
        y: ["0".to_owned(), "0".to_owned()],
      },
    }
  }

  /// Formats this point as a Pact object literal
  /// `{ 'x: [c0 c1], 'y: [c0 c1] }`.
  #[must_use]
  pub fn to_pact_literal(&self) -> String {
    format!(
      "{{ 'x: [{} {}], 'y: [{} {}] }}",
      self.x[0], self.x[1], self.y[0], self.y[1]
    )
  }
}

/// Unpacked affine coordinates of a BN254 Groth16 verifying key for pure-Pact
/// verifier code generation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyingKeyCoords {
  pub alpha1: G1Coords,
  pub beta2: G2Coords,
  pub gamma2: G2Coords,
  pub delta2: G2Coords,
  pub ic: Vec<G1Coords>,
}

impl VerifyingKeyCoords {
  /// Unpacks a [`Groth16VerifyingKey`] into decimal affine coordinates.
  #[must_use]
  pub fn from_vk(vk: &Groth16VerifyingKey) -> Self {
    Self {
      alpha1: G1Coords::from_affine(vk.alpha1),
      beta2: G2Coords::from_affine(vk.beta2),
      gamma2: G2Coords::from_affine(vk.gamma2),
      delta2: G2Coords::from_affine(vk.delta2),
      ic: vk.ic.iter().copied().map(G1Coords::from_affine).collect(),
    }
  }

  /// Decodes canonical [`VerifyingKeyBytes`] and unpacks affine coordinates.
  ///
  /// # Errors
  ///
  /// Returns [`ZkKadenaError::Verify`] if `bytes` is malformed or invalid.
  pub fn from_vk_bytes(bytes: &VerifyingKeyBytes) -> Result<Self, ZkKadenaError> {
    let vk = Groth16VerifyingKey::from_bytes(bytes.as_bytes())?;
    Ok(Self::from_vk(&vk))
  }
}

/// Unpacked affine coordinates of a BN254 Groth16 proof `(A, B, C)` formatted for
/// Pact verifier calls (`{ 'a: ..., 'b: ..., 'c: ... }`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofCoords {
  pub a: G1Coords,
  pub b: G2Coords,
  pub c: G1Coords,
}

impl ProofCoords {
  /// Unpacks a [`Groth16Proof`] into decimal affine coordinates.
  #[must_use]
  pub fn from_proof(proof: &Groth16Proof) -> Self {
    Self {
      a: G1Coords::from_affine(proof.a),
      b: G2Coords::from_affine(proof.b),
      c: G1Coords::from_affine(proof.c),
    }
  }

  /// Formats the proof as a Pact object literal matching the emitted verifier's
  /// `groth16-proof` schema.
  #[must_use]
  pub fn to_pact_literal(&self) -> String {
    format!(
      "{{ 'a: {}, 'b: {}, 'c: {} }}",
      self.a.to_pact_literal(),
      self.b.to_pact_literal(),
      self.c.to_pact_literal()
    )
  }
}

/// Complete BN254 Groth16 setup output: proving key, canonical verifying key,
/// verifying key hash, and unpacked affine coordinates for Pact codegen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Groth16Keys {
  pub pk: ProvingKeyBytes,
  pub vk: VerifyingKeyBytes,
  pub vk_hash: String,
  pub vk_coords: VerifyingKeyCoords,
  pub public_input_count: usize,
}

/// Complete BN254 Groth16 proof bundle containing both compressed bytes
/// compatible with `kda_pact_crypto::zk_verify` and Pact-formatted affine
/// coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Groth16ProofBundle {
  pub proof: Groth16ProofBytes,
  pub proof_base64url: String,
  pub proof_coords: ProofCoords,
  pub public_inputs: Vec<String>,
}

/// `ark_relations::r1cs::ConstraintSynthesizer` adapter over a
/// [`kda_pact_zk_ir::R1csSystem`] and optional full witness assignment.
#[derive(Clone, Debug)]
pub struct R1csCircuitAdapter<'a> {
  r1cs: &'a R1csSystem,
  witness: Option<&'a [Fr]>,
}

impl<'a> R1csCircuitAdapter<'a> {
  /// Creates a synthesizer adapter for key generation (`witness = None`) or
  /// proving (`witness = Some(&fr_witness)`).
  #[must_use]
  pub const fn new(r1cs: &'a R1csSystem, witness: Option<&'a [Fr]>) -> Self {
    Self { r1cs, witness }
  }
}

impl ConstraintSynthesizer<Fr> for R1csCircuitAdapter<'_> {
  fn generate_constraints(self, cs: ConstraintSystemRef<Fr>) -> Result<(), SynthesisError> {
    if self.r1cs.num_variables == 0 {
      return Err(SynthesisError::Unsatisfiable);
    }

    let mut wire_vars: Vec<Option<Variable>> = vec![None; self.r1cs.num_variables];
    wire_vars[WireId::ONE.index()] = Some(Variable::One);

    // Allocate public instance variables in exact `r1cs.public_wires` order so
    // `vk.gamma_abc_g1[1 + i]` aligns 1-to-1 with `public_inputs[i]`.
    for &pub_wire in &self.r1cs.public_wires {
      let idx = pub_wire.index();
      if idx == 0 || idx >= wire_vars.len() || wire_vars[idx].is_some() {
        return Err(SynthesisError::Unsatisfiable);
      }
      let var = cs.new_input_variable(|| {
        self
          .witness
          .and_then(|w| w.get(idx).copied())
          .ok_or(SynthesisError::AssignmentMissing)
      })?;
      wire_vars[idx] = Some(var);
    }

    // Allocate all remaining private/auxiliary witness wires in wire-id order.
    for (idx, slot) in wire_vars.iter_mut().enumerate().skip(1) {
      if slot.is_none() {
        let var = cs.new_witness_variable(|| {
          self
            .witness
            .and_then(|w| w.get(idx).copied())
            .ok_or(SynthesisError::AssignmentMissing)
        })?;
        *slot = Some(var);
      }
    }

    if self.r1cs.constraints.is_empty() {
      // Ensure a non-empty QAP domain even for trivial zero-constraint circuits.
      cs.enforce_constraint(
        LinearCombination::zero(),
        LinearCombination::zero(),
        LinearCombination::zero(),
      )?;
      return Ok(());
    }

    for constraint in &self.r1cs.constraints {
      let lc_a = build_ark_lc(&constraint.a, &wire_vars)?;
      let lc_b = build_ark_lc(&constraint.b, &wire_vars)?;
      let lc_c = build_ark_lc(&constraint.c, &wire_vars)?;
      cs.enforce_constraint(lc_a, lc_b, lc_c)?;
    }

    Ok(())
  }
}

fn build_ark_lc(
  lc: &kda_pact_zk_ir::LinearCombination,
  wire_vars: &[Option<Variable>],
) -> Result<LinearCombination<Fr>, SynthesisError> {
  let mut out = LinearCombination::zero();
  for (&wire, coeff_dec) in &lc.0 {
    let var = wire_vars
      .get(wire.index())
      .and_then(|v| *v)
      .ok_or(SynthesisError::Unsatisfiable)?;
    let coeff = parse_fr_dec(coeff_dec).ok_or(SynthesisError::Unsatisfiable)?;
    out += (coeff, var);
  }
  Ok(out)
}

fn validate_r1cs_structure(r1cs: &R1csSystem) -> Result<(), ZkKadenaError> {
  if r1cs.field != FieldKind::Bn254Fr {
    return Err(ZkKadenaError::UnsupportedField(r1cs.field));
  }
  if r1cs.num_variables == 0 {
    return Err(ZkKadenaError::InvalidR1cs(
      "num_variables must be at least 1 (wire w0 = 1)".to_owned(),
    ));
  }
  if r1cs.num_public != r1cs.public_wires.len() {
    return Err(ZkKadenaError::InvalidR1cs(format!(
      "num_public ({}) does not match public_wires.len() ({})",
      r1cs.num_public,
      r1cs.public_wires.len()
    )));
  }
  let mut seen = vec![false; r1cs.num_variables];
  seen[0] = true;
  for &w in &r1cs.public_wires {
    let idx = w.index();
    if idx == 0 || idx >= r1cs.num_variables {
      return Err(ZkKadenaError::InvalidR1cs(format!(
        "public wire {w} out of bounds for {} variables",
        r1cs.num_variables
      )));
    }
    if seen[idx] {
      return Err(ZkKadenaError::InvalidR1cs(format!("duplicate public wire {w}")));
    }
    seen[idx] = true;
  }
  for constraint in &r1cs.constraints {
    for lc in [&constraint.a, &constraint.b, &constraint.c] {
      for (&w, coeff_dec) in &lc.0 {
        if w.index() >= r1cs.num_variables {
          return Err(ZkKadenaError::InvalidR1cs(format!(
            "constraint wire {w} out of bounds for {} variables",
            r1cs.num_variables
          )));
        }
        if parse_fr_dec(coeff_dec).is_none() {
          return Err(ZkKadenaError::InvalidCoefficient(coeff_dec.clone()));
        }
      }
    }
  }
  Ok(())
}

fn integer_to_fr(value: &Integer) -> Fr {
  let modulus = FieldKind::Bn254Fr.modulus();
  let reduced = value.mod_floor(&modulus).unwrap_or_else(|| value.clone());
  let big = reduced.to_big();
  Fr::from_le_bytes_mod_order(&big.magnitude().to_bytes_le())
}

fn parse_fr_dec(dec: &str) -> Option<Fr> {
  let int = Integer::parse(dec)?;
  Some(integer_to_fr(&int))
}

fn fq_to_dec(elem: Fq) -> String {
  let big: num_bigint::BigUint = elem.into_bigint().into();
  big.to_string()
}

fn fr_to_dec(elem: Fr) -> String {
  let big: num_bigint::BigUint = elem.into_bigint().into();
  big.to_string()
}

fn ark_vk_to_crypto(vk: &ArkVerifyingKey<Bn254>) -> Groth16VerifyingKey {
  Groth16VerifyingKey {
    alpha1: vk.alpha_g1,
    beta2: vk.beta_g2,
    gamma2: vk.gamma_g2,
    delta2: vk.delta_g2,
    ic: vk.gamma_abc_g1.clone(),
  }
}

fn ark_proof_to_crypto(proof: &ArkProof<Bn254>) -> Groth16Proof {
  Groth16Proof {
    a: proof.a,
    b: proof.b,
    c: proof.c,
  }
}

/// Runs BN254 Groth16 circuit-specific key generation over `r1cs`.
///
/// # Errors
///
/// Returns [`ZkKadenaError`] if `r1cs` is not over BN254 `Fr`, has invalid wire
/// indices/coefficients, or `ark-groth16` setup/serialization fails.
pub fn setup(r1cs: &R1csSystem, rng: &mut (impl RngCore + CryptoRng)) -> Result<Groth16Keys, ZkKadenaError> {
  validate_r1cs_structure(r1cs)?;
  let adapter = R1csCircuitAdapter::new(r1cs, None);
  let (proving_key, verifying_key) = Groth16::<Bn254>::circuit_specific_setup(adapter, rng)
    .map_err(|err| ZkKadenaError::SetupFailed(err.to_string()))?;

  let mut pk_bytes = Vec::new();
  proving_key
    .serialize_compressed(&mut pk_bytes)
    .map_err(|err| ZkKadenaError::Serialization(err.to_string()))?;

  let crypto_vk = ark_vk_to_crypto(&verifying_key);
  let vk_bytes = VerifyingKeyBytes::from_bytes(crypto_vk.to_bytes()?);
  let vk_hash = vk_bytes.vk_hash();
  let vk_coords = VerifyingKeyCoords::from_vk(&crypto_vk);

  Ok(Groth16Keys {
    pk: ProvingKeyBytes::from_bytes(pk_bytes),
    vk: vk_bytes,
    vk_hash,
    vk_coords,
    public_input_count: r1cs.public_wires.len(),
  })
}

/// Generates a real BN254 Groth16 proof for `r1cs` and `witness` using `pk`.
///
/// Validates R1CS satisfaction before invoking `ark-groth16` and returns both
/// canonical 128-byte compressed bytes (for [`verify_native`] / Chainweb Tier 2)
/// and unpacked affine coordinates (for pure-Pact verifier contracts).
///
/// # Errors
///
/// Returns [`ZkKadenaError`] if `r1cs` is invalid, `witness` does not satisfy
/// `r1cs`, proving key deserialization fails, or proof generation fails.
pub fn prove(
  r1cs: &R1csSystem,
  witness: &[Integer],
  pk: &ProvingKeyBytes,
  rng: &mut (impl RngCore + CryptoRng),
) -> Result<Groth16ProofBundle, ZkKadenaError> {
  validate_r1cs_structure(r1cs)?;
  check_r1cs_satisfied(r1cs, witness)?;

  let fr_witness: Vec<Fr> = witness.iter().map(integer_to_fr).collect();
  let public_inputs: Vec<String> = r1cs
    .public_wires
    .iter()
    .map(|&w| fr_to_dec(fr_witness[w.index()]))
    .collect();

  let mut pk_reader = pk.as_bytes();
  let ark_pk = ArkProvingKey::<Bn254>::deserialize_compressed(&mut pk_reader)
    .map_err(|err| ZkKadenaError::Serialization(err.to_string()))?;
  if !pk_reader.is_empty() {
    return Err(ZkKadenaError::Serialization(
      "trailing bytes in compressed Groth16 proving key".to_owned(),
    ));
  }

  let adapter = R1csCircuitAdapter::new(r1cs, Some(&fr_witness));
  let ark_proof =
    Groth16::<Bn254>::prove(&ark_pk, adapter, rng).map_err(|err| ZkKadenaError::ProveFailed(err.to_string()))?;

  let crypto_proof = ark_proof_to_crypto(&ark_proof);
  let proof_bytes = Groth16ProofBytes::from_bytes(crypto_proof.to_bytes()?);
  let proof_base64url = proof_bytes.to_base64url();
  let proof_coords = ProofCoords::from_proof(&crypto_proof);

  Ok(Groth16ProofBundle {
    proof: proof_bytes,
    proof_base64url,
    proof_coords,
    public_inputs,
  })
}

/// Verifies a compressed BN254 Groth16 proof directly through
/// [`kda_pact_crypto::zk_verify::verify_groth16_bn254`], guaranteeing bit-for-bit
/// parity between local native verification and Chainweb Tier 2 verification.
///
/// # Errors
///
/// Returns [`ZkKadenaError::Verify`] if keys/proof bytes are malformed, a
/// required point is at infinity, the public input count mismatches, or any
/// public input is outside canonical `[0, BN254_FR)`.
pub fn verify_native(
  vk: &VerifyingKeyBytes,
  proof: &Groth16ProofBytes,
  public_inputs: &[Integer],
) -> Result<bool, ZkKadenaError> {
  let big_inputs: Vec<_> = public_inputs.iter().map(Integer::to_big).collect();
  let valid = verify_groth16_bn254(vk.as_bytes(), proof.as_bytes(), &big_inputs)?;
  Ok(valid)
}

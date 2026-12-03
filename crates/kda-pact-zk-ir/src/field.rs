//! Exact prime-field arithmetic on [`kda_pact_num::Integer`] and circomlib
//! BN254 Poseidon parameters matching `kda-pact-crypto`.

use std::sync::LazyLock;

use kda_pact_num::Integer;

use crate::ir::{FieldKind, ZkIrError};

/// Decimal modulus of the BN254 (`alt_bn128`) scalar field `Fr`.
pub const BN254_FR_MODULUS_DEC: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";

/// Decimal modulus of the BLS12-381 scalar field `Fr`.
pub const BLS12_381_FR_MODULUS_DEC: &str =
  "52435875175126190479447740508185965837690552500527637822603658699938581184513";

/// Maximum number of inputs accepted by BN254 Poseidon (`hash-poseidon`).
pub(crate) const POSEIDON_MAX_INPUTS: usize = 8;

/// Number of full rounds in BN254 Poseidon (4 before and 4 after partial rounds).
pub(crate) const POSEIDON_FULL_ROUNDS: usize = 8;

/// Number of partial rounds per input arity (`1..=8`), matching circomlib and
/// `kda-pact-crypto`.
pub(crate) const POSEIDON_PARTIAL_ROUNDS: [usize; POSEIDON_MAX_INPUTS] = [56, 57, 56, 60, 60, 63, 64, 63];

static BN254_MODULUS: LazyLock<Integer> =
  LazyLock::new(|| Integer::parse(BN254_FR_MODULUS_DEC).unwrap_or(Integer::ONE));

static BLS12_381_MODULUS: LazyLock<Integer> =
  LazyLock::new(|| Integer::parse(BLS12_381_FR_MODULUS_DEC).unwrap_or(Integer::ONE));

/// Returns the cached prime modulus for `field`.
#[must_use]
pub(crate) fn modulus_ref(field: FieldKind) -> &'static Integer {
  match field {
    FieldKind::Bn254Fr => &BN254_MODULUS,
    FieldKind::Bls12_381Fr => &BLS12_381_MODULUS,
  }
}

/// Reduces `value` into `[0, modulus - 1]`.
#[must_use]
pub(crate) fn reduce(value: &Integer, modulus: &Integer) -> Integer {
  value.mod_floor(modulus).unwrap_or(Integer::ZERO)
}

/// Parses a decimal field element string and reduces it modulo `modulus`.
pub(crate) fn parse_field_dec(text: &str, modulus: &Integer) -> Result<Integer, ZkIrError> {
  let parsed = Integer::parse(text).ok_or_else(|| ZkIrError::InvalidFieldElement { value: text.to_owned() })?;
  Ok(reduce(&parsed, modulus))
}

/// Field addition `(a + b) mod p`.
#[must_use]
pub(crate) fn add_mod(a: &Integer, b: &Integer, modulus: &Integer) -> Integer {
  let sum = a + b;
  if &sum >= modulus { &sum - modulus } else { sum }
}

/// Field subtraction `(a - b) mod p` for reduced `a, b in [0, p)`.
#[must_use]
pub(crate) fn sub_mod(a: &Integer, b: &Integer, modulus: &Integer) -> Integer {
  if a >= b { a - b } else { &(a - b) + modulus }
}

/// Field negation `(-a) mod p` for reduced `a in [0, p)`.
#[must_use]
pub(crate) fn neg_mod(a: &Integer, modulus: &Integer) -> Integer {
  if a.is_zero() { Integer::ZERO } else { modulus - a }
}

/// Field multiplication `(a * b) mod p`.
#[must_use]
pub(crate) fn mul_mod(a: &Integer, b: &Integer, modulus: &Integer) -> Integer {
  reduce(&(a * b), modulus)
}

/// Field multiplicative inverse `a^{-1} mod p` via the extended Euclidean
/// algorithm. Returns `None` if `a == 0 mod p`.
#[must_use]
pub(crate) fn inv_mod(a: &Integer, modulus: &Integer) -> Option<Integer> {
  let a_red = reduce(a, modulus);
  if a_red.is_zero() {
    return None;
  }
  let mut t = Integer::ZERO;
  let mut new_t = Integer::ONE;
  let mut r = modulus.clone();
  let mut new_r = a_red;
  while !new_r.is_zero() {
    let (q, rem) = r.quot_rem(&new_r)?;
    let next_t = &t - &(&q * &new_t);
    t = new_t;
    new_t = next_t;
    r = new_r;
    new_r = rem;
  }
  if r != Integer::ONE {
    return None;
  }
  Some(if t.signum() < 0 { &t + modulus } else { t })
}

/// Computes `2^exp` as an [`Integer`] (exact, unreduced).
#[must_use]
pub(crate) fn pow2(exp: u16) -> Integer {
  Integer::ONE.shift(&Integer::from(i64::from(exp)))
}

/// Returns bit `index` (0 = LSB) of a non-negative [`Integer`].
#[must_use]
pub(crate) fn bit_is_set(val: &Integer, index: u16) -> bool {
  let shifted = val.shift(&Integer::from(-i64::from(index)));
  !shifted.bit_and(&Integer::ONE).is_zero()
}

/// Computes `x^5 mod p` (Poseidon alpha=5 S-box).
#[must_use]
pub(crate) fn sbox5(x: &Integer, modulus: &Integer) -> Integer {
  let x2 = mul_mod(x, x, modulus);
  let x4 = mul_mod(&x2, &x2, modulus);
  mul_mod(&x4, x, modulus)
}

/// Exact BN254 Poseidon MDS matrix and round constants for a given width
/// (`arity + 1`), parsed from circomlib's table matching `kda-pact-crypto`.
pub(crate) struct PoseidonParams {
  pub(crate) width: usize,
  pub(crate) partial_rounds: usize,
  pub(crate) matrix: Vec<Integer>,
  pub(crate) constants: Vec<Integer>,
}

impl PoseidonParams {
  /// Returns MDS matrix entry `(row, col)` reduced modulo BN254 `Fr`.
  #[must_use]
  pub(crate) fn mds(&self, row: usize, col: usize) -> &Integer {
    &self.matrix[row * self.width + col]
  }

  /// Returns round constant `(round, col)` reduced modulo BN254 `Fr`.
  #[must_use]
  pub(crate) fn constant(&self, round: usize, col: usize) -> &Integer {
    &self.constants[round * self.width + col]
  }
}

static POSEIDON_PARAMS: LazyLock<Vec<PoseidonParams>> =
  LazyLock::new(|| parse_poseidon_params(include_str!("data/poseidon.txt")));

fn parse_poseidon_params(text: &str) -> Vec<PoseidonParams> {
  let modulus = &*BN254_MODULUS;
  let mut params: Vec<PoseidonParams> = Vec::with_capacity(POSEIDON_MAX_INPUTS);
  for line in text.lines() {
    if let Some(width_str) = line.strip_prefix("width ") {
      let width: usize = width_str.trim().parse().unwrap_or_default();
      let arity_idx = width.saturating_sub(2);
      let partial_rounds = POSEIDON_PARTIAL_ROUNDS.get(arity_idx).copied().unwrap_or_default();
      params.push(PoseidonParams {
        width,
        partial_rounds,
        matrix: Vec::new(),
        constants: Vec::new(),
      });
      continue;
    }
    let Some(current) = params.last_mut() else {
      continue;
    };
    let row = line
      .split_whitespace()
      .map(|word| Integer::parse_radix(word, 16).map_or(Integer::ZERO, |n| reduce(&n, modulus)));
    if current.matrix.len() < current.width * current.width {
      current.matrix.extend(row);
    } else {
      current.constants.extend(row);
    }
  }
  params
}

/// Returns the BN254 Poseidon parameters for `arity` (`1..=8`).
pub(crate) fn bn254_poseidon_params(arity: usize) -> Result<&'static PoseidonParams, ZkIrError> {
  if arity == 0 || arity > POSEIDON_MAX_INPUTS {
    return Err(ZkIrError::InvalidPoseidonArity { arity });
  }
  POSEIDON_PARAMS
    .get(arity - 1)
    .ok_or(ZkIrError::InvalidPoseidonArity { arity })
}

/// Evaluates BN254 Poseidon using `kda-pact-crypto`'s reference implementation.
pub(crate) fn eval_poseidon_bn254(inputs: &[Integer]) -> Result<Integer, ZkIrError> {
  if inputs.is_empty() || inputs.len() > POSEIDON_MAX_INPUTS {
    return Err(ZkIrError::InvalidPoseidonArity { arity: inputs.len() });
  }
  let big_inputs: Vec<_> = inputs.iter().map(Integer::to_big).collect();
  let digest =
    kda_pact_crypto::poseidon(&big_inputs).map_err(|_| ZkIrError::InvalidPoseidonArity { arity: inputs.len() })?;
  Ok(Integer::from_big(digest))
}

use std::fmt;
use std::sync::LazyLock;

use ark_bn254::Fr;
use ark_ff::{Field, PrimeField, Zero};
use num_bigint::{BigInt, BigUint, Sign};

use crate::bn254::biguint;

/// `hash-poseidon` takes between one and eight inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoseidonArityError;

impl fmt::Display for PoseidonArityError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str("poseidon takes between 1 and 8 inputs")
  }
}

impl std::error::Error for PoseidonArityError {}

/// Poseidon over the BN254 scalar field with circomlib's parameters, as the
/// `hash-poseidon` native computes it. Inputs are reduced modulo the field
/// order, so negative and oversized integers are accepted.
///
/// # Errors
///
/// When there are no inputs or more than eight.
pub fn poseidon(inputs: &[BigInt]) -> Result<BigInt, PoseidonArityError> {
  if inputs.is_empty() || inputs.len() > MAX_INPUTS {
    return Err(PoseidonArityError);
  }
  let params = &PARAMS[inputs.len() - 1];
  let width = inputs.len() + 1;
  let partial_rounds = PARTIAL_ROUNDS[inputs.len() - 1];
  let half_full = FULL_ROUNDS / 2;

  let mut state = [Fr::zero(); MAX_INPUTS + 1];
  state[0] = sbox(params.constant(0, 0));
  for (k, input) in inputs.iter().enumerate() {
    state[k + 1] = sbox(to_fr(input) + params.constant(0, k + 1));
  }
  for round in 1..FULL_ROUNDS + partial_rounds {
    let full = round < half_full || round >= partial_rounds + half_full;
    let mut next = [Fr::zero(); MAX_INPUTS + 1];
    for (j, slot) in next[..width].iter_mut().enumerate() {
      let mixed = params.mix(&state[..width], j) + params.constant(round, j);
      *slot = if full || j == 0 { sbox(mixed) } else { mixed };
    }
    state = next;
  }
  let out = biguint(params.mix(&state[..width], 0).into_bigint());
  Ok(BigInt::from(out))
}

/// The constants `poseidon` runs on for one arity: its MDS matrix (row
/// major, `width` by `width`) and round constants (`width` per round), each
/// reduced into the field. A circuit that constrains `hash-poseidon` must
/// apply exactly these, round for round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoseidonParameters {
  pub width: usize,
  pub full_rounds: usize,
  pub partial_rounds: usize,
  pub matrix: Vec<BigUint>,
  pub constants: Vec<BigUint>,
}

/// The parameters `poseidon` uses for `arity` inputs.
///
/// # Errors
///
/// When `arity` is zero or more than eight.
pub fn poseidon_parameters(arity: usize) -> Result<PoseidonParameters, PoseidonArityError> {
  if arity == 0 || arity > MAX_INPUTS {
    return Err(PoseidonArityError);
  }
  let params = &PARAMS[arity - 1];
  let big = |f: &Fr| biguint(f.into_bigint());
  Ok(PoseidonParameters {
    width: params.width,
    full_rounds: FULL_ROUNDS,
    partial_rounds: PARTIAL_ROUNDS[arity - 1],
    matrix: params.matrix.iter().map(big).collect(),
    constants: params.constants.iter().map(big).collect(),
  })
}

/// The most inputs `poseidon` takes.
pub const POSEIDON_MAX_INPUTS: usize = MAX_INPUTS;

const MAX_INPUTS: usize = 8;
const FULL_ROUNDS: usize = 8;
const PARTIAL_ROUNDS: [usize; MAX_INPUTS] = [56, 57, 56, 60, 60, 63, 64, 63];

struct Params {
  width: usize,
  matrix: Vec<Fr>,
  constants: Vec<Fr>,
}

impl Params {
  fn mix(&self, state: &[Fr], row: usize) -> Fr {
    let coefficients = &self.matrix[row * self.width..(row + 1) * self.width];
    state.iter().zip(coefficients).map(|(s, m)| *s * m).sum()
  }

  fn constant(&self, round: usize, j: usize) -> Fr {
    self.constants[round * self.width + j]
  }
}

fn sbox(x: Fr) -> Fr {
  let x2 = x.square();
  x2.square() * x
}

fn to_fr(n: &BigInt) -> Fr {
  let magnitude = Fr::from_le_bytes_mod_order(&n.magnitude().to_bytes_le());
  if n.sign() == Sign::Minus { -magnitude } else { magnitude }
}

// circomlibjs's constants for widths 2 through 9, as the reference embeds
// them: per width a `width N` line, N rows of the MDS matrix, then one row
// of round constants per round.
static PARAMS: LazyLock<Vec<Params>> = LazyLock::new(|| parse_params(include_str!("data/poseidon.txt")));

fn parse_params(text: &str) -> Vec<Params> {
  let mut params: Vec<Params> = Vec::with_capacity(MAX_INPUTS);
  for line in text.lines() {
    if let Some(width) = line.strip_prefix("width ") {
      let width = width.parse().unwrap_or_default();
      params.push(Params {
        width,
        matrix: Vec::new(),
        constants: Vec::new(),
      });
      continue;
    }
    let Some(current) = params.last_mut() else { continue };
    let row = line.split_whitespace().map(parse_hex);
    if current.matrix.len() < current.width * current.width {
      current.matrix.extend(row);
    } else {
      current.constants.extend(row);
    }
  }
  params
}

fn parse_hex(word: &str) -> Fr {
  let bytes = crate::decode_base16(word.as_bytes()).unwrap_or_default();
  Fr::from_be_bytes_mod_order(&bytes)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn hash(inputs: &[i64]) -> String {
    let inputs: Vec<BigInt> = inputs.iter().map(|&i| BigInt::from(i)).collect();
    poseidon(&inputs).unwrap().to_string()
  }

  #[test]
  fn constants_have_the_expected_shape() {
    assert_eq!(PARAMS.len(), MAX_INPUTS);
    for (i, p) in PARAMS.iter().enumerate() {
      assert_eq!(p.width, i + 2);
      assert_eq!(p.matrix.len(), p.width * p.width);
      assert_eq!(p.constants.len(), p.width * (FULL_ROUNDS + PARTIAL_ROUNDS[i]));
    }
  }

  // Expected values are what `(hash-poseidon ...)` prints in pact 5.4.1.
  #[test]
  fn matches_reference_native() {
    assert_eq!(
      hash(&[1, 2]),
      "7853200120776062878684798364095072458815029376092732009249414926327459813530"
    );
    assert_eq!(
      hash(&[0]),
      "19014214495641488759237505126948346942972912379615652741039992445865937985820"
    );
    assert_eq!(
      hash(&[-1]),
      "3366645945435192953002076803303112651887535928162668198103357554665518664470"
    );
    assert_eq!(
      hash(&[1, 2, 3, 4, 5, 6, 7, 8]),
      "18604317144381847857886385684060986177838410221561136253933256952257712543953"
    );
    let order: BigInt = "21888242871839275222246405745257275088548364400416034343698204186575808495617"
      .parse()
      .unwrap();
    assert_eq!(poseidon(&[order]).unwrap().to_string(), hash(&[0]));
  }

  #[test]
  fn parameters_are_the_ones_poseidon_runs_on() {
    for arity in 1..=MAX_INPUTS {
      let p = poseidon_parameters(arity).unwrap();
      let own = &PARAMS[arity - 1];
      assert_eq!(p.width, arity + 1);
      assert_eq!(p.full_rounds, FULL_ROUNDS);
      assert_eq!(p.partial_rounds, PARTIAL_ROUNDS[arity - 1]);
      assert_eq!(p.matrix.len(), own.matrix.len());
      assert_eq!(p.constants.len(), p.width * (p.full_rounds + p.partial_rounds));
      let first = biguint(own.constants[0].into_bigint());
      assert_eq!(p.constants[0], first);
    }
    assert_eq!(poseidon_parameters(0), Err(PoseidonArityError));
    assert_eq!(poseidon_parameters(MAX_INPUTS + 1), Err(PoseidonArityError));
  }

  #[test]
  fn rejects_bad_arity() {
    assert_eq!(poseidon(&[]), Err(PoseidonArityError));
    assert_eq!(poseidon(&vec![BigInt::from(1); 9]), Err(PoseidonArityError));
  }
}

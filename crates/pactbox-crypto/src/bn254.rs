//! BN254 (`alt_bn128`) point addition, scalar multiplication and pairing
//! checks for the `point-add`, `scalar-mult` and `pairing-check` natives.
//!
//! The reference represents an Fq2 coordinate as a polynomial over Fq and
//! reduces it modulo `u^2 + 1` only when it multiplies. A G2 coordinate
//! given as three or more integers therefore survives addition unreduced,
//! comes back out with its extra coefficients, and compares unequal to its
//! reduced form, which can turn a doubling into a division by zero. G2
//! arithmetic below keeps that representation; G1 coordinates are always
//! reduced, so G1 uses arkworks directly.

use std::fmt;
use std::sync::LazyLock;

use ark_bn254::{Bn254, Fq, Fq2, Fq12, G1Affine, G2Affine};
use ark_ec::AffineRepr;
use ark_ec::pairing::Pairing;
use ark_ff::{BigInteger, Field, One, PrimeField, Zero};
use num_bigint::{BigInt, BigUint, Sign};
use num_integer::Integer as _;

/// A G1 point as the natives take and return it. Coordinates are any
/// integers and are reduced modulo the base field order; `(0, 0)` is the
/// point at infinity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct G1Point {
  pub x: BigInt,
  pub y: BigInt,
}

/// A G2 point as the natives take and return it: each coordinate is the
/// coefficient list of a polynomial in `u`, lowest degree first. Trailing
/// zero coefficients are dropped on output, and the point at infinity is
/// returned as `x: [0], y: [0]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct G2Point {
  pub x: Vec<BigInt>,
  pub y: Vec<BigInt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveError {
  NotOnCurve,
  /// The reference aborts with this when an unreduced G2 coordinate makes it
  /// invert a multiple of `u^2 + 1`.
  DivisionByZero,
}

impl fmt::Display for CurveError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::NotOnCurve => f.write_str("Point lies outside of elliptic curve"),
      Self::DivisionByZero => f.write_str("Division by zero: Extension"),
    }
  }
}

impl std::error::Error for CurveError {}

/// How `pairing-check` validates its G2 points: on the curve only before
/// Pact 5.4, on the curve and in the prime-order subgroup from 5.4 on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G2Check {
  OnCurve,
  Subgroup,
}

/// # Errors
///
/// When either point is not on the curve.
pub fn g1_add(a: &G1Point, b: &G1Point) -> Result<G1Point, CurveError> {
  let (a, b) = (g1_from(a)?, g1_from(b)?);
  Ok(g1_to((a + b).into()))
}

/// Multiplies by `scalar` reduced modulo the group order.
///
/// # Errors
///
/// When the point is not on the curve.
pub fn g1_scalar_mul(p: &G1Point, scalar: &BigInt) -> Result<G1Point, CurveError> {
  let p = g1_from(p)?;
  let scalar = ark_bn254::Fr::from_le_bytes_mod_order(&reduce(scalar, &GROUP_ORDER).to_bytes_le());
  Ok(g1_to((p * scalar).into()))
}

/// # Errors
///
/// When either point is not on the curve, or on the reference's division by
/// zero for unreduced coordinates.
pub fn g2_add(a: &G2Point, b: &G2Point) -> Result<G2Point, CurveError> {
  let (a, b) = (g2_from(a), g2_from(b));
  ensure_on_curve(&a)?;
  ensure_on_curve(&b)?;
  Ok(g2_to(&add(&a, &b)?))
}

/// Multiplies by `scalar` reduced modulo the group order.
///
/// # Errors
///
/// When the point is not on the curve, or on the reference's division by
/// zero for unreduced coordinates.
pub fn g2_scalar_mul(p: &G2Point, scalar: &BigInt) -> Result<G2Point, CurveError> {
  let p = g2_from(p);
  ensure_on_curve(&p)?;
  Ok(g2_to(&multiply(&p, &reduce(scalar, &GROUP_ORDER))?))
}

/// Whether the product of the pairings of `g1s` and `g2s`, zipped and
/// truncated to the shorter list, is one. Every point of both lists is
/// validated first, G1 before G2.
///
/// # Errors
///
/// The first point that fails validation.
pub fn pairing_check(g1s: &[G1Point], g2s: &[G2Point], check: G2Check) -> Result<bool, CurveError> {
  let g1s = g1s.iter().map(g1_from).collect::<Result<Vec<_>, _>>()?;
  let g2s: Vec<Point> = g2s.iter().map(g2_from).collect();
  for q in &g2s {
    ensure_on_curve(q)?;
    if check == G2Check::Subgroup && multiply(q, &GROUP_ORDER)? != Point::Infinity {
      return Err(CurveError::NotOnCurve);
    }
  }
  let (ps, qs): (Vec<G1Affine>, Vec<G2Affine>) = g1s
    .into_iter()
    .zip(&g2s)
    .filter_map(|(p, q)| match q {
      Point::Affine(x, y) if !p.is_zero() => Some((p, G2Affine::new_unchecked(x.reduced(), y.reduced()))),
      _ => None,
    })
    .unzip();
  Ok(Bn254::multi_pairing(ps, qs).0 == Fq12::one())
}

static GROUP_ORDER: LazyLock<BigUint> = LazyLock::new(|| biguint(ark_bn254::Fr::MODULUS));
static FIELD_ORDER: LazyLock<BigUint> = LazyLock::new(|| biguint(Fq::MODULUS));

pub(crate) fn biguint(n: impl BigInteger) -> BigUint {
  BigUint::from_bytes_le(&n.to_bytes_le())
}

fn reduce(n: &BigInt, modulus: &BigUint) -> BigUint {
  let m = BigInt::from_biguint(Sign::Plus, modulus.clone());
  n.mod_floor(&m).magnitude().clone()
}

fn fq(n: &BigInt) -> Fq {
  Fq::from_le_bytes_mod_order(&reduce(n, &FIELD_ORDER).to_bytes_le())
}

fn integer(f: Fq) -> BigInt {
  BigInt::from(biguint(f.into_bigint()))
}

fn g1_from(p: &G1Point) -> Result<G1Affine, CurveError> {
  let (x, y) = (fq(&p.x), fq(&p.y));
  let point = if x.is_zero() && y.is_zero() {
    G1Affine::zero()
  } else {
    G1Affine::new_unchecked(x, y)
  };
  if point.is_on_curve() {
    Ok(point)
  } else {
    Err(CurveError::NotOnCurve)
  }
}

fn g1_to(p: G1Affine) -> G1Point {
  let (x, y) = p.xy().unwrap_or_default();
  G1Point {
    x: integer(x),
    y: integer(y),
  }
}

/// An Fq2 element in the reference's representation: a polynomial over Fq
/// with no trailing zero coefficients, reduced modulo `u^2 + 1` only by
/// multiplication and inversion.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Poly(Vec<Fq>);

impl Poly {
  fn new(mut coefficients: Vec<Fq>) -> Self {
    while coefficients.last().is_some_and(Zero::is_zero) {
      coefficients.pop();
    }
    Self(coefficients)
  }

  fn is_zero(&self) -> bool {
    self.0.is_empty()
  }

  fn reduced(&self) -> Fq2 {
    let mut c = [Fq::zero(); 2];
    for (k, &a) in self.0.iter().enumerate() {
      // u^k is u^(k mod 2) times (-1)^(k / 2).
      if (k / 2) % 2 == 0 {
        c[k % 2] += a;
      } else {
        c[k % 2] -= a;
      }
    }
    Fq2::new(c[0], c[1])
  }

  fn from_fq2(f: Fq2) -> Self {
    Self::new(vec![f.c0, f.c1])
  }

  fn zip(&self, other: &Self, op: impl Fn(Fq, Fq) -> Fq) -> Self {
    let len = self.0.len().max(other.0.len());
    let at = |p: &Self, i: usize| p.0.get(i).copied().unwrap_or_default();
    Self::new((0..len).map(|i| op(at(self, i), at(other, i))).collect())
  }

  fn add(&self, other: &Self) -> Self {
    self.zip(other, |a, b| a + b)
  }

  fn sub(&self, other: &Self) -> Self {
    self.zip(other, |a, b| a - b)
  }

  fn mul(&self, other: &Self) -> Self {
    Self::from_fq2(self.reduced() * other.reduced())
  }

  fn div(&self, other: &Self) -> Result<Self, CurveError> {
    let inverse = other.reduced().inverse().ok_or(CurveError::DivisionByZero)?;
    Ok(Self::from_fq2(self.reduced() * inverse))
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Point {
  Infinity,
  Affine(Poly, Poly),
}

static TWIST_B: LazyLock<Poly> = LazyLock::new(|| {
  let b = Fq2::new(Fq::from(3u8), Fq::zero()) / Fq2::new(Fq::from(9u8), Fq::one());
  Poly::from_fq2(b)
});

fn g2_from(p: &G2Point) -> Point {
  let poly = |c: &[BigInt]| Poly::new(c.iter().map(fq).collect());
  let (x, y) = (poly(&p.x), poly(&p.y));
  if x.is_zero() && y.is_zero() {
    Point::Infinity
  } else {
    Point::Affine(x, y)
  }
}

fn g2_to(p: &Point) -> G2Point {
  let coefficients = |p: &Poly| p.0.iter().map(|&c| integer(c)).collect();
  match p {
    Point::Infinity => G2Point {
      x: vec![BigInt::ZERO],
      y: vec![BigInt::ZERO],
    },
    Point::Affine(x, y) => G2Point {
      x: coefficients(x),
      y: coefficients(y),
    },
  }
}

fn ensure_on_curve(p: &Point) -> Result<(), CurveError> {
  match p {
    Point::Infinity => Ok(()),
    Point::Affine(x, y) if y.mul(y).sub(&x.mul(x).mul(x)) == *TWIST_B => Ok(()),
    Point::Affine(..) => Err(CurveError::NotOnCurve),
  }
}

fn double(p: &Point) -> Result<Point, CurveError> {
  let Point::Affine(x, y) = p else {
    return Ok(Point::Infinity);
  };
  if y.is_zero() {
    return Ok(Point::Infinity);
  }
  let xx = x.mul(x);
  let slope = xx.add(&xx).add(&xx).div(&y.add(y))?;
  let x3 = slope.mul(&slope).sub(&x.add(x));
  let y3 = slope.mul(&x.sub(&x3)).sub(y);
  Ok(Point::Affine(x3, y3))
}

fn add(p: &Point, q: &Point) -> Result<Point, CurveError> {
  let (Point::Affine(x1, y1), Point::Affine(x2, y2)) = (p, q) else {
    return Ok(if *p == Point::Infinity { q.clone() } else { p.clone() });
  };
  if x1 == x2 {
    return if y1 == y2 { double(p) } else { Ok(Point::Infinity) };
  }
  let slope = y2.sub(y1).div(&x2.sub(x1))?;
  let x3 = slope.mul(&slope).sub(x1).sub(x2);
  let y3 = slope.mul(&x1.sub(&x3)).sub(y1);
  Ok(Point::Affine(x3, y3))
}

/// Right-to-left double-and-add: the reference doubles through every bit of
/// `n`, starts from the highest doubling, and adds each lower doubling whose
/// bit is set, the accumulator always on the left.
fn multiply(p: &Point, n: &BigUint) -> Result<Point, CurveError> {
  let Some(top) = n.bits().checked_sub(1) else {
    return Ok(Point::Infinity);
  };
  let mut doublings = Vec::with_capacity(usize::try_from(top).unwrap_or_default() + 1);
  doublings.push(p.clone());
  for _ in 0..top {
    let next = double(doublings.last().unwrap_or(&Point::Infinity))?;
    doublings.push(next);
  }
  let mut acc = doublings.pop().unwrap_or(Point::Infinity);
  let bits: Vec<bool> = (0..top).map(|i| n.bit(i)).collect();
  for (d, set) in doublings.iter().zip(bits).rev() {
    if set {
      acc = add(&acc, d)?;
    }
  }
  Ok(acc)
}

#[cfg(test)]
mod tests;

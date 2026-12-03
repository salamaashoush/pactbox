//! Hardened pure-Pact 5.4.1 BN254 Groth16 verifier code generator.
//!
//! Emits a self-contained Pact 5.4.1 module using `point-add`, `scalar-mult`,
//! and `pairing-check` with mandatory adversarial security guards:
//!
//! 1. Exact `BN254_FQ` base field and `BN254_FR` scalar field constants.
//! 2. Canonical scalar range check `0 <= x < BN254_FR` on every public input
//!    (defeating `nullifier + r` double-spend aliasing).
//! 3. Canonical base-field coordinate checks `0 <= coord < BN254_FQ`, non-infinity
//!    checks on proof points `(A, B, C)`, and exact G2 list arity `(= (length gx) 2)` /
//!    `(= (length gy) 2)` (defeating unreduced `Fq2` extension-field polynomials).
//! 4. Exact public input count check `(= (length public-inputs) N)`.
//! 5. Hardcoded 4-element literal lists `[p0 p1 p2 p3]` and `[q0 q1 q2 q3]`
//!    passed directly to `(pairing-check ...)` (never dynamic zip truncation).
//! 6. Exact G1 negation `(mod (- BN254_FQ y) BN254_FQ)`.
//! 7. Exact `G2Point [c0, c1]` coefficient order matching `ark-bn254` `Fq2` and
//!    `kda-pact-vm`'s BN254 natives.
//! 8. Both `verify-proof:bool` and `enforce-proof:bool` entry points.

use std::fmt::Write as _;
use std::sync::LazyLock;

use kda_pact_num::Integer;

use crate::prover::{G1Coords, G2Coords, VerifyingKeyCoords, ZkKadenaError};

/// Exact BN254 (`alt_bn128`) base field prime modulus `Fq`.
pub const BN254_FQ_DEC: &str = "21888242871839275222246405745257275088696311157297823662689037894645226208583";

/// Exact BN254 (`alt_bn128`) scalar field prime modulus `Fr`.
pub const BN254_FR_DEC: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";

static BN254_FQ_INT: LazyLock<Integer> = LazyLock::new(|| Integer::parse(BN254_FQ_DEC).unwrap_or(Integer::ZERO));

fn is_valid_pact_ident_segment(seg: &str) -> bool {
  let mut chars = seg.chars();
  let Some(first) = chars.next() else {
    return false;
  };
  let valid_start = first.is_ascii_alphabetic() || first == '_';
  let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
  valid_start && valid_rest
}

fn validate_module_name(module_name: &str) -> Result<(), ZkKadenaError> {
  if module_name.is_empty() || module_name.len() > 128 {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "invalid Pact module name `{module_name}`"
    )));
  }
  let mut parts = module_name.split('.');
  let valid = match (parts.next(), parts.next(), parts.next()) {
    (Some(single), None, None) => is_valid_pact_ident_segment(single),
    (Some(ns), Some(name), None) => is_valid_pact_ident_segment(ns) && is_valid_pact_ident_segment(name),
    _ => false,
  };
  if !valid {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "invalid Pact module name `{module_name}`"
    )));
  }
  Ok(())
}

fn is_keyset_governance(governance: &str) -> bool {
  governance.starts_with('"') || governance.starts_with('\'')
}

fn validate_governance(governance: &str) -> Result<(), ZkKadenaError> {
  if governance.is_empty() || governance.len() > 128 || governance != governance.trim() {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "invalid Pact governance specifier `{governance}`"
    )));
  }
  if let Some(inner) = governance.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
    if inner.is_empty()
      || !inner
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
      return Err(ZkKadenaError::InvalidVerifierConfig(format!(
        "invalid quoted keyset governance `{governance}`"
      )));
    }
    return Ok(());
  }
  if let Some(inner) = governance.strip_prefix('\'') {
    if inner.is_empty()
      || !inner
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
      return Err(ZkKadenaError::InvalidVerifierConfig(format!(
        "invalid symbol keyset governance `{governance}`"
      )));
    }
    return Ok(());
  }
  if !is_valid_pact_ident_segment(governance) {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "invalid governance capability identifier `{governance}`"
    )));
  }
  Ok(())
}

fn parse_canonical_fq(coord: &str, label: &str) -> Result<Integer, ZkKadenaError> {
  if coord.is_empty() || !coord.bytes().all(|b| b.is_ascii_digit()) {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "invalid decimal coordinate for {label}: `{coord}`"
    )));
  }
  let val = Integer::parse(coord).ok_or_else(|| {
    ZkKadenaError::InvalidVerifierConfig(format!("failed to parse coordinate for {label}: `{coord}`"))
  })?;
  if val.signum() < 0 || val >= *BN254_FQ_INT {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "coordinate for {label} is outside canonical BN254 Fq"
    )));
  }
  Ok(val)
}

fn validate_g1(pt: &G1Coords, label: &str, allow_infinity: bool) -> Result<(), ZkKadenaError> {
  let x = parse_canonical_fq(&pt.x, label)?;
  let y = parse_canonical_fq(&pt.y, label)?;
  if !allow_infinity && x.is_zero() && y.is_zero() {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "verifying key point {label} must not be the point at infinity"
    )));
  }
  Ok(())
}

fn validate_g2(pt: &G2Coords, label: &str) -> Result<(), ZkKadenaError> {
  let x0 = parse_canonical_fq(&pt.x[0], label)?;
  let x1 = parse_canonical_fq(&pt.x[1], label)?;
  let y0 = parse_canonical_fq(&pt.y[0], label)?;
  let y1 = parse_canonical_fq(&pt.y[1], label)?;
  if x0.is_zero() && x1.is_zero() && y0.is_zero() && y1.is_zero() {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "verifying key point {label} must not be the point at infinity"
    )));
  }
  Ok(())
}

const VERIFIER_SCHEMAS: &str = "\
  (defschema g1-point\n\
    x:integer\n\
    y:integer)\n\n\
  (defschema g2-point\n\
    x:[integer]\n\
    y:[integer])\n\n\
  (defschema groth16-proof\n\
    a:object{g1-point}\n\
    b:object{g2-point}\n\
    c:object{g1-point})\n\n";

const VERIFIER_HELPERS: &str = "\
  (defun is-canonical-fq:bool (v:integer)\n\
    @doc \"Enforce 0 <= v < BN254_FQ.\"\n\
    (and (>= v 0) (< v BN254_FQ)))\n\n\
  (defun is-canonical-fr:bool (v:integer)\n\
    @doc \"Enforce 0 <= v < BN254_FR to prevent input + r aliasing.\"\n\
    (and (>= v 0) (< v BN254_FR)))\n\n\
  (defun all-canonical-fr:bool (xs:[integer])\n\
    (fold (lambda (ok:bool x:integer) (and ok (is-canonical-fr x))) true xs))\n\n\
  (defun is-valid-g1-input:bool (p:object{g1-point})\n\
    @doc \"Enforce canonical G1 coordinates and reject the point at infinity.\"\n\
    (let ((x:integer (at 'x p))\n\
          (y:integer (at 'y p)))\n\
      (and (is-canonical-fq x)\n\
           (and (is-canonical-fq y)\n\
                (not (and (= x 0) (= y 0)))))))\n\n\
  (defun is-valid-g2-input:bool (p:object{g2-point})\n\
    @doc \"Enforce exact G2 [c0, c1] arity, canonical Fq coordinates, and non-infinity.\"\n\
    (let ((gx:[integer] (at 'x p))\n\
          (gy:[integer] (at 'y p)))\n\
      (if (and (= (length gx) 2) (= (length gy) 2))\n\
        (let ((x0:integer (at 0 gx))\n\
              (x1:integer (at 1 gx))\n\
              (y0:integer (at 0 gy))\n\
              (y1:integer (at 1 gy)))\n\
          (and (is-canonical-fq x0)\n\
               (and (is-canonical-fq x1)\n\
                    (and (is-canonical-fq y0)\n\
                         (and (is-canonical-fq y1)\n\
                              (not (and (= x0 0)\n\
                                        (and (= x1 0)\n\
                                             (and (= y0 0) (= y1 0))))))))))\n\
        false)))\n\n\
  (defun negate-g1:object{g1-point} (p:object{g1-point})\n\
    @doc \"Exact G1 additive inverse: (x, (BN254_FQ - y) mod BN254_FQ).\"\n\
    (let ((x:integer (at 'x p))\n\
          (y:integer (at 'y p)))\n\
      { 'x: x\n\
      , 'y: (mod (- BN254_FQ y) BN254_FQ)\n\
      }))\n\n";

const VERIFIER_ENTRYPOINTS: &str = "\
  (defun verify-proof:bool (proof:object{groth16-proof} public-inputs:[integer])\n\
    @doc \"Verify a BN254 Groth16 proof with canonical field, coordinate, G2 arity, and input-length guards.\"\n\
    (let ((a:object{g1-point} (at 'a proof))\n\
          (b:object{g2-point} (at 'b proof))\n\
          (c:object{g1-point} (at 'c proof)))\n\
      (if (and (= (length public-inputs) PUBLIC_INPUT_COUNT)\n\
               (and (all-canonical-fr public-inputs)\n\
                    (and (is-valid-g1-input a)\n\
                         (and (is-valid-g2-input b)\n\
                              (is-valid-g1-input c)))))\n\
        (let ((vk-x:object{g1-point} (compute-vk-x public-inputs)))\n\
          (pairing-check\n\
            [a (negate-g1 VK_ALPHA1) (negate-g1 vk-x) (negate-g1 c)]\n\
            [b VK_BETA2 VK_GAMMA2 VK_DELTA2]))\n\
        false)))\n\n\
  (defun enforce-proof:bool (proof:object{groth16-proof} public-inputs:[integer])\n\
    @doc \"Enforce that a BN254 Groth16 proof is valid for the supplied public inputs.\"\n\
    (enforce (verify-proof proof public-inputs) \"Groth16 proof verification failed\"))\n\
)\n";

/// Emits a hardened pure-Pact 5.4.1 BN254 Groth16 verifier module for `vk` and
/// `public_input_count`.
///
/// If `governance` is a capability identifier (e.g., `"GOVERNANCE"`), an
/// immutable `(defcap <governance> () (enforce false "Verifier module is immutable"))`
/// capability is emitted by default so the verifier cannot be upgraded. If
/// `governance` is a quoted keyset string (e.g., `"\"admin-keyset\""`), it is
/// placed directly in the module header.
///
/// # Errors
///
/// Returns [`ZkKadenaError::InvalidVerifierConfig`] if `module_name` or
/// `governance` is not a valid Pact identifier, if `vk.ic.len() !=
/// public_input_count + 1`, if any of `alpha1`/`beta2`/`gamma2`/`delta2` is the
/// point at infinity, or if any coordinate is non-canonical (`>= BN254_FQ`).
pub fn emit_pact_groth16_verifier(
  module_name: &str,
  governance: &str,
  vk: &VerifyingKeyCoords,
  public_input_count: usize,
) -> Result<String, ZkKadenaError> {
  validate_module_name(module_name)?;
  validate_governance(governance)?;

  let expected_ic_len = public_input_count
    .checked_add(1)
    .ok_or_else(|| ZkKadenaError::InvalidVerifierConfig("public_input_count overflow".to_owned()))?;
  if vk.ic.len() != expected_ic_len {
    return Err(ZkKadenaError::InvalidVerifierConfig(format!(
      "verifying key IC length {} does not match public_input_count + 1 ({expected_ic_len})",
      vk.ic.len()
    )));
  }

  validate_g1(&vk.alpha1, "alpha1", false)?;
  validate_g2(&vk.beta2, "beta2")?;
  validate_g2(&vk.gamma2, "gamma2")?;
  validate_g2(&vk.delta2, "delta2")?;
  for (i, ic) in vk.ic.iter().enumerate() {
    validate_g1(ic, &format!("ic[{i}]"), true)?;
  }

  let mut out = String::with_capacity(4096);

  let _ = writeln!(out, "(module {module_name} {governance}");
  let _ = writeln!(
    out,
    "  @doc \"Hardened pure-Pact 5.4.1 BN254 Groth16 verifier generated by kda-pact-zk-kadena.\""
  );
  out.push('\n');

  if !is_keyset_governance(governance) {
    let _ = writeln!(out, "  (defcap {governance} ()");
    let _ = writeln!(
      out,
      "    @doc \"Immutable verifier module: upgrades are permanently disabled.\""
    );
    let _ = writeln!(out, "    (enforce false \"Verifier module is immutable\"))");
    out.push('\n');
  }

  let _ = writeln!(out, "  (defconst BN254_FQ:integer {BN254_FQ_DEC})");
  let _ = writeln!(out, "  (defconst BN254_FR:integer {BN254_FR_DEC})");
  let _ = writeln!(out, "  (defconst PUBLIC_INPUT_COUNT:integer {public_input_count})");
  out.push('\n');

  out.push_str(VERIFIER_SCHEMAS);

  let _ = writeln!(
    out,
    "  (defconst VK_ALPHA1:object{{g1-point}} {})",
    vk.alpha1.to_pact_literal()
  );
  let _ = writeln!(
    out,
    "  (defconst VK_BETA2:object{{g2-point}} {})",
    vk.beta2.to_pact_literal()
  );
  let _ = writeln!(
    out,
    "  (defconst VK_GAMMA2:object{{g2-point}} {})",
    vk.gamma2.to_pact_literal()
  );
  let _ = writeln!(
    out,
    "  (defconst VK_DELTA2:object{{g2-point}} {})",
    vk.delta2.to_pact_literal()
  );

  for (i, ic) in vk.ic.iter().enumerate() {
    let _ = writeln!(
      out,
      "  (defconst VK_IC_{i}:object{{g1-point}} {})",
      ic.to_pact_literal()
    );
  }
  out.push('\n');

  out.push_str(VERIFIER_HELPERS);

  out.push_str("  (defun compute-vk-x:object{g1-point} (public-inputs:[integer])\n");
  if public_input_count == 0 {
    out.push_str("    VK_IC_0)\n\n");
  } else {
    out.push_str("    (let* (\n");
    out.push_str("      (acc0:object{g1-point} VK_IC_0)\n");
    for i in 0..public_input_count {
      let next = i + 1;
      let _ = writeln!(
        out,
        "      (acc{next}:object{{g1-point}} (point-add \"g1\" acc{i} (scalar-mult \"g1\" VK_IC_{next} (at {i} public-inputs))))"
      );
    }
    out.push_str("    )\n");
    let _ = writeln!(out, "      acc{public_input_count}))\n");
  }

  out.push_str(VERIFIER_ENTRYPOINTS);
  Ok(out)
}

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

use crate::prover::{G1Coords, VerifyingKeyCoords};

/// Exact BN254 (`alt_bn128`) base field prime modulus `Fq`.
pub const BN254_FQ_DEC: &str = "21888242871839275222246405745257275088696311157297823662689037894645226208583";

/// Exact BN254 (`alt_bn128`) scalar field prime modulus `Fr`.
pub const BN254_FR_DEC: &str = "21888242871839275222246405745257275088548364400416034343698204186575808495617";

fn zero_g1() -> G1Coords {
  G1Coords {
    x: "0".to_owned(),
    y: "0".to_owned(),
  }
}

fn is_keyset_governance(governance: &str) -> bool {
  let trimmed = governance.trim();
  trimmed.starts_with('"') || trimmed.starts_with('\'')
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
/// If `governance` is a capability identifier (e.g., `"GOVERNANCE"`), a
/// matching `(defcap <governance> () true)` is emitted so the module is
/// immediately self-contained. If `governance` is a quoted keyset string
/// (e.g., `"\"admin-keyset\""`), it is placed directly in the module header.
#[must_use]
pub fn emit_pact_groth16_verifier(
  module_name: &str,
  governance: &str,
  vk: &VerifyingKeyCoords,
  public_input_count: usize,
) -> String {
  let mut out = String::with_capacity(4096);

  let _ = writeln!(out, "(module {module_name} {governance}");
  let _ = writeln!(
    out,
    "  @doc \"Hardened pure-Pact 5.4.1 BN254 Groth16 verifier generated by kda-pact-zk-kadena.\""
  );
  out.push('\n');

  if !is_keyset_governance(governance) {
    let _ = writeln!(out, "  (defcap {governance} () true)");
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

  let zero = zero_g1();
  for i in 0..=public_input_count {
    let ic = vk.ic.get(i).unwrap_or(&zero);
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
  out
}

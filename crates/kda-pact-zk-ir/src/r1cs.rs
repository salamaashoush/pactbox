//! Rank-1 Constraint System (R1CS) exporter and verifier for BN254 / Groth16
//! and BLS12-381 circuits.
//!
//! Lowers all arithmetic, comparison, range-check, BN254 Poseidon (matching
//! `kda-pact-crypto` bit-for-bit), and Merkle-inclusion gates into quadratic
//! constraints `A(w) * B(w) = C(w) (mod p)`. Rejects [`Gate::AbstractSigVerify`]
//! so Ed25519/P-256 verification is never silently expanded into millions of
//! BN254 R1CS constraints.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_num::Integer;
use serde::{Deserialize, Serialize};

use crate::field::{
  POSEIDON_FULL_ROUNDS, add_mod, bit_is_set, bn254_poseidon_params, inv_mod, modulus_ref, mul_mod, neg_mod,
  parse_field_dec, pow2, reduce, sbox5, sub_mod,
};
use crate::ir::{CircuitIr, FieldKind, Gate, WireId, ZkIrError};

/// A linear combination of circuit wires: `sum_i (coeff_i * wire_i) mod p`.
///
/// Uses [`BTreeMap`] so serialization and constraint ordering are strictly
/// deterministic. Zero coefficients are omitted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LinearCombination(pub BTreeMap<WireId, String>);

impl LinearCombination {
  /// Empty linear combination representing `0`.
  #[must_use]
  pub const fn zero() -> Self {
    Self(BTreeMap::new())
  }

  /// Returns `true` if this linear combination has no non-zero terms.
  #[must_use]
  pub fn is_zero(&self) -> bool {
    self.0.is_empty()
  }
}

/// A single R1CS quadratic constraint: `A(w) * B(w) = C(w) (mod p)`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct R1csConstraint {
  pub a: LinearCombination,
  pub b: LinearCombination,
  pub c: LinearCombination,
}

/// Complete R1CS constraint system exported from a [`CircuitIr`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct R1csSystem {
  pub field: FieldKind,
  pub num_public: usize,
  pub num_variables: usize,
  pub constraints: Vec<R1csConstraint>,
  pub public_wires: Vec<WireId>,
  pub witness_wires: Vec<WireId>,
}

/// Exports `circuit` to a deterministic [`R1csSystem`].
///
/// # Errors
///
/// Returns [`ZkIrError`] if a gate has invalid parameters (such as bad bit
/// widths, invalid Poseidon arity, or BLS12-381 Poseidon) or contains an
/// unsupported [`Gate::AbstractSigVerify`] opcode.
pub fn export_r1cs(circuit: &CircuitIr) -> Result<R1csSystem, ZkIrError> {
  let mut synth = R1csSynthesizer::new(circuit, None);
  synth.synthesize(circuit)?;
  Ok(synth.finish(circuit))
}

/// Exports `circuit` to [`R1csSystem`] and simultaneously computes the full
/// matching R1CS witness vector (including all auxiliary gadget wires).
///
/// # Errors
///
/// Returns [`ZkIrError`] if evaluation fails or R1CS export fails.
pub fn synthesize_r1cs_witness(
  circuit: &CircuitIr,
  pub_vals: &BTreeMap<String, Integer>,
  priv_vals: &BTreeMap<String, Integer>,
) -> Result<(R1csSystem, Vec<Integer>), ZkIrError> {
  let base_trace = circuit.evaluate_full_trace(pub_vals, priv_vals)?;
  let mut synth = R1csSynthesizer::new(circuit, Some(base_trace));
  synth.synthesize(circuit)?;
  let witness = synth.take_witness().unwrap_or_default();
  let r1cs = synth.finish(circuit);
  Ok((r1cs, witness))
}

/// Computes the full R1CS witness vector matching [`export_r1cs`] for the
/// provided public and private inputs.
///
/// # Errors
///
/// Returns [`ZkIrError`] if circuit evaluation or witness synthesis fails.
pub fn compute_r1cs_witness(
  circuit: &CircuitIr,
  pub_vals: &BTreeMap<String, Integer>,
  priv_vals: &BTreeMap<String, Integer>,
) -> Result<Vec<Integer>, ZkIrError> {
  let (_, witness) = synthesize_r1cs_witness(circuit, pub_vals, priv_vals)?;
  Ok(witness)
}

/// Verifies that every constraint in `r1cs` is satisfied by `witness` modulo
/// the system's prime field.
///
/// # Errors
///
/// Returns [`ZkIrError`] if the witness length does not match
/// `r1cs.num_variables`, wire `w0` is not `1`, a coefficient fails to parse, or
/// any constraint fails `A(w) * B(w) == C(w) (mod p)`.
pub fn check_r1cs_satisfied(r1cs: &R1csSystem, witness: &[Integer]) -> Result<(), ZkIrError> {
  if witness.len() != r1cs.num_variables {
    return Err(ZkIrError::R1csWitnessLengthMismatch {
      expected: r1cs.num_variables,
      actual: witness.len(),
    });
  }
  let modulus = modulus_ref(r1cs.field);
  let w0 = witness.first().map_or(Integer::ZERO, |v| reduce(v, modulus));
  if w0 != Integer::ONE {
    return Err(ZkIrError::R1csInvalidConstantOne { actual: w0.to_string() });
  }

  let reduced_witness: Vec<Integer> = witness.iter().map(|v| reduce(v, modulus)).collect();

  for (constraint_index, constraint) in r1cs.constraints.iter().enumerate() {
    let va = eval_exported_lc(&constraint.a, &reduced_witness, modulus)?;
    let vb = eval_exported_lc(&constraint.b, &reduced_witness, modulus)?;
    let vc = eval_exported_lc(&constraint.c, &reduced_witness, modulus)?;
    let lhs = mul_mod(&va, &vb, modulus);
    if lhs != vc {
      return Err(ZkIrError::R1csConstraintUnsatisfied {
        constraint_index,
        lhs: lhs.to_string(),
        rhs: vc.to_string(),
      });
    }
  }
  Ok(())
}

fn eval_exported_lc(lc: &LinearCombination, witness: &[Integer], modulus: &Integer) -> Result<Integer, ZkIrError> {
  let mut acc = Integer::ZERO;
  for (&wire, coeff_str) in &lc.0 {
    let coeff = parse_field_dec(coeff_str, modulus)?;
    let w_val = witness.get(wire.index()).ok_or(ZkIrError::UndefinedWire(wire))?;
    let term = mul_mod(&coeff, w_val, modulus);
    acc = add_mod(&acc, &term, modulus);
  }
  Ok(acc)
}

/// Internal integer-coefficient linear combination used during synthesis.
type RawLc = BTreeMap<WireId, Integer>;

fn lc_zero() -> RawLc {
  BTreeMap::new()
}

fn lc_wire(w: WireId) -> RawLc {
  let mut m = BTreeMap::new();
  m.insert(w, Integer::ONE);
  m
}

fn lc_const(val: &Integer, modulus: &Integer) -> RawLc {
  let r = reduce(val, modulus);
  let mut m = BTreeMap::new();
  if !r.is_zero() {
    m.insert(WireId::ONE, r);
  }
  m
}

fn lc_add_term(lc: &mut RawLc, w: WireId, coeff: &Integer, modulus: &Integer) {
  let c = reduce(coeff, modulus);
  if c.is_zero() {
    return;
  }
  match lc.get(&w) {
    Some(existing) => {
      let sum = add_mod(existing, &c, modulus);
      if sum.is_zero() {
        lc.remove(&w);
      } else {
        lc.insert(w, sum);
      }
    },
    None => {
      lc.insert(w, c);
    },
  }
}

fn lc_add_scaled(dst: &mut RawLc, src: &RawLc, scale: &Integer, modulus: &Integer) {
  let s = reduce(scale, modulus);
  if s.is_zero() {
    return;
  }
  for (&w, coeff) in src {
    let prod = mul_mod(coeff, &s, modulus);
    lc_add_term(dst, w, &prod, modulus);
  }
}

fn lc_sub_wires(a: WireId, b: WireId, modulus: &Integer) -> RawLc {
  let mut lc = lc_wire(a);
  lc_add_term(&mut lc, b, &neg_mod(&Integer::ONE, modulus), modulus);
  lc
}

fn lc_add_wires(a: WireId, b: WireId, modulus: &Integer) -> RawLc {
  let mut lc = lc_wire(a);
  lc_add_term(&mut lc, b, &Integer::ONE, modulus);
  lc
}

fn to_exported_lc(lc: &RawLc) -> LinearCombination {
  LinearCombination(lc.iter().map(|(&w, c)| (w, c.to_string())).collect())
}

struct R1csSynthesizer {
  field: FieldKind,
  modulus: &'static Integer,
  next_var: u32,
  constraints: Vec<R1csConstraint>,
  witness: Option<Vec<Integer>>,
  range_checked: BTreeSet<(WireId, u16)>,
  extra_public_wires: Vec<WireId>,
}

impl R1csSynthesizer {
  fn new(circuit: &CircuitIr, witness: Option<Vec<Integer>>) -> Self {
    let next_var = circuit.next_wire.max(1);
    Self {
      field: circuit.field,
      modulus: modulus_ref(circuit.field),
      next_var,
      constraints: Vec::new(),
      witness,
      range_checked: BTreeSet::new(),
      extra_public_wires: Vec::new(),
    }
  }

  fn take_witness(&mut self) -> Option<Vec<Integer>> {
    self.witness.take()
  }

  fn finish(self, circuit: &CircuitIr) -> R1csSystem {
    let mut public_wires: Vec<WireId> = circuit.public_inputs.iter().map(|p| p.wire).collect();
    public_wires.extend(self.extra_public_wires);
    let public_set: BTreeSet<WireId> = public_wires.iter().copied().collect();
    let witness_wires: Vec<WireId> = circuit
      .witnesses
      .iter()
      .map(|w| w.wire)
      .filter(|w| !public_set.contains(w))
      .collect();
    R1csSystem {
      field: self.field,
      num_public: public_wires.len(),
      num_variables: usize::try_from(self.next_var).unwrap_or(1),
      constraints: self.constraints,
      public_wires,
      witness_wires,
    }
  }

  fn alloc_aux(&mut self, val: Option<Integer>) -> WireId {
    let w = WireId(self.next_var);
    self.next_var = self.next_var.saturating_add(1);
    if let Some(wit) = &mut self.witness {
      wit.push(val.unwrap_or(Integer::ZERO));
    }
    w
  }

  fn wire_val(&self, w: WireId) -> Option<Integer> {
    self.witness.as_ref().and_then(|wit| wit.get(w.index()).cloned())
  }

  fn eval_raw_lc(&self, lc: &RawLc) -> Option<Integer> {
    let wit = self.witness.as_ref()?;
    let mut acc = Integer::ZERO;
    for (&w, coeff) in lc {
      let v = wit.get(w.index())?;
      let term = mul_mod(coeff, v, self.modulus);
      acc = add_mod(&acc, &term, self.modulus);
    }
    Some(acc)
  }

  fn emit(&mut self, a: &RawLc, b: &RawLc, c: &RawLc) {
    self.constraints.push(R1csConstraint {
      a: to_exported_lc(a),
      b: to_exported_lc(b),
      c: to_exported_lc(c),
    });
  }

  fn emit_bool(&mut self, x: WireId) {
    let a = lc_wire(x);
    let b = lc_sub_wires(x, WireId::ONE, self.modulus);
    let c = lc_zero();
    self.emit(&a, &b, &c);
  }

  fn emit_range_check(&mut self, x: WireId, bits: u16, max_bits: u16) -> Result<(), ZkIrError> {
    if bits == 0 || bits > max_bits {
      return Err(ZkIrError::InvalidRangeBits { bits, max_bits });
    }
    if self.range_checked.contains(&(x, bits)) {
      return Ok(());
    }
    let val = self.wire_val(x);
    let mut sum_lc = lc_zero();
    let mut power = Integer::ONE;
    for i in 0..bits {
      let bit_val = val
        .as_ref()
        .map(|v| if bit_is_set(v, i) { Integer::ONE } else { Integer::ZERO });
      let b_wire = self.alloc_aux(bit_val);
      self.emit_bool(b_wire);
      lc_add_term(&mut sum_lc, b_wire, &power, self.modulus);
      power = add_mod(&power, &power, self.modulus);
    }
    let one = lc_wire(WireId::ONE);
    let target = lc_wire(x);
    self.emit(&sum_lc, &one, &target);
    self.range_checked.insert((x, bits));
    Ok(())
  }

  fn emit_is_zero_lc(&mut self, diff_lc: &RawLc, out: WireId) {
    let inv_val = self
      .eval_raw_lc(diff_lc)
      .map(|v| inv_mod(&v, self.modulus).unwrap_or(Integer::ZERO));
    let inv_wire = self.alloc_aux(inv_val);

    // Constraint 1: diff * inv = 1 - out
    let rhs1 = lc_sub_wires(WireId::ONE, out, self.modulus);
    let inv_lc = lc_wire(inv_wire);
    self.emit(diff_lc, &inv_lc, &rhs1);

    // Constraint 2: diff * out = 0
    let out_lc = lc_wire(out);
    let zero = lc_zero();
    self.emit(diff_lc, &out_lc, &zero);
  }

  fn emit_sbox5(&mut self, input_lc: &RawLc) -> RawLc {
    let base_val = self.eval_raw_lc(input_lc);
    let sq_val = base_val.as_ref().map(|v| mul_mod(v, v, self.modulus));
    let sq_wire = self.alloc_aux(sq_val.clone());
    let sq_lc = lc_wire(sq_wire);
    self.emit(input_lc, input_lc, &sq_lc);

    let quad_val = sq_val.as_ref().map(|v| mul_mod(v, v, self.modulus));
    let quad_wire = self.alloc_aux(quad_val.clone());
    let quad_lc = lc_wire(quad_wire);
    self.emit(&sq_lc, &sq_lc, &quad_lc);

    let fifth_val = match (&quad_val, &base_val) {
      (Some(a), Some(b)) => Some(mul_mod(a, b, self.modulus)),
      _ => None,
    };
    let fifth_wire = self.alloc_aux(fifth_val);
    let fifth_lc = lc_wire(fifth_wire);
    self.emit(&quad_lc, input_lc, &fifth_lc);
    fifth_lc
  }

  fn emit_poseidon_bn254(&mut self, inputs: &[RawLc]) -> Result<RawLc, ZkIrError> {
    if self.field != FieldKind::Bn254Fr {
      return Err(ZkIrError::UnsupportedFieldForPoseidon { field: self.field });
    }
    let params = bn254_poseidon_params(inputs.len())?;
    let width = params.width;
    let partial_rounds = params.partial_rounds;
    let half_full = POSEIDON_FULL_ROUNDS / 2;

    let mut state: Vec<RawLc> = Vec::with_capacity(width);
    // state[0] = sbox(constant(0, 0)) — pure constant, 0 constraints.
    state.push(lc_const(&sbox5(params.constant(0, 0), self.modulus), self.modulus));
    for (k, inp) in inputs.iter().enumerate() {
      let mut shifted = inp.clone();
      lc_add_term(&mut shifted, WireId::ONE, params.constant(0, k + 1), self.modulus);
      state.push(self.emit_sbox5(&shifted));
    }

    let total_rounds = POSEIDON_FULL_ROUNDS + partial_rounds;
    for round in 1..total_rounds {
      let full = round < half_full || round >= partial_rounds + half_full;
      let mut next: Vec<RawLc> = Vec::with_capacity(width);
      for j in 0..width {
        let mut mixed = lc_zero();
        for (i, st) in state.iter().enumerate() {
          lc_add_scaled(&mut mixed, st, params.mds(j, i), self.modulus);
        }
        lc_add_term(&mut mixed, WireId::ONE, params.constant(round, j), self.modulus);
        if full || j == 0 {
          next.push(self.emit_sbox5(&mixed));
        } else {
          next.push(mixed);
        }
      }
      state = next;
    }

    let mut out_lc = lc_zero();
    for (i, st) in state.iter().enumerate() {
      lc_add_scaled(&mut out_lc, st, params.mds(0, i), self.modulus);
    }
    Ok(out_lc)
  }

  fn synthesize(&mut self, circuit: &CircuitIr) -> Result<(), ZkIrError> {
    for (gate_index, gate) in circuit.gates.iter().enumerate() {
      self.synthesize_gate(gate, gate_index)?;
    }

    // Expose `circuit.outputs` and `circuit.disclosed` as real R1CS public
    // instance wires (deduplicated against `circuit.public_inputs`). Because
    // `WireId::ONE` (`w0`) is the constant wire and cannot be allocated as an
    // R1CS public input, alias it via a fresh public wire constrained equal to 1.
    let mut seen: BTreeSet<WireId> = circuit.public_inputs.iter().map(|p| p.wire).collect();
    let mut one_alias: Option<WireId> = None;
    let one = lc_wire(WireId::ONE);
    for &w in circuit.outputs.iter().chain(&circuit.disclosed) {
      if w == WireId::ONE {
        if one_alias.is_none() {
          let alias = self.alloc_aux(Some(Integer::ONE));
          let diff = lc_sub_wires(alias, WireId::ONE, self.modulus);
          let zero = lc_zero();
          self.emit(&diff, &one, &zero);
          one_alias = Some(alias);
          self.extra_public_wires.push(alias);
        }
      } else if seen.insert(w) {
        self.extra_public_wires.push(w);
      }
    }
    Ok(())
  }

  fn synthesize_gate(&mut self, gate: &Gate, gate_index: usize) -> Result<(), ZkIrError> {
    let one = lc_wire(WireId::ONE);
    match gate {
      Gate::Const { out, value } => {
        let v = parse_field_dec(value, self.modulus)?;
        let a = lc_wire(*out);
        let c = lc_const(&v, self.modulus);
        self.emit(&a, &one, &c);
      },
      Gate::Add { out, a, b } => {
        let lhs = lc_add_wires(*a, *b, self.modulus);
        let rhs = lc_wire(*out);
        self.emit(&lhs, &one, &rhs);
      },
      Gate::Sub { out, a, b } => {
        let lhs = lc_sub_wires(*a, *b, self.modulus);
        let rhs = lc_wire(*out);
        self.emit(&lhs, &one, &rhs);
      },
      Gate::Mul { out, a, b } => {
        self.emit(&lc_wire(*a), &lc_wire(*b), &lc_wire(*out));
      },
      Gate::Div { out, a, b } => {
        // Prove b != 0 via b * b_inv = 1, and out * b = a.
        let b_inv_val = match self.wire_val(*b) {
          Some(vb) => Some(inv_mod(&vb, self.modulus).ok_or(ZkIrError::DivisionByZero { gate_index })?),
          None => None,
        };
        let b_inv = self.alloc_aux(b_inv_val);
        self.emit(&lc_wire(*b), &lc_wire(b_inv), &one);
        self.emit(&lc_wire(*out), &lc_wire(*b), &lc_wire(*a));
      },
      Gate::IntDiv { out, a, b, bits } => {
        self.emit_int_div_mod(*out, *a, *b, *bits, false, gate_index)?;
      },
      Gate::Mod { out, a, b, bits } => {
        self.emit_int_div_mod(*out, *a, *b, *bits, true, gate_index)?;
      },
      Gate::AssertEq { a, b } => {
        let diff = lc_sub_wires(*a, *b, self.modulus);
        let zero = lc_zero();
        self.emit(&diff, &one, &zero);
      },
      Gate::AssertBool { x } => {
        self.emit_bool(*x);
      },
      Gate::AssertZero { x } => {
        let zero = lc_zero();
        self.emit(&lc_wire(*x), &one, &zero);
      },
      Gate::RangeCheck { x, bits } => {
        self.emit_range_check(*x, *bits, self.field.max_range_bits())?;
      },
      Gate::Select {
        out,
        cond,
        when_true,
        when_false,
      } => {
        // cond * (cond - 1) = 0
        self.emit_bool(*cond);
        // cond * (when_true - when_false) = out - when_false
        let b = lc_sub_wires(*when_true, *when_false, self.modulus);
        let c = lc_sub_wires(*out, *when_false, self.modulus);
        self.emit(&lc_wire(*cond), &b, &c);
      },
      Gate::IsZero { out, x } => {
        self.emit_is_zero_lc(&lc_wire(*x), *out);
      },
      Gate::Eq { out, a, b } => {
        let diff = lc_sub_wires(*a, *b, self.modulus);
        self.emit_is_zero_lc(&diff, *out);
      },
      Gate::LessThan { out, a, b, bits } => self.emit_less_than(*out, *a, *b, *bits)?,
      Gate::PoseidonHash { out, inputs } => {
        let input_lcs: Vec<RawLc> = inputs.iter().map(|&w| lc_wire(w)).collect();
        let out_lc = self.emit_poseidon_bn254(&input_lcs)?;
        self.emit(&out_lc, &one, &lc_wire(*out));
      },
      Gate::MerkleVerify {
        out,
        root,
        leaf,
        depth,
        path_siblings,
        path_indices,
      } => self.emit_merkle_verify(*out, *root, *leaf, *depth, path_siblings, path_indices)?,
      Gate::AbstractSigVerify { kind, .. } => {
        return Err(ZkIrError::UnsupportedInR1cs {
          op: "abstract_sig_verify",
          reason: format!(
            "abstract `{kind}` signature verification is a native ZKIR/external opcode and must not be expanded into BN254 R1CS constraints"
          ),
        });
      },
    }
    Ok(())
  }

  fn emit_int_div_mod(
    &mut self,
    out: WireId,
    a: WireId,
    b: WireId,
    bits: u16,
    is_mod: bool,
    gate_index: usize,
  ) -> Result<(), ZkIrError> {
    let max_div = self.field.max_div_bits();
    if bits == 0 || bits > max_div {
      return Err(ZkIrError::InvalidRangeBits {
        bits,
        max_bits: max_div,
      });
    }
    self.emit_range_check(a, bits, max_div)?;
    self.emit_range_check(b, bits, max_div)?;

    let qr = match (self.wire_val(a), self.wire_val(b)) {
      (Some(va), Some(vb)) => {
        if vb.is_zero() {
          return Err(ZkIrError::DivisionByZero { gate_index });
        }
        Some(va.quot_rem(&vb).ok_or(ZkIrError::DivisionByZero { gate_index })?)
      },
      _ => None,
    };

    let (q_wire, r_wire) = if is_mod {
      let q = self.alloc_aux(qr.as_ref().map(|(qv, _)| qv.clone()));
      (q, out)
    } else {
      let r = self.alloc_aux(qr.as_ref().map(|(_, rv)| rv.clone()));
      (out, r)
    };

    self.emit_range_check(q_wire, bits, max_div)?;
    self.emit_range_check(r_wire, bits, max_div)?;

    // Enforce 0 <= r < b (which also enforces b >= 1).
    let lt_wire = self.alloc_aux(self.witness.as_ref().map(|_| Integer::ONE));
    self.emit_less_than(lt_wire, r_wire, b, bits)?;
    let one = lc_wire(WireId::ONE);
    self.emit(&lc_wire(lt_wire), &one, &one);

    // Enforce q * b = a - r (no wrap-around since 2^(2 * bits) < p).
    let a_minus_r = lc_sub_wires(a, r_wire, self.modulus);
    self.emit(&lc_wire(q_wire), &lc_wire(b), &a_minus_r);
    Ok(())
  }

  fn emit_less_than(&mut self, out: WireId, a: WireId, b: WireId, bits: u16) -> Result<(), ZkIrError> {
    let one = lc_wire(WireId::ONE);
    let max_cmp = self.field.max_cmp_bits();
    if bits == 0 || bits > max_cmp {
      return Err(ZkIrError::InvalidRangeBits {
        bits,
        max_bits: max_cmp,
      });
    }
    // Ensure operands are strictly bounded in [0, 2^bits).
    self.emit_range_check(a, bits, max_cmp)?;
    self.emit_range_check(b, bits, max_cmp)?;

    // diff = a + 2^bits - b in [1, 2^(bits + 1) - 1].
    let shift = pow2(bits);
    let mut diff_lc = lc_sub_wires(a, b, self.modulus);
    lc_add_term(&mut diff_lc, WireId::ONE, &shift, self.modulus);

    let diff_val = self.eval_raw_lc(&diff_lc);
    let mut sum_lc = lc_zero();
    let mut power = Integer::ONE;
    let mut top_bit_wire = WireId::ONE;
    for i in 0..=bits {
      let bit_val = diff_val
        .as_ref()
        .map(|v| if bit_is_set(v, i) { Integer::ONE } else { Integer::ZERO });
      let bit_wire = self.alloc_aux(bit_val);
      self.emit_bool(bit_wire);
      lc_add_term(&mut sum_lc, bit_wire, &power, self.modulus);
      power = add_mod(&power, &power, self.modulus);
      if i == bits {
        top_bit_wire = bit_wire;
      }
    }
    // sum(2^i * d_i) * 1 = a + 2^bits - b
    self.emit(&sum_lc, &one, &diff_lc);
    // (1 - d_bits) * 1 = out
    let not_top = lc_sub_wires(WireId::ONE, top_bit_wire, self.modulus);
    self.emit(&not_top, &one, &lc_wire(out));
    Ok(())
  }

  fn emit_merkle_verify(
    &mut self,
    out: WireId,
    root: WireId,
    leaf: WireId,
    depth: u8,
    path_siblings: &[WireId],
    path_indices: &[WireId],
  ) -> Result<(), ZkIrError> {
    let one = lc_wire(WireId::ONE);
    let depth_usize = usize::from(depth);
    if path_siblings.len() != depth_usize || path_indices.len() != depth_usize {
      return Err(ZkIrError::InvalidMerklePath {
        depth,
        siblings: path_siblings.len(),
        indices: path_indices.len(),
      });
    }
    let mut cur_wire = leaf;
    for level in 0..depth_usize {
      let sib = path_siblings[level];
      let idx = path_indices[level];
      self.emit_bool(idx);

      // left = idx ? sib : cur_wire => idx * (sib - cur_wire) = left - cur_wire
      let left_val = match (self.wire_val(idx), self.wire_val(sib), self.wire_val(cur_wire)) {
        (Some(vi), Some(vs), Some(vc)) => {
          let diff = sub_mod(&vs, &vc, self.modulus);
          Some(add_mod(&mul_mod(&vi, &diff, self.modulus), &vc, self.modulus))
        },
        _ => None,
      };
      let left_wire = self.alloc_aux(left_val);
      let sib_minus_cur = lc_sub_wires(sib, cur_wire, self.modulus);
      let left_minus_cur = lc_sub_wires(left_wire, cur_wire, self.modulus);
      self.emit(&lc_wire(idx), &sib_minus_cur, &left_minus_cur);

      // right = cur_wire + sib - left (pure linear combination)
      let mut right_lc = lc_add_wires(cur_wire, sib, self.modulus);
      lc_add_term(
        &mut right_lc,
        left_wire,
        &neg_mod(&Integer::ONE, self.modulus),
        self.modulus,
      );

      let hashed_lc = self.emit_poseidon_bn254(&[lc_wire(left_wire), right_lc])?;
      let next_val = self.eval_raw_lc(&hashed_lc);
      let next_wire = self.alloc_aux(next_val);
      self.emit(&hashed_lc, &one, &lc_wire(next_wire));
      cur_wire = next_wire;
    }
    let diff = lc_sub_wires(cur_wire, root, self.modulus);
    self.emit_is_zero_lc(&diff, out);
    Ok(())
  }
}

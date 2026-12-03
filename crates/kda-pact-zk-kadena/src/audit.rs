//! Compositional Picus-style SMT uniqueness audit bridge from
//! [`kda_pact_zk_ir::CircuitIr`] to [`kda_pact_verify::ff_audit`].
//!
//! Translates every SSA gate in a [`CircuitIr`] into a finite-field constraint
//! system [`FfConstraintSystem`], abstracting verified cryptographic gadgets
//! (`PoseidonHash` and `MerkleVerify`) as deterministic compositional
//! uninterpreted functions (`poseidon_<arity>` and `merkle_verify_<depth>`)
//! while preserving exact O(1) integer range (`0 <= x < 2^bits`), comparison
//! (`out == ite(a < b, 1, 0)`), and Euclidean division/modulo constraints for
//! arbitrary valid bit widths.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_num::Integer;
use kda_pact_verify::ff_audit::{
  AuditError, AuditOutcome, FfConstraint, FfConstraintSystem, FfExpr, check_uniqueness, try_emit_uniqueness_smtlib,
};
use kda_pact_verify::smt::SolverKind;
use kda_pact_zk_ir::{CircuitIr, FieldKind, Gate, WireId};

/// Maximum Poseidon arity supported on BN254.
const POSEIDON_MAX_INPUTS: usize = 8;

/// Translates `circuit` into a finite-field constraint system suitable for
/// Picus-style output uniqueness auditing via [`kda_pact_verify::ff_audit`].
///
/// * [`WireId::ONE`] (`w0`) is lowered directly to the constant `1`.
/// * Public inputs become shared `FfVarRole::PublicInput` wires.
/// * Private witnesses and intermediate SSA wires become `FfVarRole::Witness`.
/// * [`CircuitIr::outputs`] become `FfVarRole::Output` (introducing an explicit
///   equality-constrained alias if an output wire is also a public input, the
///   constant wire, or repeated in `circuit.outputs`).
/// * Circuits whose outputs consist solely of trivial constants (`WireId::ONE`
///   or `Gate::Const` wires) are rejected with [`AuditError::TrivialConstantOutputs`]
///   to prevent vacuous `UNSAT` proofs; use [`audit_witness_uniqueness`] for
///   assertion-style circuits.
///
/// # Errors
///
/// Returns [`AuditError`] if `circuit` has empty outputs, trivial constant-only
/// outputs, malformed constant literals, out-of-range bit widths, unsupported
/// Poseidon fields/arities, or mismatched Merkle path lengths.
pub fn circuit_to_ff_system(circuit: &CircuitIr) -> Result<FfConstraintSystem, AuditError> {
  if circuit.outputs.is_empty() {
    return Err(AuditError::NoOutputs);
  }
  let const_wires: BTreeSet<WireId> = circuit
    .gates
    .iter()
    .filter_map(|g| match g {
      Gate::Const { out, .. } => Some(*out),
      _ => None,
    })
    .collect();
  if circuit
    .outputs
    .iter()
    .all(|&w| w == WireId::ONE || const_wires.contains(&w))
  {
    return Err(AuditError::TrivialConstantOutputs);
  }

  build_ff_system(circuit, &circuit.outputs)
}

/// Translates `circuit` into a finite-field constraint system that checks
/// **witness uniqueness** (every declared witness input in `circuit.witnesses`
/// is treated as an `FfVarRole::Output` to verify it is uniquely determined by
/// the public inputs and constraints).
///
/// Intended for assertion-style circuits that return a constant `true`
/// (`WireId::ONE`).
///
/// # Errors
///
/// Returns [`AuditError::NoOutputs`] if `circuit.witnesses` is empty, or
/// [`AuditError::InvalidConstraint`] if any gate fails validation.
pub fn circuit_to_witness_ff_system(circuit: &CircuitIr) -> Result<FfConstraintSystem, AuditError> {
  if circuit.witnesses.is_empty() {
    return Err(AuditError::NoOutputs);
  }
  let target_wires: Vec<WireId> = circuit.witnesses.iter().map(|w| w.wire).collect();
  build_ff_system(circuit, &target_wires)
}

fn build_ff_system(circuit: &CircuitIr, checked_outputs: &[WireId]) -> Result<FfConstraintSystem, AuditError> {
  let mut sys = FfConstraintSystem::new(circuit.field.modulus());
  let mut wire_names: BTreeMap<WireId, String> = BTreeMap::new();
  let mut used_names: BTreeSet<String> = BTreeSet::new();
  let mut public_wires: BTreeSet<WireId> = BTreeSet::new();

  let mut output_counts: BTreeMap<WireId, usize> = BTreeMap::new();
  for &w in checked_outputs {
    *output_counts.entry(w).or_insert(0) += 1;
  }

  for inp in &circuit.public_inputs {
    if inp.wire == WireId::ONE || wire_names.contains_key(&inp.wire) {
      continue;
    }
    let name = unique_name(&inp.name, &mut used_names);
    sys.add_public_input(name.clone());
    wire_names.insert(inp.wire, name);
    public_wires.insert(inp.wire);
  }

  let mut direct_outputs: BTreeSet<WireId> = BTreeSet::new();
  for (&w, &count) in &output_counts {
    if count == 1 && w != WireId::ONE && !public_wires.contains(&w) {
      direct_outputs.insert(w);
    }
  }

  for wit in &circuit.witnesses {
    if wit.wire == WireId::ONE || wire_names.contains_key(&wit.wire) {
      continue;
    }
    let name = unique_name(&wit.name, &mut used_names);
    if direct_outputs.contains(&wit.wire) {
      sys.add_output(name.clone());
    } else {
      sys.add_witness(name.clone());
    }
    wire_names.insert(wit.wire, name);
  }

  let max_wire = max_wire_id(circuit);
  for raw in 1..max_wire {
    let w = WireId(raw);
    if wire_names.contains_key(&w) {
      continue;
    }
    let name = unique_name(&format!("w{raw}"), &mut used_names);
    if direct_outputs.contains(&w) {
      sys.add_output(name.clone());
    } else {
      sys.add_witness(name.clone());
    }
    wire_names.insert(w, name);
  }

  for (out_idx, &w) in checked_outputs.iter().enumerate() {
    if !direct_outputs.contains(&w) {
      let out_name = unique_name(&format!("out_{out_idx}"), &mut used_names);
      sys.add_output(out_name.clone());
      let rhs = wire_expr(w, &wire_names);
      sys.add_constraint(FfConstraint::eq(FfExpr::var(out_name), rhs));
    }
  }

  for (gate_idx, gate) in circuit.gates.iter().enumerate() {
    translate_gate(circuit.field, gate, gate_idx, &wire_names, &mut used_names, &mut sys)?;
  }

  Ok(sys)
}

/// Runs compositional Picus-style output uniqueness auditing on `circuit` using
/// `kda_pact_verify::ff_audit::check_uniqueness`.
///
/// # Errors
///
/// Returns [`AuditError`] if `circuit` fails translation/validation (including
/// [`AuditError::TrivialConstantOutputs`] for constant-only assertion circuits)
/// or if the SMT solver invocation fails.
pub fn audit_circuit(circuit: &CircuitIr, solver: Option<SolverKind>) -> Result<AuditOutcome, AuditError> {
  let sys = circuit_to_ff_system(circuit)?;
  check_uniqueness(&sys, solver)
}

/// Runs compositional Picus-style **witness** uniqueness auditing on an
/// assertion-style `circuit`, checking whether every witness wire is uniquely
/// determined by the public inputs and circuit constraints.
///
/// # Errors
///
/// Returns [`AuditError`] if `circuit` has no witness wires, fails gate
/// validation, or if the SMT solver invocation fails.
pub fn audit_witness_uniqueness(circuit: &CircuitIr, solver: Option<SolverKind>) -> Result<AuditOutcome, AuditError> {
  let sys = circuit_to_witness_ff_system(circuit)?;
  check_uniqueness(&sys, solver)
}

/// Validates and emits the self-contained SMT-LIB2 uniqueness audit script for
/// `circuit` (`QF_FF`/`QF_UFFF` when `use_native_ff` is `true` and no order
/// constraints are present, or `QF_NIA`/`QF_UFNIA` otherwise). Pure and
/// `wasm32`-safe.
///
/// # Errors
///
/// Returns [`AuditError`] if `circuit` fails translation or SMT validation.
pub fn emit_circuit_audit_smtlib(circuit: &CircuitIr, use_native_ff: bool) -> Result<String, AuditError> {
  let sys = circuit_to_ff_system(circuit)?;
  try_emit_uniqueness_smtlib(&sys, use_native_ff)
}

fn unique_name(base: &str, used: &mut BTreeSet<String>) -> String {
  if used.insert(base.to_owned()) {
    return base.to_owned();
  }
  let mut idx = 1usize;
  loop {
    let candidate = format!("{base}_{idx}");
    if used.insert(candidate.clone()) {
      return candidate;
    }
    idx += 1;
  }
}

fn max_wire_id(circuit: &CircuitIr) -> u32 {
  let mut max_w = circuit.next_wire.max(1);
  let mut observe = |w: WireId| {
    max_w = max_w.max(w.0.saturating_add(1));
  };
  for inp in &circuit.public_inputs {
    observe(inp.wire);
  }
  for wit in &circuit.witnesses {
    observe(wit.wire);
  }
  for &w in circuit.outputs.iter().chain(&circuit.disclosed) {
    observe(w);
  }
  for gate in &circuit.gates {
    match gate {
      Gate::Const { out, .. }
      | Gate::AssertBool { x: out }
      | Gate::AssertZero { x: out }
      | Gate::RangeCheck { x: out, .. } => {
        observe(*out);
      },
      Gate::Add { out, a, b }
      | Gate::Sub { out, a, b }
      | Gate::Mul { out, a, b }
      | Gate::Div { out, a, b }
      | Gate::IntDiv { out, a, b, .. }
      | Gate::Mod { out, a, b, .. }
      | Gate::Eq { out, a, b }
      | Gate::LessThan { out, a, b, .. } => {
        observe(*out);
        observe(*a);
        observe(*b);
      },
      Gate::AssertEq { a, b } => {
        observe(*a);
        observe(*b);
      },
      Gate::Select {
        out,
        cond,
        when_true,
        when_false,
      } => {
        observe(*out);
        observe(*cond);
        observe(*when_true);
        observe(*when_false);
      },
      Gate::IsZero { out, x } => {
        observe(*out);
        observe(*x);
      },
      Gate::PoseidonHash { out, inputs } => {
        observe(*out);
        for &w in inputs {
          observe(w);
        }
      },
      Gate::MerkleVerify {
        out,
        root,
        leaf,
        path_siblings,
        path_indices,
        ..
      } => {
        observe(*out);
        observe(*root);
        observe(*leaf);
        for &w in path_siblings {
          observe(w);
        }
        for &w in path_indices {
          observe(w);
        }
      },
      Gate::AbstractSigVerify { msg, sig, pk, out, .. } => {
        observe(*out);
        for &w in msg.iter().chain(sig.iter()).chain(pk.iter()) {
          observe(w);
        }
      },
    }
  }
  max_w
}

fn wire_expr(w: WireId, wire_names: &BTreeMap<WireId, String>) -> FfExpr {
  if w == WireId::ONE {
    FfExpr::constant(Integer::ONE)
  } else if let Some(name) = wire_names.get(&w) {
    FfExpr::var(name.clone())
  } else {
    FfExpr::var(format!("w{}", w.0))
  }
}

fn bind_uf_output(
  out: WireId,
  fn_name: String,
  args: Vec<FfExpr>,
  wire_names: &BTreeMap<WireId, String>,
  sys: &mut FfConstraintSystem,
) {
  if out == WireId::ONE {
    sys.add_constraint(FfConstraint::eq(
      FfExpr::constant(Integer::ONE),
      FfExpr::uf(fn_name, args),
    ));
  } else if let Some(out_name) = wire_names.get(&out) {
    sys.add_constraint(FfConstraint::uf_call(out_name.clone(), fn_name, args));
  }
}

fn translate_is_zero(
  diff: FfExpr,
  out: FfExpr,
  prefix: &str,
  gate_idx: usize,
  used_names: &mut BTreeSet<String>,
  sys: &mut FfConstraintSystem,
) {
  let inv_name = unique_name(&format!("{prefix}_{gate_idx}"), used_names);
  sys.add_witness(inv_name.clone());
  let inv = FfExpr::var(inv_name);
  sys.add_constraint(FfConstraint::boolean(out.clone()));
  sys.add_constraint(FfConstraint::eq(
    diff.clone() * inv,
    FfExpr::constant(Integer::ONE) - out.clone(),
  ));
  sys.add_constraint(FfConstraint::zero(diff * out));
}

#[expect(
  clippy::too_many_arguments,
  reason = "helper unpacks Gate::IntDiv / Gate::Mod fields directly"
)]
fn translate_int_div_mod(
  field: FieldKind,
  out: FfExpr,
  a: FfExpr,
  b: FfExpr,
  bits: u16,
  is_mod: bool,
  gate_idx: usize,
  used_names: &mut BTreeSet<String>,
  sys: &mut FfConstraintSystem,
) -> Result<(), AuditError> {
  let max_div = field.max_div_bits();
  if bits == 0 || bits > max_div {
    return Err(AuditError::InvalidConstraint(format!(
      "gate {gate_idx}: invalid division/mod bit width {bits} (expected 1..={max_div})"
    )));
  }
  let aux_prefix = if is_mod { "__mod_quot" } else { "__div_rem" };
  let aux_name = unique_name(&format!("{aux_prefix}_{gate_idx}"), used_names);
  sys.add_witness(aux_name.clone());
  let aux = FfExpr::var(aux_name);

  let (q, r) = if is_mod { (aux, out) } else { (out, aux) };

  sys.add_constraint(FfConstraint::int_div_mod(q, r, a, b, bits));
  Ok(())
}

#[expect(
  clippy::too_many_lines,
  reason = "flat dispatch table translating every CircuitIr Gate variant"
)]
fn translate_gate(
  field: FieldKind,
  gate: &Gate,
  gate_idx: usize,
  wire_names: &BTreeMap<WireId, String>,
  used_names: &mut BTreeSet<String>,
  sys: &mut FfConstraintSystem,
) -> Result<(), AuditError> {
  let w = |id: WireId| wire_expr(id, wire_names);
  match gate {
    Gate::Const { out, value } => {
      let parsed = Integer::parse(value)
        .ok_or_else(|| AuditError::InvalidConstraint(format!("gate {gate_idx}: invalid decimal constant `{value}`")))?;
      sys.add_constraint(FfConstraint::eq(w(*out), FfExpr::constant(parsed)));
    },
    Gate::Add { out, a, b } => {
      sys.add_constraint(FfConstraint::eq(w(*out), w(*a) + w(*b)));
    },
    Gate::Sub { out, a, b } => {
      sys.add_constraint(FfConstraint::eq(w(*out), w(*a) - w(*b)));
    },
    Gate::Mul { out, a, b } => {
      sys.add_constraint(FfConstraint::eq(w(*out), w(*a) * w(*b)));
    },
    Gate::Div { out, a, b } => {
      sys.add_constraint(FfConstraint::neq(w(*b), FfExpr::constant(Integer::ZERO)));
      sys.add_constraint(FfConstraint::eq(w(*out) * w(*b), w(*a)));
    },
    Gate::IntDiv { out, a, b, bits } => {
      translate_int_div_mod(field, w(*out), w(*a), w(*b), *bits, false, gate_idx, used_names, sys)?;
    },
    Gate::Mod { out, a, b, bits } => {
      translate_int_div_mod(field, w(*out), w(*a), w(*b), *bits, true, gate_idx, used_names, sys)?;
    },
    Gate::AssertEq { a, b } => {
      sys.add_constraint(FfConstraint::eq(w(*a), w(*b)));
    },
    Gate::AssertBool { x } => {
      sys.add_constraint(FfConstraint::boolean(w(*x)));
    },
    Gate::AssertZero { x } => {
      sys.add_constraint(FfConstraint::zero(w(*x)));
    },
    Gate::RangeCheck { x, bits } => {
      let max_bits = field.max_range_bits();
      if *bits == 0 || *bits > max_bits {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: invalid RangeCheck bit width {bits} (expected 1..={max_bits})"
        )));
      }
      if *bits == 1 {
        sys.add_constraint(FfConstraint::boolean(w(*x)));
      } else {
        sys.add_constraint(FfConstraint::range(w(*x), *bits));
      }
    },
    Gate::Select {
      out,
      cond,
      when_true,
      when_false,
    } => {
      sys.add_constraint(FfConstraint::boolean(w(*cond)));
      sys.add_constraint(FfConstraint::eq(
        w(*out),
        w(*cond) * (w(*when_true) - w(*when_false)) + w(*when_false),
      ));
    },
    Gate::IsZero { out, x } => translate_is_zero(w(*x), w(*out), "__iszero_inv", gate_idx, used_names, sys),
    Gate::Eq { out, a, b } => translate_is_zero(w(*a) - w(*b), w(*out), "__eq_inv", gate_idx, used_names, sys),
    Gate::LessThan { out, a, b, bits } => {
      let max_cmp = field.max_cmp_bits();
      if *bits == 0 || *bits > max_cmp {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: invalid LessThan bit width {bits} (expected 1..={max_cmp})"
        )));
      }
      sys.add_constraint(FfConstraint::less_than(w(*out), w(*a), w(*b), *bits));
    },
    Gate::PoseidonHash { out, inputs } => {
      if field != FieldKind::Bn254Fr {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: BN254 Poseidon is not supported over field `{field}`"
        )));
      }
      if inputs.is_empty() || inputs.len() > POSEIDON_MAX_INPUTS {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: invalid Poseidon arity {} (expected 1..={POSEIDON_MAX_INPUTS})",
          inputs.len()
        )));
      }
      let args: Vec<FfExpr> = inputs.iter().map(|&id| w(id)).collect();
      bind_uf_output(*out, format!("poseidon_{}", inputs.len()), args, wire_names, sys);
    },
    Gate::MerkleVerify {
      out,
      root,
      leaf,
      depth,
      path_siblings,
      path_indices,
    } => {
      if field != FieldKind::Bn254Fr {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: BN254 MerkleVerify is not supported over field `{field}`"
        )));
      }
      let depth_usize = usize::from(*depth);
      if path_siblings.len() != depth_usize || path_indices.len() != depth_usize {
        return Err(AuditError::InvalidConstraint(format!(
          "gate {gate_idx}: MerkleVerify path mismatch: depth={depth}, siblings={}, indices={}",
          path_siblings.len(),
          path_indices.len()
        )));
      }
      sys.add_constraint(FfConstraint::boolean(w(*out)));
      for &idx_wire in path_indices {
        sys.add_constraint(FfConstraint::boolean(w(idx_wire)));
      }
      let mut args = Vec::with_capacity(2 + path_siblings.len() + path_indices.len());
      args.push(w(*root));
      args.push(w(*leaf));
      args.extend(path_siblings.iter().map(|&id| w(id)));
      args.extend(path_indices.iter().map(|&id| w(id)));
      bind_uf_output(*out, format!("merkle_verify_{depth}"), args, wire_names, sys);
    },
    Gate::AbstractSigVerify {
      kind,
      msg,
      sig,
      pk,
      out,
    } => {
      sys.add_constraint(FfConstraint::boolean(w(*out)));
      let mut args = Vec::with_capacity(msg.len() + sig.len() + pk.len());
      args.extend(msg.iter().map(|&id| w(id)));
      args.extend(sig.iter().map(|&id| w(id)));
      args.extend(pk.iter().map(|&id| w(id)));
      bind_uf_output(
        *out,
        format!("sig_verify_{kind}_{}_{}_{}", msg.len(), sig.len(), pk.len()),
        args,
        wire_names,
        sys,
      );
    },
  }
  Ok(())
}

//! Noir / `UltraHonk` ACIR JSON exporter.
//!
//! Emits a canonical, strictly deterministic ACIR-compatible JSON document with
//! `AssertZero`, `BlackBoxFuncCall::Range`, `BlackBoxFuncCall::CircomPoseidonBn254`,
//! native signature black-box calls, and `Brillig` witness-hint blocks.

use kda_pact_crypto::encode_base16;
use kda_pact_num::Integer;
use serde_json::{Value, json};

use crate::field::{POSEIDON_MAX_INPUTS, modulus_ref, neg_mod, parse_field_dec, pow2};
use crate::ir::{CircuitIr, FieldKind, Gate, SigKind, WireId, ZkIrError};

/// Exports `circuit` into a deterministic ACIR-compatible [`serde_json::Value`].
///
/// # Errors
///
/// Returns [`ZkIrError`] if any gate contains invalid field literals, invalid
/// bit widths, invalid Poseidon arity or field, or mismatched Merkle path lengths.
pub fn export_acir_json(circuit: &CircuitIr) -> Result<Value, ZkIrError> {
  let mut exporter = AcirExporter::new(circuit);
  exporter.export_gates(circuit)?;
  Ok(exporter.finish(circuit))
}

struct AcirExporter {
  field: FieldKind,
  modulus: &'static Integer,
  neg_one: String,
  max_range_bits: u16,
  max_cmp_bits: u16,
  max_div_bits: u16,
  next_witness: u32,
  opcodes: Vec<Value>,
  brillig_hints: Vec<Value>,
}

impl AcirExporter {
  fn new(circuit: &CircuitIr) -> Self {
    let modulus = modulus_ref(circuit.field);
    let neg_one = neg_mod(&Integer::ONE, modulus).to_string();
    Self {
      field: circuit.field,
      modulus,
      neg_one,
      max_range_bits: circuit.field.max_range_bits(),
      max_cmp_bits: circuit.field.max_cmp_bits(),
      max_div_bits: circuit.field.max_div_bits(),
      next_witness: circuit.next_wire.max(1),
      opcodes: Vec::new(),
      brillig_hints: Vec::new(),
    }
  }

  fn alloc_witness(&mut self) -> WireId {
    let w = WireId(self.next_witness);
    self.next_witness = self.next_witness.saturating_add(1);
    w
  }

  fn push_assert_zero(&mut self, mul_terms: &[Value], linear: &[Value], q_c: &str) {
    self.opcodes.push(json!({
      "AssertZero": {
        "mul_terms": mul_terms,
        "linear_combinations": linear,
        "q_c": q_c,
      }
    }));
  }

  fn push_bool(&mut self, x: WireId) {
    let neg_one = self.neg_one.clone();
    self.push_assert_zero(&[json!(["1", x.0, x.0])], &[json!([neg_one, x.0])], "0");
  }

  fn push_range(&mut self, x: WireId, bits: u16) {
    self.opcodes.push(json!({
      "BlackBoxFuncCall": {
        "Range": {
          "input": {
            "witness": x.0,
            "num_bits": bits,
          }
        }
      }
    }));
  }

  fn push_brillig_hint(&mut self, kind: &str, inputs: &[u32], constants: &[u32], outputs: &[u32]) {
    let id = self.brillig_hints.len();
    self.brillig_hints.push(json!({
      "id": id,
      "kind": kind,
      "inputs": inputs,
      "constants": constants,
      "outputs": outputs,
    }));
    self.opcodes.push(json!({
      "Brillig": {
        "id": id,
        "inputs": inputs,
        "constants": constants,
        "outputs": outputs,
      }
    }));
  }

  fn push_poseidon_blackbox(&mut self, inputs: &[WireId], out: WireId) -> Result<(), ZkIrError> {
    if self.field != FieldKind::Bn254Fr {
      return Err(ZkIrError::UnsupportedFieldForPoseidon { field: self.field });
    }
    let input_ids: Vec<u32> = inputs.iter().map(|w| w.0).collect();
    self.opcodes.push(json!({
      "BlackBoxFuncCall": {
        "CircomPoseidonBn254": {
          "inputs": input_ids,
          "outputs": [out.0],
          "len": inputs.len(),
        }
      }
    }));
    Ok(())
  }

  fn export_gates(&mut self, circuit: &CircuitIr) -> Result<(), ZkIrError> {
    let neg_one = self.neg_one.clone();
    // Pin constant wire w0 == 1.
    self.push_assert_zero(&[], &[json!(["1", WireId::ONE.0])], &neg_one);
    for gate in &circuit.gates {
      self.export_gate(gate)?;
    }
    Ok(())
  }

  fn export_gate(&mut self, gate: &Gate) -> Result<(), ZkIrError> {
    let neg_one = self.neg_one.clone();
    match gate {
      Gate::Const { out, value } => {
        let v = parse_field_dec(value, self.modulus)?;
        let neg_v = neg_mod(&v, self.modulus).to_string();
        self.push_assert_zero(&[], &[json!(["1", out.0])], &neg_v);
      },
      Gate::Add { out, a, b } => {
        self.push_assert_zero(
          &[],
          &[json!(["1", a.0]), json!(["1", b.0]), json!([neg_one, out.0])],
          "0",
        );
      },
      Gate::Sub { out, a, b } => {
        self.push_assert_zero(
          &[],
          &[json!(["1", a.0]), json!([neg_one, b.0]), json!([neg_one, out.0])],
          "0",
        );
      },
      Gate::Mul { out, a, b } => {
        self.push_assert_zero(&[json!(["1", a.0, b.0])], &[json!([neg_one, out.0])], "0");
      },
      Gate::Div { out, a, b } => {
        let b_inv = self.alloc_witness();
        self.push_brillig_hint("field_inverse", &[b.0], &[], &[b_inv.0]);
        self.push_assert_zero(&[json!(["1", b.0, b_inv.0])], &[], &neg_one);
        self.push_assert_zero(&[json!(["1", out.0, b.0])], &[json!([neg_one, a.0])], "0");
      },
      Gate::IntDiv { out, a, b, bits } => self.export_int_div_mod(*out, *a, *b, *bits, false)?,
      Gate::Mod { out, a, b, bits } => self.export_int_div_mod(*out, *a, *b, *bits, true)?,
      Gate::AssertEq { a, b } => {
        self.push_assert_zero(&[], &[json!(["1", a.0]), json!([neg_one, b.0])], "0");
      },
      Gate::AssertBool { x } => self.push_bool(*x),
      Gate::AssertZero { x } => self.push_assert_zero(&[], &[json!(["1", x.0])], "0"),
      Gate::RangeCheck { x, bits } => {
        if *bits == 0 || *bits > self.max_range_bits {
          return Err(ZkIrError::InvalidRangeBits {
            bits: *bits,
            max_bits: self.max_range_bits,
          });
        }
        self.push_range(*x, *bits);
      },
      Gate::Select {
        out,
        cond,
        when_true,
        when_false,
      } => {
        self.push_bool(*cond);
        self.push_assert_zero(
          &[
            json!(["1", cond.0, when_true.0]),
            json!([neg_one, cond.0, when_false.0]),
          ],
          &[json!(["1", when_false.0]), json!([neg_one, out.0])],
          "0",
        );
      },
      Gate::IsZero { out, x } => self.export_is_zero(*out, *x),
      Gate::Eq { out, a, b } => self.export_eq(*out, *a, *b),
      Gate::LessThan { out, a, b, bits } => self.export_less_than(*out, *a, *b, *bits)?,
      Gate::PoseidonHash { out, inputs } => {
        if inputs.is_empty() || inputs.len() > POSEIDON_MAX_INPUTS {
          return Err(ZkIrError::InvalidPoseidonArity { arity: inputs.len() });
        }
        self.push_poseidon_blackbox(inputs, *out)?;
      },
      Gate::MerkleVerify {
        out,
        root,
        leaf,
        depth,
        path_siblings,
        path_indices,
      } => self.export_merkle_verify(*out, *root, *leaf, *depth, path_siblings, path_indices)?,
      Gate::AbstractSigVerify {
        kind,
        msg,
        sig,
        pk,
        out,
      } => self.export_sig_verify(*kind, msg, sig, pk, *out),
    }
    Ok(())
  }

  fn export_int_div_mod(
    &mut self,
    out: WireId,
    a: WireId,
    b: WireId,
    bits: u16,
    is_mod: bool,
  ) -> Result<(), ZkIrError> {
    if bits == 0 || bits > self.max_div_bits {
      return Err(ZkIrError::InvalidRangeBits {
        bits,
        max_bits: self.max_div_bits,
      });
    }
    let neg_one = self.neg_one.clone();
    self.push_range(a, bits);
    self.push_range(b, bits);
    let (q, r) = if is_mod {
      (self.alloc_witness(), out)
    } else {
      (out, self.alloc_witness())
    };
    self.push_brillig_hint("int_div_mod", &[a.0, b.0], &[u32::from(bits)], &[q.0, r.0]);
    self.push_range(q, bits);
    self.push_range(r, bits);
    let lt = self.alloc_witness();
    self.export_less_than(lt, r, b, bits)?;
    self.push_assert_zero(&[], &[json!(["1", lt.0])], &neg_one);
    self.push_assert_zero(
      &[json!(["1", q.0, b.0])],
      &[json!(["1", r.0]), json!([neg_one, a.0])],
      "0",
    );
    Ok(())
  }

  fn export_is_zero(&mut self, out: WireId, x: WireId) {
    let neg_one = self.neg_one.clone();
    let inv = self.alloc_witness();
    self.push_brillig_hint("is_zero_inverse", &[x.0], &[], &[inv.0]);
    self.push_assert_zero(&[json!(["1", x.0, inv.0])], &[json!(["1", out.0])], &neg_one);
    self.push_assert_zero(&[json!(["1", x.0, out.0])], &[], "0");
  }

  fn export_eq(&mut self, out: WireId, a: WireId, b: WireId) {
    let neg_one = self.neg_one.clone();
    let diff = self.alloc_witness();
    self.push_assert_zero(
      &[],
      &[json!(["1", a.0]), json!([neg_one, b.0]), json!([neg_one, diff.0])],
      "0",
    );
    self.export_is_zero(out, diff);
  }

  fn export_less_than(&mut self, out: WireId, a: WireId, b: WireId, bits: u16) -> Result<(), ZkIrError> {
    if bits == 0 || bits > self.max_cmp_bits {
      return Err(ZkIrError::InvalidRangeBits {
        bits,
        max_bits: self.max_cmp_bits,
      });
    }
    let neg_one = self.neg_one.clone();
    self.push_range(a, bits);
    self.push_range(b, bits);
    let low = self.alloc_witness();
    let top_bit = self.alloc_witness();
    self.push_brillig_hint("less_than_split", &[a.0, b.0], &[u32::from(bits)], &[low.0, top_bit.0]);
    self.push_range(low, bits);
    self.push_bool(top_bit);
    let two_n = pow2(bits);
    let neg_two_n = neg_mod(&two_n, self.modulus).to_string();
    self.push_assert_zero(
      &[],
      &[
        json!(["1", a.0]),
        json!([neg_one, b.0]),
        json!([neg_one, low.0]),
        json!([neg_two_n, top_bit.0]),
      ],
      &two_n.to_string(),
    );
    self.push_assert_zero(&[], &[json!(["1", out.0]), json!(["1", top_bit.0])], &neg_one);
    Ok(())
  }

  fn export_merkle_verify(
    &mut self,
    out: WireId,
    root: WireId,
    leaf: WireId,
    depth: u8,
    path_siblings: &[WireId],
    path_indices: &[WireId],
  ) -> Result<(), ZkIrError> {
    if self.field != FieldKind::Bn254Fr {
      return Err(ZkIrError::UnsupportedFieldForPoseidon { field: self.field });
    }
    let depth_usize = usize::from(depth);
    if path_siblings.len() != depth_usize || path_indices.len() != depth_usize {
      return Err(ZkIrError::InvalidMerklePath {
        depth,
        siblings: path_siblings.len(),
        indices: path_indices.len(),
      });
    }
    let neg_one = self.neg_one.clone();
    let mut cur = leaf;
    for level in 0..depth_usize {
      let sib = path_siblings[level];
      let idx = path_indices[level];
      self.push_bool(idx);
      let left = self.alloc_witness();
      let right = self.alloc_witness();
      self.push_assert_zero(
        &[json!(["1", idx.0, sib.0]), json!([neg_one, idx.0, cur.0])],
        &[json!(["1", cur.0]), json!([neg_one, left.0])],
        "0",
      );
      self.push_assert_zero(
        &[],
        &[
          json!(["1", cur.0]),
          json!(["1", sib.0]),
          json!([neg_one, left.0]),
          json!([neg_one, right.0]),
        ],
        "0",
      );
      let next_cur = self.alloc_witness();
      self.push_poseidon_blackbox(&[left, right], next_cur)?;
      cur = next_cur;
    }
    self.export_eq(out, cur, root);
    Ok(())
  }

  fn export_sig_verify(&mut self, kind: SigKind, msg: &[WireId], sig: &[WireId], pk: &[WireId], out: WireId) {
    let call_name = match kind {
      SigKind::Ed25519 => "Ed25519Verify",
      SigKind::Secp256r1 => "EcdsaSecp256r1",
    };
    let to_u32 = |ws: &[WireId]| ws.iter().map(|w| w.0).collect::<Vec<u32>>();
    self.opcodes.push(json!({
      "BlackBoxFuncCall": {
        call_name: {
          "public_key": to_u32(pk),
          "signature": to_u32(sig),
          "message": to_u32(msg),
          "output": out.0,
        }
      }
    }));
  }

  fn finish(self, circuit: &CircuitIr) -> Value {
    let public_parameters: Vec<u32> = circuit.public_inputs.iter().map(|p| p.wire.0).collect();
    let private_parameters: Vec<u32> = circuit.witnesses.iter().map(|w| w.wire.0).collect();
    let return_values: Vec<u32> = circuit.outputs.iter().map(|w| w.0).collect();
    let hash_hex = encode_base16(&circuit.circuit_hash());

    json!({
      "format": "acir-v1",
      "name": circuit.name,
      "field": circuit.field.as_str(),
      "modulus": circuit.field.modulus_dec(),
      "circuit_hash": hash_hex,
      "current_witness_index": self.next_witness,
      "public_parameters": public_parameters,
      "private_parameters": private_parameters,
      "return_values": return_values,
      "opcodes": self.opcodes,
      "brillig_hints": self.brillig_hints,
    })
  }
}

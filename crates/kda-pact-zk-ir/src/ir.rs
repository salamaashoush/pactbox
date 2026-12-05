//! Deterministic SSA zero-knowledge circuit intermediate representation
//! (`CircuitIr`) and concrete prime-field evaluator.

use std::collections::BTreeMap;
use std::fmt;

use kda_pact_crypto::blake2b_256;
use kda_pact_num::Integer;
use kda_pact_target::CurveKind;
use serde::{Deserialize, Serialize};

use crate::field::{
  BLS12_381_FR_MODULUS_DEC, BN254_FR_MODULUS_DEC, POSEIDON_MAX_INPUTS, add_mod, eval_poseidon_bn254, inv_mod,
  modulus_ref, mul_mod, parse_field_dec, pow2, reduce, sub_mod,
};

/// Domain prefix prepended before hashing canonical `CircuitIr` encodings.
const CIRCUIT_HASH_DOMAIN: &[u8] = b"kda-pact-zk-ir-v1:";

/// Dense, sequentially allocated SSA wire identifier.
///
/// [`WireId::ONE`] (`WireId(0)`) is permanently reserved for the constant `1`
/// wire across all circuits and R1CS exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WireId(pub u32);

impl WireId {
  /// Constant `1` wire (`w0`).
  pub const ONE: Self = Self(0);

  /// Returns the wire index as `usize`.
  #[must_use]
  pub const fn index(self) -> usize {
    self.0 as usize
  }
}

impl fmt::Display for WireId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "w{}", self.0)
  }
}

/// Prime scalar field over which a [`CircuitIr`] operates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FieldKind {
  /// BN254 (`alt_bn128`) scalar field `Fr` (254-bit prime).
  #[serde(rename = "bn254-fr")]
  Bn254Fr,
  /// BLS12-381 scalar field `Fr` (255-bit prime).
  #[serde(rename = "bls12-381-fr")]
  Bls12_381Fr,
}

/// Returns the exact BN254 `Fr` scalar field modulus as an [`Integer`].
#[must_use]
pub fn bn254_fr_modulus() -> Integer {
  modulus_ref(FieldKind::Bn254Fr).clone()
}

/// Returns the exact BLS12-381 `Fr` scalar field modulus as an [`Integer`].
#[must_use]
pub fn bls12_381_fr_modulus() -> Integer {
  modulus_ref(FieldKind::Bls12_381Fr).clone()
}

impl FieldKind {
  /// Returns the exact prime modulus for this field.
  #[must_use]
  pub fn modulus(self) -> Integer {
    modulus_ref(self).clone()
  }

  /// Returns the canonical decimal string representation of the prime modulus.
  #[must_use]
  pub const fn modulus_dec(self) -> &'static str {
    match self {
      Self::Bn254Fr => BN254_FR_MODULUS_DEC,
      Self::Bls12_381Fr => BLS12_381_FR_MODULUS_DEC,
    }
  }

  /// Bit width of the prime modulus (`254` for BN254, `255` for BLS12-381).
  #[must_use]
  pub const fn bits(self) -> u16 {
    match self {
      Self::Bn254Fr => 254,
      Self::Bls12_381Fr => 255,
    }
  }

  /// Maximum safe bit width `n` for unsigned comparisons (`2^(n + 1) < p`).
  #[must_use]
  pub const fn max_cmp_bits(self) -> u16 {
    match self {
      Self::Bn254Fr => 252,
      Self::Bls12_381Fr => 253,
    }
  }

  /// Maximum bit width allowed in a [`Gate::RangeCheck`] (`2^bits < p`).
  #[must_use]
  pub const fn max_range_bits(self) -> u16 {
    match self {
      Self::Bn254Fr => 253,
      Self::Bls12_381Fr => 254,
    }
  }

  /// Maximum safe bit width `n` for unsigned Euclidean division/modulo
  /// (`2^(2n) < p` so `q * b + r` never wraps modulo `p`).
  #[must_use]
  pub const fn max_div_bits(self) -> u16 {
    match self {
      Self::Bn254Fr => 126,
      Self::Bls12_381Fr => 127,
    }
  }

  /// Corresponding [`CurveKind`] from `kda-pact-target`.
  #[must_use]
  pub const fn curve(self) -> CurveKind {
    match self {
      Self::Bn254Fr => CurveKind::Bn254,
      Self::Bls12_381Fr => CurveKind::Bls12_381,
    }
  }

  /// Canonical kebab-case identifier.
  #[must_use]
  pub const fn as_str(self) -> &'static str {
    match self {
      Self::Bn254Fr => "bn254-fr",
      Self::Bls12_381Fr => "bls12-381-fr",
    }
  }
}

impl From<CurveKind> for FieldKind {
  fn from(curve: CurveKind) -> Self {
    match curve {
      CurveKind::Bn254 => Self::Bn254Fr,
      CurveKind::Bls12_381 => Self::Bls12_381Fr,
    }
  }
}

impl fmt::Display for FieldKind {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(self.as_str())
  }
}

/// Elliptic-curve signature scheme for [`Gate::AbstractSigVerify`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SigKind {
  Ed25519,
  Secp256r1,
}

impl fmt::Display for SigKind {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ed25519 => f.write_str("ed25519"),
      Self::Secp256r1 => f.write_str("secp256r1"),
    }
  }
}

/// Public (instance) input declaration in a [`CircuitIr`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PublicInput {
  pub name: String,
  pub wire: WireId,
  pub bits: Option<u16>,
}

/// Private (witness) input declaration in a [`CircuitIr`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WitnessInput {
  pub name: String,
  pub wire: WireId,
  pub bits: Option<u16>,
}

/// Fixed-capacity bounded list representation with per-slot boolean validity
/// masks, used for `filter`, `distinct`, and variable-length bounded lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundedList {
  pub elems: Vec<WireId>,
  pub valid: Vec<WireId>,
}

impl BoundedList {
  /// Constructs a bounded list where every slot is unconditionally valid.
  #[must_use]
  pub fn all_valid(elems: Vec<WireId>) -> Self {
    let valid = vec![WireId::ONE; elems.len()];
    Self { elems, valid }
  }

  /// Static capacity (number of allocated slots).
  #[must_use]
  pub fn len(&self) -> usize {
    self.elems.len()
  }

  /// Returns `true` if the list has zero allocated slots.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.elems.is_empty()
  }
}

/// SSA gate in a [`CircuitIr`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Gate {
  /// Constant field element (canonical decimal string reduced mod `p`).
  Const { out: WireId, value: String },
  /// Field addition `out = a + b (mod p)`.
  Add { out: WireId, a: WireId, b: WireId },
  /// Field subtraction `out = a - b (mod p)`.
  Sub { out: WireId, a: WireId, b: WireId },
  /// Field multiplication `out = a * b (mod p)`.
  Mul { out: WireId, a: WireId, b: WireId },
  /// Field division `out = a * b^{-1} (mod p)` (requires `b != 0`; callers in
  /// conditional paths must pass a path-guarded `b_safe`).
  Div { out: WireId, a: WireId, b: WireId },
  /// Unsigned `bits`-bit Euclidean integer division: `out = floor(a / b)` with
  /// `q * b + r == a`, `0 <= r < b`, and `0 <= a, b, q, r < 2^bits`.
  IntDiv {
    out: WireId,
    a: WireId,
    b: WireId,
    bits: u16,
  },
  /// Unsigned `bits`-bit Euclidean remainder: `out = a mod b` with
  /// `q * b + r == a`, `0 <= r < b`, and `0 <= a, b, q, r < 2^bits`.
  Mod {
    out: WireId,
    a: WireId,
    b: WireId,
    bits: u16,
  },
  /// Constrains `a == b`.
  AssertEq { a: WireId, b: WireId },
  /// Constrains `x * (x - 1) == 0`.
  AssertBool { x: WireId },
  /// Constrains `x == 0`.
  AssertZero { x: WireId },
  /// Bit-decomposition unsigned range proof `0 <= x < 2^bits` (`1..=254`).
  RangeCheck { x: WireId, bits: u16 },
  /// Path-guarded multiplexer: `out = cond * when_true + (1 - cond) * when_false`.
  Select {
    out: WireId,
    cond: WireId,
    when_true: WireId,
    when_false: WireId,
  },
  /// Boolean indicator: `out = 1` iff `x == 0`, else `0`.
  IsZero { out: WireId, x: WireId },
  /// Boolean indicator: `out = 1` iff `a == b`, else `0`.
  Eq { out: WireId, a: WireId, b: WireId },
  /// Unsigned `bits`-bit strict comparison: `out = 1` iff `a < b`, else `0`.
  LessThan {
    out: WireId,
    a: WireId,
    b: WireId,
    bits: u16,
  },
  /// BN254-compatible Poseidon hash (`1..=8` inputs).
  PoseidonHash { out: WireId, inputs: Vec<WireId> },
  /// Binary Poseidon Merkle inclusion check: `out = 1` iff hashing `leaf` up
  /// `depth` levels using `path_siblings` and boolean `path_indices` equals
  /// `root`.
  MerkleVerify {
    out: WireId,
    root: WireId,
    leaf: WireId,
    depth: u8,
    path_siblings: Vec<WireId>,
    path_indices: Vec<WireId>,
  },
  /// Abstract native signature verification opcode (never expanded into
  /// millions of BN254 R1CS constraints).
  AbstractSigVerify {
    kind: SigKind,
    msg: Vec<WireId>,
    sig: Vec<WireId>,
    pk: Vec<WireId>,
    out: WireId,
  },
}

/// Errors produced during `CircuitIr` evaluation, R1CS export/checking, or
/// ACIR export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZkIrError {
  MissingPublicInput(String),
  MissingWitnessInput(String),
  UndefinedWire(WireId),
  DivisionByZero {
    gate_index: usize,
  },
  AssertionFailed {
    gate_index: usize,
    reason: String,
  },
  RangeCheckFailed {
    gate_index: usize,
    bits: u16,
    value: String,
  },
  InvalidRangeBits {
    bits: u16,
    max_bits: u16,
  },
  InvalidPoseidonArity {
    arity: usize,
  },
  InvalidMerklePath {
    depth: u8,
    siblings: usize,
    indices: usize,
  },
  InvalidFieldElement {
    value: String,
  },
  UnsupportedFieldForPoseidon {
    field: FieldKind,
  },
  UnsupportedInR1cs {
    op: &'static str,
    reason: String,
  },
  UnsupportedAbstractGate {
    op: &'static str,
  },
  R1csWitnessLengthMismatch {
    expected: usize,
    actual: usize,
  },
  R1csInvalidConstantOne {
    actual: String,
  },
  R1csConstraintUnsatisfied {
    constraint_index: usize,
    lhs: String,
    rhs: String,
  },
  Serialization(String),
}

impl fmt::Display for ZkIrError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::MissingPublicInput(name) => write!(f, "missing public input `{name}`"),
      Self::MissingWitnessInput(name) => write!(f, "missing witness input `{name}`"),
      Self::UndefinedWire(w) => write!(f, "wire `{w}` referenced before definition"),
      Self::DivisionByZero { gate_index } => write!(f, "division by zero at gate {gate_index}"),
      Self::AssertionFailed { gate_index, reason } => write!(f, "assertion failed at gate {gate_index}: {reason}"),
      Self::RangeCheckFailed {
        gate_index,
        bits,
        value,
      } => write!(
        f,
        "range check failed at gate {gate_index}: value `{value}` does not fit in {bits} bits"
      ),
      Self::InvalidRangeBits { bits, max_bits } => {
        write!(f, "invalid bit width {bits}: expected 1..={max_bits}")
      },
      Self::InvalidPoseidonArity { arity } => {
        write!(f, "invalid Poseidon arity {arity}: expected 1..={POSEIDON_MAX_INPUTS}")
      },
      Self::InvalidMerklePath {
        depth,
        siblings,
        indices,
      } => write!(
        f,
        "Merkle path mismatch: depth is {depth}, got {siblings} siblings and {indices} indices"
      ),
      Self::InvalidFieldElement { value } => write!(f, "invalid decimal field element `{value}`"),
      Self::UnsupportedFieldForPoseidon { field } => {
        write!(f, "BN254 Poseidon is not supported over field `{field}`")
      },
      Self::UnsupportedInR1cs { op, reason } => write!(f, "gate `{op}` cannot be exported to R1CS: {reason}"),
      Self::UnsupportedAbstractGate { op } => {
        write!(
          f,
          "abstract gate `{op}` cannot be evaluated concretely in field evaluator"
        )
      },
      Self::R1csWitnessLengthMismatch { expected, actual } => {
        write!(f, "R1CS witness length mismatch: expected {expected}, got {actual}")
      },
      Self::R1csInvalidConstantOne { actual } => {
        write!(f, "R1CS wire w0 (constant ONE) must be 1, got `{actual}`")
      },
      Self::R1csConstraintUnsatisfied {
        constraint_index,
        lhs,
        rhs,
      } => write!(
        f,
        "R1CS constraint {constraint_index} unsatisfied: A*B = {lhs}, C = {rhs}"
      ),
      Self::Serialization(msg) => write!(f, "serialization error: {msg}"),
    }
  }
}

impl std::error::Error for ZkIrError {}

/// Deterministic SSA zero-knowledge circuit intermediate representation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CircuitIr {
  pub name: String,
  pub field: FieldKind,
  pub public_inputs: Vec<PublicInput>,
  pub witnesses: Vec<WitnessInput>,
  pub outputs: Vec<WireId>,
  #[serde(default, skip_serializing_if = "Vec::is_empty")]
  pub disclosed: Vec<WireId>,
  pub gates: Vec<Gate>,
  pub next_wire: u32,
}

impl CircuitIr {
  /// Creates an empty circuit with [`WireId::ONE`] (`w0`) reserved.
  #[must_use]
  pub fn new(name: impl Into<String>, field: FieldKind) -> Self {
    Self {
      name: name.into(),
      field,
      public_inputs: Vec::new(),
      witnesses: Vec::new(),
      outputs: Vec::new(),
      disclosed: Vec::new(),
      gates: Vec::new(),
      next_wire: 1,
    }
  }

  /// Allocates the next sequential SSA [`WireId`].
  pub fn alloc_wire(&mut self) -> WireId {
    let id = WireId(self.next_wire);
    self.next_wire = self.next_wire.saturating_add(1);
    id
  }

  /// Registers a new public input and returns its allocated [`WireId`].
  pub fn add_public_input(&mut self, name: impl Into<String>, bits: Option<u16>) -> WireId {
    let wire = self.alloc_wire();
    self.public_inputs.push(PublicInput {
      name: name.into(),
      wire,
      bits,
    });
    wire
  }

  /// Registers a new private witness input and returns its allocated [`WireId`].
  pub fn add_witness(&mut self, name: impl Into<String>, bits: Option<u16>) -> WireId {
    let wire = self.alloc_wire();
    self.witnesses.push(WitnessInput {
      name: name.into(),
      wire,
      bits,
    });
    wire
  }

  /// Appends a [`Gate`] to this circuit.
  pub fn push_gate(&mut self, gate: Gate) {
    self.gates.push(gate);
  }

  /// Computes a deterministic Blake2b-256 hash over the canonical serialized
  /// representation of this circuit.
  #[must_use]
  pub fn circuit_hash(&self) -> [u8; 32] {
    let json = serde_json::to_vec(self).unwrap_or_default();
    let mut payload = Vec::with_capacity(CIRCUIT_HASH_DOMAIN.len() + json.len());
    payload.extend_from_slice(CIRCUIT_HASH_DOMAIN);
    payload.extend_from_slice(&json);
    blake2b_256(&payload)
  }

  /// Evaluates the circuit over its prime field and returns the concrete values
  /// of all [`CircuitIr::outputs`].
  ///
  /// # Errors
  ///
  /// Returns [`ZkIrError`] if an input is missing, an assertion or range check
  /// fails, a division by zero occurs, or an abstract gate is encountered.
  pub fn evaluate_witness(
    &self,
    pub_vals: &BTreeMap<String, Integer>,
    priv_vals: &BTreeMap<String, Integer>,
  ) -> Result<Vec<Integer>, ZkIrError> {
    let wires = self.evaluate_full_trace(pub_vals, priv_vals)?;
    let mut out = Vec::with_capacity(self.outputs.len());
    for &w in &self.outputs {
      let val = wires.get(w.index()).cloned().ok_or(ZkIrError::UndefinedWire(w))?;
      out.push(val);
    }
    Ok(out)
  }

  /// Evaluates the circuit and returns the full wire trace indexed by
  /// [`WireId::index`].
  ///
  /// # Errors
  ///
  /// Returns [`ZkIrError`] if any input is missing or any gate fails.
  pub fn evaluate_full_trace(
    &self,
    pub_vals: &BTreeMap<String, Integer>,
    priv_vals: &BTreeMap<String, Integer>,
  ) -> Result<Vec<Integer>, ZkIrError> {
    let modulus = modulus_ref(self.field);
    let total = usize::try_from(self.next_wire).unwrap_or(1).max(1);
    let mut wires: Vec<Option<Integer>> = vec![None; total];
    wires[WireId::ONE.index()] = Some(Integer::ONE);

    for inp in &self.public_inputs {
      let raw = pub_vals
        .get(&inp.name)
        .ok_or_else(|| ZkIrError::MissingPublicInput(inp.name.clone()))?;
      set_wire(&mut wires, inp.wire, reduce(raw, modulus))?;
    }

    for wit in &self.witnesses {
      let raw = priv_vals
        .get(&wit.name)
        .ok_or_else(|| ZkIrError::MissingWitnessInput(wit.name.clone()))?;
      set_wire(&mut wires, wit.wire, reduce(raw, modulus))?;
    }

    for (gate_index, gate) in self.gates.iter().enumerate() {
      GateEval {
        gate_index,
        field: self.field,
        modulus,
        wires: &mut wires,
      }
      .gate(gate)?;
    }

    wires
      .into_iter()
      .enumerate()
      .map(|(i, opt)| {
        let w = WireId(u32::try_from(i).unwrap_or(u32::MAX));
        opt.ok_or(ZkIrError::UndefinedWire(w))
      })
      .collect()
  }
}

fn get_wire(wires: &[Option<Integer>], w: WireId) -> Result<&Integer, ZkIrError> {
  wires
    .get(w.index())
    .and_then(Option::as_ref)
    .ok_or(ZkIrError::UndefinedWire(w))
}

fn set_wire(wires: &mut [Option<Integer>], w: WireId, val: Integer) -> Result<(), ZkIrError> {
  let slot = wires.get_mut(w.index()).ok_or(ZkIrError::UndefinedWire(w))?;
  *slot = Some(val);
  Ok(())
}

fn ensure_bool(val: &Integer, gate_index: usize, label: &str) -> Result<bool, ZkIrError> {
  if val.is_zero() {
    Ok(false)
  } else if *val == Integer::ONE {
    Ok(true)
  } else {
    Err(ZkIrError::AssertionFailed {
      gate_index,
      reason: format!("{label} expected boolean (0 or 1), got `{val}`"),
    })
  }
}

fn check_range(val: &Integer, bits: u16, max_bits: u16, gate_index: usize) -> Result<(), ZkIrError> {
  if bits == 0 || bits > max_bits {
    return Err(ZkIrError::InvalidRangeBits { bits, max_bits });
  }
  let bound = pow2(bits);
  if val.signum() < 0 || val >= &bound {
    return Err(ZkIrError::RangeCheckFailed {
      gate_index,
      bits,
      value: val.to_string(),
    });
  }
  Ok(())
}

/// One gate's evaluation over the wires assigned so far.
struct GateEval<'w> {
  gate_index: usize,
  field: FieldKind,
  modulus: &'w Integer,
  wires: &'w mut [Option<Integer>],
}

impl GateEval<'_> {
  fn gate(&mut self, gate: &Gate) -> Result<(), ZkIrError> {
    let (gate_index, field, modulus) = (self.gate_index, self.field, self.modulus);
    let wires = &mut *self.wires;
    match gate {
      Gate::Const { out, value } => {
        let v = parse_field_dec(value, modulus)?;
        set_wire(wires, *out, v)
      },
      Gate::Add { out, a, b } => {
        let val = add_mod(get_wire(wires, *a)?, get_wire(wires, *b)?, modulus);
        set_wire(wires, *out, val)
      },
      Gate::Sub { out, a, b } => {
        let val = sub_mod(get_wire(wires, *a)?, get_wire(wires, *b)?, modulus);
        set_wire(wires, *out, val)
      },
      Gate::Mul { out, a, b } => {
        let val = mul_mod(get_wire(wires, *a)?, get_wire(wires, *b)?, modulus);
        set_wire(wires, *out, val)
      },
      Gate::Div { out, a, b } => {
        let va = get_wire(wires, *a)?;
        let vb = get_wire(wires, *b)?;
        let inv = inv_mod(vb, modulus).ok_or(ZkIrError::DivisionByZero { gate_index })?;
        let val = mul_mod(va, &inv, modulus);
        set_wire(wires, *out, val)
      },
      Gate::IntDiv { out, a, b, bits } => {
        let (q, _) = self.quot_rem(*a, *b, *bits)?;
        set_wire(self.wires, *out, q)
      },
      Gate::Mod { out, a, b, bits } => {
        let (_, r) = self.quot_rem(*a, *b, *bits)?;
        set_wire(self.wires, *out, r)
      },
      Gate::AssertEq { a, b } => {
        let va = get_wire(wires, *a)?;
        let vb = get_wire(wires, *b)?;
        if va != vb {
          return Err(assertion_failed(gate_index, format!("expected `{va}` == `{vb}`")));
        }
        Ok(())
      },
      Gate::AssertBool { x } => {
        let vx = get_wire(wires, *x)?;
        let _ = ensure_bool(vx, gate_index, "AssertBool")?;
        Ok(())
      },
      Gate::AssertZero { x } => {
        let vx = get_wire(wires, *x)?;
        if !vx.is_zero() {
          return Err(assertion_failed(gate_index, format!("expected 0, got `{vx}`")));
        }
        Ok(())
      },
      Gate::RangeCheck { x, bits } => {
        let vx = get_wire(wires, *x)?;
        check_range(vx, *bits, field.max_range_bits(), gate_index)
      },
      Gate::Select {
        out,
        cond,
        when_true,
        when_false,
      } => {
        let pick_true = ensure_bool(get_wire(wires, *cond)?, gate_index, "Select condition")?;
        let chosen = get_wire(wires, if pick_true { *when_true } else { *when_false })?.clone();
        set_wire(wires, *out, chosen)
      },
      Gate::IsZero { out, x } => {
        let res = flag(get_wire(wires, *x)?.is_zero());
        set_wire(wires, *out, res)
      },
      Gate::Eq { out, a, b } => {
        let res = flag(get_wire(wires, *a)? == get_wire(wires, *b)?);
        set_wire(wires, *out, res)
      },
      Gate::LessThan { out, a, b, bits } => {
        let (va, vb) = (get_wire(wires, *a)?, get_wire(wires, *b)?);
        check_range(va, *bits, field.max_cmp_bits(), gate_index)?;
        check_range(vb, *bits, field.max_cmp_bits(), gate_index)?;
        set_wire(wires, *out, flag(va < vb))
      },
      Gate::PoseidonHash { out, inputs } => eval_poseidon_gate(*out, inputs, field, wires),
      Gate::MerkleVerify {
        out,
        root,
        leaf,
        depth,
        path_siblings,
        path_indices,
      } => self.merkle(*out, *root, *leaf, *depth, path_siblings, path_indices),
      Gate::AbstractSigVerify { .. } => Err(ZkIrError::UnsupportedAbstractGate {
        op: "abstract_sig_verify",
      }),
    }
  }

  /// Integer quotient and remainder of `a` by `b`, both range-checked to `bits`.
  fn quot_rem(&self, a: WireId, b: WireId, bits: u16) -> Result<(Integer, Integer), ZkIrError> {
    let gate_index = self.gate_index;
    let va = get_wire(self.wires, a)?;
    let vb = get_wire(self.wires, b)?;
    let max_div = self.field.max_div_bits();
    check_range(va, bits, max_div, gate_index)?;
    check_range(vb, bits, max_div, gate_index)?;
    if vb.is_zero() {
      return Err(ZkIrError::DivisionByZero { gate_index });
    }
    va.quot_rem(vb).ok_or(ZkIrError::DivisionByZero { gate_index })
  }

  fn merkle(
    &mut self,
    out: WireId,
    root: WireId,
    leaf: WireId,
    depth: u8,
    path_siblings: &[WireId],
    path_indices: &[WireId],
  ) -> Result<(), ZkIrError> {
    let (gate_index, field) = (self.gate_index, self.field);
    let wires = &mut *self.wires;
    if field != FieldKind::Bn254Fr {
      return Err(ZkIrError::UnsupportedFieldForPoseidon { field });
    }
    let depth_usize = usize::from(depth);
    if path_siblings.len() != depth_usize || path_indices.len() != depth_usize {
      return Err(ZkIrError::InvalidMerklePath {
        depth,
        siblings: path_siblings.len(),
        indices: path_indices.len(),
      });
    }
    let mut cur = get_wire(wires, leaf)?.clone();
    for level in 0..depth_usize {
      let sib = get_wire(wires, path_siblings[level])?.clone();
      let idx_val = get_wire(wires, path_indices[level])?;
      let is_right = ensure_bool(idx_val, gate_index, "MerkleVerify path index")?;
      let pair = if is_right { [sib, cur] } else { [cur, sib] };
      cur = eval_poseidon_bn254(&pair)?;
    }
    let expected_root = get_wire(wires, root)?;
    let res = flag(&cur == expected_root);
    set_wire(wires, out, res)
  }
}

fn assertion_failed(gate_index: usize, reason: String) -> ZkIrError {
  ZkIrError::AssertionFailed { gate_index, reason }
}

fn flag(on: bool) -> Integer {
  if on { Integer::ONE } else { Integer::ZERO }
}

fn eval_poseidon_gate(
  out: WireId,
  inputs: &[WireId],
  field: FieldKind,
  wires: &mut [Option<Integer>],
) -> Result<(), ZkIrError> {
  if field != FieldKind::Bn254Fr {
    return Err(ZkIrError::UnsupportedFieldForPoseidon { field });
  }
  let vals = inputs
    .iter()
    .map(|&w| get_wire(wires, w).cloned())
    .collect::<Result<Vec<_>, _>>()?;
  let digest = eval_poseidon_bn254(&vals)?;
  set_wire(wires, out, digest)
}

//! Compositional Picus-style uniqueness (determinism) auditing over prime
//! finite fields (`F_p`).
//!
//! Given a generic finite-field arithmetic constraint system `C(pub, w, out)`
//! — optionally abstracting already-verified sub-gadgets such as Poseidon or
//! Merkle path verifiers as deterministic uninterpreted functions — this module
//! checks the relational uniqueness formula:
//!
//! ```text
//! C(pub, w_a, out_a) ∧ C(pub, w_b, out_b) ∧ (∨_i out_a[i] ≠ out_b[i])
//! ```
//!
//! * `UNSAT` proves that the circuit outputs are uniquely determined by the
//!   public inputs (no underconstrained witness can produce a distinct output).
//! * `SAT` returns a concrete counterexample pair `(witness_a, output_a)` and
//!   `(witness_b, output_b)` sharing the same `public_inputs` with
//!   `output_a ≠ output_b`.
//!
//! When `cvc5` compiled with `CoCoALib` is available, the query runs natively in
//! `QF_FF` / `QF_UFFF` (`--ff-solver=split`). Otherwise it automatically falls
//! back to `z3` in `QF_NIA` / `QF_UFNIA` using explicit Euclidean modular
//! arithmetic `(mod ... p)` with `0 <= x < p` range constraints.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::ops::{Add, Mul, Neg, Sub};

use kda_pact_num::Integer;

#[cfg(target_arch = "wasm32")]
use crate::smt::SolverConfig;
use crate::smt::term::sanitize;
#[cfg(not(target_arch = "wasm32"))]
use crate::smt::{Answer, Session, SolverConfig, probe_cvc5_cocoa};
use crate::smt::{Emitter, FunId, Logic, SolverKind, Sort, TermId, Terms};

/// Role of a wire/variable in a finite-field constraint system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FfVarRole {
  /// Public input shared identically across both copies of the uniqueness check.
  PublicInput,
  /// Private witness or intermediate wire, duplicated into copies A and B.
  Witness,
  /// Circuit output wire, duplicated into copies A and B and checked for
  /// uniqueness (`out_a == out_b`).
  Output,
}

/// A named variable (wire) in a finite-field constraint system.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FfVar {
  pub name: String,
  pub role: FfVarRole,
}

impl FfVar {
  #[must_use]
  pub fn public_input(name: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      role: FfVarRole::PublicInput,
    }
  }

  #[must_use]
  pub fn witness(name: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      role: FfVarRole::Witness,
    }
  }

  #[must_use]
  pub fn output(name: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      role: FfVarRole::Output,
    }
  }
}

/// An abstract call to a verified deterministic sub-gadget (such as a Poseidon
/// hash or Merkle path step), modeled as an uninterpreted function over `F_p`
/// so the solver can exploit congruence without expanding internal round
/// polynomials into a Gröbner basis.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FfUfCall {
  /// Uninterpreted function name (e.g., `"poseidon_2"`).
  pub name: String,
  /// Field expressions passed as arguments to the sub-gadget.
  pub args: Vec<FfExpr>,
}

impl FfUfCall {
  #[must_use]
  pub fn new(name: impl Into<String>, args: Vec<FfExpr>) -> Self {
    Self {
      name: name.into(),
      args,
    }
  }
}

/// Arithmetic expression over a prime field `F_p`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FfExpr {
  /// Field constant (reduced modulo `p` during encoding).
  Const(Integer),
  /// Reference to a declared wire by name.
  Var(String),
  /// Field addition `a + b (mod p)`.
  Add(Box<Self>, Box<Self>),
  /// Field subtraction `a - b (mod p)`.
  Sub(Box<Self>, Box<Self>),
  /// Field multiplication `a * b (mod p)`.
  Mul(Box<Self>, Box<Self>),
  /// Field additive inverse `-a (mod p)`.
  Neg(Box<Self>),
  /// Deterministic uninterpreted sub-gadget call (e.g., Poseidon / Merkle).
  Uf(FfUfCall),
}

impl FfExpr {
  #[must_use]
  pub fn constant(value: impl Into<Integer>) -> Self {
    Self::Const(value.into())
  }

  #[must_use]
  pub fn var(name: impl Into<String>) -> Self {
    Self::Var(name.into())
  }

  #[must_use]
  pub fn uf(name: impl Into<String>, args: Vec<Self>) -> Self {
    Self::Uf(FfUfCall::new(name, args))
  }
}

impl Add for FfExpr {
  type Output = Self;

  fn add(self, rhs: Self) -> Self::Output {
    Self::Add(Box::new(self), Box::new(rhs))
  }
}

impl Sub for FfExpr {
  type Output = Self;

  fn sub(self, rhs: Self) -> Self::Output {
    Self::Sub(Box::new(self), Box::new(rhs))
  }
}

impl Mul for FfExpr {
  type Output = Self;

  fn mul(self, rhs: Self) -> Self::Output {
    Self::Mul(Box::new(self), Box::new(rhs))
  }
}

impl Neg for FfExpr {
  type Output = Self;

  fn neg(self) -> Self::Output {
    Self::Neg(Box::new(self))
  }
}

/// A constraint in a finite-field arithmetic system.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FfConstraint {
  /// Field equality `lhs == rhs` in `F_p`.
  Eq { lhs: FfExpr, rhs: FfExpr },
  /// Field disequality `lhs != rhs` in `F_p`.
  Neq { lhs: FfExpr, rhs: FfExpr },
  /// Booleanity constraint `expr ∈ {0, 1}` (equivalent to `expr * (expr - 1) == 0`).
  Bool(FfExpr),
  /// Explicit compositional binding `output == call`.
  UfCall { output: String, call: FfUfCall },
  /// Unsigned `bits`-bit range constraint `0 <= var < 2^bits` (with `2^bits < p`).
  Range { var: FfExpr, bits: u16 },
  /// Exact unsigned `bits`-bit strict comparison:
  /// `0 <= a < 2^bits`, `0 <= b < 2^bits`, and `out == ite(a < b, 1, 0)`.
  LessThan {
    out: FfExpr,
    a: FfExpr,
    b: FfExpr,
    bits: u16,
  },
  /// Exact unsigned `bits`-bit non-wrapping Euclidean division and remainder
  /// (`2^(2 * bits) < p`): `0 <= a < 2^bits`, `1 <= b < 2^bits`,
  /// `quot == div(a, b)`, and `rem == mod(a, b)`.
  IntDivMod {
    quot: FfExpr,
    rem: FfExpr,
    a: FfExpr,
    b: FfExpr,
    bits: u16,
  },
}

impl FfConstraint {
  #[must_use]
  pub fn eq(lhs: FfExpr, rhs: FfExpr) -> Self {
    Self::Eq { lhs, rhs }
  }

  #[must_use]
  pub fn zero(expr: FfExpr) -> Self {
    Self::Eq {
      lhs: expr,
      rhs: FfExpr::Const(Integer::ZERO),
    }
  }

  #[must_use]
  pub fn neq(lhs: FfExpr, rhs: FfExpr) -> Self {
    Self::Neq { lhs, rhs }
  }

  #[must_use]
  pub fn boolean(expr: FfExpr) -> Self {
    Self::Bool(expr)
  }

  #[must_use]
  pub fn uf_call(output: impl Into<String>, name: impl Into<String>, args: Vec<FfExpr>) -> Self {
    Self::UfCall {
      output: output.into(),
      call: FfUfCall::new(name, args),
    }
  }

  #[must_use]
  pub const fn range(var: FfExpr, bits: u16) -> Self {
    Self::Range { var, bits }
  }

  #[must_use]
  pub const fn less_than(out: FfExpr, a: FfExpr, b: FfExpr, bits: u16) -> Self {
    Self::LessThan { out, a, b, bits }
  }

  #[must_use]
  pub const fn int_div_mod(quot: FfExpr, rem: FfExpr, a: FfExpr, b: FfExpr, bits: u16) -> Self {
    Self::IntDivMod { quot, rem, a, b, bits }
  }
}

/// A generic finite-field constraint system over `F_p` for Picus-style
/// uniqueness auditing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfConstraintSystem {
  /// Prime field modulus `p` (must be `>= 2`).
  pub modulus: Integer,
  /// Declared wires (public inputs, witnesses, and outputs).
  pub vars: Vec<FfVar>,
  /// Constraints over the declared wires.
  pub constraints: Vec<FfConstraint>,
}

impl FfConstraintSystem {
  #[must_use]
  pub fn new(modulus: impl Into<Integer>) -> Self {
    Self {
      modulus: modulus.into(),
      vars: Vec::new(),
      constraints: Vec::new(),
    }
  }

  pub fn add_public_input(&mut self, name: impl Into<String>) -> &mut Self {
    self.vars.push(FfVar::public_input(name));
    self
  }

  pub fn add_witness(&mut self, name: impl Into<String>) -> &mut Self {
    self.vars.push(FfVar::witness(name));
    self
  }

  pub fn add_output(&mut self, name: impl Into<String>) -> &mut Self {
    self.vars.push(FfVar::output(name));
    self
  }

  pub fn add_constraint(&mut self, constraint: FfConstraint) -> &mut Self {
    self.constraints.push(constraint);
    self
  }

  /// Whether any constraint references an uninterpreted sub-gadget function.
  #[must_use]
  pub fn has_uf(&self) -> bool {
    self.constraints.iter().any(constraint_has_uf)
  }

  /// Whether any constraint requires exact integer order (`Range`, `LessThan`,
  /// or `IntDivMod`), which must be solved in `QF_NIA` / `QF_UFNIA` rather than
  /// pure `QF_FF`.
  #[must_use]
  pub fn has_order_constraints(&self) -> bool {
    self.constraints.iter().any(|c| {
      matches!(
        c,
        FfConstraint::Range { .. } | FfConstraint::LessThan { .. } | FfConstraint::IntDivMod { .. }
      )
    })
  }
}

/// Verdict of a Picus-style uniqueness audit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditOutcome {
  /// `UNSAT`: outputs are uniquely determined by the public inputs.
  Unique,
  /// `SAT`: two satisfying executions share `public_inputs` yet produce
  /// different outputs (`output_a != output_b`).
  Underconstrained {
    public_inputs: BTreeMap<String, Integer>,
    witness_a: BTreeMap<String, Integer>,
    witness_b: BTreeMap<String, Integer>,
    output_a: BTreeMap<String, Integer>,
    output_b: BTreeMap<String, Integer>,
  },
  /// The solver returned `unknown` (e.g., timeout or incomplete decision
  /// procedure).
  Unknown(String),
}

/// Errors returned while validating or solving a uniqueness audit query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditError {
  /// The prime modulus is smaller than 2.
  InvalidModulus(Integer),
  /// A wire name was declared more than once.
  DuplicateVar(String),
  /// A constraint referenced an undeclared wire name.
  UnknownVar(String),
  /// The same uninterpreted function name was applied with different arities.
  InconsistentUfArity {
    name: String,
    expected: usize,
    found: usize,
  },
  /// No output variables were declared.
  NoOutputs,
  /// All declared circuit outputs are trivial constants (e.g., `WireId::ONE`),
  /// which would make output uniqueness vacuously `UNSAT`.
  TrivialConstantOutputs,
  /// A gate or constraint parameter is malformed or out of field bounds.
  InvalidConstraint(String),
  /// External solver invocation or model parsing failed.
  Solver(String),
}

impl fmt::Display for AuditError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::InvalidModulus(p) => write!(f, "invalid finite-field modulus {p}: expected integer >= 2"),
      Self::DuplicateVar(name) => write!(f, "duplicate finite-field variable `{name}`"),
      Self::UnknownVar(name) => write!(f, "undeclared finite-field variable `{name}`"),
      Self::InconsistentUfArity { name, expected, found } => {
        write!(
          f,
          "uninterpreted function `{name}` called with {found} args, previously {expected}"
        )
      },
      Self::NoOutputs => write!(
        f,
        "constraint system declares no output variables to check for uniqueness"
      ),
      Self::TrivialConstantOutputs => write!(
        f,
        "circuit outputs consist solely of trivial constants; use witness uniqueness auditing for assertion-style circuits"
      ),
      Self::InvalidConstraint(msg) => write!(f, "invalid finite-field constraint: {msg}"),
      Self::Solver(msg) => write!(f, "SMT solver error: {msg}"),
    }
  }
}

impl std::error::Error for AuditError {}

/// Validates `sys` and emits a self-contained SMT-LIB2 script encoding the
/// Picus-style uniqueness check.
///
/// * When `use_native_ff` is `true` and `sys` has no order constraints
///   (`Range`/`LessThan`), emits native finite-field SMT-LIB2 (`QF_FF` or
///   `QF_UFFF`).
/// * Otherwise emits the modular integer encoding (`QF_NIA` or `QF_UFNIA`)
///   with exact O(1) `0 <= x < 2^bits` range bounds and `ite(a < b, 1, 0)`
///   comparisons.
///
/// This function is pure and `wasm32`-safe.
///
/// # Errors
///
/// Returns [`AuditError`] if `sys` fails validation (modulus < 2, empty
/// outputs, duplicate/unknown vars, inconsistent UF arity, or invalid range
/// bit widths).
pub fn try_emit_uniqueness_smtlib(sys: &FfConstraintSystem, use_native_ff: bool) -> Result<String, AuditError> {
  validate(sys)?;
  Ok(emit_uniqueness_smtlib_unchecked(sys, use_native_ff))
}

fn emit_uniqueness_smtlib_unchecked(sys: &FfConstraintSystem, use_native_ff: bool) -> String {
  let effective_native_ff = use_native_ff && !sys.has_order_constraints();
  let encoded = encode_uniqueness(sys, effective_native_ff);
  let mut out = String::new();
  out.push_str("(set-option :produce-models true)\n");
  let _ = writeln!(out, "(set-logic {})", encoded.logic.smtlib_name());
  let mut emitter = Emitter::default();
  for &t in encoded.all_wire_terms() {
    emitter.ensure(&encoded.terms, t, &mut out);
  }
  for &a in &encoded.assertions {
    emitter.ensure(&encoded.terms, a, &mut out);
    let expr = emitter.expr(&encoded.terms, a);
    let _ = writeln!(out, "(assert {expr})");
  }
  out.push_str("(check-sat)\n");
  out
}

/// Emits a self-contained SMT-LIB2 script encoding the Picus-style uniqueness
/// check for `sys`. Prefer [`try_emit_uniqueness_smtlib`] to validate `sys`
/// before emission.
///
/// This function is pure and `wasm32`-safe.
#[must_use]
pub fn emit_uniqueness_smtlib(sys: &FfConstraintSystem, use_native_ff: bool) -> String {
  emit_uniqueness_smtlib_unchecked(sys, use_native_ff)
}

/// Parses a finite-field SMT-LIB2 literal (`#f<val>m<p>`, `#f-<val>m<p>`, or
/// `(as ff<val> (_ FiniteField <p>))`), normalizing the value into `[0, p)`.
#[must_use]
pub fn parse_ff_literal(text: &str) -> Option<(Integer, Integer)> {
  crate::model::parse_ff_literal(text)
}

/// Checks Picus-style output uniqueness of `sys`.
///
/// * If `sys` contains order constraints (`Range` / `LessThan`), automatically
///   uses `z3` with `QF_NIA` / `QF_UFNIA` so range and comparison semantics are
///   exact in O(1) for arbitrary bit widths.
/// * Otherwise, `solver = None` or `Some(SolverKind::Cvc5)` probes `cvc5` for
///   `CoCoALib` `QF_FF` support at runtime and falls back to `z3` if unavailable.
///
/// # Errors
///
/// Returns an [`AuditError`] if `sys` fails validation (invalid modulus,
/// duplicate/unknown variables, inconsistent UF arities, invalid range bits, or
/// no output wires) or if the external SMT solver cannot be started or returns
/// an error.
pub fn check_uniqueness(sys: &FfConstraintSystem, solver: Option<SolverKind>) -> Result<AuditOutcome, AuditError> {
  validate(sys)?;
  #[cfg(target_arch = "wasm32")]
  {
    let _ = solver;
    Err(AuditError::Solver(
      "external SMT solvers are unavailable on wasm32 targets".to_owned(),
    ))
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    if sys.has_order_constraints() {
      return run_uniqueness(sys, &SolverConfig::z3(), false);
    }
    let (config, use_native_ff) = match solver {
      None | Some(SolverKind::Cvc5) => {
        if has_default_cvc5_cocoa() {
          (SolverConfig::cvc5(), true)
        } else {
          (SolverConfig::z3(), false)
        }
      },
      Some(SolverKind::Z3) => (SolverConfig::z3(), false),
    };
    run_uniqueness(sys, &config, use_native_ff)
  }
}

/// Checks Picus-style output uniqueness using an explicit [`SolverConfig`].
///
/// If `sys` has order constraints (`Range` / `LessThan`) or `config.kind ==
/// SolverKind::Cvc5` without `CoCoALib`, automatically falls back to `z3`
/// (`QF_NIA` / `QF_UFNIA`) with the same timeout.
///
/// # Errors
///
/// Returns an [`AuditError`] if `sys` is invalid or solver execution fails.
pub fn check_uniqueness_with_config(
  sys: &FfConstraintSystem,
  config: &SolverConfig,
) -> Result<AuditOutcome, AuditError> {
  validate(sys)?;
  #[cfg(target_arch = "wasm32")]
  {
    let _ = config;
    Err(AuditError::Solver(
      "external SMT solvers are unavailable on wasm32 targets".to_owned(),
    ))
  }
  #[cfg(not(target_arch = "wasm32"))]
  {
    if sys.has_order_constraints() {
      let mut fallback = if config.kind == SolverKind::Z3 {
        config.clone()
      } else {
        let mut z3 = SolverConfig::z3();
        z3.timeout_ms = config.timeout_ms;
        z3
      };
      if fallback.timeout_ms == 0 {
        fallback.timeout_ms = config.timeout_ms;
      }
      return run_uniqueness(sys, &fallback, false);
    }
    match config.kind {
      SolverKind::Cvc5 => {
        if probe_cvc5_cocoa(config) {
          run_uniqueness(sys, config, true)
        } else {
          let mut fallback = SolverConfig::z3();
          fallback.timeout_ms = config.timeout_ms;
          run_uniqueness(sys, &fallback, false)
        }
      },
      SolverKind::Z3 => run_uniqueness(sys, config, false),
    }
  }
}

#[cfg(not(target_arch = "wasm32"))]
fn has_default_cvc5_cocoa() -> bool {
  static SUPPORTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
  *SUPPORTED.get_or_init(|| probe_cvc5_cocoa(&SolverConfig::cvc5()))
}

#[cfg(not(target_arch = "wasm32"))]
fn run_uniqueness(
  sys: &FfConstraintSystem,
  config: &SolverConfig,
  use_native_ff: bool,
) -> Result<AuditOutcome, AuditError> {
  let encoded = encode_uniqueness(sys, use_native_ff);
  let mut session = Session::start_with_logic(config, encoded.logic).map_err(AuditError::Solver)?;
  for &t in encoded.all_wire_terms() {
    session.ensure(&encoded.terms, t);
  }
  for &a in &encoded.assertions {
    session.assert(&encoded.terms, a);
  }
  match session.check() {
    Answer::Unsat => Ok(AuditOutcome::Unique),
    Answer::Unknown(reason) => Ok(AuditOutcome::Unknown(reason)),
    Answer::Error(msg) => Err(AuditError::Solver(msg)),
    Answer::Sat => {
      let public_inputs = read_wire_map(&mut session, &encoded.terms, &encoded.public_inputs, &sys.modulus)?;
      let witness_a = read_wire_map(&mut session, &encoded.terms, &encoded.witness_a, &sys.modulus)?;
      let witness_b = read_wire_map(&mut session, &encoded.terms, &encoded.witness_b, &sys.modulus)?;
      let output_a = read_wire_map(&mut session, &encoded.terms, &encoded.output_a, &sys.modulus)?;
      let output_b = read_wire_map(&mut session, &encoded.terms, &encoded.output_b, &sys.modulus)?;
      Ok(AuditOutcome::Underconstrained {
        public_inputs,
        witness_a,
        witness_b,
        output_a,
        output_b,
      })
    },
  }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_wire_map(
  session: &mut Session,
  terms: &Terms,
  wires: &[(String, TermId)],
  modulus: &Integer,
) -> Result<BTreeMap<String, Integer>, AuditError> {
  if wires.is_empty() {
    return Ok(BTreeMap::new());
  }
  let term_ids: Vec<TermId> = wires.iter().map(|(_, t)| *t).collect();
  let values = session.values(terms, &term_ids).map_err(AuditError::Solver)?;
  let mut out = BTreeMap::new();
  for ((name, _), sexp) in wires.iter().zip(values) {
    let elem = sexp
      .as_field_elem(modulus)
      .ok_or_else(|| AuditError::Solver(format!("unreadable field value for `{name}`: {}", sexp.text())))?;
    out.insert(name.clone(), elem);
  }
  Ok(out)
}

fn validate(sys: &FfConstraintSystem) -> Result<(), AuditError> {
  if sys.modulus < Integer::from(2) {
    return Err(AuditError::InvalidModulus(sys.modulus.clone()));
  }
  let mut declared = BTreeSet::new();
  let mut has_output = false;
  for var in &sys.vars {
    if !declared.insert(var.name.clone()) {
      return Err(AuditError::DuplicateVar(var.name.clone()));
    }
    if var.role == FfVarRole::Output {
      has_output = true;
    }
  }
  if !has_output {
    return Err(AuditError::NoOutputs);
  }
  let mut uf_arities: BTreeMap<String, usize> = BTreeMap::new();
  for c in &sys.constraints {
    validate_constraint(c, &sys.modulus, &declared, &mut uf_arities)?;
  }
  Ok(())
}

fn pow2_int(bits: u16) -> Integer {
  Integer::ONE.shift(&Integer::from(i64::from(bits)))
}

fn validate_constraint(
  c: &FfConstraint,
  modulus: &Integer,
  declared: &BTreeSet<String>,
  uf_arities: &mut BTreeMap<String, usize>,
) -> Result<(), AuditError> {
  match c {
    FfConstraint::Eq { lhs, rhs } | FfConstraint::Neq { lhs, rhs } => {
      validate_expr(lhs, declared, uf_arities)?;
      validate_expr(rhs, declared, uf_arities)
    },
    FfConstraint::Bool(e) => validate_expr(e, declared, uf_arities),
    FfConstraint::UfCall { output, call } => {
      if !declared.contains(output) {
        return Err(AuditError::UnknownVar(output.clone()));
      }
      validate_uf_call(call, declared, uf_arities)
    },
    FfConstraint::Range { var, bits } => {
      if *bits == 0 || pow2_int(*bits) >= *modulus {
        return Err(AuditError::InvalidConstraint(format!(
          "Range bit width {bits} is invalid for modulus {modulus} (requires 1 <= bits and 2^bits < p)"
        )));
      }
      validate_expr(var, declared, uf_arities)
    },
    FfConstraint::LessThan { out, a, b, bits } => {
      if *bits == 0 || pow2_int(bits.saturating_add(1)) > *modulus {
        return Err(AuditError::InvalidConstraint(format!(
          "LessThan bit width {bits} is invalid for modulus {modulus} (requires 1 <= bits and 2^(bits+1) <= p)"
        )));
      }
      validate_expr(out, declared, uf_arities)?;
      validate_expr(a, declared, uf_arities)?;
      validate_expr(b, declared, uf_arities)
    },
    FfConstraint::IntDivMod { quot, rem, a, b, bits } => {
      let doubled = bits.saturating_mul(2);
      if *bits == 0 || doubled > 512 || pow2_int(doubled) >= *modulus {
        return Err(AuditError::InvalidConstraint(format!(
          "IntDivMod bit width {bits} is invalid for modulus {modulus} (requires 1 <= bits and 2^(2*bits) < p)"
        )));
      }
      validate_expr(quot, declared, uf_arities)?;
      validate_expr(rem, declared, uf_arities)?;
      validate_expr(a, declared, uf_arities)?;
      validate_expr(b, declared, uf_arities)
    },
  }
}

fn validate_expr(
  expr: &FfExpr,
  declared: &BTreeSet<String>,
  uf_arities: &mut BTreeMap<String, usize>,
) -> Result<(), AuditError> {
  match expr {
    FfExpr::Const(_) => Ok(()),
    FfExpr::Var(name) => {
      if declared.contains(name) {
        Ok(())
      } else {
        Err(AuditError::UnknownVar(name.clone()))
      }
    },
    FfExpr::Add(a, b) | FfExpr::Sub(a, b) | FfExpr::Mul(a, b) => {
      validate_expr(a, declared, uf_arities)?;
      validate_expr(b, declared, uf_arities)
    },
    FfExpr::Neg(a) => validate_expr(a, declared, uf_arities),
    FfExpr::Uf(call) => validate_uf_call(call, declared, uf_arities),
  }
}

fn validate_uf_call(
  call: &FfUfCall,
  declared: &BTreeSet<String>,
  uf_arities: &mut BTreeMap<String, usize>,
) -> Result<(), AuditError> {
  let arity = call.args.len();
  if let Some(&expected) = uf_arities.get(&call.name) {
    if expected != arity {
      return Err(AuditError::InconsistentUfArity {
        name: call.name.clone(),
        expected,
        found: arity,
      });
    }
  } else {
    uf_arities.insert(call.name.clone(), arity);
  }
  for arg in &call.args {
    validate_expr(arg, declared, uf_arities)?;
  }
  Ok(())
}

fn constraint_has_uf(c: &FfConstraint) -> bool {
  match c {
    FfConstraint::Eq { lhs, rhs } | FfConstraint::Neq { lhs, rhs } => expr_has_uf(lhs) || expr_has_uf(rhs),
    FfConstraint::Bool(e) => expr_has_uf(e),
    FfConstraint::UfCall { .. } => true,
    FfConstraint::Range { var, .. } => expr_has_uf(var),
    FfConstraint::LessThan { out, a, b, .. } => expr_has_uf(out) || expr_has_uf(a) || expr_has_uf(b),
    FfConstraint::IntDivMod { quot, rem, a, b, .. } => {
      expr_has_uf(quot) || expr_has_uf(rem) || expr_has_uf(a) || expr_has_uf(b)
    },
  }
}

fn expr_has_uf(expr: &FfExpr) -> bool {
  match expr {
    FfExpr::Const(_) | FfExpr::Var(_) => false,
    FfExpr::Add(a, b) | FfExpr::Sub(a, b) | FfExpr::Mul(a, b) => expr_has_uf(a) || expr_has_uf(b),
    FfExpr::Neg(a) => expr_has_uf(a),
    FfExpr::Uf(_) => true,
  }
}

struct EncodedQuery {
  terms: Terms,
  logic: Logic,
  assertions: Vec<TermId>,
  #[cfg(not(target_arch = "wasm32"))]
  public_inputs: Vec<(String, TermId)>,
  #[cfg(not(target_arch = "wasm32"))]
  witness_a: Vec<(String, TermId)>,
  #[cfg(not(target_arch = "wasm32"))]
  witness_b: Vec<(String, TermId)>,
  #[cfg(not(target_arch = "wasm32"))]
  output_a: Vec<(String, TermId)>,
  #[cfg(not(target_arch = "wasm32"))]
  output_b: Vec<(String, TermId)>,
  wire_order: Vec<TermId>,
}

impl EncodedQuery {
  fn all_wire_terms(&self) -> &[TermId] {
    &self.wire_order
  }
}

struct Encoder {
  terms: Terms,
  modulus: Integer,
  use_native_ff: bool,
  wire_sort: Sort,
  used_symbols: BTreeSet<String>,
  uf_funs: BTreeMap<(String, usize), FunId>,
  bounded_terms: BTreeSet<TermId>,
  range_assertions: Vec<TermId>,
}

impl Encoder {
  fn new(modulus: Integer, use_native_ff: bool) -> Self {
    let wire_sort = if use_native_ff {
      Sort::Field(modulus.clone())
    } else {
      Sort::Int
    };
    Self {
      terms: Terms::default(),
      modulus,
      use_native_ff,
      wire_sort,
      used_symbols: BTreeSet::new(),
      uf_funs: BTreeMap::new(),
      bounded_terms: BTreeSet::new(),
      range_assertions: Vec::new(),
    }
  }

  fn alloc_symbol(&mut self, base: &str) -> String {
    let mut candidate = sanitize(base);
    if candidate.is_empty() || is_reserved_smt_symbol(&candidate) || candidate.starts_with(|c: char| c.is_ascii_digit())
    {
      candidate = format!("v_{candidate}");
    }
    if self.used_symbols.insert(candidate.clone()) {
      return candidate;
    }
    let mut suffix = 1usize;
    loop {
      let numbered = format!("{candidate}_{suffix}");
      if self.used_symbols.insert(numbered.clone()) {
        return numbered;
      }
      suffix += 1;
    }
  }

  fn declare_wire(&mut self, prefix: &str, name: &str) -> TermId {
    let sym = self.alloc_symbol(&format!("{prefix}_{name}"));
    let fun = self.terms.declare(&sym, Vec::new(), self.wire_sort.clone());
    let term = self.terms.app(fun, Vec::new());
    self.assert_range(term);
    term
  }

  fn declare_uf(&mut self, name: &str, arity: usize) -> FunId {
    let key = (name.to_owned(), arity);
    if let Some(&f) = self.uf_funs.get(&key) {
      return f;
    }
    let sym = self.alloc_symbol(name);
    let params = vec![self.wire_sort.clone(); arity];
    let fun = self.terms.declare(&sym, params, self.wire_sort.clone());
    self.uf_funs.insert(key, fun);
    fun
  }

  fn assert_range(&mut self, term: TermId) {
    if self.use_native_ff || !self.bounded_terms.insert(term) {
      return;
    }
    let zero = self.terms.small(0);
    let p = self.terms.int(self.modulus.clone());
    let lo = self.terms.le(zero, term);
    let hi = self.terms.lt(term, p);
    let both = self.terms.and(lo, hi);
    self.range_assertions.push(both);
  }

  fn field_const(&mut self, value: &Integer) -> TermId {
    let norm = if self.modulus.signum() > 0 {
      value.mod_floor(&self.modulus).unwrap_or_else(|| value.clone())
    } else {
      value.clone()
    };
    if self.use_native_ff {
      self.terms.ff(norm, self.modulus.clone())
    } else {
      self.terms.int(norm)
    }
  }

  fn encode_expr(&mut self, expr: &FfExpr, env: &mut BTreeMap<String, TermId>, copy_prefix: &str) -> TermId {
    match expr {
      FfExpr::Const(v) => self.field_const(v),
      FfExpr::Var(name) => {
        if let Some(&t) = env.get(name) {
          t
        } else {
          let t = self.declare_wire(copy_prefix, name);
          env.insert(name.clone(), t);
          t
        }
      },
      FfExpr::Add(a, b) => {
        let a = self.encode_expr(a, env, copy_prefix);
        let b = self.encode_expr(b, env, copy_prefix);
        if self.use_native_ff {
          self.terms.ff_add(a, b)
        } else {
          let sum = self.terms.add(a, b);
          let p = self.terms.int(self.modulus.clone());
          self.terms.rem(sum, p)
        }
      },
      FfExpr::Sub(a, b) => {
        let a = self.encode_expr(a, env, copy_prefix);
        let b = self.encode_expr(b, env, copy_prefix);
        if self.use_native_ff {
          self.terms.ff_sub(a, b)
        } else {
          let diff = self.terms.sub(a, b);
          let p = self.terms.int(self.modulus.clone());
          self.terms.rem(diff, p)
        }
      },
      FfExpr::Mul(a, b) => {
        let a = self.encode_expr(a, env, copy_prefix);
        let b = self.encode_expr(b, env, copy_prefix);
        if self.use_native_ff {
          self.terms.ff_mul(a, b)
        } else {
          let prod = self.terms.mul(a, b);
          let p = self.terms.int(self.modulus.clone());
          self.terms.rem(prod, p)
        }
      },
      FfExpr::Neg(a) => {
        let a = self.encode_expr(a, env, copy_prefix);
        if self.use_native_ff {
          self.terms.ff_neg(a)
        } else {
          let neg = self.terms.neg(a);
          let p = self.terms.int(self.modulus.clone());
          self.terms.rem(neg, p)
        }
      },
      FfExpr::Uf(call) => self.encode_uf_call(call, env, copy_prefix),
    }
  }

  fn encode_uf_call(&mut self, call: &FfUfCall, env: &mut BTreeMap<String, TermId>, copy_prefix: &str) -> TermId {
    let args: Vec<TermId> = call
      .args
      .iter()
      .map(|a| self.encode_expr(a, env, copy_prefix))
      .collect();
    let fun = self.declare_uf(&call.name, args.len());
    let app = self.terms.app(fun, args);
    // In QF_UFNIA fallback mode, bound UF outputs into [0, p) so they represent
    // canonical field elements just as in QF_UFFF.
    self.assert_range(app);
    app
  }

  fn encode_constraint(&mut self, c: &FfConstraint, env: &mut BTreeMap<String, TermId>, copy_prefix: &str) -> TermId {
    match c {
      FfConstraint::Eq { lhs, rhs } => {
        let l = self.encode_expr(lhs, env, copy_prefix);
        let r = self.encode_expr(rhs, env, copy_prefix);
        self.terms.eq(l, r)
      },
      FfConstraint::Neq { lhs, rhs } => {
        let l = self.encode_expr(lhs, env, copy_prefix);
        let r = self.encode_expr(rhs, env, copy_prefix);
        let eq = self.terms.eq(l, r);
        self.terms.not(eq)
      },
      FfConstraint::Bool(e) => {
        let v = self.encode_expr(e, env, copy_prefix);
        let zero = self.field_const(&Integer::ZERO);
        let one = self.field_const(&Integer::ONE);
        let is_zero = self.terms.eq(v, zero);
        let is_one = self.terms.eq(v, one);
        self.terms.or(is_zero, is_one)
      },
      FfConstraint::UfCall { output, call } => {
        let out_term = self.encode_expr(&FfExpr::Var(output.clone()), env, copy_prefix);
        let call_term = self.encode_uf_call(call, env, copy_prefix);
        self.terms.eq(out_term, call_term)
      },
      FfConstraint::Range { var, bits } => {
        let v = self.encode_expr(var, env, copy_prefix);
        let zero = self.terms.small(0);
        let bound = self.terms.int(pow2_int(*bits));
        let lo = self.terms.le(zero, v);
        let hi = self.terms.lt(v, bound);
        self.terms.and(lo, hi)
      },
      FfConstraint::LessThan { out, a, b, bits } => {
        let out_t = self.encode_expr(out, env, copy_prefix);
        let a_t = self.encode_expr(a, env, copy_prefix);
        let b_t = self.encode_expr(b, env, copy_prefix);
        let zero = self.terms.small(0);
        let one = self.terms.small(1);
        let bound = self.terms.int(pow2_int(*bits));
        let a_lo = self.terms.le(zero, a_t);
        let a_hi = self.terms.lt(a_t, bound);
        let b_lo = self.terms.le(zero, b_t);
        let b_hi = self.terms.lt(b_t, bound);
        let cmp = self.terms.lt(a_t, b_t);
        let expected = self.terms.ite(cmp, one, zero);
        let out_eq = self.terms.eq(out_t, expected);
        self.terms.and_all(&[a_lo, a_hi, b_lo, b_hi, out_eq])
      },
      FfConstraint::IntDivMod { quot, rem, a, b, bits } => {
        let q_t = self.encode_expr(quot, env, copy_prefix);
        let r_t = self.encode_expr(rem, env, copy_prefix);
        let a_t = self.encode_expr(a, env, copy_prefix);
        let b_t = self.encode_expr(b, env, copy_prefix);
        let zero = self.terms.small(0);
        let one = self.terms.small(1);
        let bound = self.terms.int(pow2_int(*bits));
        let a_lo = self.terms.le(zero, a_t);
        let a_hi = self.terms.lt(a_t, bound);
        let b_lo = self.terms.le(one, b_t);
        let b_hi = self.terms.lt(b_t, bound);
        let expected_q = self.terms.div(a_t, b_t);
        let expected_r = self.terms.rem(a_t, b_t);
        let q_eq = self.terms.eq(q_t, expected_q);
        let r_eq = self.terms.eq(r_t, expected_r);
        self.terms.and_all(&[a_lo, a_hi, b_lo, b_hi, q_eq, r_eq])
      },
    }
  }
}

fn encode_uniqueness(sys: &FfConstraintSystem, use_native_ff: bool) -> EncodedQuery {
  let effective_native_ff = use_native_ff && !sys.has_order_constraints();
  let effective_modulus = if sys.modulus < Integer::from(2) {
    Integer::from(2)
  } else {
    sys.modulus.clone()
  };
  let has_uf = sys.has_uf();
  let logic = match (effective_native_ff, has_uf) {
    (true, false) => Logic::QfFf,
    (true, true) => Logic::QfUfff,
    (false, false) => Logic::QfNia,
    (false, true) => Logic::QfUfnia,
  };
  let mut enc = Encoder::new(effective_modulus, effective_native_ff);
  let mut env_a = BTreeMap::new();
  let mut env_b = BTreeMap::new();
  #[cfg(not(target_arch = "wasm32"))]
  let mut public_inputs = Vec::new();
  #[cfg(not(target_arch = "wasm32"))]
  let mut witness_a = Vec::new();
  #[cfg(not(target_arch = "wasm32"))]
  let mut witness_b = Vec::new();
  let mut output_a = Vec::new();
  let mut output_b = Vec::new();
  let mut wire_order = Vec::new();

  for var in &sys.vars {
    match var.role {
      FfVarRole::PublicInput => {
        let t = enc.declare_wire("pub", &var.name);
        env_a.insert(var.name.clone(), t);
        env_b.insert(var.name.clone(), t);
        #[cfg(not(target_arch = "wasm32"))]
        public_inputs.push((var.name.clone(), t));
        wire_order.push(t);
      },
      FfVarRole::Witness => {
        let ta = enc.declare_wire("a", &var.name);
        let tb = enc.declare_wire("b", &var.name);
        env_a.insert(var.name.clone(), ta);
        env_b.insert(var.name.clone(), tb);
        #[cfg(not(target_arch = "wasm32"))]
        {
          witness_a.push((var.name.clone(), ta));
          witness_b.push((var.name.clone(), tb));
        }
        wire_order.push(ta);
        wire_order.push(tb);
      },
      FfVarRole::Output => {
        let ta = enc.declare_wire("a", &var.name);
        let tb = enc.declare_wire("b", &var.name);
        env_a.insert(var.name.clone(), ta);
        env_b.insert(var.name.clone(), tb);
        output_a.push((var.name.clone(), ta));
        output_b.push((var.name.clone(), tb));
        wire_order.push(ta);
        wire_order.push(tb);
      },
    }
  }

  let mut constraint_assertions = Vec::with_capacity(sys.constraints.len().saturating_mul(2).saturating_add(1));
  for c in &sys.constraints {
    let ca = enc.encode_constraint(c, &mut env_a, "a");
    constraint_assertions.push(ca);
  }
  for c in &sys.constraints {
    let cb = enc.encode_constraint(c, &mut env_b, "b");
    constraint_assertions.push(cb);
  }

  let diffs: Vec<TermId> = output_a
    .iter()
    .zip(&output_b)
    .map(|((_, a), (_, b))| {
      let eq = enc.terms.eq(*a, *b);
      enc.terms.not(eq)
    })
    .collect();
  let any_diff = enc.terms.or_all(&diffs);
  constraint_assertions.push(any_diff);

  let mut assertions = enc.range_assertions;
  assertions.extend(constraint_assertions);

  EncodedQuery {
    terms: enc.terms,
    logic,
    assertions,
    #[cfg(not(target_arch = "wasm32"))]
    public_inputs,
    #[cfg(not(target_arch = "wasm32"))]
    witness_a,
    #[cfg(not(target_arch = "wasm32"))]
    witness_b,
    #[cfg(not(target_arch = "wasm32"))]
    output_a,
    #[cfg(not(target_arch = "wasm32"))]
    output_b,
    wire_order,
  }
}

fn is_reserved_smt_symbol(name: &str) -> bool {
  matches!(
    name,
    "and"
      | "or"
      | "not"
      | "xor"
      | "ite"
      | "let"
      | "as"
      | "true"
      | "false"
      | "div"
      | "mod"
      | "abs"
      | "forall"
      | "exists"
      | "assert"
      | "check-sat"
      | "declare-fun"
      | "define-fun"
      | "ff.add"
      | "ff.mul"
      | "ff.neg"
      | "Int"
      | "Bool"
      | "String"
      | "Guard"
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  fn square_plus_one_circuit(modulus: i64) -> FfConstraintSystem {
    let mut sys = FfConstraintSystem::new(modulus);
    sys
      .add_public_input("x")
      .add_output("out")
      .add_constraint(FfConstraint::eq(
        FfExpr::var("out"),
        FfExpr::add(FfExpr::mul(FfExpr::var("x"), FfExpr::var("x")), FfExpr::constant(1)),
      ));
    sys
  }

  fn underconstrained_circuit(modulus: i64) -> FfConstraintSystem {
    let mut sys = FfConstraintSystem::new(modulus);
    sys
      .add_public_input("x")
      .add_witness("w")
      .add_output("out")
      .add_constraint(FfConstraint::eq(FfExpr::var("out"), FfExpr::var("w")));
    sys
  }

  fn compositional_poseidon_circuit(modulus: i64) -> FfConstraintSystem {
    let mut sys = FfConstraintSystem::new(modulus);
    sys
      .add_public_input("x")
      .add_public_input("k")
      .add_witness("h")
      .add_output("out")
      .add_constraint(FfConstraint::uf_call(
        "h",
        "poseidon_2",
        vec![FfExpr::var("x"), FfExpr::var("k")],
      ))
      .add_constraint(FfConstraint::eq(
        FfExpr::var("out"),
        FfExpr::add(FfExpr::var("h"), FfExpr::constant(3)),
      ));
    sys
  }

  fn solver_on_path(program: &str) -> bool {
    std::process::Command::new(program)
      .arg("--version")
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .status()
      .is_ok()
  }

  #[test]
  fn emits_valid_native_qf_ff_without_guard() {
    let sys = square_plus_one_circuit(17);
    let smt = emit_uniqueness_smtlib(&sys, true);
    assert!(smt.contains("(set-logic QF_FF)"), "missing QF_FF:\n{smt}");
    assert!(smt.contains("(_ FiniteField 17)"), "missing FiniteField sort:\n{smt}");
    assert!(smt.contains("ff.mul"), "missing ff.mul:\n{smt}");
    assert!(smt.contains("ff.add"), "missing ff.add:\n{smt}");
    assert!(smt.contains("#f1m17"), "missing #f1m17:\n{smt}");
    assert!(!smt.contains("Guard"), "unexpected Guard sort in QF_FF:\n{smt}");
    assert!(smt.contains("(check-sat)"), "missing check-sat:\n{smt}");
  }

  #[test]
  fn emits_valid_native_qf_ufff_with_poseidon_uf() {
    let sys = compositional_poseidon_circuit(17);
    let smt = emit_uniqueness_smtlib(&sys, true);
    assert!(smt.contains("(set-logic QF_UFFF)"), "missing QF_UFFF:\n{smt}");
    assert!(
      smt.contains("(declare-fun poseidon_2 ((_ FiniteField 17) (_ FiniteField 17)) (_ FiniteField 17))"),
      "missing compositional poseidon_2 declaration:\n{smt}"
    );
    assert!(smt.contains("#f3m17"), "missing #f3m17:\n{smt}");
    assert!(!smt.contains("Guard"), "unexpected Guard sort:\n{smt}");
  }

  #[test]
  fn emits_valid_qf_nia_and_qf_ufnia_modular_fallback() {
    let pure_sys = square_plus_one_circuit(17);
    let nia = emit_uniqueness_smtlib(&pure_sys, false);
    assert!(nia.contains("(set-logic QF_NIA)"), "missing QF_NIA:\n{nia}");
    assert!(nia.contains("(* pub_x pub_x)"), "missing mul:\n{nia}");
    assert!(nia.contains("(mod "), "missing modular reduction:\n{nia}");
    assert!(nia.contains("17)"), "missing modulus 17:\n{nia}");
    assert!(nia.contains("(<= 0 pub_x)"), "missing lower bound:\n{nia}");
    assert!(nia.contains("(< pub_x 17)"), "missing upper bound:\n{nia}");
    assert!(!nia.contains("FiniteField"), "unexpected FiniteField in QF_NIA:\n{nia}");
    assert!(!nia.contains("Guard"), "unexpected Guard sort:\n{nia}");

    let uf_sys = compositional_poseidon_circuit(17);
    let ufnia = emit_uniqueness_smtlib(&uf_sys, false);
    assert!(ufnia.contains("(set-logic QF_UFNIA)"), "missing QF_UFNIA:\n{ufnia}");
    assert!(
      ufnia.contains("(declare-fun poseidon_2 (Int Int) Int)"),
      "missing poseidon_2 UF declaration in QF_UFNIA:\n{ufnia}"
    );
    assert!(!ufnia.contains("Guard"), "unexpected Guard sort:\n{ufnia}");
  }

  #[test]
  fn emits_ff_neg_and_sub_in_native_ff() {
    let mut sys = FfConstraintSystem::new(17);
    sys
      .add_public_input("x")
      .add_public_input("y")
      .add_output("out")
      .add_constraint(FfConstraint::eq(
        FfExpr::var("out"),
        FfExpr::var("x") - FfExpr::var("y"),
      ));
    let smt = emit_uniqueness_smtlib(&sys, true);
    assert!(smt.contains("(set-logic QF_FF)"), "missing QF_FF:\n{smt}");
    assert!(smt.contains("ff.neg"), "missing ff.neg:\n{smt}");
    assert!(smt.contains("ff.add"), "missing ff.add:\n{smt}");
  }

  #[test]
  fn probe_cvc5_cocoa_handles_non_cvc5_and_missing_binary() {
    assert!(!probe_cvc5_cocoa(&SolverConfig::z3()));
    let mut missing = SolverConfig::cvc5();
    missing.program = std::path::PathBuf::from("nonexistent-cvc5-binary-for-probe-test");
    assert!(!probe_cvc5_cocoa(&missing));
  }

  #[test]
  fn validates_constraint_system_errors() {
    let mut bad_mod = FfConstraintSystem::new(1);
    bad_mod.add_output("out");
    assert_eq!(
      check_uniqueness(&bad_mod, Some(SolverKind::Z3)),
      Err(AuditError::InvalidModulus(Integer::ONE))
    );

    let mut dup = FfConstraintSystem::new(17);
    dup.add_public_input("x").add_output("x");
    assert_eq!(
      check_uniqueness(&dup, Some(SolverKind::Z3)),
      Err(AuditError::DuplicateVar("x".to_owned()))
    );

    let mut no_out = FfConstraintSystem::new(17);
    no_out.add_public_input("x");
    assert_eq!(
      check_uniqueness(&no_out, Some(SolverKind::Z3)),
      Err(AuditError::NoOutputs)
    );

    let mut unknown = FfConstraintSystem::new(17);
    unknown
      .add_output("out")
      .add_constraint(FfConstraint::eq(FfExpr::var("out"), FfExpr::var("ghost")));
    assert_eq!(
      check_uniqueness(&unknown, Some(SolverKind::Z3)),
      Err(AuditError::UnknownVar("ghost".to_owned()))
    );

    let mut bad_arity = FfConstraintSystem::new(17);
    bad_arity
      .add_public_input("x")
      .add_output("out")
      .add_constraint(FfConstraint::eq(
        FfExpr::var("out"),
        FfExpr::add(
          FfExpr::uf("poseidon", vec![FfExpr::var("x")]),
          FfExpr::uf("poseidon", vec![FfExpr::var("x"), FfExpr::constant(1)]),
        ),
      ));
    assert_eq!(
      check_uniqueness(&bad_arity, Some(SolverKind::Z3)),
      Err(AuditError::InconsistentUfArity {
        name: "poseidon".to_owned(),
        expected: 1,
        found: 2,
      })
    );
  }

  #[test]
  fn solver_proves_well_constrained_circuit_unique() {
    if !solver_on_path("z3") && !solver_on_path("cvc5") {
      return;
    }
    let sys = square_plus_one_circuit(17);
    let outcome = check_uniqueness(&sys, None);
    assert_eq!(outcome, Ok(AuditOutcome::Unique));
  }

  #[test]
  fn solver_catches_underconstrained_witness() {
    if !solver_on_path("z3") && !solver_on_path("cvc5") {
      return;
    }
    let sys = underconstrained_circuit(17);
    let outcome = check_uniqueness(&sys, None);
    match outcome {
      Ok(AuditOutcome::Underconstrained {
        public_inputs,
        witness_a,
        witness_b,
        output_a,
        output_b,
      }) => {
        assert!(public_inputs.contains_key("x"));
        assert_eq!(output_a.get("out"), witness_a.get("w"));
        assert_eq!(output_b.get("out"), witness_b.get("w"));
        assert_ne!(output_a.get("out"), output_b.get("out"));
        for val in output_a.values().chain(output_b.values()) {
          assert!(*val >= Integer::ZERO && *val < Integer::from(17));
        }
      },
      other => panic!("expected Underconstrained, got {other:?}"),
    }
  }

  #[test]
  fn solver_proves_compositional_poseidon_circuit_unique() {
    if !solver_on_path("z3") && !solver_on_path("cvc5") {
      return;
    }
    let sys = compositional_poseidon_circuit(17);
    let outcome = check_uniqueness(&sys, None);
    assert_eq!(outcome, Ok(AuditOutcome::Unique));

    // Requesting Cvc5 explicitly also succeeds (via native QF_UFFF if CoCoALib
    // is compiled in, or automatic Z3 QF_UFNIA fallback otherwise).
    if solver_on_path("z3") {
      assert_eq!(check_uniqueness(&sys, Some(SolverKind::Cvc5)), Ok(AuditOutcome::Unique));
    }

    // Conversely, if a Poseidon argument is an unconstrained witness, the
    // compositional checker must flag the circuit as underconstrained.
    let mut bad = FfConstraintSystem::new(17);
    bad
      .add_public_input("x")
      .add_witness("w")
      .add_output("out")
      .add_constraint(FfConstraint::uf_call(
        "out",
        "poseidon_2",
        vec![FfExpr::var("x"), FfExpr::var("w")],
      ));
    match check_uniqueness(&bad, None) {
      Ok(AuditOutcome::Underconstrained {
        witness_a,
        witness_b,
        output_a,
        output_b,
        ..
      }) => {
        assert_ne!(witness_a.get("w"), witness_b.get("w"));
        assert_ne!(output_a.get("out"), output_b.get("out"));
      },
      other => panic!("expected Underconstrained for unconstrained UF arg, got {other:?}"),
    }
  }

  #[test]
  fn solver_catches_underconstrained_boolean_and_proves_bn254_unique() {
    if !solver_on_path("z3") && !solver_on_path("cvc5") {
      return;
    }
    // Boolean witness `b in {0, 1}` with `out = b` is underconstrained:
    // counterexample must have `{0, 1}` outputs!
    let mut bool_sys = FfConstraintSystem::new(17);
    bool_sys
      .add_witness("b")
      .add_output("out")
      .add_constraint(FfConstraint::boolean(FfExpr::var("b")))
      .add_constraint(FfConstraint::eq(FfExpr::var("out"), FfExpr::var("b")));
    match check_uniqueness(&bool_sys, None) {
      Ok(AuditOutcome::Underconstrained { output_a, output_b, .. }) => {
        let a = output_a.get("out");
        let b = output_b.get("out");
        assert_ne!(a, b);
        assert!(a == Some(&Integer::ZERO) || a == Some(&Integer::ONE));
        assert!(b == Some(&Integer::ZERO) || b == Some(&Integer::ONE));
      },
      other => panic!("expected Underconstrained boolean counterexample, got {other:?}"),
    }

    // BN254 scalar field prime (254-bit).
    let Some(bn254) = Integer::parse("21888242871839275222246405745257275088548364400416034343698204186575808495617")
    else {
      panic!("valid BN254 prime");
    };
    let mut bn_sys = FfConstraintSystem::new(bn254);
    bn_sys
      .add_public_input("x")
      .add_output("out")
      .add_constraint(FfConstraint::eq(
        FfExpr::var("out"),
        FfExpr::add(FfExpr::mul(FfExpr::var("x"), FfExpr::var("x")), FfExpr::constant(1)),
      ));
    assert_eq!(check_uniqueness(&bn_sys, None), Ok(AuditOutcome::Unique));
  }

  #[test]
  fn try_emit_validates_and_encodes_exact_64bit_range_and_less_than() {
    let mut no_out = FfConstraintSystem::new(17);
    no_out.add_public_input("x");
    assert_eq!(try_emit_uniqueness_smtlib(&no_out, true), Err(AuditError::NoOutputs));

    let mut bad_mod = FfConstraintSystem::new(1);
    bad_mod.add_output("out");
    assert_eq!(
      try_emit_uniqueness_smtlib(&bad_mod, false),
      Err(AuditError::InvalidModulus(Integer::ONE))
    );

    let Some(bn254) = Integer::parse("21888242871839275222246405745257275088548364400416034343698204186575808495617")
    else {
      panic!("valid BN254 prime");
    };

    // 254-bit range check exceeds BN254 modulus -> rejected.
    let mut bad_bits = FfConstraintSystem::new(bn254.clone());
    bad_bits
      .add_public_input("x")
      .add_output("out")
      .add_constraint(FfConstraint::range(FfExpr::var("x"), 254))
      .add_constraint(FfConstraint::eq(FfExpr::var("out"), FfExpr::var("x")));
    assert!(matches!(
      try_emit_uniqueness_smtlib(&bad_bits, true),
      Err(AuditError::InvalidConstraint(_))
    ));

    // Exact 64-bit LessThan + 252-bit RangeCheck emit O(1) QF_NIA constraints!
    let mut sys = FfConstraintSystem::new(bn254);
    sys
      .add_public_input("a")
      .add_public_input("b")
      .add_output("out")
      .add_constraint(FfConstraint::range(FfExpr::var("a"), 252))
      .add_constraint(FfConstraint::less_than(
        FfExpr::var("out"),
        FfExpr::var("a"),
        FfExpr::var("b"),
        64,
      ));
    let Ok(smt) = try_emit_uniqueness_smtlib(&sys, true) else {
      panic!("expected valid SMT-LIB2 emission");
    };
    assert!(smt.contains("(set-logic QF_NIA)"), "expected QF_NIA:\n{smt}");
    assert!(smt.contains("18446744073709551616"), "expected 2^64 bound:\n{smt}");
    assert!(smt.contains("ite"), "expected exact ite comparison:\n{smt}");

    if solver_on_path("z3") {
      assert_eq!(check_uniqueness(&sys, None), Ok(AuditOutcome::Unique));
    }
  }
}

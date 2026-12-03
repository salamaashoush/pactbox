//! Non-forking, path-guarded Pact-to-[`CircuitIr`] lowerer.
//!
//! Threads a boolean `path_cond` wire (initialized to [`WireId::ONE`]) through
//! every control-flow construct (`if`, `and`, `or`) so:
//!
//! - Branches never fork; both sides of `(if c t e)` are lowered under
//!   `path_cond * c` and `path_cond * (1 - c)` and merged with [`Gate::Select`].
//! - Assertions `(enforce cond msg)` are guarded as
//!   `AssertEq(Select(path_cond, cond, 1), 1)`.
//! - Field division `(/ a b)` substitutes `b_safe = Select(path_cond, b, 1)` so
//!   untaken branches never fail invertibility.
//! - Ordered comparisons (`<`, `<=`, `>`, `>=`), `mod`, and bounded
//!   subtractions enforce explicit bit-width bounds (from `@model [(field-bits
//!   ...)]`, booleans, or small non-negative literals), emitting
//!   [`DIAG_ZK_UNBOUNDED`] when an operand lacks a known bit bound.

use std::collections::{BTreeMap, BTreeSet};

use kda_pact_ir::{
  Arg, Body, Builtin, ConstValue, Def, DefConst, Defun, Expr, ExprId, ExtType, Form, Literal, Module, Name, NameKind,
  Span,
};
use kda_pact_num::Integer;
use kda_pact_target::{
  DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_UNBOUNDED, DIAG_ZK_UNSUPPORTED_BUILTIN, ModuleMeta, TableAdt, TargetDiagnostic,
  ZK_MODULE_NAME, ZkFnMeta,
};
use kda_pact_value::{ModuleName, PactValue, PrimType, Type};

use crate::field::{POSEIDON_MAX_INPUTS, modulus_ref, reduce};
use crate::ir::{BoundedList, CircuitIr, FieldKind, Gate, WireId};

/// Default Merkle tree depth used by `zk.merkle-member` when neither
/// `@model [(circuit-bound { 'merkle-depth: D })]` nor a `HistoricMerkleTree`
/// table declares a depth.
pub const DEFAULT_MERKLE_DEPTH: u8 = 8;

/// Default maximum list capacity when no `(circuit-bound { 'max-list-len: N })`
/// is specified.
const DEFAULT_MAX_LIST_LEN: usize = 64;

/// Maximum inline call depth for intra-module helper functions.
const MAX_INLINE_DEPTH: usize = 32;

/// Canonical witness name for the sibling wire at `level` of the `call_index`-th
/// `zk.merkle-member` call in a lowered function.
#[must_use]
pub fn merkle_sibling_witness_name(call_index: usize, level: u8) -> String {
  format!("merkle_{call_index}_sibling_{level}")
}

/// Canonical witness name for the path-direction bit wire at `level` of the
/// `call_index`-th `zk.merkle-member` call in a lowered function.
#[must_use]
pub fn merkle_index_witness_name(call_index: usize, level: u8) -> String {
  format!("merkle_{call_index}_index_{level}")
}

/// Lowers a single `defun` named `fn_name` in `module` into a deterministic
/// [`CircuitIr`] over `field`.
///
/// # Errors
///
/// Returns one or more [`TargetDiagnostic`]s if the function does not exist or
/// contains unsupported operations, missing `field-bits` bounds, or invalid
/// ZK intrinsic invocations.
pub fn lower_function(
  module: &Module,
  meta: &ModuleMeta,
  fn_name: &str,
  field: FieldKind,
) -> Result<CircuitIr, Vec<TargetDiagnostic>> {
  let Some(defun) = module.defs.iter().find_map(|d| match d {
    Def::Defun(f) if f.spec.name.as_ref() == fn_name => Some(f),
    _ => None,
  }) else {
    return Err(vec![
      TargetDiagnostic::error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("function `{fn_name}` not found in module `{}`", module.name),
      )
      .with_span(module.span.clone()),
    ]);
  };

  let lowerer = Lowerer::new(module, meta, defun, field);
  lowerer.lower_entry()
}

/// Lowers all ZK entry functions in `module` into a deterministic map keyed by
/// function name.
///
/// If any `defun` is explicitly marked `@model [(zk)]`, all such functions are
/// lowered; otherwise every `defun` in `module` is lowered.
///
/// # Errors
///
/// Returns all accumulated [`TargetDiagnostic`]s if any target function fails
/// lowering.
pub fn lower_zk_module(
  module: &Module,
  meta: &ModuleMeta,
  field: FieldKind,
) -> Result<BTreeMap<String, CircuitIr>, Vec<TargetDiagnostic>> {
  let explicit_zk: Vec<&str> = module
    .defs
    .iter()
    .filter_map(|d| match d {
      Def::Defun(f)
        if meta.functions.get(f.spec.name.as_ref()).is_some_and(|m| m.is_zk)
          || module.extended.circuits.contains_key(f.spec.name.as_ref()) =>
      {
        Some(f.spec.name.as_ref())
      },
      _ => None,
    })
    .collect();

  let target_fns: Vec<&str> = if explicit_zk.is_empty() {
    module
      .defs
      .iter()
      .filter_map(|d| match d {
        Def::Defun(f) => Some(f.spec.name.as_ref()),
        _ => None,
      })
      .collect()
  } else {
    explicit_zk
  };

  let mut circuits = BTreeMap::new();
  let mut diags = Vec::new();
  for name in target_fns {
    match lower_function(module, meta, name, field) {
      Ok(circuit) => {
        circuits.insert(name.to_owned(), circuit);
      },
      Err(mut errs) => diags.append(&mut errs),
    }
  }
  if diags.is_empty() { Ok(circuits) } else { Err(diags) }
}

/// Scalar wire accompanied by static bit-width and booleanity metadata.
#[derive(Clone, Copy, Debug)]
struct WireInfo {
  wire: WireId,
  /// Known unsigned bit bound (`0 <= val < 2^bits`), if available.
  bits: Option<u16>,
  /// `true` if `bits` originated from an explicit `@model [(field-bits ...)]`
  /// annotation (triggers underflow range-checking on subtraction).
  explicit_bound: bool,
  /// `true` if the wire is guaranteed to be `0` or `1`.
  is_bool: bool,
}

impl WireInfo {
  const fn unbounded(wire: WireId) -> Self {
    Self {
      wire,
      bits: None,
      explicit_bound: false,
      is_bool: false,
    }
  }

  const fn boolean(wire: WireId) -> Self {
    Self {
      wire,
      bits: Some(1),
      explicit_bound: false,
      is_bool: true,
    }
  }

  const fn bounded(wire: WireId, bits: u16, explicit_bound: bool) -> Self {
    Self {
      wire,
      bits: Some(bits),
      explicit_bound,
      is_bool: bits == 1,
    }
  }
}

/// Bounded list value carrying per-element static metadata.
#[derive(Clone, Debug)]
struct ListVal {
  list: BoundedList,
  elem_bits: Vec<Option<u16>>,
  elem_explicit: Vec<bool>,
  elem_bool: Vec<bool>,
}

/// Compile-time lowered representation of a Pact expression.
#[derive(Clone, Debug)]
enum LowerVal<'a> {
  Wire(WireInfo),
  List(ListVal),
  Object(BTreeMap<String, LowerVal<'a>>),
  StringConst(String),
  Unit,
  Closure {
    body: &'a Body,
    arity: usize,
    expr: ExprId,
    captured: Vec<LowerVal<'a>>,
  },
  FnRef(String),
  ZkIntrinsic(&'static str),
}

impl LowerVal<'_> {
  const fn one() -> Self {
    Self::Wire(WireInfo::boolean(WireId::ONE))
  }
}

fn unwrap_defun_body(body: &Body) -> ExprId {
  match body.expr(body.root()) {
    Expr::Lam { body, .. } | Expr::Nullary(body) => *body,
    _ => body.root(),
  }
}

fn is_zk_module(module: &ModuleName) -> bool {
  module.namespace.is_none() && module.name.as_ref() == ZK_MODULE_NAME
}

const fn ext_unsigned_bits(ty: &ExtType) -> Option<u16> {
  match ty {
    ExtType::U8 => Some(8),
    ExtType::U16 => Some(16),
    ExtType::U32 => Some(32),
    ExtType::U64 => Some(64),
    ExtType::U128 => Some(128),
    _ => None,
  }
}

fn nonneg_literal_bits(n: &Integer, max_bits: u16) -> Option<u16> {
  if n.signum() < 0 {
    return None;
  }
  if n.is_zero() {
    return Some(1);
  }
  let bits = u16::try_from(n.bits()).ok()?;
  (bits <= max_bits).then_some(bits)
}

struct Lowerer<'a> {
  module: &'a Module,
  meta: &'a ModuleMeta,
  entry: &'a Defun,
  fn_meta: Option<&'a ZkFnMeta>,
  field: FieldKind,
  modulus: &'static Integer,
  circuit: CircuitIr,
  defuns: BTreeMap<String, &'a Defun>,
  consts: BTreeMap<String, &'a DefConst>,
  const_cache: BTreeMap<String, WireId>,
  public_names: BTreeSet<String>,
  witness_cache: BTreeMap<String, WireInfo>,
  evaluating_consts: BTreeSet<String>,
  range_checked: BTreeSet<(WireId, u16)>,
  bool_checked: BTreeSet<WireId>,
  merkle_calls: usize,
  inline_depth: usize,
  diags: Vec<TargetDiagnostic>,
}

impl<'a> Lowerer<'a> {
  fn new(module: &'a Module, meta: &'a ModuleMeta, entry: &'a Defun, field: FieldKind) -> Self {
    let fn_name = entry.spec.name.as_ref();
    let mut defuns = BTreeMap::new();
    let mut consts = BTreeMap::new();
    for def in &module.defs {
      match def {
        Def::Defun(d) => {
          defuns.insert(d.spec.name.to_string(), d);
        },
        Def::Const(c) => {
          consts.insert(c.spec.name.to_string(), c);
        },
        Def::Cap(_) | Def::Schema(_) | Def::Table(_) | Def::Pact(_) => {},
      }
    }
    let mut const_cache = BTreeMap::new();
    const_cache.insert("1".to_owned(), WireId::ONE);
    let mut bool_checked = BTreeSet::new();
    bool_checked.insert(WireId::ONE);

    Self {
      module,
      meta,
      entry,
      fn_meta: meta.functions.get(fn_name),
      field,
      modulus: modulus_ref(field),
      circuit: CircuitIr::new(fn_name, field),
      defuns,
      consts,
      const_cache,
      public_names: BTreeSet::new(),
      witness_cache: BTreeMap::new(),
      evaluating_consts: BTreeSet::new(),
      range_checked: BTreeSet::new(),
      bool_checked,
      merkle_calls: 0,
      inline_depth: 0,
      diags: Vec::new(),
    }
  }

  fn max_list_len(&self) -> usize {
    self
      .fn_meta
      .and_then(|m| m.circuit_bounds.as_ref())
      .and_then(|b| b.max_list_len)
      .map_or(DEFAULT_MAX_LIST_LEN, |n| {
        usize::try_from(n).unwrap_or(DEFAULT_MAX_LIST_LEN)
      })
  }

  fn resolve_merkle_depth(&mut self, span: &Span) -> Option<u8> {
    if let Some(bounds) = self.fn_meta.and_then(|m| m.circuit_bounds.as_ref()) {
      for key in ["merkle-depth", "merkle_depth", "depth"] {
        if let Some(&d) = bounds.custom.get(key) {
          if (1..=64).contains(&d)
            && let Ok(depth) = u8::try_from(d)
          {
            return Some(depth);
          }
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("invalid `circuit-bound` Merkle depth `{d}`: expected 1..=64"),
            span,
          );
          return None;
        }
      }
    }
    let mut tree_depths = BTreeSet::new();
    for table in self.meta.tables.values() {
      if let Some(TableAdt::HistoricMerkleTree { depth }) = table.adt {
        tree_depths.insert(depth);
      }
    }
    match tree_depths.len() {
      0 => Some(DEFAULT_MERKLE_DEPTH),
      1 => tree_depths.into_iter().next(),
      _ => {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          "ambiguous Merkle tree depth: module declares multiple HistoricMerkleTree tables with distinct depths; specify `@model [(circuit-bound { 'merkle-depth: D })]` on this function",
          span,
        );
        None
      },
    }
  }

  fn emit_error(&mut self, code: &'static str, msg: impl Into<String>, span: &Span) {
    self
      .diags
      .push(TargetDiagnostic::error(code, msg).with_span(span.clone()));
  }

  fn emit_unbounded(&mut self, msg: impl Into<String>, span: &Span, hint: impl Into<String>) {
    self.diags.push(
      TargetDiagnostic::error(DIAG_ZK_UNBOUNDED, msg)
        .with_span(span.clone())
        .with_hint(hint),
    );
  }

  fn const_wire(&mut self, val: &Integer) -> WireInfo {
    let reduced = reduce(val, self.modulus);
    let key = reduced.to_string();
    let wire = if let Some(&w) = self.const_cache.get(&key) {
      w
    } else {
      let w = self.circuit.alloc_wire();
      self.circuit.push_gate(Gate::Const {
        out: w,
        value: key.clone(),
      });
      self.const_cache.insert(key, w);
      w
    };
    if reduced.is_zero() || reduced == Integer::ONE {
      self.bool_checked.insert(wire);
      WireInfo::boolean(wire)
    } else {
      let bits = nonneg_literal_bits(val, self.field.max_cmp_bits());
      WireInfo {
        wire,
        bits,
        explicit_bound: false,
        is_bool: false,
      }
    }
  }

  fn zero_wire(&mut self) -> WireId {
    self.const_wire(&Integer::ZERO).wire
  }

  fn ensure_bool(&mut self, info: WireInfo) -> WireInfo {
    if !info.is_bool && !self.bool_checked.contains(&info.wire) {
      self.circuit.push_gate(Gate::AssertBool { x: info.wire });
      self.bool_checked.insert(info.wire);
    }
    WireInfo::boolean(info.wire)
  }

  fn ensure_range(&mut self, wire: WireId, bits: u16, span: &Span) {
    let max_bits = self.field.max_range_bits();
    if bits == 0 || bits > max_bits {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("bit width {bits} is outside supported range 1..={max_bits}"),
        span,
      );
      return;
    }
    if self.range_checked.insert((wire, bits)) {
      self.circuit.push_gate(Gate::RangeCheck { x: wire, bits });
    }
  }

  fn emit_add(&mut self, a: WireId, b: WireId) -> WireId {
    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Add { out, a, b });
    out
  }

  fn emit_sub(&mut self, a: WireId, b: WireId) -> WireId {
    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Sub { out, a, b });
    out
  }

  fn emit_mul(&mut self, a: WireId, b: WireId) -> WireId {
    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Mul { out, a, b });
    out
  }

  fn emit_select(&mut self, cond: WireId, when_true: WireId, when_false: WireId) -> WireId {
    if cond == WireId::ONE {
      return when_true;
    }
    if when_true == when_false {
      return when_true;
    }
    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Select {
      out,
      cond,
      when_true,
      when_false,
    });
    out
  }

  fn combine_path(&mut self, path_cond: WireId, cond: WireId) -> WireId {
    if path_cond == WireId::ONE {
      cond
    } else if cond == WireId::ONE {
      path_cond
    } else {
      let out = self.emit_mul(path_cond, cond);
      self.bool_checked.insert(out);
      out
    }
  }

  fn lower_entry(mut self) -> Result<CircuitIr, Vec<TargetDiagnostic>> {
    let locals = self.init_entry_params();
    let root = unwrap_defun_body(&self.entry.body);
    let result = self.lower_expr(&self.entry.body, root, &locals, WireId::ONE);
    if let Some(val) = result {
      self.collect_outputs(&val);
    }
    if self.diags.is_empty() {
      Ok(self.circuit)
    } else {
      Err(self.diags)
    }
  }

  fn init_entry_params(&mut self) -> Vec<LowerVal<'a>> {
    let mut locals = Vec::with_capacity(self.entry.args.len());
    for arg in &self.entry.args {
      let val = self.alloc_param(arg);
      locals.push(val);
    }
    locals
  }

  fn alloc_param(&mut self, arg: &Arg) -> LowerVal<'a> {
    let name = arg.name.as_ref();
    let entry_name = self.entry.spec.name.as_ref();
    let is_witness = self.fn_meta.is_some_and(|m| m.witness_params.contains(name))
      || self
        .module
        .extended
        .circuits
        .get(entry_name)
        .is_some_and(|c| c.witness_params.iter().any(|w| w.as_ref() == name));
    let param_ext_ty = self
      .module
      .extended
      .fn_types
      .get(entry_name)
      .and_then(|ft| ft.params.iter().find(|(p, _)| p.as_ref() == name))
      .and_then(|(_, ty)| ty.as_ref());

    if let Some(ExtType::Vec(len, elem_ty)) = param_ext_ty {
      return self.alloc_vec_param(name, *len, elem_ty, is_witness, &arg.span);
    }

    if matches!(&arg.ty, Some(Type::List(_))) {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "list parameter `{name}` is not supported as a ZK circuit entry parameter; pass fixed scalar parameters, a fixed-length `(vec N T)`, or an object schema"
        ),
        &arg.span,
      );
      return LowerVal::Unit;
    }

    if let Some(Type::Object(schema)) = &arg.ty {
      let schema_meta = self.meta.schemas.get(schema.name.name.as_ref());
      let mut fields = BTreeMap::new();
      for (field, field_ty) in &schema.fields {
        let field_name = field.0.as_ref();
        let full_name = format!("{name}.{field_name}");
        let field_priv = is_witness || schema_meta.is_some_and(|sm| sm.is_field_private(field_name));
        let field_ext_ty = self
          .module
          .extended
          .schema_field_types
          .get(&(schema.name.name.clone(), field.0.clone()));
        if let Some(ExtType::Vec(len, elem_ty)) = field_ext_ty {
          let vec_val = self.alloc_vec_param(&full_name, *len, elem_ty, field_priv, &arg.span);
          fields.insert(field_name.to_owned(), vec_val);
          continue;
        }
        if matches!(field_ty, Type::List(_)) {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("list field `{full_name}` is not supported in ZK circuit object parameters"),
            &arg.span,
          );
          continue;
        }
        let explicit_bits = schema_meta
          .and_then(|sm| sm.field_bits.get(field_name).copied().or(sm.default_field_bits))
          .or_else(|| field_ext_ty.and_then(ext_unsigned_bits))
          .or_else(|| self.fn_meta.and_then(|fm| fm.field_bits.get(&full_name).copied()))
          .or_else(|| self.fn_meta.and_then(|fm| fm.default_field_bits));
        let is_bool = matches!(field_ty, Type::Prim(PrimType::Bool));
        let wire_info = self.alloc_input_wire(&full_name, field_priv, explicit_bits, is_bool, &arg.span);
        fields.insert(field_name.to_owned(), LowerVal::Wire(wire_info));
      }
      return LowerVal::Object(fields);
    }

    let explicit_bits = self
      .fn_meta
      .and_then(|m| m.field_bits.get(name).copied().or(m.default_field_bits))
      .or_else(|| param_ext_ty.and_then(ext_unsigned_bits));
    let is_bool = matches!(&arg.ty, Some(Type::Prim(PrimType::Bool)));
    let wire_info = self.alloc_input_wire(name, is_witness, explicit_bits, is_bool, &arg.span);
    LowerVal::Wire(wire_info)
  }

  fn alloc_vec_param(
    &mut self,
    name: &str,
    len: u32,
    elem_ty: &ExtType,
    is_witness: bool,
    span: &Span,
  ) -> LowerVal<'a> {
    let max_len = self.max_list_len();
    let len_usize = usize::try_from(len).unwrap_or(usize::MAX);
    if len_usize > max_len {
      self.emit_unbounded(
        format!("fixed-length vector parameter `{name}` of length {len} exceeds circuit bound {max_len}"),
        span,
        "increase `(circuit-bound { 'max-list-len: N })` in this function's `@model`",
      );
      return LowerVal::Unit;
    }
    if matches!(
      elem_ty,
      ExtType::Vec(..)
        | ExtType::List(_)
        | ExtType::Object(_)
        | ExtType::AnyObject
        | ExtType::Maybe(_)
        | ExtType::Either(..)
        | ExtType::JubjubPoint
    ) {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "nested or composite element type in fixed-length vector parameter `{name}` is not supported in ZK circuits"
        ),
        span,
      );
      return LowerVal::Unit;
    }

    let elem_is_bool = matches!(elem_ty, ExtType::Prim(PrimType::Bool));
    let elem_bits = ext_unsigned_bits(elem_ty).or_else(|| {
      self
        .fn_meta
        .and_then(|m| m.field_bits.get(name).copied().or(m.default_field_bits))
    });

    let mut elems = Vec::with_capacity(len_usize);
    let mut elem_bits_vec = Vec::with_capacity(len_usize);
    let mut elem_explicit = Vec::with_capacity(len_usize);
    let mut elem_bool = Vec::with_capacity(len_usize);
    for i in 0..len_usize {
      let elem_name = format!("{name}[{i}]");
      let info = self.alloc_input_wire(&elem_name, is_witness, elem_bits, elem_is_bool, span);
      elems.push(info.wire);
      elem_bits_vec.push(info.bits);
      elem_explicit.push(info.explicit_bound);
      elem_bool.push(info.is_bool);
    }

    LowerVal::List(ListVal {
      list: BoundedList::all_valid(elems),
      elem_bits: elem_bits_vec,
      elem_explicit,
      elem_bool,
    })
  }

  fn alloc_input_wire(
    &mut self,
    name: &str,
    is_witness: bool,
    explicit_bits: Option<u16>,
    is_bool: bool,
    span: &Span,
  ) -> WireInfo {
    if is_witness {
      if self.public_names.contains(name) {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("witness `{name}` collides with public input `{name}`"),
          span,
        );
        return WireInfo::unbounded(self.zero_wire());
      }
      if let Some(&cached) = self.witness_cache.get(name) {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("duplicate witness input `{name}`"),
          span,
        );
        return cached;
      }
    } else if self.witness_cache.contains_key(name) || !self.public_names.insert(name.to_owned()) {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("public input `{name}` collides with an existing input name"),
        span,
      );
      return WireInfo::unbounded(self.zero_wire());
    }

    let bits = if is_bool { Some(1) } else { explicit_bits };
    let wire = if is_witness {
      self.circuit.add_witness(name, bits)
    } else {
      self.circuit.add_public_input(name, bits)
    };
    let info = if is_bool {
      self.circuit.push_gate(Gate::AssertBool { x: wire });
      self.bool_checked.insert(wire);
      WireInfo::boolean(wire)
    } else if let Some(b) = explicit_bits {
      self.ensure_range(wire, b, span);
      WireInfo::bounded(wire, b, true)
    } else {
      WireInfo::unbounded(wire)
    };
    if is_witness {
      self.witness_cache.insert(name.to_owned(), info);
    }
    info
  }

  fn collect_disclosed(&mut self, val: &LowerVal<'_>) {
    match val {
      LowerVal::Wire(info) => self.circuit.disclosed.push(info.wire),
      LowerVal::List(lv) => {
        self.circuit.disclosed.extend_from_slice(&lv.list.elems);
        if lv.list.valid.iter().any(|&v| v != WireId::ONE) {
          self.circuit.disclosed.extend_from_slice(&lv.list.valid);
        }
      },
      LowerVal::Object(fields) => {
        for v in fields.values() {
          self.collect_disclosed(v);
        }
      },
      LowerVal::StringConst(_)
      | LowerVal::Unit
      | LowerVal::Closure { .. }
      | LowerVal::FnRef(_)
      | LowerVal::ZkIntrinsic(_) => {},
    }
  }

  fn collect_outputs(&mut self, val: &LowerVal<'_>) {
    match val {
      LowerVal::Wire(info) => self.circuit.outputs.push(info.wire),
      LowerVal::List(lv) => {
        self.circuit.outputs.extend_from_slice(&lv.list.elems);
        if lv.list.valid.iter().any(|&v| v != WireId::ONE) {
          self.circuit.outputs.extend_from_slice(&lv.list.valid);
        }
      },
      LowerVal::Object(fields) => {
        for v in fields.values() {
          self.collect_outputs(v);
        }
      },
      LowerVal::StringConst(_)
      | LowerVal::Unit
      | LowerVal::Closure { .. }
      | LowerVal::FnRef(_)
      | LowerVal::ZkIntrinsic(_) => {},
    }
  }

  fn require_wire(&mut self, val: &LowerVal<'_>, context: &str, span: &Span) -> Option<WireInfo> {
    if let LowerVal::Wire(info) = val {
      Some(*info)
    } else {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("expected scalar field value in {context}"),
        span,
      );
      None
    }
  }

  fn require_list(&mut self, val: LowerVal<'a>, context: &str, span: &Span) -> Option<ListVal> {
    if let LowerVal::List(lv) = val {
      Some(lv)
    } else {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("expected list value in {context}"),
        span,
      );
      None
    }
  }

  fn lower_expr(
    &mut self,
    body: &'a Body,
    id: ExprId,
    locals: &[LowerVal<'a>],
    path_cond: WireId,
  ) -> Option<LowerVal<'a>> {
    let span = body.span(id);
    match body.expr(id) {
      Expr::Const(lit) => self.lower_literal(lit, span),
      Expr::Value(val) => self.lower_pact_value(val, span),
      Expr::Var(name) => self.lower_var(name, locals, path_cond, span),
      Expr::Let { value, body: inner, .. } => {
        let bound = self.lower_expr(body, *value, locals, path_cond)?;
        let mut next_locals = locals.to_vec();
        next_locals.push(bound);
        self.lower_expr(body, *inner, &next_locals, path_cond)
      },
      Expr::Sequence(first, second) => {
        let _ = self.lower_expr(body, *first, locals, path_cond);
        self.lower_expr(body, *second, locals, path_cond)
      },
      Expr::Lam { args, body: inner } => Some(LowerVal::Closure {
        body,
        arity: args.len(),
        expr: *inner,
        captured: locals.to_vec(),
      }),
      Expr::Nullary(inner) => Some(LowerVal::Closure {
        body,
        arity: 0,
        expr: *inner,
        captured: locals.to_vec(),
      }),
      Expr::List(items) => self.lower_list_literal(body, items, locals, path_cond, span),
      Expr::Object(entries) => {
        let mut fields = BTreeMap::new();
        for (field, expr_id) in entries {
          let v = self.lower_expr(body, *expr_id, locals, path_cond)?;
          fields.insert(field.0.to_string(), v);
        }
        Some(LowerVal::Object(fields))
      },
      Expr::Form(form) => self.lower_form(body, form, locals, path_cond, span),
      Expr::App { func, args } => self.lower_app(body, *func, args, locals, path_cond, span),
      Expr::Builtin(b) => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!(
            "unapplied builtin `{}` cannot be represented as a circuit value",
            b.name()
          ),
          span,
        );
        None
      },
      Expr::HostNative(_) => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          "REPL host natives are not supported in ZK circuits",
          span,
        );
        None
      },
    }
  }

  fn lower_literal(&mut self, lit: &Literal, span: &Span) -> Option<LowerVal<'a>> {
    match lit {
      Literal::Integer(n) => Some(LowerVal::Wire(self.const_wire(n))),
      Literal::Bool(true) => Some(LowerVal::one()),
      Literal::Bool(false) => {
        let z = self.zero_wire();
        Some(LowerVal::Wire(WireInfo::boolean(z)))
      },
      Literal::String(s) => Some(LowerVal::StringConst(s.to_string())),
      Literal::Unit => Some(LowerVal::Unit),
      Literal::Decimal(_) => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          "decimal literals are not supported in prime-field ZK circuits; use scaled integers",
          span,
        );
        None
      },
    }
  }

  fn lower_pact_value(&mut self, val: &PactValue, span: &Span) -> Option<LowerVal<'a>> {
    match val {
      PactValue::Integer(n) => Some(LowerVal::Wire(self.const_wire(n))),
      PactValue::Bool(true) => Some(LowerVal::one()),
      PactValue::Bool(false) => Some(LowerVal::Wire(WireInfo::boolean(self.zero_wire()))),
      PactValue::String(s) => Some(LowerVal::StringConst(s.to_string())),
      PactValue::Unit => Some(LowerVal::Unit),
      PactValue::List(items) => {
        let mut elems = Vec::with_capacity(items.len());
        let mut elem_bits = Vec::with_capacity(items.len());
        let mut elem_explicit = Vec::with_capacity(items.len());
        let mut elem_bool = Vec::with_capacity(items.len());
        for item in items.iter() {
          let lowered = self.lower_pact_value(item, span)?;
          let w = self.require_wire(&lowered, "constant list", span)?;
          elems.push(w.wire);
          elem_bits.push(w.bits);
          elem_explicit.push(w.explicit_bound);
          elem_bool.push(w.is_bool);
        }
        Some(LowerVal::List(ListVal {
          list: BoundedList::all_valid(elems),
          elem_bits,
          elem_explicit,
          elem_bool,
        }))
      },
      PactValue::Object(obj) => {
        let mut fields = BTreeMap::new();
        for (k, v) in obj.iter() {
          fields.insert(k.0.to_string(), self.lower_pact_value(v, span)?);
        }
        Some(LowerVal::Object(fields))
      },
      _ => {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          "unsupported constant value in ZK circuit",
          span,
        );
        None
      },
    }
  }

  fn lower_var(
    &mut self,
    name: &Name,
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    match &name.kind {
      NameKind::Bound(idx) => {
        let pos = locals.len().checked_sub((*idx as usize) + 1);
        if let Some(val) = pos.and_then(|i| locals.get(i)) {
          Some(val.clone())
        } else {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("unbound local variable `{}`", name.text),
            span,
          );
          None
        }
      },
      NameKind::TopLevel(module_name, _) => {
        if is_zk_module(module_name) {
          let intrinsic = match name.text.as_ref() {
            "witness" => "witness",
            "disclose" => "disclose",
            "checkpoint" => "checkpoint",
            "commit" => "commit",
            "persistent-hash" => "persistent-hash",
            "transient-hash" => "transient-hash",
            "merkle-member" => "merkle-member",
            other => {
              self.emit_error(
                DIAG_ZK_UNSUPPORTED_BUILTIN,
                format!("unknown `zk.{other}` intrinsic"),
                span,
              );
              return None;
            },
          };
          return Some(LowerVal::ZkIntrinsic(intrinsic));
        }
        if module_name == &self.module.name {
          if let Some(&defconst) = self.consts.get(name.text.as_ref()) {
            return match &defconst.value {
              ConstValue::Value(v) => self.lower_pact_value(v, span),
              ConstValue::Term(const_body) => {
                let const_name = name.text.to_string();
                if self.inline_depth >= MAX_INLINE_DEPTH || !self.evaluating_consts.insert(const_name.clone()) {
                  self.emit_unbounded(
                    format!("constant `{const_name}` evaluation exceeded recursion depth or formed a cycle"),
                    span,
                    "eliminate cyclic or deeply nested defconst definitions",
                  );
                  return None;
                }
                self.inline_depth += 1;
                let res = self.lower_expr(const_body, const_body.root(), &[], path_cond);
                self.inline_depth -= 1;
                self.evaluating_consts.remove(&const_name);
                res
              },
            };
          }
          if self.defuns.contains_key(name.text.as_ref()) {
            return Some(LowerVal::FnRef(name.text.to_string()));
          }
        }
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "unsupported external reference `{}.{}` in ZK circuit",
            module_name, name.text
          ),
          span,
        );
        None
      },
      NameKind::ModRef(..) | NameKind::Dynamic { .. } => {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "module references and dynamic dispatch (`{}`) are not supported in ZK circuits",
            name.text
          ),
          span,
        );
        None
      },
    }
  }

  fn lower_list_literal(
    &mut self,
    body: &'a Body,
    items: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let max_len = self.max_list_len();
    if items.len() > max_len {
      self.emit_unbounded(
        format!("list length {} exceeds circuit bound {max_len}", items.len()),
        span,
        "increase `(circuit-bound { 'max-list-len: N })` in this function's `@model`",
      );
      return None;
    }
    let mut elems = Vec::with_capacity(items.len());
    let mut elem_bits = Vec::with_capacity(items.len());
    let mut elem_explicit = Vec::with_capacity(items.len());
    let mut elem_bool = Vec::with_capacity(items.len());
    for &item_id in items {
      let val = self.lower_expr(body, item_id, locals, path_cond)?;
      let info = self.require_wire(&val, "list element", body.span(item_id))?;
      elems.push(info.wire);
      elem_bits.push(info.bits);
      elem_explicit.push(info.explicit_bound);
      elem_bool.push(info.is_bool);
    }
    Some(LowerVal::List(ListVal {
      list: BoundedList::all_valid(elems),
      elem_bits,
      elem_explicit,
      elem_bool,
    }))
  }

  fn lower_form(
    &mut self,
    body: &'a Body,
    form: &Form,
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    match *form {
      Form::If(cond_e, then_e, else_e) => {
        let cond_val = self.lower_expr(body, cond_e, locals, path_cond)?;
        let cond_wire = self.require_wire(&cond_val, "`if` condition", body.span(cond_e))?;
        let cond_bool = self.ensure_bool(cond_wire);
        let not_cond = self.emit_sub(WireId::ONE, cond_bool.wire);
        self.bool_checked.insert(not_cond);

        let then_path = self.combine_path(path_cond, cond_bool.wire);
        let else_path = self.combine_path(path_cond, not_cond);

        let then_val = self.lower_expr(body, then_e, locals, then_path)?;
        let else_val = self.lower_expr(body, else_e, locals, else_path)?;
        self.select_val(cond_bool.wire, then_val, else_val, span)
      },
      Form::And(a_e, b_e) => {
        let a_val = self.lower_expr(body, a_e, locals, path_cond)?;
        let a_wire = self.require_wire(&a_val, "`and` left operand", body.span(a_e))?;
        let a_bool = self.ensure_bool(a_wire);

        let b_path = self.combine_path(path_cond, a_bool.wire);
        let b_val = self.lower_expr(body, b_e, locals, b_path)?;
        let b_wire = self.require_wire(&b_val, "`and` right operand", body.span(b_e))?;
        let b_bool = self.ensure_bool(b_wire);

        let out = self.emit_mul(a_bool.wire, b_bool.wire);
        self.bool_checked.insert(out);
        Some(LowerVal::Wire(WireInfo::boolean(out)))
      },
      Form::Or(a_e, b_e) => {
        let a_val = self.lower_expr(body, a_e, locals, path_cond)?;
        let a_wire = self.require_wire(&a_val, "`or` left operand", body.span(a_e))?;
        let a_bool = self.ensure_bool(a_wire);

        let not_a = self.emit_sub(WireId::ONE, a_bool.wire);
        self.bool_checked.insert(not_a);
        let b_path = self.combine_path(path_cond, not_a);
        let b_val = self.lower_expr(body, b_e, locals, b_path)?;
        let b_wire = self.require_wire(&b_val, "`or` right operand", body.span(b_e))?;
        let b_bool = self.ensure_bool(b_wire);

        // a + b - a * b
        let sum = self.emit_add(a_bool.wire, b_bool.wire);
        let prod = self.emit_mul(a_bool.wire, b_bool.wire);
        let out = self.emit_sub(sum, prod);
        self.bool_checked.insert(out);
        Some(LowerVal::Wire(WireInfo::boolean(out)))
      },
      Form::Enforce(test_e, _msg_e) => {
        let test_val = self.lower_expr(body, test_e, locals, path_cond)?;
        let test_wire = self.require_wire(&test_val, "`enforce` condition", body.span(test_e))?;
        let test_bool = self.ensure_bool(test_wire);

        let guarded = self.emit_select(path_cond, test_bool.wire, WireId::ONE);
        self.circuit.push_gate(Gate::AssertEq {
          a: guarded,
          b: WireId::ONE,
        });
        Some(LowerVal::one())
      },
      Form::Pure(inner) => self.lower_expr(body, inner, locals, path_cond),
      Form::WithCapability(_, _) => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          "`with-capability` is not supported in ZK circuits; enforce capabilities on-chain in the verifier contract",
          span,
        );
        None
      },
      Form::EnforceOne(_, _) | Form::Try(_, _) | Form::CreateUserGuard(_) | Form::Error(_) => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          "non-deterministic or exception-handling Pact special form is not supported in ZK circuits",
          span,
        );
        None
      },
    }
  }

  fn select_val(
    &mut self,
    cond: WireId,
    when_true: LowerVal<'a>,
    when_false: LowerVal<'a>,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    match (when_true, when_false) {
      (LowerVal::Wire(t), LowerVal::Wire(f)) => {
        let out = self.emit_select(cond, t.wire, f.wire);
        let is_bool = t.is_bool && f.is_bool;
        if is_bool {
          self.bool_checked.insert(out);
        }
        let bits = match (t.bits, f.bits) {
          (Some(a), Some(b)) => Some(a.max(b)),
          _ => None,
        };
        let explicit_bound = bits.is_some() && (t.explicit_bound || f.explicit_bound);
        Some(LowerVal::Wire(WireInfo {
          wire: out,
          bits,
          explicit_bound,
          is_bool,
        }))
      },
      (LowerVal::Unit, LowerVal::Unit) => Some(LowerVal::Unit),
      (LowerVal::Object(mut m1), LowerVal::Object(mut m2)) => {
        let mut keys = BTreeSet::new();
        keys.extend(m1.keys().cloned());
        keys.extend(m2.keys().cloned());
        let mut merged = BTreeMap::new();
        for k in keys {
          let (Some(v1), Some(v2)) = (m1.remove(&k), m2.remove(&k)) else {
            self.emit_error(
              DIAG_TARGET_INCOMPATIBLE,
              format!("mismatched object field `{k}` across `if` branches"),
              span,
            );
            return None;
          };
          merged.insert(k, self.select_val(cond, v1, v2, span)?);
        }
        Some(LowerVal::Object(merged))
      },
      (LowerVal::List(lv1), LowerVal::List(lv2)) => {
        let len = lv1.list.len().max(lv2.list.len());
        let zero = self.zero_wire();
        let mut elems = Vec::with_capacity(len);
        let mut valid = Vec::with_capacity(len);
        let mut elem_bits = Vec::with_capacity(len);
        let mut elem_explicit = Vec::with_capacity(len);
        let mut elem_bool = Vec::with_capacity(len);
        for i in 0..len {
          let w1 = lv1.list.elems.get(i).copied().unwrap_or(zero);
          let w2 = lv2.list.elems.get(i).copied().unwrap_or(zero);
          let v1 = lv1.list.valid.get(i).copied().unwrap_or(zero);
          let v2 = lv2.list.valid.get(i).copied().unwrap_or(zero);
          elems.push(self.emit_select(cond, w1, w2));
          let mv = self.emit_select(cond, v1, v2);
          self.bool_checked.insert(mv);
          valid.push(mv);
          let mb = match (
            lv1.elem_bits.get(i).copied().flatten(),
            lv2.elem_bits.get(i).copied().flatten(),
          ) {
            (Some(a), Some(b)) => Some(a.max(b)),
            _ => None,
          };
          elem_bits.push(mb);
          elem_explicit.push(
            lv1.elem_explicit.get(i).copied().unwrap_or(false) || lv2.elem_explicit.get(i).copied().unwrap_or(false),
          );
          elem_bool
            .push(lv1.elem_bool.get(i).copied().unwrap_or(false) && lv2.elem_bool.get(i).copied().unwrap_or(false));
        }
        Some(LowerVal::List(ListVal {
          list: BoundedList { elems, valid },
          elem_bits,
          elem_explicit,
          elem_bool,
        }))
      },
      _ => {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          "incompatible value shapes across `if` branches in ZK circuit",
          span,
        );
        None
      },
    }
  }

  fn lower_app(
    &mut self,
    body: &'a Body,
    func_id: ExprId,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    if let Expr::Builtin(builtin) = body.expr(func_id) {
      return self.lower_builtin(*builtin, body, arg_ids, locals, path_cond, span);
    }

    let callee = self.lower_expr(body, func_id, locals, path_cond)?;
    match callee {
      LowerVal::ZkIntrinsic(name) => self.lower_zk_intrinsic(name, body, arg_ids, locals, path_cond, span),
      LowerVal::Closure { .. } | LowerVal::FnRef(_) => {
        let mut arg_vals = Vec::with_capacity(arg_ids.len());
        for &aid in arg_ids {
          arg_vals.push(self.lower_expr(body, aid, locals, path_cond)?);
        }
        self.invoke_callable(&callee, arg_vals, path_cond, span)
      },
      _ => {
        self.emit_error(
          DIAG_TARGET_INCOMPATIBLE,
          "attempt to call non-function value in ZK circuit",
          span,
        );
        None
      },
    }
  }

  fn invoke_callable(
    &mut self,
    callee: &LowerVal<'a>,
    arg_vals: Vec<LowerVal<'a>>,
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    if self.inline_depth >= MAX_INLINE_DEPTH {
      self.emit_unbounded(
        "function call depth exceeded maximum ZK circuit inline limit",
        span,
        "eliminate recursive or excessively deep helper calls",
      );
      return None;
    }
    match callee {
      LowerVal::Closure {
        body,
        arity,
        expr,
        captured,
      } => {
        if arg_vals.len() != *arity {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("closure expects {arity} arguments, got {}", arg_vals.len()),
            span,
          );
          return None;
        }
        let mut call_locals = captured.clone();
        call_locals.extend(arg_vals);
        self.inline_depth += 1;
        let res = self.lower_expr(body, *expr, &call_locals, path_cond);
        self.inline_depth -= 1;
        res
      },
      LowerVal::FnRef(name) => {
        let Some(&defun) = self.defuns.get(name) else {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("helper function `{name}` not found"),
            span,
          );
          return None;
        };
        if arg_vals.len() != defun.args.len() {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!(
              "function `{name}` expects {} arguments, got {}",
              defun.args.len(),
              arg_vals.len()
            ),
            span,
          );
          return None;
        }
        let root = unwrap_defun_body(&defun.body);
        self.inline_depth += 1;
        let res = self.lower_expr(&defun.body, root, &arg_vals, path_cond);
        self.inline_depth -= 1;
        res
      },
      _ => {
        self.emit_error(DIAG_TARGET_INCOMPATIBLE, "expected callable closure or function", span);
        None
      },
    }
  }

  fn lower_zk_intrinsic(
    &mut self,
    name: &str,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    match name {
      "witness" => self.lower_zk_witness(body, arg_ids, locals, path_cond, span),
      "disclose" => {
        let [arg] = arg_ids else {
          self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`zk.disclose` expects 1 argument", span);
          return None;
        };
        let val = self.lower_expr(body, *arg, locals, path_cond)?;
        self.collect_disclosed(&val);
        Some(val)
      },
      "checkpoint" => {
        if !arg_ids.is_empty() {
          self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`zk.checkpoint` expects 0 arguments", span);
          return None;
        }
        Some(LowerVal::one())
      },
      "commit" => {
        let (vw, nw) = self.lower_binary_wires("zk.commit", body, arg_ids, locals, path_cond, span)?;
        let out = self.circuit.alloc_wire();
        self.circuit.push_gate(Gate::PoseidonHash {
          out,
          inputs: vec![vw.wire, nw.wire],
        });
        Some(LowerVal::Wire(WireInfo::unbounded(out)))
      },
      "persistent-hash" | "transient-hash" => self.lower_zk_fold_hash(name, body, arg_ids, locals, path_cond, span),
      "merkle-member" => self.lower_zk_merkle_member(body, arg_ids, locals, path_cond, span),
      other => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!("unsupported `zk.{other}` intrinsic"),
          span,
        );
        None
      },
    }
  }

  fn lower_zk_witness(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [name_arg] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`zk.witness` expects 1 argument", span);
      return None;
    };
    let key_val = self.lower_expr(body, *name_arg, locals, path_cond)?;
    let LowerVal::StringConst(wit_name) = key_val else {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`zk.witness` requires a constant string or symbol name",
        body.span(*name_arg),
      );
      return None;
    };
    if self.public_names.contains(&wit_name) {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`zk.witness` name `{wit_name}` collides with public input `{wit_name}`"),
        body.span(*name_arg),
      );
      return None;
    }
    if let Some(&cached) = self.witness_cache.get(&wit_name) {
      return Some(LowerVal::Wire(cached));
    }
    let explicit_bits = self
      .fn_meta
      .and_then(|m| m.field_bits.get(&wit_name).copied().or(m.default_field_bits));
    let info = self.alloc_input_wire(&wit_name, true, explicit_bits, false, span);
    Some(LowerVal::Wire(info))
  }

  fn lower_zk_fold_hash(
    &mut self,
    name: &str,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [list_e] = arg_ids else {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`zk.{name}` expects 1 list argument"),
        span,
      );
      return None;
    };
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, &format!("`zk.{name}`"), body.span(*list_e))?;
    let mut acc = if name == "persistent-hash" {
      self.zero_wire()
    } else {
      WireId::ONE
    };
    for (&elem, &is_valid) in lv.list.elems.iter().zip(&lv.list.valid) {
      let hashed = self.circuit.alloc_wire();
      self.circuit.push_gate(Gate::PoseidonHash {
        out: hashed,
        inputs: vec![acc, elem],
      });
      acc = self.emit_select(is_valid, hashed, acc);
    }
    Some(LowerVal::Wire(WireInfo::unbounded(acc)))
  }

  fn lower_zk_merkle_member(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (root_w, leaf_w) = self.lower_binary_wires("zk.merkle-member", body, arg_ids, locals, path_cond, span)?;
    let depth = self.resolve_merkle_depth(span)?;
    let call_idx = self.merkle_calls;
    self.merkle_calls += 1;

    let mut path_siblings = Vec::with_capacity(usize::from(depth));
    let mut path_indices = Vec::with_capacity(usize::from(depth));
    for level in 0..depth {
      let sib_name = merkle_sibling_witness_name(call_idx, level);
      let idx_name = merkle_index_witness_name(call_idx, level);
      let sib_wire = self.circuit.add_witness(sib_name, None);
      let idx_wire = self.circuit.add_witness(idx_name, Some(1));
      self.circuit.push_gate(Gate::AssertBool { x: idx_wire });
      self.bool_checked.insert(idx_wire);
      path_siblings.push(sib_wire);
      path_indices.push(idx_wire);
    }

    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::MerkleVerify {
      out,
      root: root_w.wire,
      leaf: leaf_w.wire,
      depth,
      path_siblings,
      path_indices,
    });
    self.bool_checked.insert(out);
    Some(LowerVal::Wire(WireInfo::boolean(out)))
  }

  fn lower_builtin(
    &mut self,
    builtin: Builtin,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    match builtin {
      Builtin::Add => self.lower_add(body, arg_ids, locals, path_cond, span),
      Builtin::Sub => self.lower_sub(body, arg_ids, locals, path_cond, span),
      Builtin::Multiply => self.lower_mul(body, arg_ids, locals, path_cond, span),
      Builtin::Divide => self.lower_div(body, arg_ids, locals, path_cond, span),
      Builtin::Negate => self.lower_negate(body, arg_ids, locals, path_cond, span),
      Builtin::Not => self.lower_not(body, arg_ids, locals, path_cond, span),
      Builtin::Eq | Builtin::Neq => self.lower_eq(builtin, body, arg_ids, locals, path_cond, span),
      Builtin::Lt | Builtin::Leq | Builtin::Gt | Builtin::Geq => {
        self.lower_cmp(builtin, body, arg_ids, locals, path_cond, span)
      },
      Builtin::Mod => self.lower_mod(body, arg_ids, locals, path_cond, span),
      Builtin::HashPoseidon | Builtin::PoseidonHashHackachain => {
        self.lower_poseidon(body, arg_ids, locals, path_cond, span)
      },
      Builtin::Map => self.lower_map(body, arg_ids, locals, path_cond, span),
      Builtin::Fold => self.lower_fold(body, arg_ids, locals, path_cond, span),
      Builtin::Filter => self.lower_filter(body, arg_ids, locals, path_cond, span),
      Builtin::Distinct => self.lower_distinct(body, arg_ids, locals, path_cond, span),
      Builtin::Length => self.lower_length(body, arg_ids, locals, path_cond, span),
      Builtin::Reverse => self.lower_reverse(body, arg_ids, locals, path_cond, span),
      Builtin::At => self.lower_at(body, arg_ids, locals, path_cond, span),
      Builtin::Identity => {
        let [arg] = arg_ids else {
          self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`identity` expects 1 argument", span);
          return None;
        };
        self.lower_expr(body, *arg, locals, path_cond)
      },
      other => {
        self.emit_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!("builtin `{}` is not supported in ZK circuit lowering", other.name()),
          span,
        );
        None
      },
    }
  }

  fn lower_binary_wires(
    &mut self,
    op_name: &str,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<(WireInfo, WireInfo)> {
    let [a_e, b_e] = arg_ids else {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`{op_name}` expects 2 arguments"),
        span,
      );
      return None;
    };
    let a_val = self.lower_expr(body, *a_e, locals, path_cond)?;
    let b_val = self.lower_expr(body, *b_e, locals, path_cond)?;
    let a = self.require_wire(&a_val, op_name, body.span(*a_e))?;
    let b = self.require_wire(&b_val, op_name, body.span(*b_e))?;
    Some((a, b))
  }

  fn lower_add(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires("+", body, arg_ids, locals, path_cond, span)?;
    let out = self.emit_add(a.wire, b.wire);
    let max_cmp = self.field.max_cmp_bits();
    let bits = match (a.bits, b.bits) {
      (Some(ba), Some(bb)) => {
        let next = ba.max(bb).saturating_add(1);
        (next <= max_cmp).then_some(next)
      },
      _ => None,
    };
    let explicit_bound = bits.is_some() && (a.explicit_bound || b.explicit_bound);
    Some(LowerVal::Wire(WireInfo {
      wire: out,
      bits,
      explicit_bound,
      is_bool: false,
    }))
  }

  fn lower_sub(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires("-", body, arg_ids, locals, path_cond, span)?;
    let out = self.emit_sub(a.wire, b.wire);

    // Checked subtraction when either operand carries an explicit `@model [(field-bits ...)]` bound.
    if a.explicit_bound || b.explicit_bound {
      let (Some(ba), Some(bb)) = (a.bits, b.bits) else {
        self.emit_unbounded(
          "checked subtraction requires both operands to have a known `field-bits` bound",
          span,
          "add `(field-bits <param> N)` to this function's `@model`",
        );
        return None;
      };
      let bits = ba.max(bb);
      let max_cmp = self.field.max_cmp_bits();
      if bits == 0 || bits > max_cmp {
        self.emit_unbounded(
          format!("checked subtraction bit width {bits} exceeds safe non-underflowing limit {max_cmp}"),
          span,
          format!("reduce `field-bits` to at most {max_cmp} bits for checked subtraction"),
        );
        return None;
      }
      let zero = self.zero_wire();
      let guarded_diff = self.emit_select(path_cond, out, zero);
      self.ensure_range(guarded_diff, bits, span);
      return Some(LowerVal::Wire(WireInfo::bounded(guarded_diff, bits, true)));
    }

    Some(LowerVal::Wire(WireInfo::unbounded(out)))
  }

  fn lower_mul(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires("*", body, arg_ids, locals, path_cond, span)?;
    let out = self.emit_mul(a.wire, b.wire);
    let max_cmp = self.field.max_cmp_bits();
    let bits = match (a.bits, b.bits) {
      (Some(ba), Some(bb)) => {
        let next = ba.saturating_add(bb);
        if next > max_cmp {
          if a.explicit_bound && b.explicit_bound {
            self.emit_unbounded(
              format!(
                "multiplication of {ba}-bit and {bb}-bit bounded values requires {next} bits, exceeding safe field limit {max_cmp}"
              ),
              span,
              format!("reduce operand `field-bits` so their sum does not exceed {max_cmp}"),
            );
            return None;
          }
          None
        } else {
          Some(next)
        }
      },
      _ => None,
    };
    let explicit_bound = bits.is_some() && (a.explicit_bound || b.explicit_bound);
    let is_bool = a.is_bool && b.is_bool;
    if is_bool {
      self.bool_checked.insert(out);
    }
    Some(LowerVal::Wire(WireInfo {
      wire: out,
      bits,
      explicit_bound,
      is_bool,
    }))
  }

  fn lower_div(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires("/", body, arg_ids, locals, path_cond, span)?;
    // When both operands have known unsigned bit bounds, lower `/` as exact
    // Pact Euclidean integer division (`Gate::IntDiv`), avoiding prime-field
    // modular inverse discrepancies (e.g. 7 / 2 = 3, not 7 * 2^-1 mod p).
    let max_div = self.field.max_div_bits();
    match (a.bits, b.bits) {
      (Some(ba), Some(bb)) => {
        let bits = ba.max(bb);
        if bits == 0 || bits > max_div {
          self.emit_unbounded(
            format!("integer division `/` bit width {bits} exceeds safe non-wrapping limit {max_div}"),
            span,
            format!("bound `/` operands to at most {max_div} bits via `(field-bits ...)`"),
          );
          return None;
        }
        let zero = self.zero_wire();
        let a_safe = self.emit_select(path_cond, a.wire, zero);
        let b_safe = self.emit_select(path_cond, b.wire, WireId::ONE);
        self.ensure_range(a_safe, bits, span);
        self.ensure_range(b_safe, bits, span);
        let out = self.circuit.alloc_wire();
        self.circuit.push_gate(Gate::IntDiv {
          out,
          a: a_safe,
          b: b_safe,
          bits,
        });
        Some(LowerVal::Wire(WireInfo::bounded(
          out,
          bits,
          a.explicit_bound || b.explicit_bound,
        )))
      },
      _ if a.explicit_bound || b.explicit_bound => {
        self.emit_unbounded(
          "integer division `/` with a bounded operand requires both operands to have a known `field-bits` bound",
          span,
          "annotate both operands with `@model [(field-bits <param> N)]`",
        );
        None
      },
      _ => {
        // Unbounded field elements: path-guarded prime-field division a * b^{-1} mod p.
        let b_safe = self.emit_select(path_cond, b.wire, WireId::ONE);
        let out = self.circuit.alloc_wire();
        self.circuit.push_gate(Gate::Div {
          out,
          a: a.wire,
          b: b_safe,
        });
        Some(LowerVal::Wire(WireInfo::unbounded(out)))
      },
    }
  }

  fn lower_negate(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [a_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`negate` expects 1 argument", span);
      return None;
    };
    let a_val = self.lower_expr(body, *a_e, locals, path_cond)?;
    let a = self.require_wire(&a_val, "`negate`", body.span(*a_e))?;
    let zero = self.zero_wire();
    let out = self.emit_sub(zero, a.wire);
    Some(LowerVal::Wire(WireInfo::unbounded(out)))
  }

  fn lower_not(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [a_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`not` expects 1 argument", span);
      return None;
    };
    let a_val = self.lower_expr(body, *a_e, locals, path_cond)?;
    let a = self.require_wire(&a_val, "`not`", body.span(*a_e))?;
    let a_bool = self.ensure_bool(a);
    let out = self.emit_sub(WireId::ONE, a_bool.wire);
    self.bool_checked.insert(out);
    Some(LowerVal::Wire(WireInfo::boolean(out)))
  }

  fn lower_eq(
    &mut self,
    builtin: Builtin,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires(builtin.name(), body, arg_ids, locals, path_cond, span)?;
    let eq_wire = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Eq {
      out: eq_wire,
      a: a.wire,
      b: b.wire,
    });
    self.bool_checked.insert(eq_wire);
    let out = if builtin == Builtin::Neq {
      let neq = self.emit_sub(WireId::ONE, eq_wire);
      self.bool_checked.insert(neq);
      neq
    } else {
      eq_wire
    };
    Some(LowerVal::Wire(WireInfo::boolean(out)))
  }

  fn lower_cmp(
    &mut self,
    builtin: Builtin,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let op = builtin.name();
    let (a, b) = self.lower_binary_wires(op, body, arg_ids, locals, path_cond, span)?;
    let (Some(ba), Some(bb)) = (a.bits, b.bits) else {
      self.emit_unbounded(
        format!("comparison `{op}` requires both operands to have a known `field-bits` bound"),
        span,
        "annotate parameters with `@model [(field-bits <param> N)]` (e.g. 64)",
      );
      return None;
    };
    let bits = ba.max(bb);
    let max_cmp = self.field.max_cmp_bits();
    if bits == 0 || bits > max_cmp {
      self.emit_unbounded(
        format!("comparison `{op}` bit width {bits} exceeds safe field comparison limit {max_cmp}"),
        span,
        format!("reduce `field-bits` to at most {max_cmp} bits for ordered comparisons"),
      );
      return None;
    }

    // Guard operands in untaken paths so out-of-range values on dead branches
    // never trip the mandatory bit-decomposition range checks.
    let zero = self.zero_wire();
    let a_eff = self.emit_select(path_cond, a.wire, zero);
    let b_eff = self.emit_select(path_cond, b.wire, zero);
    self.ensure_range(a_eff, bits, span);
    self.ensure_range(b_eff, bits, span);

    let (lhs, rhs, invert) = match builtin {
      Builtin::Lt => (a_eff, b_eff, false),
      Builtin::Gt => (b_eff, a_eff, false),
      Builtin::Leq => (b_eff, a_eff, true),
      Builtin::Geq => (a_eff, b_eff, true),
      _ => return None,
    };

    let lt_wire = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::LessThan {
      out: lt_wire,
      a: lhs,
      b: rhs,
      bits,
    });
    self.bool_checked.insert(lt_wire);
    let out = if invert {
      let inv = self.emit_sub(WireId::ONE, lt_wire);
      self.bool_checked.insert(inv);
      inv
    } else {
      lt_wire
    };
    Some(LowerVal::Wire(WireInfo::boolean(out)))
  }

  fn lower_mod(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let (a, b) = self.lower_binary_wires("mod", body, arg_ids, locals, path_cond, span)?;
    let (Some(ba), Some(bb)) = (a.bits, b.bits) else {
      self.emit_unbounded(
        "`mod` requires both operands to have a known `field-bits` bound",
        span,
        "annotate parameters with `@model [(field-bits <param> N)]`",
      );
      return None;
    };
    let bits = ba.max(bb);
    // Ensure q * b + r < 2^(2*bits) < p (no field wrap-around).
    let max_mod_bits = self.field.max_div_bits();
    if bits == 0 || bits > max_mod_bits {
      self.emit_unbounded(
        format!("`mod` bit width {bits} exceeds safe non-wrapping limit {max_mod_bits}"),
        span,
        format!("bound `mod` operands to at most {max_mod_bits} bits via `(field-bits ...)`"),
      );
      return None;
    }

    let zero = self.zero_wire();
    let a_safe = self.emit_select(path_cond, a.wire, zero);
    let b_safe = self.emit_select(path_cond, b.wire, WireId::ONE);
    self.ensure_range(a_safe, bits, span);
    self.ensure_range(b_safe, bits, span);

    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::Mod {
      out,
      a: a_safe,
      b: b_safe,
      bits,
    });

    Some(LowerVal::Wire(WireInfo::bounded(out, bits, true)))
  }

  fn lower_poseidon(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    // `kda-pact-ir` desugars `(hash-poseidon a b ...)` to a single `Expr::List`
    // argument. Support both desugared list form and direct multi-arg IR.
    let input_wires: Vec<WireId> = if let [single] = arg_ids {
      let lowered = self.lower_expr(body, *single, locals, path_cond)?;
      match lowered {
        LowerVal::List(lv) => {
          if lv.list.valid.iter().any(|&v| v != WireId::ONE) {
            self.emit_error(
              DIAG_TARGET_INCOMPATIBLE,
              "`hash-poseidon` cannot hash a masked/filtered bounded list; use `zk.persistent-hash` or `zk.transient-hash`",
              body.span(*single),
            );
            return None;
          }
          lv.list.elems
        },
        LowerVal::Wire(w) => vec![w.wire],
        _ => {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`hash-poseidon` expects scalar field arguments",
            span,
          );
          return None;
        },
      }
    } else {
      let mut ws = Vec::with_capacity(arg_ids.len());
      for &aid in arg_ids {
        let v = self.lower_expr(body, aid, locals, path_cond)?;
        ws.push(self.require_wire(&v, "`hash-poseidon`", body.span(aid))?.wire);
      }
      ws
    };

    if input_wires.is_empty() || input_wires.len() > POSEIDON_MAX_INPUTS {
      self.emit_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "`hash-poseidon` expects between 1 and {POSEIDON_MAX_INPUTS} inputs, got {}",
          input_wires.len()
        ),
        span,
      );
      return None;
    }

    let out = self.circuit.alloc_wire();
    self.circuit.push_gate(Gate::PoseidonHash {
      out,
      inputs: input_wires,
    });
    Some(LowerVal::Wire(WireInfo::unbounded(out)))
  }

  fn lower_map(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [fn_e, list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`map` expects 2 arguments", span);
      return None;
    };
    let func = self.lower_expr(body, *fn_e, locals, path_cond)?;
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, "`map`", body.span(*list_e))?;

    let mut out_elems = Vec::with_capacity(lv.list.len());
    let mut out_bits = Vec::with_capacity(lv.list.len());
    let mut out_explicit = Vec::with_capacity(lv.list.len());
    let mut out_bool = Vec::with_capacity(lv.list.len());

    for i in 0..lv.list.len() {
      let elem_info = WireInfo {
        wire: lv.list.elems[i],
        bits: lv.elem_bits[i],
        explicit_bound: lv.elem_explicit[i],
        is_bool: lv.elem_bool[i],
      };
      let elem_path = self.combine_path(path_cond, lv.list.valid[i]);
      let mapped = self.invoke_callable(&func, vec![LowerVal::Wire(elem_info)], elem_path, span)?;
      let mapped_w = self.require_wire(&mapped, "`map` result", span)?;
      out_elems.push(mapped_w.wire);
      out_bits.push(mapped_w.bits);
      out_explicit.push(mapped_w.explicit_bound);
      out_bool.push(mapped_w.is_bool);
    }

    Some(LowerVal::List(ListVal {
      list: BoundedList {
        elems: out_elems,
        valid: lv.list.valid,
      },
      elem_bits: out_bits,
      elem_explicit: out_explicit,
      elem_bool: out_bool,
    }))
  }

  fn lower_fold(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [fn_e, init_e, list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`fold` expects 3 arguments", span);
      return None;
    };
    let func = self.lower_expr(body, *fn_e, locals, path_cond)?;
    let mut acc = self.lower_expr(body, *init_e, locals, path_cond)?;
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, "`fold`", body.span(*list_e))?;

    for i in 0..lv.list.len() {
      let elem_info = WireInfo {
        wire: lv.list.elems[i],
        bits: lv.elem_bits[i],
        explicit_bound: lv.elem_explicit[i],
        is_bool: lv.elem_bool[i],
      };
      let valid = lv.list.valid[i];
      let elem_path = self.combine_path(path_cond, valid);
      let next = self.invoke_callable(&func, vec![acc.clone(), LowerVal::Wire(elem_info)], elem_path, span)?;
      acc = if valid == WireId::ONE {
        next
      } else {
        self.select_val(valid, next, acc, span)?
      };
    }

    Some(acc)
  }

  fn lower_filter(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [pred_e, list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`filter` expects 2 arguments", span);
      return None;
    };
    let pred = self.lower_expr(body, *pred_e, locals, path_cond)?;
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, "`filter`", body.span(*list_e))?;

    let mut new_valid = Vec::with_capacity(lv.list.len());
    for i in 0..lv.list.len() {
      let elem_info = WireInfo {
        wire: lv.list.elems[i],
        bits: lv.elem_bits[i],
        explicit_bound: lv.elem_explicit[i],
        is_bool: lv.elem_bool[i],
      };
      let elem_path = self.combine_path(path_cond, lv.list.valid[i]);
      let keep_val = self.invoke_callable(&pred, vec![LowerVal::Wire(elem_info)], elem_path, span)?;
      let keep_w = self.require_wire(&keep_val, "`filter` predicate", span)?;
      let keep_bool = self.ensure_bool(keep_w);
      let combined = self.combine_path(lv.list.valid[i], keep_bool.wire);
      new_valid.push(combined);
    }

    Some(LowerVal::List(ListVal {
      list: BoundedList {
        elems: lv.list.elems,
        valid: new_valid,
      },
      elem_bits: lv.elem_bits,
      elem_explicit: lv.elem_explicit,
      elem_bool: lv.elem_bool,
    }))
  }

  fn lower_distinct(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`distinct` expects 1 argument", span);
      return None;
    };
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, "`distinct`", body.span(*list_e))?;

    let mut new_valid = Vec::with_capacity(lv.list.len());
    for i in 0..lv.list.len() {
      let mut keep = lv.list.valid[i];
      for j in 0..i {
        let eq = self.circuit.alloc_wire();
        self.circuit.push_gate(Gate::Eq {
          out: eq,
          a: lv.list.elems[j],
          b: lv.list.elems[i],
        });
        self.bool_checked.insert(eq);
        let dup = self.combine_path(lv.list.valid[j], eq);
        let not_dup = self.emit_sub(WireId::ONE, dup);
        self.bool_checked.insert(not_dup);
        keep = self.combine_path(keep, not_dup);
      }
      new_valid.push(keep);
    }

    Some(LowerVal::List(ListVal {
      list: BoundedList {
        elems: lv.list.elems,
        valid: new_valid,
      },
      elem_bits: lv.elem_bits,
      elem_explicit: lv.elem_explicit,
      elem_bool: lv.elem_bool,
    }))
  }

  fn lower_length(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`length` expects 1 argument", span);
      return None;
    };
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let lv = self.require_list(list_val, "`length`", body.span(*list_e))?;
    if lv.list.valid.iter().all(|&v| v == WireId::ONE) {
      let len_int = Integer::from(i64::try_from(lv.list.len()).unwrap_or(i64::MAX));
      return Some(LowerVal::Wire(self.const_wire(&len_int)));
    }
    let mut sum = self.zero_wire();
    for &v in &lv.list.valid {
      sum = self.emit_add(sum, v);
    }
    let bits = u16::try_from(Integer::from(i64::try_from(lv.list.len()).unwrap_or(1)).bits())
      .ok()
      .map(|b| b.max(1));
    Some(LowerVal::Wire(WireInfo {
      wire: sum,
      bits,
      explicit_bound: false,
      is_bool: lv.list.len() <= 1,
    }))
  }

  fn lower_reverse(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [list_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`reverse` expects 1 argument", span);
      return None;
    };
    let list_val = self.lower_expr(body, *list_e, locals, path_cond)?;
    let mut lv = self.require_list(list_val, "`reverse`", body.span(*list_e))?;
    lv.list.elems.reverse();
    lv.list.valid.reverse();
    lv.elem_bits.reverse();
    lv.elem_explicit.reverse();
    lv.elem_bool.reverse();
    Some(LowerVal::List(lv))
  }

  fn lower_at(
    &mut self,
    body: &'a Body,
    arg_ids: &[ExprId],
    locals: &[LowerVal<'a>],
    path_cond: WireId,
    span: &Span,
  ) -> Option<LowerVal<'a>> {
    let [key_e, container_e] = arg_ids else {
      self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`at` expects 2 arguments", span);
      return None;
    };
    let container = self.lower_expr(body, *container_e, locals, path_cond)?;
    match container {
      LowerVal::Object(mut fields) => {
        let key_val = self.lower_expr(body, *key_e, locals, path_cond)?;
        let LowerVal::StringConst(key) = key_val else {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`at` on an object requires a constant field name",
            body.span(*key_e),
          );
          return None;
        };
        if let Some(v) = fields.remove(&key) {
          Some(v)
        } else {
          self.emit_error(DIAG_TARGET_INCOMPATIBLE, format!("object has no field `{key}`"), span);
          None
        }
      },
      LowerVal::List(lv) => {
        if lv.list.valid.iter().any(|&v| v != WireId::ONE) {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`at` on a masked/filtered bounded list is not supported because filtered-out slots shift indices",
            span,
          );
          return None;
        }
        let Expr::Const(Literal::Integer(idx)) = body.expr(*key_e) else {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`at` on a list in ZK circuits currently requires a constant integer index",
            body.span(*key_e),
          );
          return None;
        };
        let Some(pos) = idx.to_i64().and_then(|i| usize::try_from(i).ok()) else {
          self.emit_error(DIAG_TARGET_INCOMPATIBLE, format!("invalid list index `{idx}`"), span);
          return None;
        };
        if pos >= lv.list.len() {
          self.emit_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("list index {pos} out of bounds for length {}", lv.list.len()),
            span,
          );
          return None;
        }
        Some(LowerVal::Wire(WireInfo {
          wire: lv.list.elems[pos],
          bits: lv.elem_bits[pos],
          explicit_bound: lv.elem_explicit[pos],
          is_bool: lv.elem_bool[pos],
        }))
      },
      _ => {
        self.emit_error(DIAG_TARGET_INCOMPATIBLE, "`at` expects an object or list", span);
        None
      },
    }
  }
}

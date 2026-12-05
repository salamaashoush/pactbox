//! Pact 5 [`Module`] + [`ModuleMeta`] to [`MoonIr`] lowerer.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use kda_pact_crypto::{encode_base16, sha256};
use kda_pact_ir::{
  Arg, Body, Builtin, CapMeta, ConstValue, Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, Expr, ExprId,
  ExtType, Form, Governance, IfDef, Interface, LedgerKind, Literal, ManagedMeta, Module, Name, NameKind, Span, Step,
};
use kda_pact_num::{Decimal, Integer};
use kda_pact_target::{
  DIAG_TARGET_INCOMPATIBLE, DIAG_ZK_UNSUPPORTED_BUILTIN, DiagnosticSeverity, ModuleMeta, SchemaMeta, TableAdt,
  TableRole, TargetDiagnostic, TargetId, TargetItem, ZkFnMeta, check_target, is_zk_module, midnight_profile,
};
use kda_pact_value::{ModuleName, PactValue, PrimType, Schema, Type};
use moonproof_ir::ir::{
  BindingTarget, ContractCircuitSig, FieldType, IntLit, StateValue, Storage, StructField, TupleItem,
};
use moonproof_ir::{
  Argument, CapabilitiesMeta, CapabilityDef, CapabilityKind, CircuitBody, CircuitBoundsMeta, CircuitCapUsage,
  Constructor, DebugInfo, Expression, FieldRole, FrontendLanguage, FrontendMeta, GovernanceSpec, LedgerField, MoonIr,
  Native, PrivacyClass, PrivacyMeta, RuntimeValue, SemanticTypeRole, SourceSpan, Statement, TypeDescriptor, Witness,
  WorkflowMeta, WorkflowStepMeta,
};

use crate::vm::{
  block_time_op, caller_op, cell_read_op, cell_write_op, checkpoint_op, counter_decrement_op, counter_increment_op,
  counter_read_op, descriptor_to_rv, either_descriptor, emit_log_vm_ops, historic_merkle_check_root_op,
  historic_merkle_insert_op, historic_merkle_root_op, init_cell_op, init_counter_op, init_historic_merkle_tree_op,
  init_list_op, init_map_or_set_op, init_merkle_tree_op, list_head_op, list_push_front_op, map_insert_op,
  map_lookup_op, map_or_set_member_op, map_or_set_remove_op, maybe_descriptor, merkle_insert_op, merkle_root_op,
  set_insert_op, u64_descriptor, unit_descriptor,
};

/// Canonical compiler identifier recorded in [`FrontendMeta`].
pub const COMPILER_NAME: &str = "kda-pact-target-midnight";

/// Compiler version string recorded in `contract.mpir` and manifests.
pub const COMPILER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Pact source language version recorded in `contract.mpir` and manifests.
pub const LANGUAGE_VERSION: &str = "pact-5.0";

/// Target Midnight runtime version recorded in `contract.mpir` and manifests.
pub const RUNTIME_VERSION: &str = "0.21.0";

/// Default Merkle tree depth for private tables and `zk.merkle-member`.
const DEFAULT_MERKLE_DEPTH: u8 = 32;

/// Default bounded vector capacity when no `max-list-len` bound is declared.
const DEFAULT_MAX_LIST_LEN: u32 = 16;

/// Fixed-point decimal scale used for Pact `decimal` values on Midnight (`10^12`).
const DECIMAL_SCALE: u8 = 12;

/// Sanitizes a Pact identifier into a Midnight/ZKIR-safe identifier (`-` → `_`).
#[must_use]
pub fn sanitize_ident(name: &str) -> String {
  let mut out = String::with_capacity(name.len());
  for ch in name.chars() {
    if ch.is_ascii_alphanumeric() || ch == '_' {
      out.push(ch);
    } else {
      out.push('_');
    }
  }
  if out.is_empty() {
    "_unnamed".to_owned()
  } else if out.as_bytes()[0].is_ascii_digit() {
    format!("_{out}")
  } else {
    out
  }
}

/// Converts a Pact [`Span`] into a Moonproof [`SourceSpan`], registering any
/// non-empty source file name in `sources`.
fn to_source_span(span: &Span, sources: &mut BTreeSet<String>) -> SourceSpan {
  let file = if span.source.is_empty() {
    None
  } else {
    let s = span.source.as_str().to_owned();
    sources.insert(s.clone());
    Some(s)
  };
  SourceSpan {
    file,
    start_line: span.start.line,
    start_col: span.start.col,
    end_line: span.end.line,
    end_col: span.end.col,
  }
}

/// Computes a deterministic SHA-256 hex digest of the module source or hash.
fn compute_source_hash(module: &Module) -> String {
  let digest = if module.code.is_empty() {
    sha256(&[module.name.to_string().as_bytes(), module.hash.0.0.as_ref()].concat())
  } else {
    sha256(module.code.as_bytes())
  };
  encode_base16(&digest)
}

fn unwrap_defun_body(body: &Body) -> ExprId {
  match body.expr(body.root()) {
    Expr::Lam { body, .. } | Expr::Nullary(body) => *body,
    _ => body.root(),
  }
}

fn uint_descriptor(bits: u16) -> TypeDescriptor {
  if bits > 128 {
    return TypeDescriptor::Field;
  }
  let max = if bits == 128 { u128::MAX } else { (1_u128 << bits) - 1 };
  TypeDescriptor::Uint {
    maxval: IntLit::from_u128(max),
    alignment_bytes: None,
  }
}

fn ext_uint_descriptor(bits: u16) -> TypeDescriptor {
  let max = if bits == 128 { u128::MAX } else { (1_u128 << bits) - 1 };
  TypeDescriptor::Uint {
    maxval: IntLit::from_u128(max),
    alignment_bytes: Some(u32::from(bits / 8)),
  }
}

fn decimal_descriptor() -> TypeDescriptor {
  TypeDescriptor::Uint {
    maxval: IntLit::from_u128(u128::MAX),
    alignment_bytes: Some(16),
  }
}

fn bytes32_descriptor() -> TypeDescriptor {
  TypeDescriptor::Bytes { length: 32 }
}

fn bytes64_descriptor() -> TypeDescriptor {
  TypeDescriptor::Bytes { length: 64 }
}

fn zswap_coin_public_key_descriptor() -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "ZswapCoinPublicKey".to_owned(),
    elements: vec![StructField {
      name: "bytes".to_owned(),
      field_type: bytes32_descriptor(),
    }],
  }
}

fn sig_pair_descriptor(name: &str) -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: name.to_owned(),
    elements: vec![
      StructField {
        name: "r".to_owned(),
        field_type: bytes32_descriptor(),
      },
      StructField {
        name: "s".to_owned(),
        field_type: bytes32_descriptor(),
      },
    ],
  }
}

fn modref_contract_name(ifaces: &BTreeSet<ModuleName>) -> String {
  if ifaces.is_empty() {
    return "Contract".to_owned();
  }
  ifaces
    .iter()
    .map(|m| sanitize_ident(&m.to_string()))
    .collect::<Vec<_>>()
    .join("__")
}

fn is_unit_type(ty: &TypeDescriptor) -> bool {
  matches!(ty, TypeDescriptor::Tuple { types } if types.is_empty())
}

fn pact_exec_state_descriptor() -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "PactExecState".to_owned(),
    elements: vec![
      StructField {
        name: "step".to_owned(),
        field_type: TypeDescriptor::Uint {
          maxval: IntLit::from_u128(u128::from(u32::MAX)),
          alignment_bytes: Some(4),
        },
      },
      StructField {
        name: "completed".to_owned(),
        field_type: TypeDescriptor::Boolean,
      },
      StructField {
        name: "yield_hash".to_owned(),
        field_type: bytes32_descriptor(),
      },
    ],
  }
}

fn merkle_path_entry_descriptor() -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "MerkleTreePathEntry".to_owned(),
    elements: vec![
      StructField {
        name: "sibling".to_owned(),
        field_type: TypeDescriptor::Field,
      },
      StructField {
        name: "goes_left".to_owned(),
        field_type: TypeDescriptor::Boolean,
      },
    ],
  }
}

fn merkle_path_descriptor(depth: u8) -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: format!("MerkleTreePath_{depth}"),
    elements: vec![
      StructField {
        name: "leaf".to_owned(),
        field_type: TypeDescriptor::Field,
      },
      StructField {
        name: "path".to_owned(),
        field_type: TypeDescriptor::Vector {
          length: u32::from(depth),
          elt_type: Box::new(merkle_path_entry_descriptor()),
        },
      },
    ],
  }
}

fn type_signature_key(ty: &TypeDescriptor) -> String {
  match ty {
    TypeDescriptor::Struct { name, elements } => {
      let fields: Vec<String> = elements
        .iter()
        .map(|f| format!("{}:{}", f.name, type_signature_key(&f.field_type)))
        .collect();
      format!("Struct<{name}{{{}}}>", fields.join(","))
    },
    TypeDescriptor::Enum { name, elements } => {
      format!("Enum<{name}{{{}}}>", elements.join(","))
    },
    TypeDescriptor::Uint {
      maxval,
      alignment_bytes,
    } => format!("Uint<{maxval},{alignment_bytes:?}>"),
    TypeDescriptor::Vector { length, elt_type } => {
      format!("Vector<{length},{}>", type_signature_key(elt_type))
    },
    TypeDescriptor::Tuple { types } => {
      let parts: Vec<String> = types.iter().map(type_signature_key).collect();
      format!("Tuple<{}>", parts.join(","))
    },
    TypeDescriptor::Contract { name, circuits } => {
      let sigs: Vec<String> = circuits
        .iter()
        .map(|c| {
          let args: Vec<String> = c.argument_types.iter().map(type_signature_key).collect();
          format!("{}({})->{}", c.name, args.join(","), type_signature_key(&c.result_type))
        })
        .collect();
      format!("Contract<{name}{{{}}}>", sigs.join(";"))
    },
    other => other.to_string(),
  }
}

fn uint_bit_width_for_type(ty: &TypeDescriptor) -> Option<u32> {
  match ty {
    TypeDescriptor::Uint { maxval, .. } => {
      let max = maxval.as_u128()?;
      if max == 0 {
        Some(1)
      } else {
        Some(128 - max.leading_zeros())
      }
    },
    TypeDescriptor::Counter => Some(64),
    _ => None,
  }
}

fn expr_has_side_effects(expr: &Expression) -> bool {
  match expr {
    Expression::Assert { .. }
    | Expression::AdtOp(_)
    | Expression::Emit { .. }
    | Expression::Call { .. }
    | Expression::Assign { .. }
    | Expression::ContractCall { .. }
    | Expression::Map { .. }
    | Expression::Fold { .. } => true,
    Expression::Literal { .. }
    | Expression::Var { .. }
    | Expression::Default { .. }
    | Expression::EnumRef { .. }
    | Expression::Unimplemented => false,
    Expression::If { cond, then, r#else } => {
      expr_has_side_effects(cond) || expr_has_side_effects(then) || expr_has_side_effects(r#else)
    },
    Expression::EltRef { value, .. }
    | Expression::TupleRef { value, .. }
    | Expression::TupleSlice { value, .. }
    | Expression::Not { value }
    | Expression::Cast { value, .. }
    | Expression::SafeCast { value, .. }
    | Expression::DowncastUnsigned { value, .. }
    | Expression::FieldToBytes { value, .. }
    | Expression::CastToField { value, .. }
    | Expression::CastFromField { value, .. }
    | Expression::CastFromBytes { value, .. }
    | Expression::VectorToBytes { value, .. }
    | Expression::BytesToVector { value, .. }
    | Expression::CastFromEnum { value, .. }
    | Expression::CastToEnum { value, .. } => expr_has_side_effects(value),
    Expression::VectorRef { value, index, .. } | Expression::BytesRef { value, index, .. } => {
      expr_has_side_effects(value) || expr_has_side_effects(index)
    },
    Expression::VectorSlice { value, start, .. } | Expression::BytesSlice { value, start, .. } => {
      expr_has_side_effects(value) || expr_has_side_effects(start)
    },
    Expression::Binop { left, right, .. }
    | Expression::Eq { left, right, .. }
    | Expression::Neq { left, right, .. }
    | Expression::And { left, right }
    | Expression::Or { left, right } => expr_has_side_effects(left) || expr_has_side_effects(right),
    Expression::Tuple { items } | Expression::Vector { items } => items.iter().any(|i| expr_has_side_effects(&i.value)),
    Expression::New { arguments, .. } => arguments.iter().any(expr_has_side_effects),
    Expression::Seq { items } => items.iter().any(expr_has_side_effects),
  }
}

/// Lowers a validated Pact 5 [`Module`] and its parsed [`ModuleMeta`] directly
/// into a [`MoonIr`].
///
/// Runs [`check_target`] against [`midnight_profile`] before lowering, and rejects unsupported Pact builtins,
/// control forms (`try`, `create-user-guard`), ungranted `require-capability`,
/// bare reads on private tables, and out-of-range literals with structured
/// [`TargetDiagnostic`] errors.
///
/// # Errors
///
/// Returns one or more [`TargetDiagnostic`]s if the module violates Midnight
/// target constraints, leaks private witness data without an explicit
/// `(zk.disclose ...)`, or uses features that cannot be soundly lowered to
/// [`MoonIr`].
pub fn lower_to_moon_ir(module: &Module, meta: &ModuleMeta) -> Result<MoonIr, Vec<TargetDiagnostic>> {
  lower_to_moon_ir_with_interfaces(module, meta, &[])
}

/// Lowers a validated Pact 5 [`Module`], its parsed [`ModuleMeta`], and any
/// resolved Pact [`Interface`] definitions referenced via `ModRef` (`module{iface}`)
/// directly into a [`MoonIr`].
///
/// # Errors
///
/// Returns one or more [`TargetDiagnostic`]s if the module violates Midnight
/// target constraints, leaks private witness data without an explicit
/// `(zk.disclose ...)`, or uses features that cannot be soundly lowered to
/// [`MoonIr`].
pub fn lower_to_moon_ir_with_interfaces(
  module: &Module,
  meta: &ModuleMeta,
  interfaces: &[&Interface],
) -> Result<MoonIr, Vec<TargetDiagnostic>> {
  let profile = midnight_profile();
  let diags = check_target(TargetItem::Module(module, meta), &profile);
  if diags.iter().any(|d| d.severity == DiagnosticSeverity::Error) {
    return Err(diags);
  }
  lower_to_moon_ir_prevalidated(module, meta, interfaces)
}

/// Lowers a Pact 5 [`Module`] that has **already** passed [`check_target`]
/// under [`midnight_profile`] directly into a [`MoonIr`], avoiding a second target check.
///
/// # Errors
///
/// Returns one or more [`TargetDiagnostic`]s if the module uses features that
/// cannot be soundly lowered to [`MoonIr`].
pub fn lower_to_moon_ir_prevalidated(
  module: &Module,
  meta: &ModuleMeta,
  interfaces: &[&Interface],
) -> Result<MoonIr, Vec<TargetDiagnostic>> {
  let mut lowerer = MidnightLowerer::new(module, meta, interfaces);
  lowerer.lower_module();
  if lowerer
    .diagnostics
    .iter()
    .any(|d| d.severity == DiagnosticSeverity::Error)
  {
    return Err(lowerer.diagnostics);
  }
  Ok(lowerer.finish())
}

#[derive(Clone, Debug)]
struct LocalBinding {
  ir_name: String,
  ty: TypeDescriptor,
  is_block_time: bool,
}

impl LocalBinding {
  const fn new(ir_name: String, ty: TypeDescriptor) -> Self {
    Self {
      ir_name,
      ty,
      is_block_time: false,
    }
  }
}

#[derive(Clone, Debug)]
struct ManagedCapInfo {
  param_index: Option<usize>,
  manager_raw: Option<String>,
  event_tag: u32,
}

#[derive(Clone, Debug)]
struct TypedExpr {
  expr: Expression,
  ty: TypeDescriptor,
}

impl TypedExpr {
  fn unit() -> Self {
    Self {
      expr: Expression::Literal {
        value: RuntimeValue::unit(),
      },
      ty: unit_descriptor(),
    }
  }

  fn bool_lit(v: bool) -> Self {
    Self {
      expr: Expression::Literal {
        value: RuntimeValue::Bool(v),
      },
      ty: TypeDescriptor::Boolean,
    }
  }
}

#[derive(Clone, Debug)]
struct TableBinding {
  raw_name: String,
  ir_name: String,
  role: TableRole,
  adt: TableAdt,
  ledger_index: u32,
  key_type: TypeDescriptor,
  row_type: TypeDescriptor,
  /// Synthetic single-field wrapper name emitted by `defledger` desugaring
  /// (e.g. `"value"`, `"count"`, `"spent"`, `"present"`), if any.
  unwrapped_value_field: Option<String>,
}

#[derive(Clone, Debug)]
struct CircuitSig {
  ir_name: String,
  arg_types: Vec<TypeDescriptor>,
  result_type: TypeDescriptor,
}

#[derive(Clone, Debug)]
struct LedgerInitSpec {
  name: String,
  slot: u32,
  storage: Storage,
  merkle_depth: u8,
}

/// How a `defledger` table is stored: its ledger slot and the table
/// binding the lowering reads it through.
struct LedgerLayout {
  slot_name: String,
  storage: Storage,
  merkle_depth: u8,
  role: TableRole,
  adt: TableAdt,
  field_role: FieldRole,
  key_type: TypeDescriptor,
  row_type: TypeDescriptor,
  unwrapped_value_field: Option<String>,
}

/// The field a non-object ledger value is wrapped in as a row.
fn wrap_field(ext: &ExtType) -> Option<String> {
  (!matches!(ext, ExtType::Object(_))).then(|| "value".to_owned())
}

impl LedgerLayout {
  /// A public ledger slot holding contract state, keyed by `Bytes<32>`.
  fn state(slot_name: String, storage: Storage, adt: TableAdt, row_type: TypeDescriptor) -> Self {
    Self {
      slot_name,
      storage,
      merkle_depth: DEFAULT_MERKLE_DEPTH,
      role: TableRole::Ledger,
      adt,
      field_role: FieldRole::State,
      key_type: bytes32_descriptor(),
      row_type,
      unwrapped_value_field: None,
    }
  }
}

/// Where a defpact keeps its progress: a public state map, or a private
/// commitment tree with its nullifier set.
#[derive(Clone, Copy, Debug)]
enum PactStorage {
  Public { state: u32 },
  Private { tree: u32, nullifiers: u32 },
}

/// The defpact step (or its rollback) a circuit lowers.
#[derive(Clone, Copy, Debug)]
struct PactStep<'s> {
  ir_base: &'s str,
  storage: PactStorage,
  index: u32,
  is_final: bool,
  is_rollback: bool,
}

/// An application being lowered: its argument expressions, the type its
/// context expects, and its source span.
#[derive(Clone, Copy)]
struct Call<'c> {
  body: &'c Body,
  args: &'c [ExprId],
  expected_ty: Option<&'c TypeDescriptor>,
  span: &'c Span,
}

impl<'c> Call<'c> {
  fn new(body: &'c Body, args: &'c [ExprId], expected_ty: Option<&'c TypeDescriptor>, span: &'c Span) -> Self {
    Self {
      body,
      args,
      expected_ty,
      span,
    }
  }
}

#[derive(Clone, Copy, Debug)]
struct Conditional {
  cond: ExprId,
  then_id: ExprId,
  else_id: ExprId,
}

/// A public defpact's state map entry for the running pact id.
struct PublicPactState<'e> {
  field: String,
  idx: u32,
  pact_id: &'e Expression,
  desc: TypeDescriptor,
}

struct MidnightLowerer<'a> {
  module: &'a Module,
  meta: &'a ModuleMeta,
  ir: MoonIr,
  diagnostics: Vec<TargetDiagnostic>,
  sources: BTreeSet<String>,
  circuit_spans: IndexMap<String, SourceSpan>,
  field_spans: IndexMap<String, SourceSpan>,
  privacy: PrivacyMeta,
  capabilities: CapabilitiesMeta,
  event_tags: BTreeMap<String, u32>,
  managed_caps: BTreeMap<String, ManagedCapInfo>,
  cap_composes: BTreeMap<String, Vec<String>>,
  cap_sigs: BTreeMap<String, CircuitSig>,
  defun_sigs: BTreeMap<String, CircuitSig>,
  contract_sigs: BTreeMap<String, Vec<ContractCircuitSig>>,
  schemas: BTreeMap<String, TypeDescriptor>,
  schemas_by_fields: BTreeMap<Vec<String>, TypeDescriptor>,
  descriptor_keys: BTreeSet<String>,
  enums: BTreeMap<String, TypeDescriptor>,
  tables: BTreeMap<String, TableBinding>,
  consts: BTreeMap<String, &'a DefConst>,
  defuns: BTreeMap<String, &'a Defun>,
  witness_names: BTreeSet<String>,
  native_monos: BTreeMap<(String, String), u64>,
  next_native_uniq: u64,
  ledger_inits: Vec<LedgerInitSpec>,
  constructor_args: Vec<Argument>,
  constructor_body_stmts: Vec<Statement>,
  synthesized_ctor_stmts: Vec<Statement>,
  keyset_cells: BTreeMap<String, (String, u32)>,
  in_constructor: bool,
  has_explicit_zk: bool,
  merkle_counter: u32,
  local_counter: u32,
  anon_struct_counter: u32,
  default_commitment_tree: Option<(String, u32, u8)>,
  current_fn_meta: Option<&'a ZkFnMeta>,
  current_pact_id: Option<String>,
  granted_caps: BTreeSet<String>,
}

impl<'a> MidnightLowerer<'a> {
  fn new(module: &'a Module, meta: &'a ModuleMeta, interfaces: &[&Interface]) -> Self {
    let mut consts = BTreeMap::new();
    let mut defuns = BTreeMap::new();
    for def in &module.defs {
      match def {
        Def::Const(c) => {
          consts.insert(c.spec.name.to_string(), c);
        },
        Def::Defun(d) => {
          defuns.insert(d.spec.name.to_string(), d);
        },
        Def::Cap(_) | Def::Schema(_) | Def::Table(_) | Def::Pact(_) => {},
      }
    }

    let has_explicit_zk = module.defs.iter().any(|d| match d {
      Def::Defun(f) => meta.functions.get(f.spec.name.as_ref()).is_some_and(|m| m.is_zk),
      _ => false,
    });

    let mut frontend_meta = IndexMap::new();
    frontend_meta.insert("compiler".to_owned(), COMPILER_NAME.to_owned());
    frontend_meta.insert("target-profile".to_owned(), TargetId::MIDNIGHT.to_owned());
    if let Some(sys) = meta.zk_system {
      frontend_meta.insert("zk-system".to_owned(), sys.as_str().to_owned());
    }

    let ir = MoonIr::new(COMPILER_VERSION, LANGUAGE_VERSION, RUNTIME_VERSION).with_frontend(FrontendMeta {
      language: FrontendLanguage::Pact5,
      frontend_version: COMPILER_VERSION.to_owned(),
      source_module: Some(module.name.to_string()),
      source_hash: Some(compute_source_hash(module)),
      metadata: frontend_meta,
    });

    let governance = match &module.governance {
      Governance::KeySet(ks) => GovernanceSpec::Keyset { name: ks.to_string() },
      Governance::Capability(fqn) => GovernanceSpec::Capability {
        name: fqn.name.to_string(),
      },
    };

    let capabilities = CapabilitiesMeta {
      governance: Some(governance),
      capabilities: Vec::new(),
      circuit_usage: IndexMap::new(),
    };

    let mut this = Self {
      module,
      meta,
      ir,
      diagnostics: Vec::new(),
      sources: BTreeSet::new(),
      circuit_spans: IndexMap::new(),
      field_spans: IndexMap::new(),
      privacy: PrivacyMeta::default(),
      capabilities,
      event_tags: BTreeMap::new(),
      managed_caps: BTreeMap::new(),
      cap_composes: BTreeMap::new(),
      cap_sigs: BTreeMap::new(),
      defun_sigs: BTreeMap::new(),
      contract_sigs: BTreeMap::new(),
      schemas: BTreeMap::new(),
      schemas_by_fields: BTreeMap::new(),
      descriptor_keys: BTreeSet::new(),
      enums: BTreeMap::new(),
      tables: BTreeMap::new(),
      consts,
      defuns,
      witness_names: BTreeSet::new(),
      native_monos: BTreeMap::new(),
      next_native_uniq: 1,
      ledger_inits: Vec::new(),
      constructor_args: Vec::new(),
      constructor_body_stmts: Vec::new(),
      synthesized_ctor_stmts: Vec::new(),
      keyset_cells: BTreeMap::new(),
      in_constructor: false,
      has_explicit_zk,
      merkle_counter: 0,
      local_counter: 0,
      anon_struct_counter: 0,
      default_commitment_tree: None,
      current_fn_meta: None,
      current_pact_id: None,
      granted_caps: BTreeSet::new(),
    };
    for iface in interfaces {
      this.preregister_interface(iface);
    }
    this
  }

  fn preregister_interface(&mut self, iface: &Interface) {
    let contract_name = sanitize_ident(&iface.name.to_string());
    let mut sigs = Vec::new();
    for def in &iface.defs {
      if let IfDef::Defun(d) = def {
        let arg_types = d
          .args
          .iter()
          .map(|a| self.lower_type(a.ty.as_ref(), None, None))
          .collect();
        let result_type = self.lower_type(d.spec.ty.as_ref(), None, None);
        sigs.push(ContractCircuitSig {
          name: sanitize_ident(&d.spec.name),
          argument_types: arg_types,
          result_type,
        });
      }
    }
    self.contract_sigs.insert(contract_name, sigs);
  }

  fn push_error(&mut self, code: &'static str, message: impl Into<String>, span: Option<&Span>) {
    let mut diag = TargetDiagnostic::error(code, message);
    if let Some(s) = span {
      diag = diag.with_span(s.clone());
    }
    self.diagnostics.push(diag);
  }

  fn is_constructor_name(&self, name: &str) -> bool {
    self.meta.constructor.as_deref() == Some(name)
  }

  fn lower_module(&mut self) {
    // 0. Enums from `defenum` → TypeDescriptor::Enum + ir.descriptors
    for (enum_name, variants) in &self.module.extended.enums {
      let ir_name = sanitize_ident(enum_name.as_ref());
      let td = TypeDescriptor::Enum {
        name: ir_name.clone(),
        elements: variants.iter().map(|v| sanitize_ident(v.as_ref())).collect(),
      };
      self.enums.insert(ir_name.clone(), td.clone());
      self.add_descriptor_dedup(&ir_name, td);
    }

    // 1. Schemas → TypeDescriptor::Struct + PrivacyMeta (<Schema>.<field>) + SemanticTypeRole
    for def in &self.module.defs {
      if let Def::Schema(schema) = def {
        self.lower_schema(schema);
      }
    }

    // 2. Tables → LedgerFields + init specs
    for def in &self.module.defs {
      if let Def::Table(table) = def {
        self.lower_table(table);
      }
    }

    // 3. Pre-register capability metadata, composed graphs, constructor args, and defun signatures
    for def in &self.module.defs {
      if let Def::Cap(cap) = def {
        self.register_capability_meta(cap);
      }
    }
    for def in &self.module.defs {
      if let Def::Defun(defun) = def {
        if self.is_constructor_name(defun.spec.name.as_ref()) {
          self.preregister_constructor_args(defun);
        } else {
          self.preregister_defun_sig(defun);
        }
      }
    }

    // 4. Lower capability helper circuits
    for def in &self.module.defs {
      if let Def::Cap(cap) = def {
        self.lower_defcap_circuit(cap);
      }
    }

    // 5. Lower defpacts → WorkflowMeta + state LedgerFields + step/rollback circuits
    for def in &self.module.defs {
      if let Def::Pact(pact) = def {
        self.lower_defpact(pact);
      }
    }

    // 6. Lower defuns → CircuitBody (or Constructor for `definit` / `@model [(constructor)]`)
    for def in &self.module.defs {
      if let Def::Defun(defun) = def {
        if self.is_constructor_name(defun.spec.name.as_ref()) {
          self.lower_constructor(defun);
        } else {
          self.lower_defun(defun);
        }
      }
    }
  }

  fn finish(mut self) -> MoonIr {
    let ledger_len = self.ir.ledger.len();
    let initial_state = if ledger_len == 0 {
      StateValue::Null
    } else {
      StateValue::Array {
        items: vec![StateValue::Null; ledger_len],
      }
    };

    let init_ops: Vec<Expression> = self
      .ledger_inits
      .iter()
      .map(|spec| match &spec.storage {
        Storage::Cell { of } => init_cell_op(&spec.name, spec.slot, of),
        Storage::Counter => init_counter_op(&spec.name, spec.slot),
        Storage::Map { .. } => init_map_or_set_op("Map", &spec.name, spec.slot),
        Storage::Set { .. } => init_map_or_set_op("Set", &spec.name, spec.slot),
        Storage::MerkleTree { .. } => init_merkle_tree_op(&spec.name, spec.slot, spec.merkle_depth),
        Storage::HistoricMerkleTree { .. } => init_historic_merkle_tree_op(&spec.name, spec.slot, spec.merkle_depth),
        Storage::List { .. } => init_list_op(&spec.name, spec.slot),
      })
      .collect();

    for (name, circuits) in &self.contract_sigs {
      self.ir.contracts.push(TypeDescriptor::Contract {
        name: name.clone(),
        circuits: circuits.clone(),
      });
    }

    let register_operations: Vec<String> = self
      .ir
      .circuits
      .iter()
      .filter(|c| c.exported)
      .map(|c| c.name.clone())
      .collect();

    let mut ctor_stmts = std::mem::take(&mut self.synthesized_ctor_stmts);
    ctor_stmts.extend(std::mem::take(&mut self.constructor_body_stmts));
    let body = compact_statements(ctor_stmts);

    self.ir.constructor = Constructor {
      arguments: std::mem::take(&mut self.constructor_args),
      initial_state,
      init_ops,
      register_operations,
      body,
    };

    if !self.contract_sigs.is_empty() {
      patch_ir_contracts(&mut self.ir, &self.contract_sigs);
    }

    let debug_info = DebugInfo {
      sources: self.sources.into_iter().collect(),
      circuit_spans: self.circuit_spans,
      field_spans: self.field_spans,
      return_spans: IndexMap::new(),
    };

    self
      .ir
      .with_debug_info(debug_info)
      .with_capabilities(self.capabilities)
      .with_privacy(self.privacy)
  }

  fn register_schema(&mut self, ir_name: String, td: TypeDescriptor) {
    if let TypeDescriptor::Struct { elements, .. } = &td {
      let mut keys: Vec<String> = elements.iter().map(|f| f.name.clone()).collect();
      keys.sort();
      self.schemas_by_fields.entry(keys).or_insert_with(|| td.clone());
    }
    self.schemas.insert(ir_name, td);
  }

  fn add_descriptor_dedup(&mut self, name: &str, td: TypeDescriptor) {
    let key = type_signature_key(&td);
    if !self.descriptor_keys.insert(key) {
      return;
    }
    if !self.ir.descriptors.contains_key(name) {
      self.ir.add_descriptor(name, td);
      return;
    }
    let mut suffix = 1_u32;
    loop {
      let candidate = format!("{name}_{suffix}");
      if !self.ir.descriptors.contains_key(&candidate) {
        self.ir.add_descriptor(candidate, td);
        return;
      }
      suffix = suffix.saturating_add(1);
    }
  }

  fn register_nominal_descriptors(&mut self, ty: &TypeDescriptor) {
    match ty {
      TypeDescriptor::Struct { name, elements } => {
        for f in elements {
          self.register_nominal_descriptors(&f.field_type);
        }
        if !name.starts_with("Record_") {
          self.add_descriptor_dedup(name, ty.clone());
        }
      },
      TypeDescriptor::Enum { name, .. } => {
        self.add_descriptor_dedup(name, ty.clone());
      },
      TypeDescriptor::Vector { elt_type, .. }
      | TypeDescriptor::Alias { of: elt_type, .. }
      | TypeDescriptor::Cell { of: elt_type }
      | TypeDescriptor::Set { of: elt_type }
      | TypeDescriptor::List { of: elt_type }
      | TypeDescriptor::MerkleTree { of: elt_type, .. }
      | TypeDescriptor::HistoricMerkleTree { of: elt_type, .. } => {
        self.register_nominal_descriptors(elt_type);
      },
      TypeDescriptor::Map { key, value } => {
        self.register_nominal_descriptors(key);
        self.register_nominal_descriptors(value);
      },
      TypeDescriptor::Tuple { types } => {
        for t in types {
          self.register_nominal_descriptors(t);
        }
      },
      _ => {},
    }
  }

  fn ensure_constructor_arg(&mut self, name: &str, arg_type: &TypeDescriptor, is_guard: bool) {
    if !self.constructor_args.iter().any(|a| a.name == name) {
      self.register_nominal_descriptors(arg_type);
      self.constructor_args.push(Argument {
        name: name.to_owned(),
        arg_type: arg_type.clone(),
      });
    }
    if is_guard {
      let role_key = format!("constructor.{name}");
      self.ir.type_roles.insert(role_key, SemanticTypeRole::Guard);
    }
  }

  fn ensure_keyset_cell(&mut self, ks_name: &str, span: &Span) -> (String, u32) {
    let sanitized = sanitize_ident(ks_name);
    if let Some(existing) = self.keyset_cells.get(&sanitized) {
      return existing.clone();
    }
    let cell_name = format!("__ks_{sanitized}");
    let src_span = to_source_span(span, &mut self.sources);
    let slot = self.add_ledger_slot(
      cell_name.clone(),
      Storage::Cell {
        of: bytes32_descriptor(),
      },
      DEFAULT_MERKLE_DEPTH,
      src_span,
    );
    self.privacy.field_roles.insert(cell_name.clone(), FieldRole::Authority);
    let b32 = bytes32_descriptor();
    self.ensure_constructor_arg(&sanitized, &b32, true);

    let existing_ty = self
      .constructor_args
      .iter()
      .find(|a| a.name == sanitized)
      .map(|a| a.arg_type.clone());
    let arg_ref = match existing_ty {
      Some(TypeDescriptor::Struct { ref name, .. }) if name == "ZswapCoinPublicKey" => {
        let tmp = self.fresh_local(&format!("{sanitized}_bytes"));
        self.synthesized_ctor_stmts.push(Statement::Const {
          binding: BindingTarget {
            name: tmp.clone(),
            binding_type: bytes32_descriptor(),
          },
          value: Expression::EltRef {
            value: Box::new(Expression::Var {
              name: sanitized.clone(),
            }),
            field: "bytes".to_owned(),
            index: IntLit::ZERO,
          },
        });
        Expression::Var { name: tmp }
      },
      _ => Expression::Var {
        name: sanitized.clone(),
      },
    };
    self.synthesized_ctor_stmts.push(Statement::Expr {
      value: cell_write_op(&cell_name, slot, &bytes32_descriptor(), &arg_ref),
    });

    let entry = (cell_name, slot);
    self.keyset_cells.insert(sanitized, entry.clone());
    entry
  }

  fn emit_account_id(&mut self, sk: TypedExpr) -> TypedExpr {
    let vec_ty = TypeDescriptor::Vector {
      length: 1,
      elt_type: Box::new(sk.ty),
    };
    let vec_expr = Expression::Vector {
      items: vec![TupleItem {
        kind: "single".to_owned(),
        length: None,
        value: sk.expr,
      }],
    };
    self.emit_persistent_hash(TypedExpr {
      expr: vec_expr,
      ty: vec_ty,
    })
  }

  fn emit_guard_preimage_assert(
    &mut self,
    expected_guard: Expression,
    message: &str,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    self.register_witness(Witness {
      name: "wit_guard_sk".to_owned(),
      arguments: Vec::new(),
      result_type: bytes32_descriptor(),
    });
    let sk_var = self.fresh_local("guard_sk");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: sk_var.clone(),
        binding_type: bytes32_descriptor(),
      },
      value: Expression::Call {
        span: None,
        function: "wit_guard_sk".to_owned(),
        function_uniq: None,
        arguments: Vec::new(),
      },
    });
    let derived = self.emit_account_id(TypedExpr {
      expr: Expression::Var { name: sk_var },
      ty: bytes32_descriptor(),
    });
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::Eq {
          of_type: Some(bytes32_descriptor()),
          left: Box::new(derived.expr),
          right: Box::new(expected_guard),
        }),
        message: message.to_owned(),
      },
    });
    TypedExpr::bool_lit(true)
  }

  fn next_ledger_index(&self) -> u32 {
    u32::try_from(self.ir.ledger.len()).unwrap_or(u32::MAX)
  }

  fn fresh_local(&mut self, base: &str) -> String {
    let id = self.local_counter;
    self.local_counter = self.local_counter.saturating_add(1);
    format!("{}_{id}", sanitize_ident(base))
  }

  fn register_witness(&mut self, witness: Witness) {
    if self.witness_names.insert(witness.name.clone()) {
      self.ir.add_witness(witness);
    }
  }

  /// Registers a monomorphized `class: "circuit"` [`Native`] declaration keyed by
  /// `(canonical_intrinsic, arg_types)` and returns its unique `internal_uniq` ID.
  fn register_native_mono(&mut self, canonical: &str, arguments: Vec<Argument>, result_type: TypeDescriptor) -> u64 {
    self.register_native_mono_with_class(canonical, "circuit", arguments, result_type)
  }

  fn register_native_mono_with_class(
    &mut self,
    canonical: &str,
    class: &str,
    arguments: Vec<Argument>,
    result_type: TypeDescriptor,
  ) -> u64 {
    let sig_key: String = arguments
      .iter()
      .map(|a| type_signature_key(&a.arg_type))
      .collect::<Vec<_>>()
      .join("|");
    let key = (format!("{class}:{canonical}"), sig_key);
    if let Some(&uniq) = self.native_monos.get(&key) {
      return uniq;
    }
    let uniq = self.next_native_uniq;
    self.next_native_uniq = self.next_native_uniq.saturating_add(1);
    let mut native = Native::new_intrinsic(canonical, canonical, class, arguments, result_type);
    native.internal_uniq = Some(uniq);
    self.ir.add_native(native);
    self.native_monos.insert(key, uniq);
    uniq
  }

  fn emit_own_public_key(&mut self) -> TypedExpr {
    let pk_ty = zswap_coin_public_key_descriptor();
    self.ir.add_descriptor("ZswapCoinPublicKey", pk_ty.clone());
    let uniq = self.register_native_mono_with_class("ownPublicKey", "witness", Vec::new(), pk_ty.clone());
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "ownPublicKey".to_owned(),
        function_uniq: Some(uniq),
        arguments: Vec::new(),
      },
      ty: pk_ty,
    }
  }

  fn emit_keccak256(&mut self, input: TypedExpr) -> TypedExpr {
    let uniq = self.register_native_mono(
      "keccak256",
      vec![Argument {
        name: "value".to_owned(),
        arg_type: input.ty,
      }],
      bytes32_descriptor(),
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "keccak256".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![input.expr],
      },
      ty: bytes32_descriptor(),
    }
  }

  fn emit_hash_to_curve(&mut self, input: TypedExpr) -> TypedExpr {
    let uniq = self.register_native_mono(
      "hashToCurve",
      vec![Argument {
        name: "value".to_owned(),
        arg_type: input.ty,
      }],
      TypeDescriptor::JubjubPoint,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "hashToCurve".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![input.expr],
      },
      ty: TypeDescriptor::JubjubPoint,
    }
  }

  fn emit_jubjub_point_x(&mut self, pt: Expression) -> TypedExpr {
    let uniq = self.register_native_mono(
      "jubjubPointX",
      vec![Argument {
        name: "pt".to_owned(),
        arg_type: TypeDescriptor::JubjubPoint,
      }],
      TypeDescriptor::Field,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "jubjubPointX".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![pt],
      },
      ty: TypeDescriptor::Field,
    }
  }

  fn normalize_sig_arg(&mut self, sig: TypedExpr, struct_name: &str, stmts: &mut Vec<Statement>) -> TypedExpr {
    match &sig.ty {
      TypeDescriptor::Bytes { length: 64 } => sig,
      TypeDescriptor::Struct { elements, .. }
        if elements.len() == 2
          && matches!(elements[0].field_type, TypeDescriptor::Bytes { length: 32 })
          && matches!(elements[1].field_type, TypeDescriptor::Bytes { length: 32 }) =>
      {
        sig
      },
      _ => {
        let r = self.coerce_expr(sig, &bytes32_descriptor(), stmts);
        let sig_ty = sig_pair_descriptor(struct_name);
        self.ir.add_descriptor(struct_name, sig_ty.clone());
        TypedExpr {
          expr: Expression::New {
            of_type: sig_ty.clone(),
            arguments: vec![
              r.expr,
              Expression::Default {
                of_type: bytes32_descriptor(),
              },
            ],
          },
          ty: sig_ty,
        }
      },
    }
  }

  fn emit_ed25519_verify(
    &mut self,
    msg: TypedExpr,
    sig: TypedExpr,
    pk: TypedExpr,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let sig = self.normalize_sig_arg(sig, "Ed25519Signature", stmts);
    let pk = if matches!(
      pk.ty,
      TypeDescriptor::Curve25519Point | TypeDescriptor::Bytes { length: 32 }
    ) {
      pk
    } else {
      self.coerce_expr(pk, &bytes32_descriptor(), stmts)
    };
    let uniq = self.register_native_mono(
      "ed25519Verify",
      vec![
        Argument {
          name: "msg".to_owned(),
          arg_type: msg.ty,
        },
        Argument {
          name: "sig".to_owned(),
          arg_type: sig.ty,
        },
        Argument {
          name: "pk".to_owned(),
          arg_type: pk.ty,
        },
      ],
      TypeDescriptor::Boolean,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "ed25519Verify".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![msg.expr, sig.expr, pk.expr],
      },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn emit_ecdsa_verify(
    &mut self,
    native_name: &str,
    point_ty: TypeDescriptor,
    msg_hash: TypedExpr,
    sig: TypedExpr,
    pk: TypedExpr,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let msg_hash = self.coerce_expr(msg_hash, &bytes32_descriptor(), stmts);
    let sig = self.normalize_sig_arg(sig, "EcdsaSig", stmts);
    let pk = if pk.ty == point_ty {
      pk
    } else if let TypeDescriptor::Bytes { length } = pk.ty {
      TypedExpr {
        expr: Expression::CastFromBytes {
          to: point_ty.clone(),
          length,
          value: Box::new(pk.expr),
        },
        ty: point_ty,
      }
    } else {
      let pk_b32 = self.coerce_expr(pk, &bytes32_descriptor(), stmts);
      TypedExpr {
        expr: Expression::CastFromBytes {
          to: point_ty.clone(),
          length: 32,
          value: Box::new(pk_b32.expr),
        },
        ty: point_ty,
      }
    };
    let uniq = self.register_native_mono(
      native_name,
      vec![
        Argument {
          name: "msg_hash".to_owned(),
          arg_type: msg_hash.ty,
        },
        Argument {
          name: "sig".to_owned(),
          arg_type: sig.ty,
        },
        Argument {
          name: "pk".to_owned(),
          arg_type: pk.ty,
        },
      ],
      TypeDescriptor::Boolean,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: native_name.to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![msg_hash.expr, sig.expr, pk.expr],
      },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn emit_persistent_hash(&mut self, input: TypedExpr) -> TypedExpr {
    let uniq = self.register_native_mono(
      "persistentHash",
      vec![Argument {
        name: "value".to_owned(),
        arg_type: input.ty,
      }],
      bytes32_descriptor(),
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "persistentHash".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![input.expr],
      },
      ty: bytes32_descriptor(),
    }
  }

  fn emit_transient_hash(&mut self, input: TypedExpr) -> TypedExpr {
    let uniq = self.register_native_mono(
      "transientHash",
      vec![Argument {
        name: "value".to_owned(),
        arg_type: input.ty,
      }],
      TypeDescriptor::Field,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "transientHash".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![input.expr],
      },
      ty: TypeDescriptor::Field,
    }
  }

  fn emit_persistent_commit(&mut self, val: TypedExpr, opening: TypedExpr, stmts: &mut Vec<Statement>) -> TypedExpr {
    // Ensure opening is 32 bytes (`Field` or `Bytes<32>`) so runtime `persistent_commit`
    // and `zkir-compiler` produce bit-for-bit identical SHA-256 digests.
    let opening = match &opening.ty {
      TypeDescriptor::Field | TypeDescriptor::Bytes { length: 32 } => opening,
      _ => self.coerce_expr(opening, &TypeDescriptor::Field, stmts),
    };
    let uniq = self.register_native_mono(
      "persistentCommit",
      vec![
        Argument {
          name: "value".to_owned(),
          arg_type: val.ty,
        },
        Argument {
          name: "opening".to_owned(),
          arg_type: opening.ty,
        },
      ],
      bytes32_descriptor(),
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "persistentCommit".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![val.expr, opening.expr],
      },
      ty: bytes32_descriptor(),
    }
  }

  fn emit_transient_commit(&mut self, val: TypedExpr, opening: TypedExpr, stmts: &mut Vec<Statement>) -> TypedExpr {
    let opening = self.coerce_expr(opening, &TypeDescriptor::Field, stmts);
    let uniq = self.register_native_mono(
      "transientCommit",
      vec![
        Argument {
          name: "value".to_owned(),
          arg_type: val.ty,
        },
        Argument {
          name: "opening".to_owned(),
          arg_type: TypeDescriptor::Field,
        },
      ],
      TypeDescriptor::Field,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "transientCommit".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![val.expr, opening.expr],
      },
      ty: TypeDescriptor::Field,
    }
  }

  fn emit_degrade_to_transient(&mut self, bytes32_expr: Expression) -> TypedExpr {
    let uniq = self.register_native_mono(
      "degradeToTransient",
      vec![Argument {
        name: "x".to_owned(),
        arg_type: bytes32_descriptor(),
      }],
      TypeDescriptor::Field,
    );
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: "degradeToTransient".to_owned(),
        function_uniq: Some(uniq),
        arguments: vec![bytes32_expr],
      },
      ty: TypeDescriptor::Field,
    }
  }

  fn bind_vm_ref(&mut self, val: TypedExpr, hint: &str, stmts: &mut Vec<Statement>) -> Expression {
    if matches!(val.expr, Expression::Var { .. }) {
      return val.expr;
    }
    let tmp = self.fresh_local(hint);
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: tmp.clone(),
        binding_type: val.ty,
      },
      value: val.expr,
    });
    Expression::Var { name: tmp }
  }

  fn coerce_uint_to_uint(val: TypedExpr, src_max: IntLit, dst_max: IntLit, target: &TypeDescriptor) -> TypedExpr {
    if matches!(val.expr, Expression::Literal { .. }) {
      return TypedExpr {
        expr: val.expr,
        ty: target.clone(),
      };
    }
    if dst_max >= src_max {
      TypedExpr {
        expr: Expression::SafeCast {
          to: target.clone(),
          from: val.ty,
          value: Box::new(val.expr),
        },
        ty: target.clone(),
      }
    } else {
      TypedExpr {
        expr: Expression::CastFromField {
          maxval: dst_max,
          field_type: FieldType::Field,
          value: Box::new(Expression::CastToField {
            field_type: FieldType::Field,
            from: val.ty,
            value: Box::new(val.expr),
          }),
        },
        ty: target.clone(),
      }
    }
  }

  fn coerce_special(&mut self, val: &TypedExpr, target: &TypeDescriptor) -> Option<TypedExpr> {
    match (&val.ty, target) {
      (TypeDescriptor::Struct { name, .. }, TypeDescriptor::Bytes { length: 32 })
        if matches!(name.as_str(), "ZswapCoinPublicKey" | "ContractAddress" | "UserAddress") =>
      {
        Some(TypedExpr {
          expr: Expression::EltRef {
            value: Box::new(val.expr.clone()),
            field: "bytes".to_owned(),
            index: IntLit::ZERO,
          },
          ty: bytes32_descriptor(),
        })
      },
      (TypeDescriptor::Bytes { length: 32 }, TypeDescriptor::Struct { name, .. })
        if matches!(name.as_str(), "ZswapCoinPublicKey" | "ContractAddress" | "UserAddress") =>
      {
        Some(TypedExpr {
          expr: Expression::New {
            of_type: target.clone(),
            arguments: vec![val.expr.clone()],
          },
          ty: target.clone(),
        })
      },
      (TypeDescriptor::Struct { name, .. }, TypeDescriptor::Field) if name == "ZswapCoinPublicKey" => {
        let bytes_expr = Expression::EltRef {
          value: Box::new(val.expr.clone()),
          field: "bytes".to_owned(),
          index: IntLit::ZERO,
        };
        Some(self.emit_degrade_to_transient(bytes_expr))
      },
      (TypeDescriptor::Bytes { .. }, TypeDescriptor::Enum { elements, .. }) => {
        if let Expression::Literal {
          value: RuntimeValue::Bytes(bytes),
        } = &val.expr
        {
          let trimmed = bytes
            .iter()
            .rposition(|&b| b != 0)
            .map_or(&[][..], |end| &bytes[..=end]);
          if let Ok(s) = std::str::from_utf8(trimmed) {
            let sanitized = sanitize_ident(s);
            if let Some(variant) = elements.iter().find(|v| v.as_str() == s || v.as_str() == sanitized) {
              return Some(TypedExpr {
                expr: Expression::EnumRef {
                  of_type: target.clone(),
                  variant: variant.clone(),
                },
                ty: target.clone(),
              });
            }
          }
        }
        None
      },
      (TypeDescriptor::JubjubPoint, TypeDescriptor::Field) => Some(self.emit_jubjub_point_x(val.expr.clone())),
      (TypeDescriptor::JubjubPoint, TypeDescriptor::Uint { maxval, .. }) => {
        let x = self.emit_jubjub_point_x(val.expr.clone());
        Some(TypedExpr {
          expr: Expression::CastFromField {
            maxval: *maxval,
            field_type: FieldType::Field,
            value: Box::new(x.expr),
          },
          ty: target.clone(),
        })
      },
      (TypeDescriptor::Bytes { length: 32 }, TypeDescriptor::Field) => {
        Some(self.emit_degrade_to_transient(val.expr.clone()))
      },
      (TypeDescriptor::Bytes { length: 32 }, TypeDescriptor::Uint { maxval, .. }) => {
        let field = self.emit_degrade_to_transient(val.expr.clone());
        Some(TypedExpr {
          expr: Expression::CastFromField {
            maxval: *maxval,
            field_type: FieldType::Field,
            value: Box::new(field.expr),
          },
          ty: target.clone(),
        })
      },
      _ => None,
    }
  }

  fn coerce_maybe_or_either(
    &mut self,
    src_name: &str,
    src_elems: &[StructField],
    dst_elems: &[StructField],
    val: TypedExpr,
    target: &TypeDescriptor,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Expression::New { ref arguments, .. } = val.expr else {
      return TypedExpr {
        expr: val.expr,
        ty: target.clone(),
      };
    };
    if arguments.len() != dst_elems.len() {
      return TypedExpr {
        expr: val.expr,
        ty: target.clone(),
      };
    }
    let is_zero_or_default = |e: &Expression| {
      matches!(
        e,
        Expression::Literal {
          value: RuntimeValue::Int(0),
        } | Expression::Default { .. }
      )
    };
    let tag_bool = match &arguments[0] {
      Expression::Literal {
        value: RuntimeValue::Bool(b),
      } => Some(*b),
      _ => None,
    };
    let mut coerced_args = Vec::with_capacity(dst_elems.len());
    for (idx, ((arg_expr, src_f), dst_f)) in arguments.iter().cloned().zip(src_elems).zip(dst_elems).enumerate() {
      let is_inactive = matches!(
        (src_name, idx, tag_bool),
        ("Maybe" | "Either", 1, Some(false)) | ("Either", 2, Some(true))
      );
      if is_inactive && is_zero_or_default(&arg_expr) {
        coerced_args.push(Expression::Default {
          of_type: dst_f.field_type.clone(),
        });
      } else {
        let c = self.coerce_expr(
          TypedExpr {
            expr: arg_expr,
            ty: src_f.field_type.clone(),
          },
          &dst_f.field_type,
          stmts,
        );
        coerced_args.push(c.expr);
      }
    }
    TypedExpr {
      expr: Expression::New {
        of_type: target.clone(),
        arguments: coerced_args,
      },
      ty: target.clone(),
    }
  }

  /// Coerces `val` to `target` using explicit, ZKIR-sound conversions
  /// (`degradeToTransient`, `FieldToBytes`, `CastToField`, `CastFromField`, `SafeCast`).
  fn coerce_expr(&mut self, val: TypedExpr, target: &TypeDescriptor, stmts: &mut Vec<Statement>) -> TypedExpr {
    if &val.ty == target {
      return val;
    }

    if is_unit_type(target) {
      if expr_has_side_effects(&val.expr) {
        stmts.push(Statement::Expr { value: val.expr });
      }
      return TypedExpr::unit();
    }

    if let Some(coerced) = self.coerce_special(&val, target) {
      return coerced;
    }

    match (&val.ty, target) {
      (TypeDescriptor::Struct { .. }, TypeDescriptor::Struct { .. }) => self.coerce_struct(val, target, stmts),
      _ => Self::coerce_scalar(val, target),
    }
  }

  fn coerce_scalar(val: TypedExpr, target: &TypeDescriptor) -> TypedExpr {
    match (&val.ty, target) {
      (TypeDescriptor::Field, TypeDescriptor::Bytes { length: 32 }) => TypedExpr {
        expr: Expression::FieldToBytes {
          length: 32,
          field_type: Some(FieldType::Field),
          value: Box::new(val.expr),
        },
        ty: bytes32_descriptor(),
      },
      (TypeDescriptor::Uint { .. } | TypeDescriptor::Counter, TypeDescriptor::Bytes { length: 32 }) => {
        let as_field = Expression::CastToField {
          field_type: FieldType::Field,
          from: val.ty,
          value: Box::new(val.expr),
        };
        TypedExpr {
          expr: Expression::FieldToBytes {
            length: 32,
            field_type: Some(FieldType::Field),
            value: Box::new(as_field),
          },
          ty: bytes32_descriptor(),
        }
      },
      (TypeDescriptor::Uint { .. } | TypeDescriptor::Counter, TypeDescriptor::Field) => {
        let expr = if matches!(val.expr, Expression::Literal { .. }) {
          val.expr
        } else {
          Expression::CastToField {
            field_type: FieldType::Field,
            from: val.ty,
            value: Box::new(val.expr),
          }
        };
        TypedExpr {
          expr,
          ty: TypeDescriptor::Field,
        }
      },
      (TypeDescriptor::Field, TypeDescriptor::Uint { maxval, .. }) => {
        let expr = if matches!(val.expr, Expression::Literal { .. }) {
          val.expr
        } else {
          Expression::CastFromField {
            maxval: *maxval,
            field_type: FieldType::Field,
            value: Box::new(val.expr),
          }
        };
        TypedExpr {
          expr,
          ty: target.clone(),
        }
      },
      (TypeDescriptor::Uint { maxval: src_max, .. }, TypeDescriptor::Uint { maxval: dst_max, .. }) => {
        let (src_max, dst_max) = (*src_max, *dst_max);
        Self::coerce_uint_to_uint(val, src_max, dst_max, target)
      },
      _ => val,
    }
  }

  fn coerce_struct(&mut self, val: TypedExpr, target: &TypeDescriptor, stmts: &mut Vec<Statement>) -> TypedExpr {
    match (&val.ty, target) {
      (
        TypeDescriptor::Struct {
          name: src_name,
          elements: src_elems,
        },
        TypeDescriptor::Struct {
          name: dst_name,
          elements: dst_elems,
        },
      ) if src_name == dst_name
        && matches!(src_name.as_str(), "Maybe" | "Either")
        && src_elems.len() == dst_elems.len() =>
      {
        let src_name = src_name.clone();
        let src_elems = src_elems.clone();
        self.coerce_maybe_or_either(&src_name, &src_elems, dst_elems, val, target, stmts)
      },
      (
        TypeDescriptor::Struct {
          elements: src_elems, ..
        },
        TypeDescriptor::Struct {
          elements: dst_elems, ..
        },
      ) if src_elems.len() == dst_elems.len()
        && src_elems
          .iter()
          .zip(dst_elems)
          .all(|(a, b)| a.name == b.name && a.field_type == b.field_type) =>
      {
        TypedExpr {
          expr: val.expr,
          ty: target.clone(),
        }
      },
      _ => val,
    }
  }

  fn unify_types(a: &TypeDescriptor, b: &TypeDescriptor) -> TypeDescriptor {
    if a == b {
      return a.clone();
    }
    match (a, b) {
      (TypeDescriptor::Bytes { .. }, TypeDescriptor::Enum { .. }) => b.clone(),
      (TypeDescriptor::Struct { name: n1, elements: e1 }, TypeDescriptor::Struct { name: n2, elements: e2 })
        if n1 == n2 && matches!(n1.as_str(), "Maybe" | "Either") && e1.len() == e2.len() =>
      {
        let elements = e1
          .iter()
          .zip(e2)
          .map(|(f1, f2)| StructField {
            name: f1.name.clone(),
            field_type: Self::unify_types(&f1.field_type, &f2.field_type),
          })
          .collect();
        TypeDescriptor::Struct {
          name: n1.clone(),
          elements,
        }
      },
      (
        TypeDescriptor::Field,
        TypeDescriptor::Uint { .. } | TypeDescriptor::Bytes { length: 32 } | TypeDescriptor::JubjubPoint,
      )
      | (
        TypeDescriptor::Uint { .. } | TypeDescriptor::Bytes { length: 32 } | TypeDescriptor::JubjubPoint,
        TypeDescriptor::Field,
      ) => TypeDescriptor::Field,
      (TypeDescriptor::Uint { maxval: m1, .. }, TypeDescriptor::Uint { maxval: m2, .. }) => {
        if m1 >= m2 {
          a.clone()
        } else {
          b.clone()
        }
      },
      (TypeDescriptor::Struct { name, .. }, TypeDescriptor::Bytes { length: 32 })
      | (TypeDescriptor::Bytes { length: 32 }, TypeDescriptor::Struct { name, .. })
        if matches!(name.as_str(), "ZswapCoinPublicKey" | "ContractAddress" | "UserAddress") =>
      {
        bytes32_descriptor()
      },
      _ => a.clone(),
    }
  }

  fn lower_ext_type(&mut self, ext: &ExtType, role_key: Option<&str>) -> TypeDescriptor {
    match ext {
      ExtType::U8 => ext_uint_descriptor(8),
      ExtType::U16 => ext_uint_descriptor(16),
      ExtType::U32 => ext_uint_descriptor(32),
      ExtType::U64 => ext_uint_descriptor(64),
      ExtType::U128 => ext_uint_descriptor(128),
      ExtType::I64 | ExtType::I128 => {
        let bits = if matches!(ext, ExtType::I64) { 64 } else { 128 };
        let desc = ext_uint_descriptor(bits);
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self
            .ir
            .type_roles
            .insert(key.to_owned(), SemanticTypeRole::SignedInt { bits });
        }
        desc
      },
      ExtType::Field | ExtType::AnyObject | ExtType::Any => TypeDescriptor::Field,
      ExtType::Bytes(n) => TypeDescriptor::Bytes { length: *n },
      ExtType::PubKey => {
        let td = zswap_coin_public_key_descriptor();
        self.add_descriptor_dedup("ZswapCoinPublicKey", td.clone());
        td
      },
      ExtType::ContractAddr => {
        let td = TypeDescriptor::contract_address();
        self.add_descriptor_dedup("ContractAddress", td.clone());
        td
      },
      ExtType::JubjubPoint => TypeDescriptor::JubjubPoint,
      ExtType::Vec(n, inner) => TypeDescriptor::Vector {
        length: *n,
        elt_type: Box::new(self.lower_ext_type(inner, None)),
      },
      ExtType::Maybe(inner) => maybe_descriptor(self.lower_ext_type(inner, None)),
      ExtType::Either(a, b) => {
        let la = self.lower_ext_type(a, None);
        let lb = self.lower_ext_type(b, None);
        either_descriptor(la, lb)
      },
      ExtType::Enum(name) => {
        let ir_name = sanitize_ident(name.as_ref());
        if let Some(existing) = self.enums.get(&ir_name) {
          return existing.clone();
        }
        let variants = self
          .module
          .extended
          .enums
          .get(name)
          .map(|vs| vs.iter().map(|v| sanitize_ident(v.as_ref())).collect())
          .unwrap_or_default();
        let td = TypeDescriptor::Enum {
          name: ir_name.clone(),
          elements: variants,
        };
        self.enums.insert(ir_name.clone(), td.clone());
        self.add_descriptor_dedup(&ir_name, td.clone());
        td
      },
      ExtType::Prim(p) => self.lower_type(Some(&Type::Prim(*p)), None, role_key),
      ExtType::Object(schema_name) => {
        let ir_name = sanitize_ident(schema_name.as_ref());
        if let Some(existing) = self.schemas.get(&ir_name) {
          return existing.clone();
        }
        if let Some(def_schema) = self.module.defs.iter().find_map(|d| match d {
          Def::Schema(s) if s.name == *schema_name => Some(s),
          _ => None,
        }) {
          let td = self.lower_schema_type(&def_schema.schema);
          self.register_schema(ir_name.clone(), td.clone());
          self.add_descriptor_dedup(&ir_name, td.clone());
          return td;
        }
        TypeDescriptor::Field
      },
      ExtType::List(inner) => {
        let elt = self.lower_ext_type(inner, None);
        let desc = TypeDescriptor::Vector {
          length: DEFAULT_MAX_LIST_LEN,
          elt_type: Box::new(elt),
        };
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self.ir.type_roles.insert(
            key.to_owned(),
            SemanticTypeRole::BoundedList {
              max_len: DEFAULT_MAX_LIST_LEN,
            },
          );
        }
        desc
      },
      ExtType::ModRef(ifaces) => {
        let set: BTreeSet<ModuleName> = ifaces.iter().cloned().collect();
        self.lower_modref_type(&set)
      },
    }
  }

  fn lower_type(&mut self, ty: Option<&Type>, bits: Option<u16>, role_key: Option<&str>) -> TypeDescriptor {
    let Some(ty) = ty else {
      return bits.map_or(TypeDescriptor::Field, uint_descriptor);
    };
    match ty {
      Type::Prim(PrimType::Bool) => TypeDescriptor::Boolean,
      Type::Prim(PrimType::Integer) => {
        if let Some(b) = bits {
          uint_descriptor(b)
        } else {
          if let Some(key) = role_key {
            self
              .ir
              .type_roles
              .insert(key.to_owned(), SemanticTypeRole::SignedInt { bits: 64 });
          }
          TypeDescriptor::Field
        }
      },
      Type::Prim(PrimType::Decimal) => {
        let desc = decimal_descriptor();
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self.ir.type_roles.insert(
            key.to_owned(),
            SemanticTypeRole::FixedDecimal {
              scale: DECIMAL_SCALE,
              signed: false,
            },
          );
        }
        desc
      },
      Type::Prim(PrimType::String) => bytes32_descriptor(),
      Type::Prim(PrimType::Guard) => {
        let desc = bytes32_descriptor();
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self.ir.type_roles.insert(key.to_owned(), SemanticTypeRole::Guard);
        }
        desc
      },
      Type::Prim(PrimType::Time) => {
        let desc = u64_descriptor();
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self.ir.type_roles.insert(key.to_owned(), SemanticTypeRole::Timestamp);
        }
        desc
      },
      Type::Prim(PrimType::Unit) => unit_descriptor(),
      Type::Object(schema) => self.lower_schema_type(schema),
      Type::List(elem) => {
        let inner = self.lower_type(Some(elem), None, None);
        let desc = TypeDescriptor::Vector {
          length: DEFAULT_MAX_LIST_LEN,
          elt_type: Box::new(inner),
        };
        if let Some(key) = role_key {
          self.ir.add_descriptor(key, desc.clone());
          self.ir.type_roles.insert(
            key.to_owned(),
            SemanticTypeRole::BoundedList {
              max_len: DEFAULT_MAX_LIST_LEN,
            },
          );
        }
        desc
      },
      Type::AnyList => TypeDescriptor::Vector {
        length: DEFAULT_MAX_LIST_LEN,
        elt_type: Box::new(TypeDescriptor::Field),
      },
      Type::ModRef(ifaces) => self.lower_modref_type(ifaces),
      Type::AnyObject | Type::Any | Type::CapToken | Type::Table(_) => TypeDescriptor::Field,
    }
  }

  fn lower_modref_type(&mut self, ifaces: &BTreeSet<ModuleName>) -> TypeDescriptor {
    let contract_name = modref_contract_name(ifaces);
    // Merge any pre-registered individual interface signatures when a ModRef names multiple interfaces.
    if !self.contract_sigs.contains_key(&contract_name) {
      let mut merged = Vec::new();
      for iface in ifaces {
        let single = sanitize_ident(&iface.to_string());
        if let Some(sigs) = self.contract_sigs.get(&single) {
          for sig in sigs {
            if !merged
              .iter()
              .any(|existing: &ContractCircuitSig| existing.name == sig.name)
            {
              merged.push(sig.clone());
            }
          }
        }
      }
      self.contract_sigs.insert(contract_name.clone(), merged);
    }
    let circuits = self.contract_sigs.get(&contract_name).cloned().unwrap_or_default();
    TypeDescriptor::Contract {
      name: contract_name,
      circuits,
    }
  }

  fn lower_schema_type(&mut self, schema: &Schema) -> TypeDescriptor {
    let schema_name = sanitize_ident(schema.name.name.as_ref());
    if let Some(existing) = self.schemas.get(&schema_name) {
      return existing.clone();
    }
    let schema_meta: Option<&SchemaMeta> = self.meta.schemas.get(schema.name.name.as_ref());
    let mut elements = Vec::with_capacity(schema.fields.len());
    for (field, field_ty) in &schema.fields {
      let field_name = sanitize_ident(field.0.as_ref());
      let bits = schema_meta.and_then(|m| m.field_bits.get(field.0.as_ref()).copied().or(m.default_field_bits));
      let role_key = format!("{schema_name}.{field_name}");
      let ext_ty = self
        .module
        .extended
        .schema_field_types
        .get(&(schema.name.name.clone(), field.0.clone()))
        .cloned();
      let td = if let Some(ext) = ext_ty {
        self.lower_ext_type(&ext, Some(&role_key))
      } else {
        self.lower_type(Some(field_ty), bits, Some(&role_key))
      };
      elements.push(StructField {
        name: field_name,
        field_type: td,
      });
    }
    TypeDescriptor::Struct {
      name: schema_name,
      elements,
    }
  }

  fn is_synthetic_ledger_schema(&self, schema_name: &str) -> bool {
    schema_name
      .strip_prefix("__ledger_")
      .is_some_and(|tbl| self.module.extended.ledger_decls.contains_key(tbl))
  }

  fn lower_schema(&mut self, def_schema: &DefSchema) {
    if self.is_synthetic_ledger_schema(def_schema.name.as_ref()) {
      return;
    }
    let schema_ir_name = sanitize_ident(&def_schema.name);
    let schema_meta = self.meta.schemas.get(def_schema.name.as_ref());
    let td = self.lower_schema_type(&def_schema.schema);
    self.register_schema(schema_ir_name.clone(), td.clone());
    self.add_descriptor_dedup(&schema_ir_name, td);

    for field in def_schema.schema.fields.keys() {
      let key = format!("{schema_ir_name}.{}", sanitize_ident(field.0.as_ref()));
      let class = if schema_meta.is_some_and(|m| m.is_field_private(field.0.as_ref())) {
        PrivacyClass::Private
      } else {
        PrivacyClass::Public
      };
      self.privacy.field_classes.insert(key, class);
    }
  }

  fn resolve_table_merkle_depth(&self, table_name: &str) -> u8 {
    if let Some(tm) = self.meta.tables.get(table_name) {
      if let Some(TableAdt::HistoricMerkleTree { depth } | TableAdt::MerkleTree { depth }) = tm.adt {
        return depth;
      }
      if let Some(kda_pact_target::MetaValue::Integer(d)) = tm.options.get("depth")
        && (1..=64).contains(d)
        && let Ok(depth) = u8::try_from(*d)
      {
        return depth;
      }
    }
    DEFAULT_MERKLE_DEPTH
  }

  fn add_ledger_slot(&mut self, name: String, storage: Storage, merkle_depth: u8, span: SourceSpan) -> u32 {
    let slot = self.next_ledger_index();
    self.ir.add_ledger_field(LedgerField {
      name: name.clone(),
      index: vec![slot],
      exported: true,
      storage: storage.clone(),
    });
    self.ledger_inits.push(LedgerInitSpec {
      name: name.clone(),
      slot,
      storage,
      merkle_depth,
    });
    self.field_spans.insert(name, span);
    slot
  }

  fn lower_table(&mut self, table: &DefTable) {
    let raw_name = table.name.to_string();
    let ir_name = sanitize_ident(&raw_name);
    let span = to_source_span(&table.span, &mut self.sources);

    if let Some(ledger_kind) = self.module.extended.ledger_decls.get(table.name.as_ref()).cloned() {
      self.lower_extended_ledger_table(table, raw_name, ir_name, &ledger_kind, span);
      return;
    }

    let table_meta = self.meta.tables.get(&raw_name);
    let role = table_meta.map_or(TableRole::Ledger, |m| m.role);
    let row_type = self.lower_schema_type(&table.schema);
    let key_type = bytes32_descriptor();

    match role {
      TableRole::Nullifier => {
        let storage = Storage::Set { of: key_type.clone() };
        let idx = self.add_ledger_slot(ir_name.clone(), storage, DEFAULT_MERKLE_DEPTH, span);
        self.privacy.field_roles.insert(ir_name.clone(), FieldRole::Nullifier);
        self.tables.insert(
          raw_name.clone(),
          TableBinding {
            raw_name,
            ir_name,
            role: TableRole::Nullifier,
            adt: TableAdt::Set,
            ledger_index: idx,
            key_type,
            row_type,
            unwrapped_value_field: None,
          },
        );
      },
      TableRole::Private => {
        let depth = self.resolve_table_merkle_depth(&raw_name);
        let tree_name = format!("{ir_name}_commitments");
        let storage = Storage::HistoricMerkleTree {
          of: bytes32_descriptor(),
        };
        let idx = self.add_ledger_slot(tree_name.clone(), storage, depth, span);
        self
          .privacy
          .field_roles
          .insert(tree_name.clone(), FieldRole::Commitment);
        if self.default_commitment_tree.is_none() {
          self.default_commitment_tree = Some((tree_name.clone(), idx, depth));
        }
        self.tables.insert(
          raw_name.clone(),
          TableBinding {
            raw_name,
            ir_name: tree_name,
            role: TableRole::Private,
            adt: TableAdt::HistoricMerkleTree { depth },
            ledger_index: idx,
            key_type,
            row_type,
            unwrapped_value_field: None,
          },
        );
      },
      TableRole::Ledger => {
        let adt = table_meta.and_then(|m| m.adt).unwrap_or(TableAdt::Map);
        let has_balance = table.schema.fields.keys().any(|f| f.0.as_ref() == "balance");
        let (storage, merkle_depth) = match adt {
          TableAdt::Cell => (Storage::Cell { of: row_type.clone() }, DEFAULT_MERKLE_DEPTH),
          TableAdt::Counter => (Storage::Counter, DEFAULT_MERKLE_DEPTH),
          TableAdt::Set => (Storage::Set { of: key_type.clone() }, DEFAULT_MERKLE_DEPTH),
          TableAdt::List => (Storage::List { of: row_type.clone() }, DEFAULT_MERKLE_DEPTH),
          TableAdt::MerkleTree { depth } => (Storage::MerkleTree { of: row_type.clone() }, depth),
          TableAdt::HistoricMerkleTree { depth } => (Storage::HistoricMerkleTree { of: row_type.clone() }, depth),
          TableAdt::Map => (
            Storage::Map {
              key: key_type.clone(),
              value: row_type.clone(),
            },
            DEFAULT_MERKLE_DEPTH,
          ),
        };
        let idx = self.add_ledger_slot(ir_name.clone(), storage, merkle_depth, span);
        self.privacy.field_roles.insert(
          ir_name.clone(),
          if has_balance {
            FieldRole::Balance
          } else {
            FieldRole::State
          },
        );
        self.tables.insert(
          raw_name.clone(),
          TableBinding {
            raw_name,
            ir_name,
            role: TableRole::Ledger,
            adt,
            ledger_index: idx,
            key_type,
            row_type,
            unwrapped_value_field: None,
          },
        );
      },
    }
  }

  fn lower_extended_ledger_table(
    &mut self,
    table: &DefTable,
    raw_name: String,
    ir_name: String,
    kind: &LedgerKind,
    span: SourceSpan,
  ) {
    let LedgerLayout {
      slot_name,
      storage,
      merkle_depth,
      role,
      adt,
      field_role,
      key_type,
      row_type,
      unwrapped_value_field,
    } = self.ledger_layout(table, &raw_name, ir_name, kind);

    let idx = self.add_ledger_slot(slot_name.clone(), storage, merkle_depth, span);
    self.privacy.field_roles.insert(slot_name.clone(), field_role);
    if role == TableRole::Private && self.default_commitment_tree.is_none() {
      self.default_commitment_tree = Some((slot_name.clone(), idx, merkle_depth));
    }
    self.tables.insert(
      raw_name.clone(),
      TableBinding {
        raw_name,
        ir_name: slot_name,
        role,
        adt,
        ledger_index: idx,
        key_type,
        row_type,
        unwrapped_value_field,
      },
    );
  }

  fn ledger_value_type(&mut self, ext: &ExtType) -> TypeDescriptor {
    let ty = self.lower_ext_type(ext, None);
    self.register_nominal_descriptors(&ty);
    ty
  }

  fn map_layout(
    &mut self,
    table: &DefTable,
    raw_name: &str,
    ir_name: String,
    key: &ExtType,
    value: &ExtType,
  ) -> LedgerLayout {
    let key_ty = self.lower_ext_type(key, None);
    let val_ty = self.lower_ext_type(value, None);
    self.register_nominal_descriptors(&key_ty);
    self.register_nominal_descriptors(&val_ty);
    let has_balance = raw_name.contains("balance") || table.schema.fields.keys().any(|f| f.0.as_ref() == "balance");
    let storage = Storage::Map {
      key: key_ty.clone(),
      value: val_ty.clone(),
    };
    LedgerLayout {
      field_role: if has_balance {
        FieldRole::Balance
      } else {
        FieldRole::State
      },
      key_type: key_ty,
      unwrapped_value_field: wrap_field(value),
      ..LedgerLayout::state(ir_name, storage, TableAdt::Map, val_ty)
    }
  }

  fn ledger_layout(&mut self, table: &DefTable, raw_name: &str, ir_name: String, kind: &LedgerKind) -> LedgerLayout {
    match kind {
      LedgerKind::Counter => LedgerLayout {
        unwrapped_value_field: Some("count".to_owned()),
        ..LedgerLayout::state(ir_name, Storage::Counter, TableAdt::Counter, u64_descriptor())
      },
      LedgerKind::Cell(v) => {
        let val_ty = self.ledger_value_type(v);
        LedgerLayout {
          unwrapped_value_field: wrap_field(v),
          ..LedgerLayout::state(ir_name, Storage::Cell { of: val_ty.clone() }, TableAdt::Cell, val_ty)
        }
      },
      LedgerKind::Map { key, value } => self.map_layout(table, raw_name, ir_name, key, value),
      LedgerKind::Set(t) => {
        let elem_ty = self.ledger_value_type(t);
        LedgerLayout {
          key_type: elem_ty.clone(),
          unwrapped_value_field: Some("present".to_owned()),
          ..LedgerLayout::state(
            ir_name,
            Storage::Set { of: elem_ty },
            TableAdt::Set,
            TypeDescriptor::Boolean,
          )
        }
      },
      LedgerKind::Nullifier(t) => {
        let elem_ty = self.ledger_value_type(t);
        LedgerLayout {
          role: TableRole::Nullifier,
          field_role: FieldRole::Nullifier,
          key_type: elem_ty.clone(),
          unwrapped_value_field: Some("spent".to_owned()),
          ..LedgerLayout::state(
            ir_name,
            Storage::Set { of: elem_ty },
            TableAdt::Set,
            TypeDescriptor::Boolean,
          )
        }
      },
      LedgerKind::List(v) => {
        let val_ty = self.ledger_value_type(v);
        LedgerLayout {
          unwrapped_value_field: wrap_field(v),
          ..LedgerLayout::state(ir_name, Storage::List { of: val_ty.clone() }, TableAdt::List, val_ty)
        }
      },
      LedgerKind::MerkleTree { depth, value } => {
        let val_ty = self.ledger_value_type(value);
        let storage = Storage::MerkleTree { of: val_ty.clone() };
        LedgerLayout {
          merkle_depth: *depth,
          unwrapped_value_field: wrap_field(value),
          ..LedgerLayout::state(ir_name, storage, TableAdt::MerkleTree { depth: *depth }, val_ty)
        }
      },
      LedgerKind::HistoricMerkleTree { depth, value } => {
        let val_ty = self.ledger_value_type(value);
        let storage = Storage::HistoricMerkleTree { of: val_ty.clone() };
        LedgerLayout {
          merkle_depth: *depth,
          unwrapped_value_field: wrap_field(value),
          ..LedgerLayout::state(ir_name, storage, TableAdt::HistoricMerkleTree { depth: *depth }, val_ty)
        }
      },
      LedgerKind::PrivateTree { depth, value } => {
        let val_ty = self.ledger_value_type(value);
        let storage = Storage::HistoricMerkleTree {
          of: bytes32_descriptor(),
        };
        LedgerLayout {
          merkle_depth: *depth,
          role: TableRole::Private,
          field_role: FieldRole::Commitment,
          unwrapped_value_field: wrap_field(value),
          ..LedgerLayout::state(
            format!("{ir_name}_commitments"),
            storage,
            TableAdt::HistoricMerkleTree { depth: *depth },
            val_ty,
          )
        }
      },
    }
  }

  fn register_capability_meta(&mut self, cap: &DefCap) {
    let cap_name = cap.spec.name.to_string();
    let (kind, managed_param, manager_circuit) = match &cap.meta {
      CapMeta::Unmanaged => (CapabilityKind::Basic, None, None),
      CapMeta::Event => {
        let next_tag = u32::try_from(self.event_tags.len()).unwrap_or(0).saturating_add(1);
        self.event_tags.insert(cap_name.clone(), next_tag);
        (CapabilityKind::Event, None, None)
      },
      CapMeta::Managed(ManagedMeta::Auto) => {
        let next_tag = u32::try_from(self.event_tags.len()).unwrap_or(0).saturating_add(1);
        self.event_tags.insert(cap_name.clone(), next_tag);
        self.managed_caps.insert(
          cap_name.clone(),
          ManagedCapInfo {
            param_index: None,
            manager_raw: None,
            event_tag: next_tag,
          },
        );
        (CapabilityKind::Managed, None, None)
      },
      CapMeta::Managed(ManagedMeta::User { index, param, manager }) => {
        let next_tag = u32::try_from(self.event_tags.len()).unwrap_or(0).saturating_add(1);
        self.event_tags.insert(cap_name.clone(), next_tag);
        self.managed_caps.insert(
          cap_name.clone(),
          ManagedCapInfo {
            param_index: usize::try_from(*index).ok(),
            manager_raw: Some(manager.name.to_string()),
            event_tag: next_tag,
          },
        );
        (
          CapabilityKind::Managed,
          Some(param.to_string()),
          Some(sanitize_ident(manager.name.as_ref())),
        )
      },
    };

    let mut arguments = Vec::with_capacity(cap.args.len());
    let mut arg_types = Vec::with_capacity(cap.args.len());
    for arg in &cap.args {
      let arg_type = self.lower_type(arg.ty.as_ref(), None, None);
      arg_types.push(arg_type.clone());
      arguments.push(Argument {
        name: sanitize_ident(&arg.name),
        arg_type,
      });
    }

    let composes = collect_composed_caps(&cap.body);
    self.cap_composes.insert(cap_name.clone(), composes.clone());
    self.cap_sigs.insert(
      cap_name.clone(),
      CircuitSig {
        ir_name: format!("__cap_{}", sanitize_ident(&cap_name)),
        arg_types,
        result_type: TypeDescriptor::Boolean,
      },
    );

    self.capabilities.capabilities.push(CapabilityDef {
      name: cap_name,
      kind,
      arguments,
      managed_param,
      manager_circuit,
      composes,
    });
  }

  fn expand_cap_grants(&self, root_cap: &str) -> BTreeSet<String> {
    let mut granted = BTreeSet::new();
    let mut stack = vec![root_cap.to_owned()];
    while let Some(name) = stack.pop() {
      if granted.insert(name.clone())
        && let Some(composed) = self.cap_composes.get(&name)
      {
        for child in composed {
          if !granted.contains(child) {
            stack.push(child.clone());
          }
        }
      }
    }
    granted
  }

  fn resolve_fn_param_type(
    &mut self,
    fn_raw_name: &str,
    arg: &Arg,
    fn_meta: Option<&ZkFnMeta>,
    role_key: Option<&str>,
  ) -> TypeDescriptor {
    let ext_ty = self
      .module
      .extended
      .fn_types
      .get(fn_raw_name)
      .and_then(|ft| ft.params.iter().find(|(n, _)| n == &arg.name))
      .and_then(|(_, et)| et.clone());
    if let Some(ext) = ext_ty {
      let td = self.lower_ext_type(&ext, role_key);
      self.register_nominal_descriptors(&td);
      return td;
    }
    let bits = fn_meta.and_then(|m| m.field_bits.get(arg.name.as_ref()).copied().or(m.default_field_bits));
    let td = self.lower_type(arg.ty.as_ref(), bits, role_key);
    self.register_nominal_descriptors(&td);
    td
  }

  fn resolve_fn_ret_type(
    &mut self,
    fn_raw_name: &str,
    defun: &Defun,
    fn_meta: Option<&ZkFnMeta>,
  ) -> Option<TypeDescriptor> {
    let ext_ret = self
      .module
      .extended
      .fn_types
      .get(fn_raw_name)
      .and_then(|ft| ft.ret.clone());
    if let Some(ext) = ext_ret {
      let td = self.lower_ext_type(&ext, None);
      self.register_nominal_descriptors(&td);
      return Some(td);
    }
    defun.spec.ty.as_ref().map(|ty| {
      let td = self.lower_type(Some(ty), fn_meta.and_then(|m| m.default_field_bits), None);
      self.register_nominal_descriptors(&td);
      td
    })
  }

  fn preregister_constructor_args(&mut self, defun: &Defun) {
    let raw_name = defun.spec.name.to_string();
    let fn_meta = self.meta.functions.get(&raw_name);
    for arg in &defun.args {
      let param_ir = sanitize_ident(&arg.name);
      let role_key = format!("constructor.{param_ir}");
      let arg_type = self.resolve_fn_param_type(&raw_name, arg, fn_meta, Some(&role_key));
      let is_guard = matches!(arg.ty, Some(Type::Prim(PrimType::Guard)));
      self.ensure_constructor_arg(&param_ir, &arg_type, is_guard);
    }
  }

  fn preregister_defun_sig(&mut self, defun: &Defun) {
    let raw_name = defun.spec.name.to_string();
    let ir_name = sanitize_ident(&raw_name);
    let fn_meta = self.meta.functions.get(&raw_name);
    let mut arg_types = Vec::new();
    for arg in &defun.args {
      let is_witness = fn_meta.is_some_and(|m| m.witness_params.contains(arg.name.as_ref()));
      if is_witness {
        continue;
      }
      arg_types.push(self.resolve_fn_param_type(&raw_name, arg, fn_meta, None));
    }
    let result_type = self
      .resolve_fn_ret_type(&raw_name, defun, fn_meta)
      .unwrap_or_else(|| self.lower_type(None, fn_meta.and_then(|m| m.default_field_bits), None));
    self.defun_sigs.insert(
      raw_name,
      CircuitSig {
        ir_name,
        arg_types,
        result_type,
      },
    );
  }

  fn lower_defcap_circuit(&mut self, cap: &DefCap) {
    let cap_name = cap.spec.name.to_string();
    let circuit_name = format!("__cap_{}", sanitize_ident(&cap_name));
    let span = to_source_span(&cap.span, &mut self.sources);
    self.circuit_spans.insert(circuit_name.clone(), span);

    let mut arguments = Vec::with_capacity(cap.args.len());
    let mut env = Vec::with_capacity(cap.args.len());
    for arg in &cap.args {
      let name = sanitize_ident(&arg.name);
      let arg_type = self.lower_type(arg.ty.as_ref(), None, None);
      arguments.push(Argument {
        name: name.clone(),
        arg_type: arg_type.clone(),
      });
      env.push(LocalBinding::new(name, arg_type));
    }

    let next_caps = self.expand_cap_grants(&cap_name);
    let saved_caps = std::mem::replace(&mut self.granted_caps, next_caps);
    let saved_meta = self.current_fn_meta.take();
    let saved_pact = self.current_pact_id.take();

    let mut stmts = Vec::new();
    let ret = self.lower_expr(
      &cap.body,
      cap.body.root(),
      Some(&TypeDescriptor::Boolean),
      &mut env,
      &mut stmts,
    );
    let ret = self.coerce_expr(ret, &TypeDescriptor::Boolean, &mut stmts);
    stmts.push(Statement::Expr { value: ret.expr });
    let body = compact_statements(stmts);

    self.granted_caps = saved_caps;
    self.current_fn_meta = saved_meta;
    self.current_pact_id = saved_pact;

    self.ir.add_circuit(CircuitBody {
      name: circuit_name.clone(),
      internal_name: circuit_name,
      internal_uniq: None,
      exported: false,
      pure: false,
      proof: false,
      arguments,
      result_type: TypeDescriptor::Boolean,
      body,
    });
  }

  fn alloc_pact_storage(&mut self, ir_base: &str, is_private_pact: bool, pact_span: SourceSpan) -> PactStorage {
    if is_private_pact {
      let tree_name = format!("{ir_base}_commitments");
      let tree_idx = self.add_ledger_slot(
        tree_name.clone(),
        Storage::HistoricMerkleTree {
          of: bytes32_descriptor(),
        },
        DEFAULT_MERKLE_DEPTH,
        pact_span.clone(),
      );
      self.privacy.field_roles.insert(tree_name, FieldRole::Commitment);

      let null_name = format!("{ir_base}_nullifiers");
      let null_idx = self.add_ledger_slot(
        null_name.clone(),
        Storage::Set {
          of: bytes32_descriptor(),
        },
        DEFAULT_MERKLE_DEPTH,
        pact_span,
      );
      self.privacy.field_roles.insert(null_name, FieldRole::Nullifier);

      PactStorage::Private {
        tree: tree_idx,
        nullifiers: null_idx,
      }
    } else {
      let state_desc = pact_exec_state_descriptor();
      self.ir.add_descriptor("PactExecState", state_desc.clone());
      let state_name = format!("{ir_base}_state");
      let idx = self.add_ledger_slot(
        state_name.clone(),
        Storage::Map {
          key: bytes32_descriptor(),
          value: state_desc,
        },
        DEFAULT_MERKLE_DEPTH,
        pact_span,
      );
      self.privacy.field_roles.insert(state_name, FieldRole::State);
      PactStorage::Public { state: idx }
    }
  }

  fn lower_defpact(&mut self, pact: &DefPact) {
    let raw_name = pact.spec.name.to_string();
    let ir_base = sanitize_ident(&raw_name);
    let pact_meta = self.meta.functions.get(&raw_name);
    let is_private_pact = pact_meta.is_some_and(|m| m.is_private)
      || (0..pact.steps.len()).any(|i| {
        let idx = u32::try_from(i).unwrap_or(u32::MAX);
        self
          .meta
          .steps
          .get(&(raw_name.clone(), idx))
          .is_some_and(|m| m.is_private)
      });

    let pact_span = to_source_span(&pact.span, &mut self.sources);
    let storage = self.alloc_pact_storage(&ir_base, is_private_pact, pact_span);
    let total_steps = u32::try_from(pact.steps.len()).unwrap_or(u32::MAX);

    let mut workflow_steps = Vec::with_capacity(pact.steps.len());
    for (i, step) in pact.steps.iter().enumerate() {
      let step_idx = u32::try_from(i).unwrap_or(u32::MAX);
      let is_final = step_idx.saturating_add(1) >= total_steps;
      let step_meta = self.meta.steps.get(&(raw_name.clone(), step_idx)).or(pact_meta);

      let (body, rollback, entity) = match step {
        Step::Plain(b) => (b, None, None),
        Step::WithRollback(b, r) => (b, Some(r), None),
        Step::LegacyEntity { entity, body } => (body, None, extract_string_const(entity, entity.root())),
        Step::LegacyEntityWithRollback { entity, body, rollback } => {
          (body, Some(rollback), extract_string_const(entity, entity.root()))
        },
      };

      let step_circuit = format!("{ir_base}__step_{step_idx}");
      let yields = collect_yield_fields(body);
      let step = PactStep {
        ir_base: &ir_base,
        storage,
        index: step_idx,
        is_final,
        is_rollback: false,
      };
      self.lower_pact_step_circuit(&step_circuit, &pact.args, body, step_meta, step);

      let rollback_circuit = rollback.map(|rb_body| {
        let rb_name = format!("{ir_base}__rollback_{step_idx}");
        let rollback = PactStep {
          is_final: true,
          is_rollback: true,
          ..step
        };
        self.lower_pact_step_circuit(&rb_name, &pact.args, rb_body, step_meta, rollback);
        rb_name
      });

      workflow_steps.push(WorkflowStepMeta {
        index: step_idx,
        circuit: step_circuit,
        rollback_circuit,
        entity,
        yields,
      });
    }

    self.ir.add_workflow(WorkflowMeta {
      name: raw_name,
      steps: workflow_steps,
    });
  }

  fn emit_private_pact_prelude(
    &mut self,
    ir_base: &str,
    step_idx: u32,
    is_rollback: bool,
    tree_idx: u32,
    null_idx: u32,
    stmts: &mut Vec<Statement>,
  ) {
    if step_idx > 0 || is_rollback {
      let null_wit = if is_rollback {
        format!("{ir_base}_rollback_{step_idx}_nullifier")
      } else {
        format!("{ir_base}_step_{step_idx}_nullifier")
      };
      self.register_witness(Witness {
        name: null_wit.clone(),
        arguments: Vec::new(),
        result_type: bytes32_descriptor(),
      });
      let null_var = self.fresh_local("step_nullifier");
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: null_var.clone(),
          binding_type: bytes32_descriptor(),
        },
        value: Expression::Call {
          span: None,
          function: null_wit,
          function_uniq: None,
          arguments: Vec::new(),
        },
      });
      let null_ref = Expression::Var { name: null_var };
      let null_field = format!("{ir_base}_nullifiers");
      let spent_var = self.fresh_local("nullifier_spent");
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: spent_var.clone(),
          binding_type: TypeDescriptor::Boolean,
        },
        value: map_or_set_member_op("Set", &null_field, null_idx, &bytes32_descriptor(), &null_ref),
      });
      stmts.push(Statement::Expr {
        value: Expression::Assert {
          cond: Box::new(Expression::Not {
            value: Box::new(Expression::Var { name: spent_var }),
          }),
          message: "defpact step nullifier already spent".to_owned(),
        },
      });
      stmts.push(Statement::Expr {
        value: set_insert_op(&null_field, null_idx, &bytes32_descriptor(), &null_ref),
      });
    }
    if !is_rollback {
      let comm_wit = format!("{ir_base}_step_{step_idx}_commitment");
      self.register_witness(Witness {
        name: comm_wit.clone(),
        arguments: Vec::new(),
        result_type: bytes32_descriptor(),
      });
      let comm_var = self.fresh_local("step_commitment");
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: comm_var.clone(),
          binding_type: bytes32_descriptor(),
        },
        value: Expression::Call {
          span: None,
          function: comm_wit,
          function_uniq: None,
          arguments: Vec::new(),
        },
      });
      let comm_ref = Expression::Var { name: comm_var };
      stmts.push(Statement::Expr {
        value: historic_merkle_insert_op(
          &format!("{ir_base}_commitments"),
          tree_idx,
          &bytes32_descriptor(),
          &comm_ref,
        ),
      });
    }
  }

  fn emit_public_pact_prev_check(
    &mut self,
    state: &PublicPactState<'_>,
    exists_var: String,
    step: PactStep<'_>,
    stmts: &mut Vec<Statement>,
  ) {
    let PactStep {
      index: step_idx,
      is_rollback,
      ..
    } = step;
    let u32_ty = TypeDescriptor::Uint {
      maxval: IntLit::from_u128(u128::from(u32::MAX)),
      alignment_bytes: Some(4),
    };
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::Var { name: exists_var }),
        message: if is_rollback {
          "defpact instance not found for rollback".to_owned()
        } else {
          "defpact instance not found".to_owned()
        },
      },
    });
    let prev_var = self.fresh_local("pact_prev");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: prev_var.clone(),
        binding_type: state.desc.clone(),
      },
      value: map_lookup_op(
        &state.field,
        state.idx,
        &bytes32_descriptor(),
        state.pact_id,
        state.desc.clone(),
      ),
    });
    let expected_prev_step = if is_rollback {
      step_idx
    } else {
      step_idx.saturating_sub(1)
    };
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::Eq {
          of_type: Some(u32_ty),
          left: Box::new(Expression::EltRef {
            value: Box::new(Expression::Var { name: prev_var.clone() }),
            field: "step".to_owned(),
            index: IntLit::ZERO,
          }),
          right: Box::new(Expression::Literal {
            value: RuntimeValue::Int(i128::from(expected_prev_step)),
          }),
        }),
        message: if is_rollback {
          "defpact rollback step mismatch".to_owned()
        } else {
          "defpact out-of-order step".to_owned()
        },
      },
    });
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::Not {
          value: Box::new(Expression::EltRef {
            value: Box::new(Expression::Var { name: prev_var }),
            field: "completed".to_owned(),
            index: IntLit::ONE,
          }),
        }),
        message: "defpact already completed".to_owned(),
      },
    });
  }

  fn emit_public_pact_prelude(
    &mut self,
    pact_id_ref: &Expression,
    step: PactStep<'_>,
    idx: u32,
    stmts: &mut Vec<Statement>,
  ) {
    let state = PublicPactState {
      field: format!("{}_state", step.ir_base),
      idx,
      pact_id: pact_id_ref,
      desc: pact_exec_state_descriptor(),
    };
    let exists_var = self.fresh_local("pact_exists");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: exists_var.clone(),
        binding_type: TypeDescriptor::Boolean,
      },
      value: map_or_set_member_op("Map", &state.field, idx, &bytes32_descriptor(), pact_id_ref),
    });

    if step.index == 0 && !step.is_rollback {
      stmts.push(Statement::Expr {
        value: Expression::Assert {
          cond: Box::new(Expression::Not {
            value: Box::new(Expression::Var { name: exists_var }),
          }),
          message: "defpact instance already started".to_owned(),
        },
      });
    } else {
      self.emit_public_pact_prev_check(&state, exists_var, step, stmts);
    }

    let next_var = self.fresh_local("pact_next");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: next_var.clone(),
        binding_type: state.desc.clone(),
      },
      value: Expression::New {
        of_type: state.desc.clone(),
        arguments: vec![
          Expression::Literal {
            value: RuntimeValue::Int(i128::from(step.index)),
          },
          Expression::Literal {
            value: RuntimeValue::Bool(step.is_final || step.is_rollback),
          },
          Expression::Literal {
            value: RuntimeValue::Bytes(vec![0_u8; 32]),
          },
        ],
      },
    });
    let next_ref = Expression::Var { name: next_var };
    stmts.push(Statement::Expr {
      value: map_insert_op(
        &state.field,
        idx,
        &bytes32_descriptor(),
        pact_id_ref,
        &state.desc,
        &next_ref,
      ),
    });
  }

  fn emit_pact_step_prelude(&mut self, pact_id_var: &str, step: PactStep<'_>, stmts: &mut Vec<Statement>) {
    match step.storage {
      PactStorage::Private { tree, nullifiers } => {
        self.emit_private_pact_prelude(step.ir_base, step.index, step.is_rollback, tree, nullifiers, stmts);
      },
      PactStorage::Public { state } => {
        let pact_id_ref = Expression::Var {
          name: pact_id_var.to_owned(),
        };
        self.emit_public_pact_prelude(&pact_id_ref, step, state, stmts);
      },
    }
  }

  fn lower_pact_step_circuit(
    &mut self,
    circuit_name: &str,
    args: &[Arg],
    body: &Body,
    step_meta: Option<&'a ZkFnMeta>,
    step: PactStep<'_>,
  ) {
    let span = to_source_span(body.span(body.root()), &mut self.sources);
    self.circuit_spans.insert(circuit_name.to_owned(), span);

    let pact_id_name = "pact_id".to_owned();
    self
      .privacy
      .field_classes
      .insert(format!("{circuit_name}.{pact_id_name}"), PrivacyClass::Public);

    let (mut user_args, mut env, mut stmts, witness_count) =
      self.bind_function_params(step.ir_base, circuit_name, args, step_meta);
    let mut arguments = Vec::with_capacity(1 + user_args.len());
    arguments.push(Argument {
      name: pact_id_name.clone(),
      arg_type: bytes32_descriptor(),
    });
    arguments.append(&mut user_args);

    self.emit_pact_step_prelude(&pact_id_name, step, &mut stmts);

    let saved_meta = self.current_fn_meta.replace_opt(step_meta);
    let saved_pact = self.current_pact_id.replace(pact_id_name);
    let saved_caps = std::mem::take(&mut self.granted_caps);

    let ret = self.lower_expr(body, body.root(), None, &mut env, &mut stmts);
    let result_type = ret.ty.clone();
    stmts.push(Statement::Expr { value: ret.expr });
    let ir_body = compact_statements(stmts);

    self.current_fn_meta = saved_meta;
    self.current_pact_id = saved_pact;
    self.granted_caps = saved_caps;

    self.record_cap_usage(circuit_name, body);
    self.record_circuit_bounds(circuit_name, step_meta, arguments.len(), witness_count);

    self.ir.add_circuit(CircuitBody {
      name: circuit_name.to_owned(),
      internal_name: circuit_name.to_owned(),
      internal_uniq: None,
      exported: true,
      pure: false,
      proof: true,
      arguments,
      result_type,
      body: ir_body,
    });
  }

  fn lower_constructor(&mut self, defun: &'a Defun) {
    let raw_name = defun.spec.name.to_string();
    let fn_meta = self.meta.functions.get(&raw_name);

    let mut env = Vec::with_capacity(defun.args.len());
    for arg in &defun.args {
      let param_ir = sanitize_ident(&arg.name);
      let existing = self
        .constructor_args
        .iter()
        .find(|a| a.name == param_ir)
        .map(|a| a.arg_type.clone());
      let arg_type = if let Some(td) = existing {
        td
      } else {
        let role_key = format!("constructor.{param_ir}");
        let td = self.resolve_fn_param_type(&raw_name, arg, fn_meta, Some(&role_key));
        let is_guard = matches!(arg.ty, Some(Type::Prim(PrimType::Guard)));
        self.ensure_constructor_arg(&param_ir, &td, is_guard);
        td
      };
      env.push(LocalBinding::new(param_ir, arg_type));
    }

    let mut stmts = Vec::new();
    let saved_meta = self.current_fn_meta.replace_opt(fn_meta);
    let saved_pact = self.current_pact_id.take();
    let saved_caps = std::mem::take(&mut self.granted_caps);
    let saved_in_ctor = self.in_constructor;
    self.in_constructor = true;

    let root = unwrap_defun_body(&defun.body);
    let ret = self.lower_expr(&defun.body, root, None, &mut env, &mut stmts);
    if expr_has_side_effects(&ret.expr) {
      stmts.push(Statement::Expr { value: ret.expr });
    }

    self.in_constructor = saved_in_ctor;
    self.current_fn_meta = saved_meta;
    self.current_pact_id = saved_pact;
    self.granted_caps = saved_caps;

    self.constructor_body_stmts.extend(stmts);
  }

  fn lower_defun(&mut self, defun: &'a Defun) {
    let raw_name = defun.spec.name.to_string();
    let circuit_name = sanitize_ident(&raw_name);
    let fn_meta = self.meta.functions.get(&raw_name);
    let is_private_fn = fn_meta.is_some_and(|m| m.is_private);
    let exported = !is_private_fn;
    let proof = if is_private_fn {
      false
    } else if self.has_explicit_zk {
      fn_meta.is_some_and(|m| m.is_zk)
    } else {
      true
    };

    let span = to_source_span(&defun.span, &mut self.sources);
    self.circuit_spans.insert(circuit_name.clone(), span);

    let (arguments, mut env, mut stmts, witness_count) =
      self.bind_function_params(&raw_name, &circuit_name, &defun.args, fn_meta);

    let declared_ret_ty = self.resolve_fn_ret_type(&raw_name, defun, fn_meta);

    let saved_meta = self.current_fn_meta.replace_opt(fn_meta);
    let saved_pact = self.current_pact_id.take();
    let saved_caps = std::mem::take(&mut self.granted_caps);

    let root = unwrap_defun_body(&defun.body);
    let ret = self.lower_expr(&defun.body, root, declared_ret_ty.as_ref(), &mut env, &mut stmts);
    let (ret_expr, result_type) = if let Some(target_ty) = declared_ret_ty {
      let coerced = self.coerce_expr(ret, &target_ty, &mut stmts);
      (coerced.expr, target_ty)
    } else {
      (ret.expr, ret.ty)
    };
    stmts.push(Statement::Expr { value: ret_expr });
    let body = compact_statements(stmts);

    self.current_fn_meta = saved_meta;
    self.current_pact_id = saved_pact;
    self.granted_caps = saved_caps;

    self.record_cap_usage(&circuit_name, &defun.body);
    self.record_circuit_bounds(&circuit_name, fn_meta, arguments.len(), witness_count);

    self.ir.add_circuit(CircuitBody {
      name: circuit_name.clone(),
      internal_name: circuit_name,
      internal_uniq: None,
      exported,
      pure: false,
      proof,
      arguments,
      result_type,
      body,
    });
  }

  fn bind_function_params(
    &mut self,
    raw_fn_name: &str,
    circuit_name: &str,
    args: &[Arg],
    fn_meta: Option<&ZkFnMeta>,
  ) -> (Vec<Argument>, Vec<LocalBinding>, Vec<Statement>, usize) {
    let mut public_args = Vec::new();
    let mut env = Vec::with_capacity(args.len());
    let mut stmts = Vec::new();
    let mut witness_count = 0_usize;

    for arg in args {
      let param_ir = sanitize_ident(&arg.name);
      let param_key = format!("{circuit_name}.{param_ir}");
      let arg_type = self.resolve_fn_param_type(raw_fn_name, arg, fn_meta, Some(&param_key));
      let is_witness = fn_meta.is_some_and(|m| m.witness_params.contains(arg.name.as_ref()));

      if is_witness {
        witness_count = witness_count.saturating_add(1);
        self.privacy.field_classes.insert(param_key, PrivacyClass::Private);
        let wit_name = format!("{circuit_name}_{param_ir}");
        self.register_witness(Witness {
          name: wit_name.clone(),
          arguments: Vec::new(),
          result_type: arg_type.clone(),
        });
        stmts.push(Statement::Const {
          binding: BindingTarget {
            name: param_ir.clone(),
            binding_type: arg_type.clone(),
          },
          value: Expression::Call {
            span: None,
            function: wit_name,
            function_uniq: None,
            arguments: Vec::new(),
          },
        });
      } else {
        self.privacy.field_classes.insert(param_key, PrivacyClass::Public);
        public_args.push(Argument {
          name: param_ir.clone(),
          arg_type: arg_type.clone(),
        });
      }
      env.push(LocalBinding::new(param_ir, arg_type));
    }

    (public_args, env, stmts, witness_count)
  }

  fn record_cap_usage(&mut self, circuit_name: &str, body: &Body) {
    let usage = collect_cap_usage(body);
    if !usage.acquires.is_empty() || !usage.requires.is_empty() || !usage.emits.is_empty() {
      self.capabilities.circuit_usage.insert(circuit_name.to_owned(), usage);
    }
  }

  fn record_circuit_bounds(
    &mut self,
    circuit_name: &str,
    fn_meta: Option<&ZkFnMeta>,
    pub_inputs: usize,
    wit_count: usize,
  ) {
    let max_constraints = fn_meta
      .and_then(|m| m.circuit_bounds.as_ref())
      .and_then(|b| b.max_constraints);
    let max_public_inputs = u32::try_from(pub_inputs).ok();
    let max_witness_elements = u32::try_from(wit_count).ok();
    self.privacy.circuit_bounds.insert(
      circuit_name.to_owned(),
      CircuitBoundsMeta {
        max_constraints,
        max_public_inputs,
        max_witness_elements,
      },
    );
  }

  fn lower_expr(
    &mut self,
    body: &Body,
    id: ExprId,
    expected_ty: Option<&TypeDescriptor>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let span = body.span(id);
    match body.expr(id) {
      Expr::Const(lit) => self.lower_literal(lit, expected_ty, span),
      Expr::Value(val) => self.lower_pact_value(val, expected_ty, span),
      Expr::Var(name) => self.lower_var(name, expected_ty, env, stmts, span),
      Expr::Let {
        arg,
        value,
        body: inner,
      } => {
        if is_block_time_expr(body, *value) {
          let local_name = self.fresh_local(&arg.name);
          env.push(LocalBinding {
            ir_name: local_name,
            ty: u64_descriptor(),
            is_block_time: true,
          });
          let res = self.lower_expr(body, *inner, expected_ty, env, stmts);
          env.pop();
          return res;
        }
        let bits = self
          .current_fn_meta
          .and_then(|m| m.field_bits.get(arg.name.as_ref()).copied().or(m.default_field_bits));
        // Ignore erased container types (`AnyObject`/`Any`/`AnyList`) from desugared
        // `(maybe T)` / `(either A B)` / `jubjub-point` annotations so the lowered
        // expression's concrete `Struct` / `Vector` type is preserved.
        let declared_ty = arg.ty.as_ref().and_then(|ty| {
          if matches!(ty, Type::AnyObject | Type::Any | Type::AnyList) {
            None
          } else {
            Some(self.lower_type(Some(ty), bits, None))
          }
        });
        let val = self.lower_expr(body, *value, declared_ty.as_ref(), env, stmts);
        let local_name = self.fresh_local(&arg.name);
        // Preserve `Bytes<32>` (from `zk.commit` / `zk.persistent-hash`) even when Pact
        // typed the binding as `:integer`, so full 256-bit hashes/commitments are not
        // prematurely degraded unless used in a `Field` context.
        let binding_type = match (&declared_ty, &val.ty) {
          (Some(TypeDescriptor::Field), TypeDescriptor::Bytes { length: 32 }) => bytes32_descriptor(),
          (Some(dt), _) if dt == &val.ty => dt.clone(),
          (Some(dt), _) => {
            let coerced = self.coerce_expr(val, dt, stmts);
            stmts.push(Statement::Const {
              binding: BindingTarget {
                name: local_name.clone(),
                binding_type: coerced.ty.clone(),
              },
              value: coerced.expr,
            });
            env.push(LocalBinding::new(local_name, coerced.ty));
            let res = self.lower_expr(body, *inner, expected_ty, env, stmts);
            env.pop();
            return res;
          },
          (None, _) => val.ty.clone(),
        };
        stmts.push(Statement::Const {
          binding: BindingTarget {
            name: local_name.clone(),
            binding_type: binding_type.clone(),
          },
          value: val.expr,
        });
        env.push(LocalBinding::new(local_name, binding_type));
        let res = self.lower_expr(body, *inner, expected_ty, env, stmts);
        env.pop();
        res
      },
      Expr::Sequence(first, second) => {
        let first_val = self.lower_expr(body, *first, None, env, stmts);
        if expr_has_side_effects(&first_val.expr) {
          stmts.push(Statement::Expr { value: first_val.expr });
        }
        self.lower_expr(body, *second, expected_ty, env, stmts)
      },
      Expr::List(items) => self.lower_list(body, items, expected_ty, env, stmts),
      Expr::Object(fields) => self.lower_object(body, fields, expected_ty, env, stmts, span),
      Expr::Form(form) => self.lower_form(body, form, expected_ty, env, stmts, span),
      Expr::App { func, args } => self.lower_app(*func, Call::new(body, args, expected_ty, span), env, stmts),
      Expr::Lam { body: inner, .. } | Expr::Nullary(inner) => self.lower_expr(body, *inner, expected_ty, env, stmts),
      Expr::Builtin(b) => {
        self.push_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!(
            "unapplied builtin `{}` is not supported on the Midnight target",
            b.name()
          ),
          Some(span),
        );
        TypedExpr::unit()
      },
      Expr::HostNative(_) => {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          "host native values are not supported on the Midnight target",
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }

  fn lower_list(
    &mut self,
    body: &Body,
    items: &[ExprId],
    expected_ty: Option<&TypeDescriptor>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let expected_elt = match expected_ty {
      Some(TypeDescriptor::Vector { elt_type, .. }) => Some(elt_type.as_ref()),
      _ => None,
    };
    let mut lowered = Vec::with_capacity(items.len());
    for &item in items {
      lowered.push(self.lower_expr(body, item, expected_elt, env, stmts));
    }
    let elt_ty = if let Some(exp) = expected_elt {
      exp.clone()
    } else if let Some(first) = lowered.first() {
      let mut unified = first.ty.clone();
      for item in lowered.iter().skip(1) {
        unified = Self::unify_types(&unified, &item.ty);
      }
      unified
    } else {
      TypeDescriptor::Field
    };
    let vec_items: Vec<TupleItem> = lowered
      .into_iter()
      .map(|item| {
        let coerced = self.coerce_expr(item, &elt_ty, stmts);
        TupleItem {
          kind: "single".to_owned(),
          length: None,
          value: coerced.expr,
        }
      })
      .collect();
    let length = u32::try_from(vec_items.len()).unwrap_or(0);
    TypedExpr {
      expr: Expression::Vector { items: vec_items },
      ty: TypeDescriptor::Vector {
        length,
        elt_type: Box::new(elt_ty),
      },
    }
  }

  fn resolve_object_schema(
    &self,
    sorted_field_names: &[String],
    expected_ty: Option<&TypeDescriptor>,
  ) -> Option<TypeDescriptor> {
    if let Some(TypeDescriptor::Struct { name, elements }) = expected_ty
      && elements.len() == sorted_field_names.len()
      && elements
        .iter()
        .all(|f| sorted_field_names.binary_search(&f.name).is_ok())
    {
      return Some(TypeDescriptor::Struct {
        name: name.clone(),
        elements: elements.clone(),
      });
    }
    self.schemas_by_fields.get(sorted_field_names).cloned()
  }

  fn lower_untyped_maybe_or_either(
    &mut self,
    body: &Body,
    by_name: &BTreeMap<String, ExprId>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> Option<TypedExpr> {
    if by_name.len() == 2
      && let (Some(&is_some_id), Some(&value_id)) = (by_name.get("is_some"), by_name.get("value"))
    {
      let is_some_val = self.lower_expr(body, is_some_id, Some(&TypeDescriptor::Boolean), env, stmts);
      let is_some_bool = self.coerce_expr(is_some_val, &TypeDescriptor::Boolean, stmts);
      let val = self.lower_expr(body, value_id, None, env, stmts);
      let struct_ty = maybe_descriptor(val.ty);
      return Some(TypedExpr {
        expr: Expression::New {
          of_type: struct_ty.clone(),
          arguments: vec![is_some_bool.expr, val.expr],
        },
        ty: struct_ty,
      });
    }
    if by_name.len() == 3
      && let (Some(&is_left_id), Some(&left_id), Some(&right_id)) =
        (by_name.get("is_left"), by_name.get("left"), by_name.get("right"))
    {
      let is_left_val = self.lower_expr(body, is_left_id, Some(&TypeDescriptor::Boolean), env, stmts);
      let is_left_bool = self.coerce_expr(is_left_val, &TypeDescriptor::Boolean, stmts);
      let left_val = self.lower_expr(body, left_id, None, env, stmts);
      let right_val = self.lower_expr(body, right_id, None, env, stmts);
      let struct_ty = either_descriptor(left_val.ty, right_val.ty);
      return Some(TypedExpr {
        expr: Expression::New {
          of_type: struct_ty.clone(),
          arguments: vec![is_left_bool.expr, left_val.expr, right_val.expr],
        },
        ty: struct_ty,
      });
    }
    None
  }

  fn lower_object(
    &mut self,
    body: &Body,
    fields: &[(kda_pact_value::Field, ExprId)],
    expected_ty: Option<&TypeDescriptor>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let mut by_name: BTreeMap<String, ExprId> = BTreeMap::new();
    for (field, expr_id) in fields {
      by_name.insert(sanitize_ident(field.0.as_ref()), *expr_id);
    }
    let field_names: Vec<String> = by_name.keys().cloned().collect();

    let is_zero_lit = |eid: ExprId| matches!(body.expr(eid), Expr::Const(Literal::Integer(n)) if n.is_zero());
    let bool_field = |key: &str| {
      by_name.get(key).and_then(|&eid| match body.expr(eid) {
        Expr::Const(Literal::Bool(b)) => Some(*b),
        _ => None,
      })
    };

    if let Some(TypeDescriptor::Struct { name, elements }) = self.resolve_object_schema(&field_names, expected_ty) {
      let mut values = Vec::with_capacity(elements.len());
      let maybe_is_none = name == "Maybe" && bool_field("is_some") == Some(false);
      let either_is_left = if name == "Either" { bool_field("is_left") } else { None };
      for sf in &elements {
        if let Some(&expr_id) = by_name.get(&sf.name) {
          let is_inactive_placeholder = is_zero_lit(expr_id)
            && ((maybe_is_none && sf.name == "value")
              || (either_is_left == Some(true) && sf.name == "right")
              || (either_is_left == Some(false) && sf.name == "left"));
          if is_inactive_placeholder {
            values.push(Expression::Default {
              of_type: sf.field_type.clone(),
            });
          } else {
            let lowered = self.lower_expr(body, expr_id, Some(&sf.field_type), env, stmts);
            let coerced = self.coerce_expr(lowered, &sf.field_type, stmts);
            values.push(coerced.expr);
          }
        } else {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("object literal missing field `{}` required by schema `{name}`", sf.name),
            Some(span),
          );
          values.push(Expression::Default {
            of_type: sf.field_type.clone(),
          });
        }
      }
      let struct_ty = TypeDescriptor::Struct { name, elements };
      return TypedExpr {
        expr: Expression::New {
          of_type: struct_ty.clone(),
          arguments: values,
        },
        ty: struct_ty,
      };
    }

    if let Some(adt) = self.lower_untyped_maybe_or_either(body, &by_name, env, stmts) {
      return adt;
    }

    // Anonymous object (e.g. `yield { "locked": amount }`): give it a unique named Struct descriptor.
    let mut struct_fields = Vec::with_capacity(fields.len());
    let mut values = Vec::with_capacity(fields.len());
    for (field, expr_id) in fields {
      let val = self.lower_expr(body, *expr_id, None, env, stmts);
      struct_fields.push(StructField {
        name: sanitize_ident(field.0.as_ref()),
        field_type: val.ty,
      });
      values.push(val.expr);
    }
    let id = self.anon_struct_counter;
    self.anon_struct_counter = self.anon_struct_counter.saturating_add(1);
    let struct_name = format!("Record_{id}");
    let struct_ty = TypeDescriptor::Struct {
      name: struct_name.clone(),
      elements: struct_fields,
    };
    self.ir.add_descriptor(struct_name, struct_ty.clone());
    TypedExpr {
      expr: Expression::New {
        of_type: struct_ty.clone(),
        arguments: values,
      },
      ty: struct_ty,
    }
  }

  fn lower_var(
    &mut self,
    name: &Name,
    expected_ty: Option<&TypeDescriptor>,
    env: &[LocalBinding],
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    match &name.kind {
      NameKind::Bound(idx) | NameKind::Dynamic { index: idx, .. } => {
        let slot = env.len().checked_sub((*idx as usize) + 1);
        if let Some(binding) = slot.and_then(|i| env.get(i)) {
          TypedExpr {
            expr: Expression::Var {
              name: binding.ir_name.clone(),
            },
            ty: binding.ty.clone(),
          }
        } else {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("unbound variable `{}` during Midnight IR lowering", name.text),
            Some(span),
          );
          TypedExpr::unit()
        }
      },
      NameKind::TopLevel(module_name, _) => {
        if module_name == &self.module.name
          && let Some(&defconst) = self.consts.get(name.text.as_ref())
        {
          return match &defconst.value {
            ConstValue::Value(v) => self.lower_pact_value(v, expected_ty, span),
            ConstValue::Term(const_body) => {
              let mut empty_env = Vec::new();
              self.lower_expr(const_body, const_body.root(), expected_ty, &mut empty_env, stmts)
            },
          };
        }
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "unsupported top-level reference `{module_name}.{}` on the Midnight target",
            name.text
          ),
          Some(span),
        );
        TypedExpr::unit()
      },
      NameKind::ModRef(..) => {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "module reference `{}` is not supported on the Midnight target",
            name.text
          ),
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }

  fn lower_enforce_one(
    &mut self,
    body: &Body,
    msg: ExprId,
    checks: ExprId,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let message = extract_string_const(body, msg).unwrap_or_else(|| "enforce-one failed".to_owned());
    let cond_expr = if let Expr::List(items) = body.expr(checks) {
      let mut iter = items.iter().copied();
      if let Some(first) = iter.next() {
        let mut acc = self.lower_expr(body, first, Some(&TypeDescriptor::Boolean), env, stmts);
        acc = self.coerce_expr(acc, &TypeDescriptor::Boolean, stmts);
        for next_id in iter {
          acc = self.lower_short_circuit_with_lhs(false, acc, body, next_id, env, stmts);
        }
        acc.expr
      } else {
        Expression::Literal {
          value: RuntimeValue::Bool(false),
        }
      }
    } else {
      let c = self.lower_expr(body, checks, Some(&TypeDescriptor::Boolean), env, stmts);
      self.coerce_expr(c, &TypeDescriptor::Boolean, stmts).expr
    };
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(cond_expr),
        message,
      },
    });
    TypedExpr::bool_lit(true)
  }

  fn lower_form(
    &mut self,
    body: &Body,
    form: &Form,
    expected_ty: Option<&TypeDescriptor>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    match *form {
      Form::If(cond, then_id, else_id) => {
        self.lower_if(body, Conditional { cond, then_id, else_id }, expected_ty, env, stmts)
      },
      Form::And(a, b) => self.lower_short_circuit(true, body, a, b, env, stmts),
      Form::Or(a, b) => self.lower_short_circuit(false, body, a, b, env, stmts),
      Form::Enforce(cond, msg) => {
        let cond_val = self.lower_expr(body, cond, Some(&TypeDescriptor::Boolean), env, stmts);
        let cond_bool = self.coerce_expr(cond_val, &TypeDescriptor::Boolean, stmts);
        let message = extract_string_const(body, msg).unwrap_or_else(|| "assertion failed".to_owned());
        stmts.push(Statement::Expr {
          value: Expression::Assert {
            cond: Box::new(cond_bool.expr),
            message,
          },
        });
        TypedExpr::bool_lit(true)
      },
      Form::EnforceOne(msg, checks) => self.lower_enforce_one(body, msg, checks, env, stmts),
      Form::WithCapability(cap_app, inner) => {
        let Some(cap_name) = extract_cap_name(body, cap_app) else {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`with-capability` requires a static module capability invocation on the Midnight target",
            Some(span),
          );
          return TypedExpr::unit();
        };
        self.emit_with_capability_checks(&cap_name, body, cap_app, env, stmts, span);
        let saved_caps = self.granted_caps.clone();
        self.granted_caps.extend(self.expand_cap_grants(&cap_name));
        let res = self.lower_expr(body, inner, expected_ty, env, stmts);
        self.granted_caps = saved_caps;
        res
      },
      Form::Pure(inner) => self.lower_expr(body, inner, expected_ty, env, stmts),
      Form::Try(fallback, try_body) => {
        // Recognize `(ledger.has? map-tbl key)` desugaring from `kda-pact-ir`:
        // `(try false (begin (read map-tbl key) true))` → `Map.member(map-tbl, key)`.
        if let Expr::Const(Literal::Bool(false)) = body.expr(fallback)
          && let Expr::Sequence(first, second) = body.expr(try_body)
          && matches!(body.expr(*second), Expr::Const(Literal::Bool(true)))
          && let Expr::App { func, args } = body.expr(*first)
          && matches!(body.expr(*func), Expr::Builtin(Builtin::Read))
          && let Some(&tbl_id) = args.first()
          && let Some(binding) = self.resolve_table_binding(body, tbl_id)
          && matches!(binding.role, TableRole::Ledger | TableRole::Nullifier)
          && matches!(binding.adt, TableAdt::Map | TableAdt::Set)
        {
          let adt_name = if binding.adt == TableAdt::Map { "Map" } else { "Set" };
          let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
          return TypedExpr {
            expr: map_or_set_member_op(
              adt_name,
              &binding.ir_name,
              binding.ledger_index,
              &binding.key_type,
              &key_ref,
            ),
            ty: TypeDescriptor::Boolean,
          };
        }
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          "general `try` exception handling is not supported on the Midnight ZK target",
          Some(span),
        );
        TypedExpr::unit()
      },
      Form::CreateUserGuard(_) => {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          "`create-user-guard` is not supported on the Midnight ZK target",
          Some(span),
        );
        TypedExpr::unit()
      },
      Form::Error(msg) => {
        let message = extract_string_const(body, msg).unwrap_or_else(|| "error".to_owned());
        stmts.push(Statement::Expr {
          value: Expression::Assert {
            cond: Box::new(Expression::Literal {
              value: RuntimeValue::Bool(false),
            }),
            message,
          },
        });
        expected_ty.map_or_else(TypedExpr::unit, |ty| TypedExpr {
          expr: Expression::Default { of_type: ty.clone() },
          ty: ty.clone(),
        })
      },
    }
  }

  fn lower_if(
    &mut self,
    body: &Body,
    Conditional { cond, then_id, else_id }: Conditional,
    expected_ty: Option<&TypeDescriptor>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let cond_val = self.lower_expr(body, cond, Some(&TypeDescriptor::Boolean), env, stmts);
    let cond_bool = self.coerce_expr(cond_val, &TypeDescriptor::Boolean, stmts);

    let mut then_stmts = Vec::new();
    let then_res = self.lower_expr(body, then_id, expected_ty, env, &mut then_stmts);

    let else_expected = expected_ty.or_else(|| match &then_res.ty {
      TypeDescriptor::Struct { name, .. } if name == "Maybe" => {
        let is_none_placeholder = matches!(
          &then_res.expr,
          Expression::New { arguments, .. }
            if matches!(arguments.first(), Some(Expression::Literal { value: RuntimeValue::Bool(false) }))
        );
        (!is_none_placeholder).then_some(&then_res.ty)
      },
      TypeDescriptor::Enum { .. } => Some(&then_res.ty),
      _ => None,
    });
    let mut else_stmts = Vec::new();
    let else_res = self.lower_expr(body, else_id, else_expected, env, &mut else_stmts);

    let res_ty = expected_ty
      .cloned()
      .unwrap_or_else(|| Self::unify_branch_types(&then_res, &else_res));
    let then_val = self.coerce_expr(then_res, &res_ty, &mut then_stmts);
    let else_val = self.coerce_expr(else_res, &res_ty, &mut else_stmts);

    let has_branch_effects = !then_stmts.is_empty()
      || !else_stmts.is_empty()
      || expr_has_side_effects(&then_val.expr)
      || expr_has_side_effects(&else_val.expr);

    if !has_branch_effects {
      return TypedExpr {
        expr: Expression::If {
          cond: Box::new(cond_bool.expr),
          then: Box::new(then_val.expr),
          r#else: Box::new(else_val.expr),
        },
        ty: res_ty,
      };
    }

    if is_unit_type(&res_ty) {
      if expr_has_side_effects(&then_val.expr) || then_stmts.is_empty() {
        then_stmts.push(Statement::Expr { value: then_val.expr });
      }
      if expr_has_side_effects(&else_val.expr) || else_stmts.is_empty() {
        else_stmts.push(Statement::Expr { value: else_val.expr });
      }
      stmts.push(Statement::If {
        cond: cond_bool.expr,
        then: Box::new(compact_statements(then_stmts)),
        r#else: Some(Box::new(compact_statements(else_stmts))),
      });
      return TypedExpr::unit();
    }

    let res_var = self.fresh_local("if_res");
    stmts.push(Statement::ConstDestructure {
      bindings: vec![BindingTarget {
        name: res_var.clone(),
        binding_type: res_ty.clone(),
      }],
    });
    then_stmts.push(Statement::Expr {
      value: Expression::Assign {
        name: res_var.clone(),
        value: Box::new(then_val.expr),
      },
    });
    else_stmts.push(Statement::Expr {
      value: Expression::Assign {
        name: res_var.clone(),
        value: Box::new(else_val.expr),
      },
    });
    stmts.push(Statement::If {
      cond: cond_bool.expr,
      then: Box::new(compact_statements(then_stmts)),
      r#else: Some(Box::new(compact_statements(else_stmts))),
    });
    TypedExpr {
      expr: Expression::Var { name: res_var },
      ty: res_ty,
    }
  }

  fn unify_branch_types(a: &TypedExpr, b: &TypedExpr) -> TypeDescriptor {
    let tag_bool = |e: &Expression| match e {
      Expression::New { arguments, .. } => match arguments.first() {
        Some(Expression::Literal {
          value: RuntimeValue::Bool(flag),
        }) => Some(*flag),
        _ => None,
      },
      _ => None,
    };
    match (&a.ty, &b.ty) {
      (TypeDescriptor::Struct { name: n1, .. }, TypeDescriptor::Struct { name: n2, .. })
        if n1 == "Maybe" && n2 == "Maybe" =>
      {
        match (tag_bool(&a.expr), tag_bool(&b.expr)) {
          (Some(false), Some(true)) => return b.ty.clone(),
          (Some(true), Some(false)) => return a.ty.clone(),
          _ => {},
        }
      },
      (TypeDescriptor::Struct { name: n1, elements: e1 }, TypeDescriptor::Struct { name: n2, elements: e2 })
        if n1 == "Either" && n2 == "Either" && e1.len() == 3 && e2.len() == 3 =>
      {
        match (tag_bool(&a.expr), tag_bool(&b.expr)) {
          (Some(true), Some(false)) => {
            return either_descriptor(e1[1].field_type.clone(), e2[2].field_type.clone());
          },
          (Some(false), Some(true)) => {
            return either_descriptor(e2[1].field_type.clone(), e1[2].field_type.clone());
          },
          _ => {},
        }
      },
      _ => {},
    }
    Self::unify_types(&a.ty, &b.ty)
  }

  fn lower_short_circuit(
    &mut self,
    is_and: bool,
    body: &Body,
    a: ExprId,
    b: ExprId,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let lhs = self.lower_expr(body, a, Some(&TypeDescriptor::Boolean), env, stmts);
    let lhs = self.coerce_expr(lhs, &TypeDescriptor::Boolean, stmts);
    self.lower_short_circuit_with_lhs(is_and, lhs, body, b, env, stmts)
  }

  fn lower_short_circuit_with_lhs(
    &mut self,
    is_and: bool,
    lhs: TypedExpr,
    body: &Body,
    b: ExprId,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let mut rhs_stmts = Vec::new();
    let rhs = self.lower_expr(body, b, Some(&TypeDescriptor::Boolean), env, &mut rhs_stmts);
    let rhs = self.coerce_expr(rhs, &TypeDescriptor::Boolean, &mut rhs_stmts);

    if rhs_stmts.is_empty() && !expr_has_side_effects(&rhs.expr) {
      let expr = if is_and {
        Expression::And {
          left: Box::new(lhs.expr),
          right: Box::new(rhs.expr),
        }
      } else {
        Expression::Or {
          left: Box::new(lhs.expr),
          right: Box::new(rhs.expr),
        }
      };
      return TypedExpr {
        expr,
        ty: TypeDescriptor::Boolean,
      };
    }

    // Isolate RHS statements / side effects under `Statement::If` so short-circuit
    // semantics are preserved.
    let res_var = self.fresh_local(if is_and { "and_res" } else { "or_res" });
    stmts.push(Statement::ConstDestructure {
      bindings: vec![BindingTarget {
        name: res_var.clone(),
        binding_type: TypeDescriptor::Boolean,
      }],
    });
    rhs_stmts.push(Statement::Expr {
      value: Expression::Assign {
        name: res_var.clone(),
        value: Box::new(rhs.expr),
      },
    });
    let short_stmt = Statement::Expr {
      value: Expression::Assign {
        name: res_var.clone(),
        value: Box::new(Expression::Literal {
          value: RuntimeValue::Bool(!is_and),
        }),
      },
    };
    let (then_stmt, else_stmt) = if is_and {
      (compact_statements(rhs_stmts), short_stmt)
    } else {
      (short_stmt, compact_statements(rhs_stmts))
    };
    stmts.push(Statement::If {
      cond: lhs.expr,
      then: Box::new(then_stmt),
      r#else: Some(Box::new(else_stmt)),
    });
    TypedExpr {
      expr: Expression::Var { name: res_var },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn emit_with_capability_checks(
    &mut self,
    cap_name: &str,
    body: &Body,
    cap_app: ExprId,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) {
    let managed = self.managed_caps.get(cap_name).cloned();
    let Some(managed_info) = managed else {
      let cap_check = self.lower_cap_invocation(body, cap_app, env, stmts, span);
      stmts.push(Statement::Expr {
        value: Expression::Assert {
          cond: Box::new(cap_check.expr),
          message: format!("capability `{cap_name}` denied"),
        },
      });
      return;
    };

    // Evaluate capability arguments once and bind non-var expressions to locals so
    // the cap predicate, @managed manager circuit, and MIP-0002 event share them cleanly.
    let (sig, bound_args) = if let Expr::App { func, args } = body.expr(cap_app)
      && let Expr::Var(Name { text, .. }) = body.expr(*func)
      && let Some(sig) = self.cap_sigs.get(text.as_ref()).cloned()
    {
      let mut bound = Vec::with_capacity(args.len());
      for (i, &a) in args.iter().enumerate() {
        let exp = sig.arg_types.get(i);
        let val = self.lower_expr(body, a, exp, env, stmts);
        let coerced = if let Some(t) = exp {
          self.coerce_expr(val, t, stmts)
        } else {
          val
        };
        let ty = coerced.ty.clone();
        let ref_expr = self.bind_vm_ref(coerced, "cap_arg", stmts);
        bound.push(TypedExpr { expr: ref_expr, ty });
      }
      (sig, bound)
    } else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "capability expression must reference a module `defcap` on the Midnight target",
        Some(span),
      );
      return;
    };

    // 1. Assert the capability predicate helper circuit returns true.
    let cap_call = Expression::Call {
      span: None,
      function: sig.ir_name,
      function_uniq: None,
      arguments: bound_args.iter().map(|a| a.expr.clone()).collect(),
    };
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(cap_call),
        message: format!("capability `{cap_name}` denied"),
      },
    });

    // 2. For `@managed param manager`, invoke the manager circuit to enforce its
    //    allowance invariants on the requested managed parameter.
    if let (Some(param_idx), Some(manager_raw)) = (managed_info.param_index, managed_info.manager_raw.as_deref())
      && let Some(req_val) = bound_args.get(param_idx).cloned()
      && let Some(mgr_sig) = self.defun_sigs.get(manager_raw).cloned()
    {
      let managed_arg = match mgr_sig.arg_types.first() {
        Some(t) => self.coerce_expr(req_val.clone(), t, stmts),
        None => req_val.clone(),
      };
      let requested_arg = match mgr_sig.arg_types.get(1) {
        Some(t) => self.coerce_expr(req_val, t, stmts),
        None => req_val,
      };
      let rem_var = self.fresh_local("managed_rem");
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: rem_var,
          binding_type: mgr_sig.result_type,
        },
        value: Expression::Call {
          span: None,
          function: mgr_sig.ir_name,
          function_uniq: None,
          arguments: vec![managed_arg.expr, requested_arg.expr],
        },
      });
    }

    // 3. Emit the MIP-0002 event automatically attached to every `@managed` capability.
    let (payload_val, payload_length) = self.encode_event_payload(cap_name, bound_args);
    let payload_ty = payload_val.ty.clone();
    let payload_ref = self.bind_vm_ref(payload_val, "managed_event_payload", stmts);
    let vm_ops = emit_log_vm_ops(&payload_ty, &payload_ref);
    stmts.push(Statement::Expr {
      value: Expression::Emit {
        span: None,
        event_version: 1,
        event_tag: managed_info.event_tag,
        payload_length,
        payload: Box::new(payload_ref),
        vm_ops,
      },
    });
  }

  fn lower_cap_invocation(
    &mut self,
    body: &Body,
    cap_expr: ExprId,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    if let Expr::App { func, args } = body.expr(cap_expr)
      && let Expr::Var(Name { text, .. }) = body.expr(*func)
      && let Some(sig) = self.cap_sigs.get(text.as_ref()).cloned()
    {
      let mut lowered_args = Vec::with_capacity(args.len());
      for (i, &a) in args.iter().enumerate() {
        let exp = sig.arg_types.get(i);
        let val = self.lower_expr(body, a, exp, env, stmts);
        let coerced = if let Some(t) = exp {
          self.coerce_expr(val, t, stmts)
        } else {
          val
        };
        lowered_args.push(coerced.expr);
      }
      return TypedExpr {
        expr: Expression::Call {
          span: None,
          function: sig.ir_name,
          function_uniq: None,
          arguments: lowered_args,
        },
        ty: TypeDescriptor::Boolean,
      };
    }
    self.push_error(
      DIAG_TARGET_INCOMPATIBLE,
      "capability expression must reference a module `defcap` on the Midnight target",
      Some(span),
    );
    TypedExpr::bool_lit(false)
  }

  fn lower_app(
    &mut self,
    func: ExprId,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty,
      span,
    } = call;
    match body.expr(func) {
      Expr::Builtin(builtin) => self.lower_builtin(*builtin, call, env, stmts),
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(mod_name, _),
      }) if is_zk_module(mod_name) => self.lower_zk_intrinsic(text.as_ref(), call, env, stmts),
      Expr::Var(Name {
        text,
        kind: NameKind::TopLevel(mod_name, _),
      }) if mod_name == &self.module.name && self.defuns.contains_key(text.as_ref()) => {
        let sig = self.defun_sigs.get(text.as_ref()).cloned();
        let mut lowered_args = Vec::with_capacity(args.len());
        for (i, &a) in args.iter().enumerate() {
          let exp = sig.as_ref().and_then(|s| s.arg_types.get(i));
          let val = self.lower_expr(body, a, exp, env, stmts);
          let coerced = if let Some(t) = exp {
            self.coerce_expr(val, t, stmts)
          } else {
            val
          };
          lowered_args.push(coerced.expr);
        }
        let (fn_name, res_ty) = sig.map_or_else(
          || (sanitize_ident(text), TypeDescriptor::Field),
          |s| (s.ir_name, s.result_type),
        );
        TypedExpr {
          expr: Expression::Call {
            span: None,
            function: fn_name,
            function_uniq: None,
            arguments: lowered_args,
          },
          ty: res_ty,
        }
      },
      Expr::Var(Name {
        text,
        kind: NameKind::Dynamic { member, index },
      }) => self.lower_modref_call(text.as_ref(), member.as_ref(), *index, call, env, stmts),
      Expr::Lam {
        args: lam_args,
        body: lam_body,
      } => {
        let mut bound = Vec::with_capacity(lam_args.len());
        for (param, &arg_id) in lam_args.iter().zip(args.iter()) {
          let param_ty = param.ty.as_ref().map(|ty| self.lower_type(Some(ty), None, None));
          let val = self.lower_expr(body, arg_id, param_ty.as_ref(), env, stmts);
          let local_name = self.fresh_local(&param.name);
          stmts.push(Statement::Const {
            binding: BindingTarget {
              name: local_name.clone(),
              binding_type: val.ty.clone(),
            },
            value: val.expr,
          });
          bound.push(LocalBinding::new(local_name, val.ty));
        }
        let saved = env.len();
        env.extend(bound);
        let res = self.lower_expr(body, *lam_body, expected_ty, env, stmts);
        env.truncate(saved);
        res
      },
      other => {
        let callee_desc = match other {
          Expr::Var(n) => format!("`{}`", n.text),
          _ => "dynamic function expression".to_owned(),
        };
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("unsupported call to {callee_desc} on the Midnight target"),
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }

  fn lower_modref_call(
    &mut self,
    holder: &str,
    member: &str,
    index: u32,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty,
      span,
    } = call;
    let slot = env.len().checked_sub((index as usize) + 1);
    let Some(binding) = slot.and_then(|i| env.get(i)).cloned() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("unbound module reference `{holder}` in call `{holder}::{member}`"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let TypeDescriptor::Contract {
      name: contract_name, ..
    } = &binding.ty
    else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "dynamic call `{holder}::{member}` requires a `module{{iface}}` binding, got {}",
          binding.ty
        ),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let contract_name = contract_name.clone();
    let circuit_name = sanitize_ident(member);

    let known_sig = self
      .contract_sigs
      .get(&contract_name)
      .and_then(|sigs| sigs.iter().find(|s| s.name == circuit_name))
      .cloned();

    let mut lowered_args = Vec::with_capacity(args.len());
    let mut arg_types = Vec::with_capacity(args.len());
    for (i, &arg_id) in args.iter().enumerate() {
      let exp = known_sig.as_ref().and_then(|s| s.argument_types.get(i));
      let val = self.lower_expr(body, arg_id, exp, env, stmts);
      let coerced = if let Some(t) = exp {
        self.coerce_expr(val, t, stmts)
      } else {
        val
      };
      arg_types.push(coerced.ty);
      lowered_args.push(coerced.expr);
    }

    let result_type = known_sig.as_ref().map_or_else(
      || expected_ty.cloned().unwrap_or(TypeDescriptor::Field),
      |s| s.result_type.clone(),
    );

    let entry = self.contract_sigs.entry(contract_name.clone()).or_default();
    if !entry.iter().any(|s| s.name == circuit_name) {
      entry.push(ContractCircuitSig {
        name: circuit_name.clone(),
        argument_types: arg_types,
        result_type: result_type.clone(),
      });
    }
    let address_type = TypeDescriptor::Contract {
      name: contract_name,
      circuits: entry.clone(),
    };

    TypedExpr {
      expr: Expression::ContractCall {
        span: None,
        circuit: circuit_name,
        address: Box::new(Expression::Var { name: binding.ir_name }),
        address_type,
        arguments: lowered_args,
      },
      ty: result_type,
    }
  }

  fn lower_zk_witness(
    &mut self,
    body: &Body,
    args: &[ExprId],
    expected_ty: Option<&TypeDescriptor>,
    span: &Span,
  ) -> TypedExpr {
    let Some(raw_wit) = args.first().and_then(|&id| extract_string_const(body, id)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`zk.witness` requires a string literal witness name",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let wit_name = sanitize_ident(&raw_wit);
    let wit_ty = if let Some(b) = self.current_fn_meta.and_then(|m| m.field_bits.get(&raw_wit).copied()) {
      uint_descriptor(b)
    } else if let Some(exp) = expected_ty {
      exp.clone()
    } else if let Some(b) = self.current_fn_meta.and_then(|m| m.default_field_bits) {
      uint_descriptor(b)
    } else {
      TypeDescriptor::Field
    };
    self.register_witness(Witness {
      name: wit_name.clone(),
      arguments: Vec::new(),
      result_type: wit_ty.clone(),
    });
    TypedExpr {
      expr: Expression::Call {
        span: None,
        function: wit_name,
        function_uniq: None,
        arguments: Vec::new(),
      },
      ty: wit_ty,
    }
  }

  fn lower_zk_intrinsic(
    &mut self,
    intrinsic: &str,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty,
      span,
    } = call;
    match intrinsic {
      "witness" => self.lower_zk_witness(body, args, expected_ty, span),
      "disclose" => args.first().map_or_else(TypedExpr::unit, |&arg_id| {
        self.lower_expr(body, arg_id, expected_ty, env, stmts)
      }),
      "checkpoint" => {
        stmts.push(Statement::Expr { value: checkpoint_op() });
        TypedExpr::bool_lit(true)
      },
      "commit" | "transient-commit" => self.lower_zk_commit(intrinsic, call, env, stmts),
      "persistent-hash" | "transient-hash" | "degrade-to-transient" => self.lower_zk_hash(intrinsic, call, env, stmts),
      "merkle-member" => self.lower_merkle_member(body, args, env, stmts, span),
      "own-public-key" => self.emit_own_public_key(),
      "account-id" => self.lower_zk_account_id(call, env, stmts),
      "caller-contract" => self.emit_caller_contract(),
      "hash-to-curve" => {
        let Some(&arg_id) = args.first() else {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            "`zk.hash-to-curve` expects 1 argument",
            Some(span),
          );
          return TypedExpr::unit();
        };
        let input = self.lower_expr(body, arg_id, None, env, stmts);
        self.emit_hash_to_curve(input)
      },
      "verify-ed25519" | "verify-p256" | "verify-secp256k1" => self.lower_zk_signature(intrinsic, call, env, stmts),
      other => {
        self.push_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!("unknown `zk.{other}` intrinsic on the Midnight target"),
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }

  fn lower_zk_commit(
    &mut self,
    intrinsic: &str,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let (Some(&val_id), Some(&nonce_id)) = (args.first(), args.get(1)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`zk.{intrinsic}` expects 2 arguments"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let val = self.lower_expr(body, val_id, None, env, stmts);
    let nonce_exp = (intrinsic == "transient-commit").then_some(&TypeDescriptor::Field);
    let nonce = self.lower_expr(body, nonce_id, nonce_exp, env, stmts);
    if intrinsic == "commit" {
      self.emit_persistent_commit(val, nonce, stmts)
    } else {
      self.emit_transient_commit(val, nonce, stmts)
    }
  }

  fn lower_zk_hash(
    &mut self,
    intrinsic: &str,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`zk.{intrinsic}` expects 1 argument"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    match intrinsic {
      "persistent-hash" => {
        let input = self.lower_expr(body, arg_id, None, env, stmts);
        self.emit_persistent_hash(input)
      },
      "transient-hash" => {
        let input = self.lower_expr(body, arg_id, None, env, stmts);
        self.emit_transient_hash(input)
      },
      _ => {
        let b32 = bytes32_descriptor();
        let val = self.lower_expr(body, arg_id, Some(&b32), env, stmts);
        let val = self.coerce_expr(val, &b32, stmts);
        self.emit_degrade_to_transient(val.expr)
      },
    }
  }

  fn lower_zk_account_id(
    &mut self,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`zk.account-id` expects 1 argument (secret key)",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let b32 = bytes32_descriptor();
    let sk = self.lower_expr(body, arg_id, Some(&b32), env, stmts);
    let sk = self.coerce_expr(sk, &b32, stmts);
    self.emit_account_id(sk)
  }

  fn emit_caller_contract(&mut self) -> TypedExpr {
    let op = caller_op();
    let result_ty = match &op {
      Expression::AdtOp(inv) => inv.result_type.clone(),
      _ => unit_descriptor(),
    };
    self.register_nominal_descriptors(&result_ty);
    TypedExpr {
      expr: op,
      ty: result_ty,
    }
  }

  fn lower_zk_signature(
    &mut self,
    intrinsic: &str,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let (Some(&msg_id), Some(&sig_id), Some(&pk_id)) = (args.first(), args.get(1), args.get(2)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`zk.{intrinsic}` expects 3 arguments (msg, sig, pk)"),
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let b32 = bytes32_descriptor();
    let b64 = bytes64_descriptor();
    let msg = self.lower_expr(body, msg_id, Some(&b32), env, stmts);
    let sig = self.lower_expr(body, sig_id, Some(&b64), env, stmts);
    match intrinsic {
      "verify-ed25519" => {
        let pk = self.lower_expr(body, pk_id, Some(&b32), env, stmts);
        self.emit_ed25519_verify(msg, sig, pk, stmts)
      },
      "verify-p256" => {
        let pk = self.lower_expr(body, pk_id, Some(&TypeDescriptor::Secp256r1Point), env, stmts);
        self.emit_ecdsa_verify(
          "secp256r1EcdsaVerify",
          TypeDescriptor::Secp256r1Point,
          msg,
          sig,
          pk,
          stmts,
        )
      },
      _ => {
        let pk = self.lower_expr(body, pk_id, Some(&TypeDescriptor::Secp256k1Point), env, stmts);
        self.emit_ecdsa_verify(
          "secp256k1EcdsaVerify",
          TypeDescriptor::Secp256k1Point,
          msg,
          sig,
          pk,
          stmts,
        )
      },
    }
  }

  fn emit_merkle_fold_step(
    &mut self,
    path_var: &str,
    thash_uniq: u64,
    lvl: u8,
    acc_var: String,
    stmts: &mut Vec<Statement>,
  ) -> String {
    let entry_ty = merkle_path_entry_descriptor();
    let pair_ty = TypeDescriptor::Vector {
      length: 2,
      elt_type: Box::new(TypeDescriptor::Field),
    };
    let entry_var = self.fresh_local("merkle_entry");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: entry_var.clone(),
        binding_type: entry_ty.clone(),
      },
      value: Expression::VectorRef {
        value: Box::new(Expression::EltRef {
          value: Box::new(Expression::Var {
            name: path_var.to_owned(),
          }),
          field: "path".to_owned(),
          index: IntLit::ONE,
        }),
        index: Box::new(Expression::Literal {
          value: RuntimeValue::Int(i128::from(lvl)),
        }),
        result_type: entry_ty,
      },
    });
    let sib_expr = Expression::EltRef {
      value: Box::new(Expression::Var {
        name: entry_var.clone(),
      }),
      field: "sibling".to_owned(),
      index: IntLit::ZERO,
    };
    let goes_left_expr = Expression::EltRef {
      value: Box::new(Expression::Var { name: entry_var }),
      field: "goes_left".to_owned(),
      index: IntLit::ONE,
    };
    let pair_var = self.fresh_local("merkle_pair");
    let single = |value: Expression| TupleItem {
      kind: "single".to_owned(),
      length: None,
      value,
    };
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: pair_var.clone(),
        binding_type: pair_ty,
      },
      value: Expression::If {
        cond: Box::new(goes_left_expr),
        then: Box::new(Expression::Vector {
          items: vec![
            single(Expression::Var { name: acc_var.clone() }),
            single(sib_expr.clone()),
          ],
        }),
        r#else: Box::new(Expression::Vector {
          items: vec![single(sib_expr), single(Expression::Var { name: acc_var })],
        }),
      },
    });
    let next_acc = self.fresh_local("merkle_acc");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: next_acc.clone(),
        binding_type: TypeDescriptor::Field,
      },
      value: Expression::Call {
        span: None,
        function: "transientHash".to_owned(),
        function_uniq: Some(thash_uniq),
        arguments: vec![Expression::Var { name: pair_var }],
      },
    });
    next_acc
  }

  fn alloc_merkle_path_witness(&mut self, depth: u8, leaf_ref: &Expression, stmts: &mut Vec<Statement>) -> String {
    let entry_ty = merkle_path_entry_descriptor();
    let path_ty = merkle_path_descriptor(depth);
    self.add_descriptor_dedup("MerkleTreePathEntry", entry_ty);
    self.add_descriptor_dedup(&format!("MerkleTreePath_{depth}"), path_ty.clone());

    let call_idx = self.merkle_counter;
    self.merkle_counter = self.merkle_counter.saturating_add(1);
    let path_witness = format!("merkle_path_{call_idx}");
    self.register_witness(Witness {
      name: path_witness.clone(),
      arguments: vec![Argument {
        name: "leaf".to_owned(),
        arg_type: TypeDescriptor::Field,
      }],
      result_type: path_ty.clone(),
    });

    let path_var = self.fresh_local("merkle_path");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: path_var.clone(),
        binding_type: path_ty,
      },
      value: Expression::Call {
        span: None,
        function: path_witness,
        function_uniq: None,
        arguments: vec![leaf_ref.clone()],
      },
    });
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::Eq {
          of_type: Some(TypeDescriptor::Field),
          left: Box::new(Expression::EltRef {
            value: Box::new(Expression::Var { name: path_var.clone() }),
            field: "leaf".to_owned(),
            index: IntLit::ZERO,
          }),
          right: Box::new(leaf_ref.clone()),
        }),
        message: "merkle path leaf does not match commitment".to_owned(),
      },
    });
    path_var
  }

  fn resolve_merkle_tree_from_root_expr(&self, body: &Body, expr_id: ExprId) -> Option<TableBinding> {
    match body.expr(expr_id) {
      Expr::App { func, args } => match body.expr(*func) {
        Expr::Builtin(Builtin::At) if args.len() == 2 => self.resolve_merkle_tree_from_root_expr(body, args[1]),
        Expr::Builtin(Builtin::Read) if !args.is_empty() => {
          let binding = self.resolve_table_binding(body, args[0])?;
          matches!(
            binding.adt,
            TableAdt::HistoricMerkleTree { .. } | TableAdt::MerkleTree { .. }
          )
          .then_some(binding)
        },
        _ => None,
      },
      _ => None,
    }
  }

  /// Computes Midnight Ledger 9's canonical Merkle leaf hash
  /// `degradeToTransient(persistentHash(["mdn:lh", leaf]))`, matching
  /// `vm:leaf-hash` and `transient_crypto::merkle_tree::leaf_hash` bit-for-bit.
  fn emit_merkle_leaf_hash(
    &mut self,
    leaf_ref: Expression,
    leaf_ty: TypeDescriptor,
    stmts: &mut Vec<Statement>,
  ) -> Expression {
    let preimage = TypedExpr {
      expr: Expression::Tuple {
        items: vec![
          TupleItem {
            kind: "single".to_owned(),
            length: None,
            value: Expression::Literal {
              value: RuntimeValue::Bytes(b"mdn:lh".to_vec()),
            },
          },
          TupleItem {
            kind: "single".to_owned(),
            length: None,
            value: leaf_ref,
          },
        ],
      },
      ty: TypeDescriptor::Tuple {
        types: vec![TypeDescriptor::Bytes { length: 6 }, leaf_ty],
      },
    };
    let digest = self.emit_persistent_hash(preimage);
    let field_leaf = self.emit_degrade_to_transient(digest.expr);
    self.bind_vm_ref(field_leaf, "merkle_leaf_hash", stmts)
  }

  fn lower_merkle_member(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let (Some(&root_id), Some(&leaf_id)) = (args.first(), args.get(1)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`zk.merkle-member` expects 2 arguments (root, leaf)",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };

    let explicit_tree = self.resolve_merkle_tree_from_root_expr(body, root_id);

    let root_raw = if let Some(ref tree) = explicit_tree
      && tree.role == TableRole::Private
    {
      TypedExpr {
        expr: historic_merkle_root_op(&tree.ir_name, tree.ledger_index),
        ty: TypeDescriptor::Field,
      }
    } else {
      self.lower_expr(body, root_id, Some(&TypeDescriptor::Field), env, stmts)
    };
    let root_field = self.coerce_expr(root_raw, &TypeDescriptor::Field, stmts);
    let root_ref = self.bind_vm_ref(root_field, "merkle_expected_root", stmts);

    let leaf_expected = explicit_tree.as_ref().map(|t| &t.row_type);
    let leaf_raw = self.lower_expr(body, leaf_id, leaf_expected, env, stmts);
    let leaf_val = if let Some(exp) = leaf_expected {
      self.coerce_expr(leaf_raw, exp, stmts)
    } else {
      leaf_raw
    };
    let leaf_ty = leaf_val.ty.clone();
    let leaf_ref = self.bind_vm_ref(leaf_val, "merkle_leaf", stmts);
    let leaf_hash_ref = self.emit_merkle_leaf_hash(leaf_ref, leaf_ty, stmts);

    let depth = explicit_tree
      .as_ref()
      .and_then(|t| match t.adt {
        TableAdt::HistoricMerkleTree { depth } | TableAdt::MerkleTree { depth } => Some(depth),
        _ => None,
      })
      .or_else(|| self.default_commitment_tree.as_ref().map(|&(_, _, d)| d))
      .or_else(|| {
        self.tables.values().find_map(|t| match t.adt {
          TableAdt::HistoricMerkleTree { depth } | TableAdt::MerkleTree { depth } => Some(depth),
          _ => None,
        })
      })
      .unwrap_or(DEFAULT_MERKLE_DEPTH);

    let path_var = self.alloc_merkle_path_witness(depth, &leaf_hash_ref, stmts);
    let pair_ty = TypeDescriptor::Vector {
      length: 2,
      elt_type: Box::new(TypeDescriptor::Field),
    };
    let thash_uniq = self.register_native_mono(
      "transientHash",
      vec![Argument {
        name: "value".to_owned(),
        arg_type: pair_ty,
      }],
      TypeDescriptor::Field,
    );

    let mut acc_var = self.fresh_local("merkle_acc");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: acc_var.clone(),
        binding_type: TypeDescriptor::Field,
      },
      value: leaf_hash_ref,
    });
    for lvl in 0..depth {
      acc_var = self.emit_merkle_fold_step(&path_var, thash_uniq, lvl, acc_var, stmts);
    }

    let check_tree = explicit_tree
      .as_ref()
      .filter(|t| matches!(t.adt, TableAdt::HistoricMerkleTree { .. }))
      .map(|t| (t.ir_name.clone(), t.ledger_index))
      .or_else(|| {
        self
          .default_commitment_tree
          .as_ref()
          .map(|(n, idx, _)| (n.clone(), *idx))
      });
    if let Some((tree_name, tree_idx)) = check_tree {
      let check_op = historic_merkle_check_root_op(&tree_name, tree_idx, &root_ref);
      stmts.push(Statement::Expr {
        value: Expression::Assert {
          cond: Box::new(check_op),
          message: "merkle root not found in historic commitment tree".to_owned(),
        },
      });
    }

    TypedExpr {
      expr: Expression::Eq {
        of_type: Some(TypeDescriptor::Field),
        left: Box::new(Expression::Var { name: acc_var }),
        right: Box::new(root_ref),
      },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn lower_hash_builtin(
    &mut self,
    builtin: Builtin,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`{}` expects 1 argument", builtin.name()),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let val = self.lower_expr(body, arg_id, None, env, stmts);
    if builtin == Builtin::HashKeccak256 {
      self.emit_keccak256(val)
    } else {
      self.emit_persistent_hash(val)
    }
  }

  fn lower_builtin(
    &mut self,
    builtin: Builtin,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty,
      span,
    } = call;
    match builtin {
      Builtin::Add => self.lower_arith("+", call, env, stmts),
      Builtin::Sub => self.lower_arith("-", call, env, stmts),
      Builtin::Multiply => self.lower_arith("*", call, env, stmts),
      Builtin::Negate => self.lower_negate(call, env, stmts),
      Builtin::Not => self.lower_not(call, env, stmts),
      Builtin::Eq => self.lower_eq(false, body, args, env, stmts, span),
      Builtin::Neq => self.lower_eq(true, body, args, env, stmts, span),
      Builtin::Lt => self.lower_cmp("<", body, args, env, stmts, span),
      Builtin::Leq => self.lower_cmp("<=", body, args, env, stmts, span),
      Builtin::Gt => self.lower_cmp(">", body, args, env, stmts, span),
      Builtin::Geq => self.lower_cmp(">=", body, args, env, stmts, span),
      Builtin::At => self.lower_at(body, args, env, stmts, span),
      Builtin::Hash | Builtin::HashKeccak256 => self.lower_hash_builtin(builtin, body, args, env, stmts, span),
      Builtin::Read | Builtin::ReadWithFields => self.lower_table_read(body, args, env, stmts, span),
      Builtin::WithRead => self.lower_with_read(call, env, stmts),
      Builtin::WithDefaultRead => self.lower_with_default_read(call, env, stmts),
      Builtin::Insert => self.lower_table_write(WriteMode::Insert, call, env, stmts),
      Builtin::Write => self.lower_table_write(WriteMode::Write, call, env, stmts),
      Builtin::Update => self.lower_table_write(WriteMode::Update, call, env, stmts),
      Builtin::Contains => self.lower_contains(body, args, env, stmts, span),
      Builtin::EmitEvent => self.lower_emit_event(body, args, env, stmts, span),
      Builtin::RequireCapability => self.lower_require_capability(body, args, span),
      Builtin::ComposeCapability => self.lower_compose_capability(body, args, env, stmts, span),
      Builtin::EnforceGuard => self.lower_enforce_guard(body, args, env, stmts, span),
      Builtin::EnforceKeyset => self.lower_enforce_keyset(body, args, env, stmts, span),
      Builtin::ReadKeyset => self.lower_read_keyset(body, args, span),
      Builtin::CreateModuleGuard | Builtin::DefineKeySet | Builtin::DefineKeysetData => {
        self.reject_guard_builtin(builtin, span)
      },
      Builtin::PactId => self.lower_pact_id(span),
      Builtin::Yield | Builtin::YieldToChain | Builtin::Identity => {
        if let Some(&arg_id) = args.first() {
          self.lower_expr(body, arg_id, expected_ty, env, stmts)
        } else {
          TypedExpr::unit()
        }
      },
      other => {
        self.push_error(
          DIAG_ZK_UNSUPPORTED_BUILTIN,
          format!(
            "Pact builtin `{}` is not supported on the Midnight ZK target",
            other.name()
          ),
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }

  fn lower_negate(&mut self, call: Call<'_>, env: &mut Vec<LocalBinding>, stmts: &mut Vec<Statement>) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&arg_id) = args.first() else {
      self.push_error(DIAG_TARGET_INCOMPATIBLE, "`negate` expects 1 argument", Some(span));
      return TypedExpr::unit();
    };
    let rhs = self.lower_expr(body, arg_id, Some(&TypeDescriptor::Field), env, stmts);
    let rhs = self.coerce_expr(rhs, &TypeDescriptor::Field, stmts);
    TypedExpr {
      expr: Expression::Binop {
        op: "-".to_owned(),
        bits: None,
        of_type: Some(TypeDescriptor::Field),
        left: Box::new(Expression::Literal {
          value: RuntimeValue::Int(0),
        }),
        right: Box::new(rhs.expr),
      },
      ty: TypeDescriptor::Field,
    }
  }

  fn lower_not(&mut self, call: Call<'_>, env: &mut Vec<LocalBinding>, stmts: &mut Vec<Statement>) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&arg_id) = args.first() else {
      self.push_error(DIAG_TARGET_INCOMPATIBLE, "`not` expects 1 argument", Some(span));
      return TypedExpr::bool_lit(false);
    };
    let inner = self.lower_expr(body, arg_id, Some(&TypeDescriptor::Boolean), env, stmts);
    let inner = self.coerce_expr(inner, &TypeDescriptor::Boolean, stmts);
    TypedExpr {
      expr: Expression::Not {
        value: Box::new(inner.expr),
      },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn reject_guard_builtin(&mut self, builtin: Builtin, span: &Span) -> TypedExpr {
    if builtin == Builtin::CreateModuleGuard {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`create-module-guard` is not supported in Midnight circuits; use `enforce-guard`, `zk.account-id`, or `zk.caller-contract` instead",
        Some(span),
      );
    } else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "`{}` is not supported in Midnight circuits; initialize keysets in `definit` with `(read-keyset ...)` or use `(enforce-keyset \"name\")`",
          builtin.name()
        ),
        Some(span),
      );
    }
    TypedExpr::unit()
  }

  fn lower_pact_id(&mut self, span: &Span) -> TypedExpr {
    if let Some(ref pid) = self.current_pact_id {
      TypedExpr {
        expr: Expression::Var { name: pid.clone() },
        ty: bytes32_descriptor(),
      }
    } else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`pact-id` can only be used inside a `defpact` step on the Midnight target",
        Some(span),
      );
      TypedExpr::unit()
    }
  }

  fn lower_enforce_guard(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`enforce-guard` expects 1 argument",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    if let Some(ks_name) = extract_string_const(body, arg_id) {
      return self.lower_named_keyset_check(&ks_name, stmts, span);
    }
    let b32 = bytes32_descriptor();
    let guard_val = self.lower_expr(body, arg_id, Some(&b32), env, stmts);
    let guard_b32 = self.coerce_expr(guard_val, &b32, stmts);
    self.emit_guard_preimage_assert(guard_b32.expr, "guard check failed", stmts)
  }

  fn lower_enforce_keyset(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`enforce-keyset` expects 1 argument",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    if let Some(ks_name) = extract_string_const(body, arg_id) {
      return self.lower_named_keyset_check(&ks_name, stmts, span);
    }
    let b32 = bytes32_descriptor();
    let guard_val = self.lower_expr(body, arg_id, Some(&b32), env, stmts);
    let guard_b32 = self.coerce_expr(guard_val, &b32, stmts);
    self.emit_guard_preimage_assert(guard_b32.expr, "guard check failed", stmts)
  }

  fn lower_named_keyset_check(&mut self, ks_name: &str, stmts: &mut Vec<Statement>, span: &Span) -> TypedExpr {
    let (cell_name, slot) = self.ensure_keyset_cell(ks_name, span);
    let ks_var = self.fresh_local(&format!("ks_{ks_name}"));
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: ks_var.clone(),
        binding_type: bytes32_descriptor(),
      },
      value: cell_read_op(&cell_name, slot, bytes32_descriptor()),
    });
    self.emit_guard_preimage_assert(
      Expression::Var { name: ks_var },
      &format!("keyset `{ks_name}` check failed"),
      stmts,
    )
  }

  fn lower_read_keyset(&mut self, body: &Body, args: &[ExprId], span: &Span) -> TypedExpr {
    let Some(&arg_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`read-keyset` expects 1 argument (keyset name)",
        Some(span),
      );
      return TypedExpr::unit();
    };
    if !self.in_constructor {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`read-keyset` is only supported inside a constructor (`definit` / `@model [(constructor)]`) on the Midnight target; pass the guard as a parameter or use `(zk.witness ...)` / `definit`",
        Some(span),
      );
      return TypedExpr::unit();
    }
    let Some(ks_name) = extract_string_const(body, arg_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`read-keyset` inside a constructor requires a static string literal keyset name on the Midnight target",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let arg_name = sanitize_ident(&ks_name);
    let b32 = bytes32_descriptor();
    self.ensure_constructor_arg(&arg_name, &b32, true);
    TypedExpr {
      expr: Expression::Var { name: arg_name },
      ty: b32,
    }
  }

  fn lower_require_capability(&mut self, body: &Body, args: &[ExprId], span: &Span) -> TypedExpr {
    let Some(&cap_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`require-capability` expects a capability argument",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let Some(cap_name) = extract_cap_name(body, cap_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`require-capability` requires a static module capability name on the Midnight target",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    if !self.granted_caps.contains(&cap_name) {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "ungranted `require-capability` for `{cap_name}`: capability must be lexically acquired via `with-capability`"
        ),
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    }
    TypedExpr::bool_lit(true)
  }

  fn lower_compose_capability(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&cap_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`compose-capability` expects a capability argument",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let Some(cap_name) = extract_cap_name(body, cap_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`compose-capability` requires a static module capability invocation",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let check = self.lower_cap_invocation(body, cap_id, env, stmts, span);
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(check.expr),
        message: format!("composed capability `{cap_name}` denied"),
      },
    });
    self.granted_caps.extend(self.expand_cap_grants(&cap_name));
    TypedExpr::bool_lit(true)
  }

  fn lower_arith(
    &mut self,
    op: &str,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty,
      span,
    } = call;
    let (Some(&lhs_id), Some(&rhs_id)) = (args.first(), args.get(1)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("arithmetic operator `{op}` expects 2 arguments"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let left_raw = self.lower_expr(body, lhs_id, expected_ty, env, stmts);
    let right_raw = self.lower_expr(body, rhs_id, expected_ty.or(Some(&left_raw.ty)), env, stmts);

    let arith_ty = match (&left_raw.ty, &right_raw.ty) {
      (TypeDescriptor::Uint { .. }, TypeDescriptor::Uint { .. }) => Self::unify_types(&left_raw.ty, &right_raw.ty),
      _ => TypeDescriptor::Field,
    };
    let left = self.coerce_expr(left_raw, &arith_ty, stmts);
    let right = self.coerce_expr(right_raw, &arith_ty, stmts);
    TypedExpr {
      expr: Expression::Binop {
        op: op.to_owned(),
        bits: None,
        of_type: Some(arith_ty.clone()),
        left: Box::new(left.expr),
        right: Box::new(right.expr),
      },
      ty: arith_ty,
    }
  }

  fn lower_eq(
    &mut self,
    negated: bool,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let (Some(&lhs_id), Some(&rhs_id)) = (args.first(), args.get(1)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "equality operator expects 2 arguments",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let mut left_raw = self.lower_expr(body, lhs_id, None, env, stmts);
    let right_raw = self.lower_expr(body, rhs_id, Some(&left_raw.ty), env, stmts);
    if matches!(body.expr(lhs_id), Expr::Const(Literal::String(_)))
      && matches!(right_raw.ty, TypeDescriptor::Enum { .. })
    {
      left_raw = self.lower_expr(body, lhs_id, Some(&right_raw.ty), env, stmts);
    }
    let unified = Self::unify_types(&left_raw.ty, &right_raw.ty);
    let left = self.coerce_expr(left_raw, &unified, stmts);
    let right = self.coerce_expr(right_raw, &unified, stmts);
    let expr = if negated {
      Expression::Neq {
        of_type: Some(unified),
        left: Box::new(left.expr),
        right: Box::new(right.expr),
      }
    } else {
      Expression::Eq {
        of_type: Some(unified),
        left: Box::new(left.expr),
        right: Box::new(right.expr),
      }
    };
    TypedExpr {
      expr,
      ty: TypeDescriptor::Boolean,
    }
  }

  fn lower_cmp(
    &mut self,
    op: &str,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let (Some(&lhs_id), Some(&rhs_id)) = (args.first(), args.get(1)) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("comparison operator `{op}` expects 2 arguments"),
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };

    // Lower `(at 'block-time (chain-data))` comparisons into canonical Midnight
    // `Kernel.blockTime{LessThan,Lte,GreaterThan,Gte}` ADT ops.
    let lhs_is_bt = is_block_time_ref(body, lhs_id, env);
    let rhs_is_bt = is_block_time_ref(body, rhs_id, env);
    if lhs_is_bt ^ rhs_is_bt {
      let other_id = if lhs_is_bt { rhs_id } else { lhs_id };
      let kernel_op = match (lhs_is_bt, op) {
        (true, "<") | (false, ">") => "blockTimeLessThan",
        (true, "<=") | (false, ">=") => "blockTimeLte",
        (true, ">") | (false, "<") => "blockTimeGreaterThan",
        _ => "blockTimeGte",
      };
      let u64_ty = u64_descriptor();
      let bound_raw = self.lower_expr(body, other_id, Some(&u64_ty), env, stmts);
      let bound_u64 = self.coerce_expr(bound_raw, &u64_ty, stmts);
      let time_ref = self.bind_vm_ref(bound_u64, "block_time_bound", stmts);
      return TypedExpr {
        expr: block_time_op(kernel_op, &time_ref),
        ty: TypeDescriptor::Boolean,
      };
    }

    let left_raw = self.lower_expr(body, lhs_id, None, env, stmts);
    let right_raw = self.lower_expr(body, rhs_id, Some(&left_raw.ty), env, stmts);
    let unified = match (&left_raw.ty, &right_raw.ty) {
      (TypeDescriptor::Uint { .. }, TypeDescriptor::Uint { .. }) => Self::unify_types(&left_raw.ty, &right_raw.ty),
      _ => TypeDescriptor::Field,
    };
    let left = self.coerce_expr(left_raw, &unified, stmts);
    let right = self.coerce_expr(right_raw, &unified, stmts);
    let bits = uint_bit_width_for_type(&unified).unwrap_or(64);
    TypedExpr {
      expr: Expression::Binop {
        op: op.to_owned(),
        bits: Some(bits),
        of_type: None,
        left: Box::new(left.expr),
        right: Box::new(right.expr),
      },
      ty: TypeDescriptor::Boolean,
    }
  }

  fn lower_at(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let (Some(&key_id), Some(&target_id)) = (args.first(), args.get(1)) else {
      self.push_error(DIAG_TARGET_INCOMPATIBLE, "`at` expects 2 arguments", Some(span));
      return TypedExpr::unit();
    };
    if is_chain_data_call(body, target_id) && extract_string_const(body, key_id).as_deref() == Some("block-time") {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`(at 'block-time (chain-data))` can only be used in `<`, `<=`, `>`, or `>=` comparisons on the Midnight target",
        Some(span),
      );
      return TypedExpr::unit();
    }
    let target = self.lower_expr(body, target_id, None, env, stmts);
    if let Some(field) = extract_string_const(body, key_id) {
      // Unwrap synthetic single-field reads produced by `defledger` sugar
      // (e.g. `(at "value" (read cell "value"))`, `(at "count" (read counter "count"))`).
      if let Expr::App { func, args: read_args } = body.expr(target_id)
        && matches!(body.expr(*func), Expr::Builtin(Builtin::Read | Builtin::ReadWithFields))
        && let Some(&tbl_id) = read_args.first()
        && let Some(binding) = self.resolve_table_binding(body, tbl_id)
        && binding.unwrapped_value_field.as_deref() == Some(field.as_str())
      {
        return target;
      }
      let ir_field = sanitize_ident(&field);
      if let TypeDescriptor::Struct { name, elements } = &target.ty {
        if let Some((idx, sf)) = elements.iter().enumerate().find(|(_, f)| f.name == ir_field) {
          return TypedExpr {
            expr: Expression::EltRef {
              value: Box::new(target.expr),
              field: ir_field,
              index: IntLit::from_u128(idx as u128),
            },
            ty: sf.field_type.clone(),
          };
        }
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("struct `{name}` has no field `{field}`"),
          Some(span),
        );
        return TypedExpr::unit();
      }
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "field access `(at \"{field}\" ...)` requires a struct target, got {}",
          target.ty
        ),
        Some(span),
      );
      TypedExpr::unit()
    } else {
      let idx = self.lower_expr(body, key_id, Some(&u64_descriptor()), env, stmts);
      let elt_ty = match &target.ty {
        TypeDescriptor::Vector { elt_type, .. } => elt_type.as_ref().clone(),
        other => {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("indexed `(at ...)` requires a vector target, got {other}"),
            Some(span),
          );
          return TypedExpr::unit();
        },
      };
      TypedExpr {
        expr: Expression::VectorRef {
          value: Box::new(target.expr),
          index: Box::new(idx.expr),
          result_type: elt_ty.clone(),
        },
        ty: elt_ty,
      }
    }
  }

  fn resolve_table_binding(&self, body: &Body, expr_id: ExprId) -> Option<TableBinding> {
    if let Expr::Var(Name { text, .. }) = body.expr(expr_id) {
      return self.tables.get(text.as_ref()).cloned();
    }
    None
  }

  fn lower_list_table_read(&mut self, binding: &TableBinding, stmts: &mut Vec<Statement>) -> TypedExpr {
    let maybe_ty = maybe_descriptor(binding.row_type.clone());
    let head_var = self.fresh_local("list_head");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: head_var.clone(),
        binding_type: maybe_ty,
      },
      value: list_head_op(&binding.ir_name, binding.ledger_index, &binding.row_type),
    });
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(Expression::EltRef {
          value: Box::new(Expression::Var { name: head_var.clone() }),
          field: "is_some".to_owned(),
          index: IntLit::ZERO,
        }),
        message: format!("list table `{}` is empty", binding.raw_name),
      },
    });
    TypedExpr {
      expr: Expression::EltRef {
        value: Box::new(Expression::Var { name: head_var }),
        field: "value".to_owned(),
        index: IntLit::ONE,
      },
      ty: binding.row_type.clone(),
    }
  }

  fn lower_table_read(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&tbl_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table read requires a table argument",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let Some(binding) = self.resolve_table_binding(body, tbl_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table read references an unknown or non-static table",
        Some(span),
      );
      return TypedExpr::unit();
    };

    match binding.role {
      TableRole::Private => {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "direct `read` on private table `{}` is not permitted without an explicit `zk.merkle-member` inclusion proof",
            binding.raw_name
          ),
          Some(span),
        );
        TypedExpr::unit()
      },
      TableRole::Nullifier => {
        let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
        TypedExpr {
          expr: map_or_set_member_op(
            "Set",
            &binding.ir_name,
            binding.ledger_index,
            &binding.key_type,
            &key_ref,
          ),
          ty: TypeDescriptor::Boolean,
        }
      },
      TableRole::Ledger => match binding.adt {
        TableAdt::Cell => TypedExpr {
          expr: cell_read_op(&binding.ir_name, binding.ledger_index, binding.row_type.clone()),
          ty: binding.row_type,
        },
        TableAdt::Counter => TypedExpr {
          expr: counter_read_op(&binding.ir_name, binding.ledger_index),
          ty: u64_descriptor(),
        },
        TableAdt::Set => {
          let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
          TypedExpr {
            expr: map_or_set_member_op(
              "Set",
              &binding.ir_name,
              binding.ledger_index,
              &binding.key_type,
              &key_ref,
            ),
            ty: TypeDescriptor::Boolean,
          }
        },
        TableAdt::List => self.lower_list_table_read(&binding, stmts),
        TableAdt::MerkleTree { .. } => TypedExpr {
          expr: merkle_root_op(&binding.ir_name, binding.ledger_index),
          ty: TypeDescriptor::Field,
        },
        TableAdt::HistoricMerkleTree { .. } => TypedExpr {
          expr: historic_merkle_root_op(&binding.ir_name, binding.ledger_index),
          ty: TypeDescriptor::Field,
        },
        TableAdt::Map => {
          let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
          TypedExpr {
            expr: map_lookup_op(
              &binding.ir_name,
              binding.ledger_index,
              &binding.key_type,
              &key_ref,
              binding.row_type.clone(),
            ),
            ty: binding.row_type,
          }
        },
      },
    }
  }

  fn lower_table_key(
    &mut self,
    body: &Body,
    key_id: Option<ExprId>,
    key_ty: &TypeDescriptor,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> Expression {
    let Some(id) = key_id else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table operation requires a key argument",
        Some(span),
      );
      return Expression::Default {
        of_type: key_ty.clone(),
      };
    };
    let raw = self.lower_expr(body, id, Some(key_ty), env, stmts);
    let key = self.coerce_expr(raw, key_ty, stmts);
    self.bind_vm_ref(key, "tbl_key", stmts)
  }

  fn lower_with_read(&mut self, call: Call<'_>, env: &mut Vec<LocalBinding>, stmts: &mut Vec<Statement>) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let row = self.lower_table_read(body, &args[..args.len().min(2)], env, stmts, span);
    let row_var = self.fresh_local("row");
    let row_ty = row.ty.clone();
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: row_var.clone(),
        binding_type: row_ty.clone(),
      },
      value: row.expr,
    });
    if let Some(&handler_id) = args.get(2) {
      return self.apply_row_handler(call, handler_id, &row_var, &row_ty, env, stmts);
    }
    TypedExpr {
      expr: Expression::Var { name: row_var },
      ty: row_ty,
    }
  }

  /// Reads the row at the key of `call`, a `with-default-read`, into
  /// `row_var`, or `default_id` when absent; returns the presence flag.
  fn emit_map_default_read(
    &mut self,
    binding: &TableBinding,
    call: Call<'_>,
    default_id: Option<ExprId>,
    row_var: &str,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> String {
    let Call { body, args, span, .. } = call;
    let row_ty = &binding.row_type;
    let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
    let exists_var = self.fresh_local("row_exists");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: exists_var.clone(),
        binding_type: TypeDescriptor::Boolean,
      },
      value: map_or_set_member_op(
        "Map",
        &binding.ir_name,
        binding.ledger_index,
        &binding.key_type,
        &key_ref,
      ),
    });

    let mut else_stmts = Vec::new();
    let default_val = if let Some(def_id) = default_id {
      let unwrapped_def = unwrap_synthetic_row_expr(body, def_id, binding.unwrapped_value_field.as_deref());
      let d = self.lower_expr(body, unwrapped_def, Some(row_ty), env, &mut else_stmts);
      self.coerce_expr(d, row_ty, &mut else_stmts)
    } else {
      TypedExpr {
        expr: Expression::Default {
          of_type: row_ty.clone(),
        },
        ty: row_ty.clone(),
      }
    };

    stmts.push(Statement::ConstDestructure {
      bindings: vec![BindingTarget {
        name: row_var.to_owned(),
        binding_type: row_ty.clone(),
      }],
    });
    let then_stmt = Statement::Expr {
      value: Expression::Assign {
        name: row_var.to_owned(),
        value: Box::new(map_lookup_op(
          &binding.ir_name,
          binding.ledger_index,
          &binding.key_type,
          &key_ref,
          row_ty.clone(),
        )),
      },
    };
    else_stmts.push(Statement::Expr {
      value: Expression::Assign {
        name: row_var.to_owned(),
        value: Box::new(default_val.expr),
      },
    });
    stmts.push(Statement::If {
      cond: Expression::Var {
        name: exists_var.clone(),
      },
      then: Box::new(then_stmt),
      r#else: Some(Box::new(compact_statements(else_stmts))),
    });
    exists_var
  }

  fn emit_map_maybe_lookup(
    &mut self,
    binding: &TableBinding,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let val_ty = binding.row_type.clone();
    let maybe_ty = maybe_descriptor(val_ty.clone());
    self.register_nominal_descriptors(&maybe_ty);
    let val_var = self.fresh_local("lookup_val");
    let exists_var = self.emit_map_default_read(binding, call, None, &val_var, env, stmts);
    TypedExpr {
      expr: Expression::New {
        of_type: maybe_ty.clone(),
        arguments: vec![Expression::Var { name: exists_var }, Expression::Var { name: val_var }],
      },
      ty: maybe_ty,
    }
  }

  fn lower_with_default_read(
    &mut self,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&tbl_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`with-default-read` requires a table argument",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let Some(binding) = self.resolve_table_binding(body, tbl_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`with-default-read` references an unknown or non-static table",
        Some(span),
      );
      return TypedExpr::unit();
    };
    if binding.role == TableRole::Private {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "direct `with-default-read` on private table `{}` requires an explicit `zk.merkle-member` inclusion proof",
          binding.raw_name
        ),
        Some(span),
      );
      return TypedExpr::unit();
    }

    // Recognize `(ledger.lookup map key)` desugaring from `kda-pact-ir`:
    // `(with-default-read tbl key { "__ledger_lookup_none": true } (lambda (#bindObject) ...))`
    // and lower directly via `emit_map_default_read` into `Maybe<V>`.
    if binding.role == TableRole::Ledger
      && binding.adt == TableAdt::Map
      && args
        .get(2)
        .is_some_and(|&def_id| is_ledger_lookup_sentinel(body, def_id))
    {
      return self.emit_map_maybe_lookup(&binding, call, env, stmts);
    }

    // Recognize `(ledger.has? set-or-nullifier key)` desugaring from `kda-pact-ir`:
    // `(with-default-read tbl key { "spent"|"present": false } (lambda (#bindObject) (at "spent"|"present" #bindObject)))`
    // and lower directly to `Set.member(tbl, key)`.
    if (binding.role == TableRole::Nullifier || binding.adt == TableAdt::Set)
      && let Some(&handler_id) = args.get(3)
      && is_synthetic_bool_field_handler(body, handler_id, binding.unwrapped_value_field.as_deref())
    {
      return self.lower_table_read(body, &args[..args.len().min(2)], env, stmts, span);
    }

    let row_ty = if binding.adt == TableAdt::Counter {
      u64_descriptor()
    } else if binding.role == TableRole::Nullifier || binding.adt == TableAdt::Set {
      TypeDescriptor::Boolean
    } else {
      binding.row_type.clone()
    };
    let row_var = self.fresh_local("row");

    if binding.role == TableRole::Ledger && binding.adt == TableAdt::Map {
      let _ = self.emit_map_default_read(&binding, call, args.get(2).copied(), &row_var, env, stmts);
    } else {
      let row = self.lower_table_read(body, &args[..args.len().min(2)], env, stmts, span);
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: row_var.clone(),
          binding_type: row.ty.clone(),
        },
        value: row.expr,
      });
    }

    if let Some(&handler_id) = args.get(3) {
      return self.apply_row_handler(call, handler_id, &row_var, &row_ty, env, stmts);
    }
    TypedExpr {
      expr: Expression::Var { name: row_var },
      ty: row_ty,
    }
  }

  fn apply_row_handler(
    &mut self,
    call: Call<'_>,
    handler_id: ExprId,
    row_var: &str,
    row_ty: &TypeDescriptor,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args: _,
      expected_ty,
      span,
    } = call;
    if let Expr::Lam {
      args: lam_args,
      body: inner,
    } = body.expr(handler_id)
    {
      let saved = env.len();
      // Pact 5 desugars `{ "field" := var } body` into `(lambda (#bindObject) (let ((var (at "field" #bindObject))) body))`.
      if lam_args.len() == 1 && lam_args[0].name.starts_with('#') {
        env.push(LocalBinding::new(row_var.to_owned(), row_ty.clone()));
        let res = self.lower_expr(body, *inner, expected_ty, env, stmts);
        env.truncate(saved);
        return res;
      }
      for arg in lam_args {
        let ir_field = sanitize_ident(&arg.name);
        let field_local = self.fresh_local(&arg.name);
        if let TypeDescriptor::Struct { name, elements } = row_ty {
          if let Some((idx, sf)) = elements.iter().enumerate().find(|(_, f)| f.name == ir_field) {
            stmts.push(Statement::Const {
              binding: BindingTarget {
                name: field_local.clone(),
                binding_type: sf.field_type.clone(),
              },
              value: Expression::EltRef {
                value: Box::new(Expression::Var {
                  name: row_var.to_owned(),
                }),
                field: ir_field,
                index: IntLit::from_u128(idx as u128),
              },
            });
            env.push(LocalBinding::new(field_local, sf.field_type.clone()));
          } else {
            self.push_error(
              DIAG_TARGET_INCOMPATIBLE,
              format!("row binding `{}` not found in schema `{name}`", arg.name),
              Some(span),
            );
            env.push(LocalBinding::new(field_local, TypeDescriptor::Field));
          }
        } else {
          stmts.push(Statement::Const {
            binding: BindingTarget {
              name: field_local.clone(),
              binding_type: row_ty.clone(),
            },
            value: Expression::Var {
              name: row_var.to_owned(),
            },
          });
          env.push(LocalBinding::new(field_local, row_ty.clone()));
        }
      }
      let res = self.lower_expr(body, *inner, expected_ty, env, stmts);
      env.truncate(saved);
      res
    } else {
      self.lower_expr(body, handler_id, expected_ty, env, stmts)
    }
  }

  fn lower_set_table_write(
    &mut self,
    binding: &TableBinding,
    mode: WriteMode,
    key_ref: &Expression,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    if mode == WriteMode::Update {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "`update` is not supported on append-only set/nullifier table `{}`",
          binding.raw_name
        ),
        Some(span),
      );
      return TypedExpr::unit();
    }
    if mode == WriteMode::Insert {
      let exists_var = self.fresh_local("set_exists");
      stmts.push(Statement::Const {
        binding: BindingTarget {
          name: exists_var.clone(),
          binding_type: TypeDescriptor::Boolean,
        },
        value: map_or_set_member_op(
          "Set",
          &binding.ir_name,
          binding.ledger_index,
          &binding.key_type,
          key_ref,
        ),
      });
      let dup_msg = if binding.role == TableRole::Nullifier {
        "nullifier already spent"
      } else {
        "duplicate key in set table"
      };
      stmts.push(Statement::Expr {
        value: Expression::Assert {
          cond: Box::new(Expression::Not {
            value: Box::new(Expression::Var { name: exists_var }),
          }),
          message: dup_msg.to_owned(),
        },
      });
    }
    stmts.push(Statement::Expr {
      value: set_insert_op(&binding.ir_name, binding.ledger_index, &binding.key_type, key_ref),
    });
    TypedExpr::unit()
  }

  fn emit_map_existence_guard(
    &mut self,
    binding: &TableBinding,
    mode: WriteMode,
    key_ref: &Expression,
    stmts: &mut Vec<Statement>,
  ) {
    if mode != WriteMode::Insert && mode != WriteMode::Update {
      return;
    }
    let exists_var = self.fresh_local("map_exists");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: exists_var.clone(),
        binding_type: TypeDescriptor::Boolean,
      },
      value: map_or_set_member_op(
        "Map",
        &binding.ir_name,
        binding.ledger_index,
        &binding.key_type,
        key_ref,
      ),
    });
    let (cond, msg) = if mode == WriteMode::Insert {
      (
        Expression::Not {
          value: Box::new(Expression::Var { name: exists_var }),
        },
        "duplicate insert: key already exists in table".to_owned(),
      )
    } else {
      (
        Expression::Var { name: exists_var },
        "update failed: key does not exist in table".to_owned(),
      )
    };
    stmts.push(Statement::Expr {
      value: Expression::Assert {
        cond: Box::new(cond),
        message: msg,
      },
    });
  }

  fn lower_partial_row_merge(
    &mut self,
    binding: &TableBinding,
    key_ref: &Expression,
    body: &Body,
    partial_fields: &[(kda_pact_value::Field, ExprId)],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> Option<TypedExpr> {
    let TypeDescriptor::Struct { name, elements } = &binding.row_type else {
      return None;
    };
    if partial_fields.len() >= elements.len() {
      return None;
    }
    let prev_var = self.fresh_local("prev_row");
    stmts.push(Statement::Const {
      binding: BindingTarget {
        name: prev_var.clone(),
        binding_type: binding.row_type.clone(),
      },
      value: map_lookup_op(
        &binding.ir_name,
        binding.ledger_index,
        &binding.key_type,
        key_ref,
        binding.row_type.clone(),
      ),
    });
    let mut provided: BTreeMap<String, ExprId> = BTreeMap::new();
    for (f, eid) in partial_fields {
      provided.insert(sanitize_ident(f.0.as_ref()), *eid);
    }
    let mut merged_args = Vec::with_capacity(elements.len());
    for (idx, sf) in elements.iter().enumerate() {
      if let Some(&eid) = provided.get(&sf.name) {
        let v = self.lower_expr(body, eid, Some(&sf.field_type), env, stmts);
        let coerced = self.coerce_expr(v, &sf.field_type, stmts);
        merged_args.push(coerced.expr);
      } else {
        merged_args.push(Expression::EltRef {
          value: Box::new(Expression::Var { name: prev_var.clone() }),
          field: sf.name.clone(),
          index: IntLit::from_u128(idx as u128),
        });
      }
    }
    let struct_ty = TypeDescriptor::Struct {
      name: name.clone(),
      elements: elements.clone(),
    };
    Some(TypedExpr {
      expr: Expression::New {
        of_type: struct_ty.clone(),
        arguments: merged_args,
      },
      ty: struct_ty,
    })
  }

  fn lower_map_table_write(
    &mut self,
    binding: &TableBinding,
    mode: WriteMode,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
    let Some(&val_id) = args.get(2) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table write requires a row object",
        Some(span),
      );
      return TypedExpr::unit();
    };
    self.emit_map_existence_guard(binding, mode, &key_ref, stmts);

    let unwrapped_val_id = unwrap_synthetic_row_expr(body, val_id, binding.unwrapped_value_field.as_deref());
    let val = if mode == WriteMode::Update
      && binding.unwrapped_value_field.is_none()
      && let Expr::Object(partial_fields) = body.expr(unwrapped_val_id)
      && let Some(merged) = self.lower_partial_row_merge(binding, &key_ref, body, partial_fields, env, stmts)
    {
      merged
    } else {
      let v = self.lower_expr(body, unwrapped_val_id, Some(&binding.row_type), env, stmts);
      self.coerce_expr(v, &binding.row_type, stmts)
    };

    let val_ref = self.bind_vm_ref(val, "row_val", stmts);
    stmts.push(Statement::Expr {
      value: map_insert_op(
        &binding.ir_name,
        binding.ledger_index,
        &binding.key_type,
        &key_ref,
        &binding.row_type,
        &val_ref,
      ),
    });
    TypedExpr::unit()
  }

  fn lower_private_table_write(
    &mut self,
    binding: &TableBinding,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
    let Some(&val_id) = args.get(2) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table write requires a row object",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let unwrapped_val_id = unwrap_synthetic_row_expr(body, val_id, binding.unwrapped_value_field.as_deref());
    let val = self.lower_expr(body, unwrapped_val_id, Some(&binding.row_type), env, stmts);
    let val = self.coerce_expr(val, &binding.row_type, stmts);
    let commit = self.emit_persistent_commit(
      val,
      TypedExpr {
        expr: key_ref,
        ty: binding.key_type.clone(),
      },
      stmts,
    );
    let comm_ref = self.bind_vm_ref(commit, "note_commitment", stmts);
    stmts.push(Statement::Expr {
      value: historic_merkle_insert_op(&binding.ir_name, binding.ledger_index, &bytes32_descriptor(), &comm_ref),
    });
    TypedExpr::unit()
  }

  fn lower_row_val_ref(
    &mut self,
    binding: &TableBinding,
    val_id: Option<ExprId>,
    body: &Body,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> Option<Expression> {
    let Some(val_id) = val_id else {
      self.push_error(DIAG_TARGET_INCOMPATIBLE, "table write requires a row value", Some(span));
      return None;
    };
    let inner_id = unwrap_synthetic_row_expr(body, val_id, binding.unwrapped_value_field.as_deref());
    let val = self.lower_expr(body, inner_id, Some(&binding.row_type), env, stmts);
    let val = self.coerce_expr(val, &binding.row_type, stmts);
    Some(self.bind_vm_ref(val, "row_val", stmts))
  }

  fn lower_table_write(
    &mut self,
    mode: WriteMode,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call {
      body,
      args,
      expected_ty: _,
      span,
    } = call;
    let Some(&tbl_id) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table write requires a table argument",
        Some(span),
      );
      return TypedExpr::unit();
    };
    let Some(binding) = self.resolve_table_binding(body, tbl_id) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "table write references an unknown or non-static table",
        Some(span),
      );
      return TypedExpr::unit();
    };

    match binding.role {
      TableRole::Nullifier => {
        let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
        self.lower_set_table_write(&binding, mode, &key_ref, stmts, span)
      },
      TableRole::Private => self.lower_private_table_write(&binding, body, args, env, stmts, span),
      TableRole::Ledger => self.lower_ledger_table_write(&binding, mode, call, env, stmts),
    }
  }

  fn lower_ledger_table_write(
    &mut self,
    binding: &TableBinding,
    mode: WriteMode,
    call: Call<'_>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call { body, args, span, .. } = call;
    match binding.adt {
      TableAdt::Cell => self.append_row_value(binding, call, cell_write_op, env, stmts),
      TableAdt::Counter => {
        let is_dec = mode == WriteMode::Update
          && args.get(1).and_then(|&id| extract_string_const(body, id)).as_deref() == Some("dec");
        let (delta_ref, delta_ty, const_delta) = self.extract_counter_delta(body, args.get(2).copied(), env, stmts);
        let op = if is_dec {
          counter_decrement_op(
            &binding.ir_name,
            binding.ledger_index,
            &delta_ty,
            &delta_ref,
            const_delta,
          )
        } else {
          counter_increment_op(
            &binding.ir_name,
            binding.ledger_index,
            &delta_ty,
            &delta_ref,
            const_delta,
          )
        };
        stmts.push(Statement::Expr { value: op });
        TypedExpr::unit()
      },
      TableAdt::Set => {
        let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
        if mode == WriteMode::Update && is_empty_object_expr(body, args.get(2).copied()) {
          stmts.push(Statement::Expr {
            value: map_or_set_remove_op(
              "Set",
              &binding.ir_name,
              binding.ledger_index,
              &binding.key_type,
              &key_ref,
            ),
          });
          return TypedExpr::unit();
        }
        self.lower_set_table_write(binding, mode, &key_ref, stmts, span)
      },
      TableAdt::List => {
        if mode == WriteMode::Update {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!(
              "`update` is not supported on append-only list table `{}`",
              binding.raw_name
            ),
            Some(span),
          );
          return TypedExpr::unit();
        }
        self.append_row_value(binding, call, list_push_front_op, env, stmts)
      },
      TableAdt::MerkleTree { .. } => self.append_row_value(binding, call, merkle_insert_op, env, stmts),
      TableAdt::HistoricMerkleTree { .. } => {
        self.append_row_value(binding, call, historic_merkle_insert_op, env, stmts)
      },
      TableAdt::Map => {
        if mode == WriteMode::Update && is_empty_object_expr(body, args.get(2).copied()) {
          let key_ref = self.lower_table_key(body, args.get(1).copied(), &binding.key_type, env, stmts, span);
          stmts.push(Statement::Expr {
            value: map_or_set_remove_op(
              "Map",
              &binding.ir_name,
              binding.ledger_index,
              &binding.key_type,
              &key_ref,
            ),
          });
          return TypedExpr::unit();
        }
        self.lower_map_table_write(binding, mode, call, env, stmts)
      },
    }
  }

  /// Writes the row value of `call` with `op`, the ADT's own insert.
  fn append_row_value(
    &mut self,
    binding: &TableBinding,
    call: Call<'_>,
    op: fn(&str, u32, &TypeDescriptor, &Expression) -> Expression,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> TypedExpr {
    let Call { body, args, span, .. } = call;
    if let Some(val_ref) = self.lower_row_val_ref(binding, args.get(2).copied(), body, env, stmts, span) {
      stmts.push(Statement::Expr {
        value: op(&binding.ir_name, binding.ledger_index, &binding.row_type, &val_ref),
      });
    }
    TypedExpr::unit()
  }

  fn extract_counter_delta(
    &mut self,
    body: &Body,
    val_id: Option<ExprId>,
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
  ) -> (Expression, TypeDescriptor, Option<u64>) {
    let delta_id = match val_id.map(|id| (id, body.expr(id))) {
      Some((_, Expr::Object(fields))) if fields.len() == 1 => Some(fields[0].1),
      Some((id, _)) => Some(id),
      None => None,
    };
    let Some(id) = delta_id else {
      return (
        Expression::Literal {
          value: RuntimeValue::Int(1),
        },
        u64_descriptor(),
        Some(1),
      );
    };
    if let Expr::Const(Literal::Integer(n)) = body.expr(id)
      && let Some(v) = n.to_i64().and_then(|i| u64::try_from(i).ok())
    {
      return (
        Expression::Literal {
          value: RuntimeValue::Int(i128::from(v)),
        },
        u64_descriptor(),
        Some(v),
      );
    }
    let val = self.lower_expr(body, id, Some(&u64_descriptor()), env, stmts);
    let val = self.coerce_expr(val, &u64_descriptor(), stmts);
    let ref_expr = self.bind_vm_ref(val, "counter_delta", stmts);
    (ref_expr, u64_descriptor(), None)
  }

  fn lower_contains(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    if let (Some(&key_id), Some(&tbl_id)) = (args.first(), args.get(1))
      && let Some(binding) = self.resolve_table_binding(body, tbl_id)
    {
      let key_ref = self.lower_table_key(body, Some(key_id), &binding.key_type, env, stmts, span);
      let adt = match (binding.role, binding.adt) {
        (TableRole::Nullifier, _) | (_, TableAdt::Set) => "Set",
        (_, TableAdt::Map) => "Map",
        _ => {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!(
              "`contains` is only supported on Map, Set, and Nullifier tables (not `{}`)",
              binding.raw_name
            ),
            Some(span),
          );
          return TypedExpr::bool_lit(false);
        },
      };
      return TypedExpr {
        expr: map_or_set_member_op(adt, &binding.ir_name, binding.ledger_index, &binding.key_type, &key_ref),
        ty: TypeDescriptor::Boolean,
      };
    }
    self.push_error(
      DIAG_ZK_UNSUPPORTED_BUILTIN,
      "`contains` is only supported on ledger Map/Set/Nullifier tables on the Midnight target",
      Some(span),
    );
    TypedExpr::bool_lit(false)
  }

  fn encode_event_payload(&mut self, cap_name: &str, mut lowered_args: Vec<TypedExpr>) -> (TypedExpr, u32) {
    match lowered_args.len() {
      0 => (
        TypedExpr {
          expr: Expression::Literal {
            value: RuntimeValue::Bytes(vec![0_u8; 32]),
          },
          ty: bytes32_descriptor(),
        },
        32_u32,
      ),
      1 => {
        let arg = lowered_args.remove(0);
        match &arg.ty {
          TypeDescriptor::Bytes { length } => {
            let len = *length;
            (arg, len)
          },
          TypeDescriptor::Field | TypeDescriptor::Uint { .. } | TypeDescriptor::Counter => (arg, 32_u32),
          TypeDescriptor::Boolean => {
            let as_byte = TypedExpr {
              expr: Expression::If {
                cond: Box::new(arg.expr),
                then: Box::new(Expression::Literal {
                  value: RuntimeValue::Int(1),
                }),
                r#else: Box::new(Expression::Literal {
                  value: RuntimeValue::Int(0),
                }),
              },
              ty: uint_descriptor(8),
            };
            (as_byte, 1_u32)
          },
          _ => (self.emit_persistent_hash(arg), 32_u32),
        }
      },
      _ => {
        let mut fields = Vec::with_capacity(lowered_args.len());
        let mut exprs = Vec::with_capacity(lowered_args.len());
        for (i, arg) in lowered_args.into_iter().enumerate() {
          fields.push(StructField {
            name: format!("arg_{i}"),
            field_type: arg.ty,
          });
          exprs.push(arg.expr);
        }
        let struct_name = format!("EventPayload_{}", sanitize_ident(cap_name));
        let struct_ty = TypeDescriptor::Struct {
          name: struct_name.clone(),
          elements: fields,
        };
        self.ir.add_descriptor(struct_name, struct_ty.clone());
        let packed = TypedExpr {
          expr: Expression::New {
            of_type: struct_ty.clone(),
            arguments: exprs,
          },
          ty: struct_ty,
        };
        (self.emit_persistent_hash(packed), 32_u32)
      },
    }
  }

  fn lower_emit_event(
    &mut self,
    body: &Body,
    args: &[ExprId],
    env: &mut Vec<LocalBinding>,
    stmts: &mut Vec<Statement>,
    span: &Span,
  ) -> TypedExpr {
    let Some(&cap_expr) = args.first() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`emit-event` expects a `@event` capability invocation",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let (cap_name, payload_args) = if let Expr::App { func, args: cap_args } = body.expr(cap_expr)
      && let Expr::Var(Name { text, .. }) = body.expr(*func)
    {
      (text.to_string(), cap_args.as_slice())
    } else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        "`emit-event` requires a static `@event` capability application",
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };
    let Some(&event_tag) = self.event_tags.get(&cap_name) else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("`emit-event` target `{cap_name}` is not declared as an `@event` capability"),
        Some(span),
      );
      return TypedExpr::bool_lit(false);
    };

    let sig = self.cap_sigs.get(&cap_name).cloned();
    let mut lowered_args = Vec::with_capacity(payload_args.len());
    for (i, &a) in payload_args.iter().enumerate() {
      let exp = sig.as_ref().and_then(|s| s.arg_types.get(i));
      lowered_args.push(self.lower_expr(body, a, exp, env, stmts));
    }

    let (payload_val, payload_length) = self.encode_event_payload(&cap_name, lowered_args);
    let payload_ty = payload_val.ty.clone();
    let payload_ref = self.bind_vm_ref(payload_val, "event_payload", stmts);
    let vm_ops = emit_log_vm_ops(&payload_ty, &payload_ref);
    stmts.push(Statement::Expr {
      value: Expression::Emit {
        span: None,
        event_version: 1,
        event_tag,
        payload_length,
        payload: Box::new(payload_ref),
        vm_ops,
      },
    });
    TypedExpr::bool_lit(true)
  }

  fn lower_integer_value(&mut self, n: &Integer, expected_ty: Option<&TypeDescriptor>, span: &Span) -> TypedExpr {
    if n.signum() < 0 {
      if matches!(expected_ty, Some(TypeDescriptor::Uint { .. })) {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!(
            "negative integer literal `{n}` cannot be assigned to unsigned `{}`",
            expected_ty.map_or(String::new(), ToString::to_string)
          ),
          Some(span),
        );
        return TypedExpr::unit();
      }
      let abs_str = n.abs().to_string();
      let Ok(mag) = abs_str.parse::<u128>() else {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("integer literal `{n}` exceeds representable range"),
          Some(span),
        );
        return TypedExpr::unit();
      };
      let mag_rv = i128::try_from(mag).map_or_else(|_| RuntimeValue::String(abs_str), RuntimeValue::Int);
      return TypedExpr {
        expr: Expression::Binop {
          op: "-".to_owned(),
          bits: None,
          of_type: Some(TypeDescriptor::Field),
          left: Box::new(Expression::Literal {
            value: RuntimeValue::Int(0),
          }),
          right: Box::new(Expression::Literal { value: mag_rv }),
        },
        ty: TypeDescriptor::Field,
      };
    }

    let text = n.to_string();
    let Ok(val) = text.parse::<u128>() else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("integer literal `{n}` exceeds u128 range"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let rv = i128::try_from(val).map_or_else(|_| RuntimeValue::String(text), RuntimeValue::Int);
    let ty = match expected_ty {
      Some(TypeDescriptor::Uint { maxval, .. }) if maxval.as_u128().is_some_and(|m| val <= m) => {
        expected_ty.cloned().unwrap_or(TypeDescriptor::Field)
      },
      _ => TypeDescriptor::Field,
    };
    TypedExpr {
      expr: Expression::Literal { value: rv },
      ty,
    }
  }

  fn lower_decimal_value(&mut self, d: &Decimal, span: &Span) -> TypedExpr {
    if d.places() > DECIMAL_SCALE {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!(
          "decimal literal `{d}` has precision {} exceeding Midnight fixed-point scale {DECIMAL_SCALE}",
          d.places()
        ),
        Some(span),
      );
      return TypedExpr::unit();
    }
    let scale_diff = u32::from(DECIMAL_SCALE - d.places());
    let mantissa = d.mantissa();
    if mantissa.signum() < 0 {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("negative decimal literal `{d}` is not supported in unsigned FixedDecimal<{DECIMAL_SCALE}>"),
        Some(span),
      );
      return TypedExpr::unit();
    }
    let Some(val) = mantissa
      .to_string()
      .parse::<u128>()
      .ok()
      .and_then(|m| m.checked_mul(10_u128.pow(scale_diff)))
    else {
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("scaled decimal literal `{d}` overflows Uint<128>"),
        Some(span),
      );
      return TypedExpr::unit();
    };
    let rv = i128::try_from(val).map_or_else(|_| RuntimeValue::String(val.to_string()), RuntimeValue::Int);
    TypedExpr {
      expr: Expression::Literal { value: rv },
      ty: decimal_descriptor(),
    }
  }

  fn lower_string_literal(&mut self, s: &str, expected_ty: Option<&TypeDescriptor>, span: &Span) -> TypedExpr {
    if let Some(enum_td @ TypeDescriptor::Enum { name, elements }) = expected_ty {
      let sanitized = sanitize_ident(s);
      if let Some(variant) = elements.iter().find(|v| v.as_str() == s || v.as_str() == sanitized) {
        return TypedExpr {
          expr: Expression::EnumRef {
            of_type: enum_td.clone(),
            variant: variant.clone(),
          },
          ty: enum_td.clone(),
        };
      }
      self.push_error(
        DIAG_TARGET_INCOMPATIBLE,
        format!("unknown variant `{s}` for enum `{name}`"),
        Some(span),
      );
      return TypedExpr {
        expr: Expression::Default {
          of_type: enum_td.clone(),
        },
        ty: enum_td.clone(),
      };
    }
    let len = match expected_ty {
      Some(TypeDescriptor::Bytes { length }) if *length > 0 => *length,
      _ => 32,
    };
    TypedExpr {
      expr: Expression::Literal {
        value: RuntimeValue::Bytes(pad_bytes_n(s.as_bytes(), len as usize)),
      },
      ty: TypeDescriptor::Bytes { length: len },
    }
  }

  fn lower_literal(&mut self, lit: &Literal, expected_ty: Option<&TypeDescriptor>, span: &Span) -> TypedExpr {
    match lit {
      Literal::Bool(b) => TypedExpr::bool_lit(*b),
      Literal::Integer(n) => self.lower_integer_value(n, expected_ty, span),
      Literal::Decimal(d) => self.lower_decimal_value(d, span),
      Literal::String(s) => self.lower_string_literal(s.as_ref(), expected_ty, span),
      Literal::Unit => TypedExpr::unit(),
    }
  }

  fn lower_pact_value(&mut self, val: &PactValue, expected_ty: Option<&TypeDescriptor>, span: &Span) -> TypedExpr {
    match val {
      PactValue::Bool(b) => TypedExpr::bool_lit(*b),
      PactValue::Integer(n) => self.lower_integer_value(n, expected_ty, span),
      PactValue::Decimal(d) => self.lower_decimal_value(d, span),
      PactValue::String(s) => self.lower_string_literal(s.as_ref(), expected_ty, span),
      PactValue::Unit => TypedExpr::unit(),
      PactValue::Time(t) => {
        let micros = t.micros();
        let Ok(u) = u64::try_from(micros) else {
          self.push_error(
            DIAG_TARGET_INCOMPATIBLE,
            format!("timestamp value `{}` is out of unsigned u64 range", t.to_iso_string()),
            Some(span),
          );
          return TypedExpr::unit();
        };
        TypedExpr {
          expr: Expression::Literal {
            value: RuntimeValue::Int(i128::from(u)),
          },
          ty: u64_descriptor(),
        }
      },
      PactValue::List(items) => {
        let expected_elt = match expected_ty {
          Some(TypeDescriptor::Vector { elt_type, .. }) => Some(elt_type.as_ref()),
          _ => None,
        };
        let lowered: Vec<TypedExpr> = items
          .iter()
          .map(|item| self.lower_pact_value(item, expected_elt, span))
          .collect();
        let elt_ty = expected_elt
          .cloned()
          .or_else(|| lowered.first().map(|v| v.ty.clone()))
          .unwrap_or(TypeDescriptor::Field);
        let vec_items: Vec<TupleItem> = lowered
          .into_iter()
          .map(|v| TupleItem {
            kind: "single".to_owned(),
            length: None,
            value: v.expr,
          })
          .collect();
        let length = u32::try_from(vec_items.len()).unwrap_or(0);
        TypedExpr {
          expr: Expression::Vector { items: vec_items },
          ty: TypeDescriptor::Vector {
            length,
            elt_type: Box::new(elt_ty),
          },
        }
      },
      other => {
        self.push_error(
          DIAG_TARGET_INCOMPATIBLE,
          format!("constant value `{other}` cannot be represented on the Midnight ZK target"),
          Some(span),
        );
        TypedExpr::unit()
      },
    }
  }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WriteMode {
  Insert,
  Write,
  Update,
}

trait OptionReplaceExt<T> {
  fn replace_opt(&mut self, next: Option<T>) -> Option<T>;
}

impl<T> OptionReplaceExt<T> for Option<T> {
  fn replace_opt(&mut self, next: Option<T>) -> Option<T> {
    std::mem::replace(self, next)
  }
}

fn pad_bytes_n(bytes: &[u8], len: usize) -> Vec<u8> {
  if bytes.len() <= len {
    let mut out = vec![0_u8; len];
    out[..bytes.len()].copy_from_slice(bytes);
    out
  } else if len == 32 {
    sha256(bytes).to_vec()
  } else {
    let digest = sha256(bytes);
    let mut out = vec![0_u8; len];
    let copy_len = len.min(digest.len());
    out[..copy_len].copy_from_slice(&digest[..copy_len]);
    out
  }
}

fn is_chain_data_call(body: &Body, id: ExprId) -> bool {
  matches!(
    body.expr(id),
    Expr::App { func, args } if args.is_empty() && matches!(body.expr(*func), Expr::Builtin(Builtin::ChainData))
  )
}

fn is_block_time_expr(body: &Body, id: ExprId) -> bool {
  if let Expr::App { func, args } = body.expr(id)
    && matches!(body.expr(*func), Expr::Builtin(Builtin::At))
    && let [key_id, target_id] = args.as_slice()
  {
    return extract_string_const(body, *key_id).as_deref() == Some("block-time")
      && is_chain_data_call(body, *target_id);
  }
  false
}

fn is_block_time_ref(body: &Body, id: ExprId, env: &[LocalBinding]) -> bool {
  if is_block_time_expr(body, id) {
    return true;
  }
  if let Expr::Var(Name {
    kind: NameKind::Bound(idx),
    ..
  }) = body.expr(id)
    && let Some(slot) = env.len().checked_sub((*idx as usize) + 1)
    && let Some(binding) = env.get(slot)
  {
    return binding.is_block_time;
  }
  false
}

fn patch_type_descriptor(ty: &mut TypeDescriptor, contracts: &BTreeMap<String, Vec<ContractCircuitSig>>) {
  match ty {
    TypeDescriptor::Contract { name, circuits } => {
      if let Some(full) = contracts.get(name) {
        circuits.clone_from(full);
      }
    },
    TypeDescriptor::Vector { elt_type, .. }
    | TypeDescriptor::Alias { of: elt_type, .. }
    | TypeDescriptor::Cell { of: elt_type }
    | TypeDescriptor::Set { of: elt_type }
    | TypeDescriptor::List { of: elt_type }
    | TypeDescriptor::MerkleTree { of: elt_type, .. }
    | TypeDescriptor::HistoricMerkleTree { of: elt_type, .. } => {
      patch_type_descriptor(elt_type, contracts);
    },
    TypeDescriptor::Map { key, value } => {
      patch_type_descriptor(key, contracts);
      patch_type_descriptor(value, contracts);
    },
    TypeDescriptor::Tuple { types } => {
      for t in types {
        patch_type_descriptor(t, contracts);
      }
    },
    TypeDescriptor::Struct { elements, .. } => {
      for f in elements {
        patch_type_descriptor(&mut f.field_type, contracts);
      }
    },
    _ => {},
  }
}

fn patch_expr_contracts(expr: &mut Expression, contracts: &BTreeMap<String, Vec<ContractCircuitSig>>) {
  match expr {
    Expression::ContractCall {
      address,
      address_type,
      arguments,
      ..
    } => {
      patch_expr_contracts(address, contracts);
      patch_type_descriptor(address_type, contracts);
      for arg in arguments {
        patch_expr_contracts(arg, contracts);
      }
    },
    Expression::If { cond, then, r#else } => {
      patch_expr_contracts(cond, contracts);
      patch_expr_contracts(then, contracts);
      patch_expr_contracts(r#else, contracts);
    },
    Expression::Default { of_type } => patch_type_descriptor(of_type, contracts),
    Expression::New { of_type, arguments } => {
      patch_type_descriptor(of_type, contracts);
      for a in arguments {
        patch_expr_contracts(a, contracts);
      }
    },
    Expression::Call { arguments, .. } | Expression::Seq { items: arguments } => {
      for a in arguments {
        patch_expr_contracts(a, contracts);
      }
    },
    Expression::Tuple { items } | Expression::Vector { items } => {
      for it in items {
        patch_expr_contracts(&mut it.value, contracts);
      }
    },
    Expression::Binop { left, right, .. }
    | Expression::Eq { left, right, .. }
    | Expression::Neq { left, right, .. }
    | Expression::And { left, right }
    | Expression::Or { left, right } => {
      patch_expr_contracts(left, contracts);
      patch_expr_contracts(right, contracts);
    },
    Expression::EltRef { value, .. }
    | Expression::TupleRef { value, .. }
    | Expression::TupleSlice { value, .. }
    | Expression::Not { value }
    | Expression::Assign { value, .. }
    | Expression::Cast { value, .. }
    | Expression::SafeCast { value, .. }
    | Expression::DowncastUnsigned { value, .. }
    | Expression::FieldToBytes { value, .. }
    | Expression::CastToField { value, .. }
    | Expression::CastFromField { value, .. }
    | Expression::CastFromBytes { value, .. }
    | Expression::VectorToBytes { value, .. }
    | Expression::BytesToVector { value, .. }
    | Expression::CastFromEnum { value, .. }
    | Expression::CastToEnum { value, .. }
    | Expression::Assert { cond: value, .. }
    | Expression::Emit { payload: value, .. } => patch_expr_contracts(value, contracts),
    Expression::VectorRef { value, index, .. } | Expression::BytesRef { value, index, .. } => {
      patch_expr_contracts(value, contracts);
      patch_expr_contracts(index, contracts);
    },
    Expression::VectorSlice { value, start, .. } | Expression::BytesSlice { value, start, .. } => {
      patch_expr_contracts(value, contracts);
      patch_expr_contracts(start, contracts);
    },
    Expression::AdtOp(inv) => {
      patch_type_descriptor(&mut inv.result_type, contracts);
      for a in &mut inv.arguments {
        patch_expr_contracts(a, contracts);
      }
      for instr in &mut inv.vm_ops {
        for v in instr.0.values_mut() {
          patch_vm_value_contracts(v, contracts);
        }
      }
    },
    Expression::Literal { .. }
    | Expression::Var { .. }
    | Expression::EnumRef { .. }
    | Expression::Map { .. }
    | Expression::Fold { .. }
    | Expression::Unimplemented => {},
  }
}

fn patch_stmt_contracts(stmt: &mut Statement, contracts: &BTreeMap<String, Vec<ContractCircuitSig>>) {
  match stmt {
    Statement::Seq { items } => {
      for s in items {
        patch_stmt_contracts(s, contracts);
      }
    },
    Statement::If { cond, then, r#else } => {
      patch_expr_contracts(cond, contracts);
      patch_stmt_contracts(then, contracts);
      if let Some(e) = r#else {
        patch_stmt_contracts(e, contracts);
      }
    },
    Statement::Const { binding, value } => {
      patch_type_descriptor(&mut binding.binding_type, contracts);
      patch_expr_contracts(value, contracts);
    },
    Statement::ConstDestructure { bindings } => {
      for b in bindings {
        patch_type_descriptor(&mut b.binding_type, contracts);
      }
    },
    Statement::Expr { value } => patch_expr_contracts(value, contracts),
    Statement::Unimplemented | Statement::Noop => {},
  }
}

fn patch_vm_value_contracts(val: &mut RuntimeValue, contracts: &BTreeMap<String, Vec<ContractCircuitSig>>) {
  match val {
    RuntimeValue::Object(map) => {
      if map.get("type-name").and_then(RuntimeValue::as_str) == Some("Contract")
        && let Some(name) = map.get("name").and_then(RuntimeValue::as_str)
        && let Some(full) = contracts.get(name)
      {
        *val = descriptor_to_rv(&TypeDescriptor::Contract {
          name: name.to_owned(),
          circuits: full.clone(),
        });
        return;
      }
      for v in map.values_mut() {
        patch_vm_value_contracts(v, contracts);
      }
    },
    RuntimeValue::Array(items) => {
      for item in items {
        patch_vm_value_contracts(item, contracts);
      }
    },
    _ => {},
  }
}

fn patch_ir_contracts(ir: &mut MoonIr, contracts: &BTreeMap<String, Vec<ContractCircuitSig>>) {
  for field in &mut ir.ledger {
    match &mut field.storage {
      Storage::Cell { of }
      | Storage::Set { of }
      | Storage::List { of }
      | Storage::MerkleTree { of }
      | Storage::HistoricMerkleTree { of } => patch_type_descriptor(of, contracts),
      Storage::Map { key, value } => {
        patch_type_descriptor(key, contracts);
        patch_type_descriptor(value, contracts);
      },
      Storage::Counter => {},
    }
  }
  for desc in ir.descriptors.values_mut() {
    patch_type_descriptor(desc, contracts);
  }
  for w in &mut ir.witnesses {
    for a in &mut w.arguments {
      patch_type_descriptor(&mut a.arg_type, contracts);
    }
    patch_type_descriptor(&mut w.result_type, contracts);
  }
  for a in &mut ir.constructor.arguments {
    patch_type_descriptor(&mut a.arg_type, contracts);
  }
  for op in &mut ir.constructor.init_ops {
    patch_expr_contracts(op, contracts);
  }
  patch_stmt_contracts(&mut ir.constructor.body, contracts);
  for c in &mut ir.circuits {
    for a in &mut c.arguments {
      patch_type_descriptor(&mut a.arg_type, contracts);
    }
    patch_type_descriptor(&mut c.result_type, contracts);
    patch_stmt_contracts(&mut c.body, contracts);
  }
}

fn is_empty_object_expr(body: &Body, id: Option<ExprId>) -> bool {
  id.is_some_and(|eid| matches!(body.expr(eid), Expr::Object(fields) if fields.is_empty()))
}

fn extract_string_const(body: &Body, id: ExprId) -> Option<String> {
  match body.expr(id) {
    Expr::Const(Literal::String(s)) => Some(s.to_string()),
    _ => None,
  }
}

fn unwrap_synthetic_row_expr(body: &Body, id: ExprId, unwrapped_field: Option<&str>) -> ExprId {
  let Some(expected) = unwrapped_field else {
    return id;
  };
  if let Expr::Object(fields) = body.expr(id)
    && let [(field, inner)] = fields.as_slice()
    && field.0.as_ref() == expected
  {
    return *inner;
  }
  id
}

fn is_synthetic_bool_field_handler(body: &Body, handler_id: ExprId, expected_field: Option<&str>) -> bool {
  let Some(expected) = expected_field else {
    return false;
  };
  let Expr::Lam { args, body: inner } = body.expr(handler_id) else {
    return false;
  };
  if args.len() != 1 || !args[0].name.starts_with('#') {
    return false;
  }
  let Expr::App { func, args: at_args } = body.expr(*inner) else {
    return false;
  };
  if !matches!(body.expr(*func), Expr::Builtin(Builtin::At)) {
    return false;
  }
  matches!(
    at_args.as_slice(),
    [key_id, target_id]
      if extract_string_const(body, *key_id).as_deref() == Some(expected)
        && matches!(body.expr(*target_id), Expr::Var(Name { kind: NameKind::Bound(0), .. }))
  )
}

fn is_ledger_lookup_sentinel(body: &Body, id: ExprId) -> bool {
  matches!(
    body.expr(id),
    Expr::Object(fields) if fields.len() == 1 && fields[0].0.0.as_ref() == "__ledger_lookup_none"
  )
}

fn compact_statements(stmts: Vec<Statement>) -> Statement {
  match stmts.len() {
    0 => Statement::Noop,
    1 => stmts.into_iter().next().unwrap_or(Statement::Noop),
    _ => Statement::Seq { items: stmts },
  }
}

fn collect_composed_caps(body: &Body) -> Vec<String> {
  let mut out = BTreeSet::new();
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    if let Expr::App { func, args } = body.expr(ExprId(idx))
      && let Expr::Builtin(Builtin::ComposeCapability) = body.expr(*func)
      && let Some(&cap_id) = args.first()
      && let Some(cap_name) = extract_cap_name(body, cap_id)
    {
      out.insert(cap_name);
    }
  }
  out.into_iter().collect()
}

fn collect_cap_usage(body: &Body) -> CircuitCapUsage {
  let mut acquires = BTreeSet::new();
  let mut requires = BTreeSet::new();
  let mut emits = BTreeSet::new();
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    match body.expr(ExprId(idx)) {
      Expr::Form(Form::WithCapability(cap_id, _)) => {
        if let Some(name) = extract_cap_name(body, *cap_id) {
          acquires.insert(name);
        }
      },
      Expr::App { func, args } => match body.expr(*func) {
        Expr::Builtin(Builtin::RequireCapability) => {
          if let Some(&cap_id) = args.first()
            && let Some(name) = extract_cap_name(body, cap_id)
          {
            requires.insert(name);
          }
        },
        Expr::Builtin(Builtin::EmitEvent) => {
          if let Some(&cap_id) = args.first()
            && let Some(name) = extract_cap_name(body, cap_id)
          {
            emits.insert(name);
          }
        },
        _ => {},
      },
      _ => {},
    }
  }
  CircuitCapUsage {
    acquires: acquires.into_iter().collect(),
    requires: requires.into_iter().collect(),
    emits: emits.into_iter().collect(),
  }
}

fn extract_cap_name(body: &Body, id: ExprId) -> Option<String> {
  match body.expr(id) {
    Expr::App { func, .. } => match body.expr(*func) {
      Expr::Var(Name { text, .. }) => Some(text.to_string()),
      _ => None,
    },
    Expr::Var(Name { text, .. }) => Some(text.to_string()),
    _ => None,
  }
}

fn collect_yield_fields(body: &Body) -> Vec<String> {
  let mut fields = BTreeSet::new();
  for raw in 0..body.len() {
    let Ok(idx) = u32::try_from(raw) else {
      break;
    };
    if let Expr::App { func, args } = body.expr(ExprId(idx))
      && matches!(body.expr(*func), Expr::Builtin(Builtin::Yield | Builtin::YieldToChain))
      && let Some(&obj_id) = args.first()
      && let Expr::Object(entries) = body.expr(obj_id)
    {
      for (field, _) in entries {
        fields.insert(field.0.to_string());
      }
    }
  }
  fields.into_iter().collect()
}

//! Canonical Midnight Impact VM instruction (`VmInstr`) and `AdtOpInvocation`
//! builders matching `moonproof-vm` (`vm_decode.rs`) and
//! `moonproof-zkir-compiler` (`lower.rs`) bit-for-bit.

use std::collections::BTreeMap;

use moonproof_ir::ir::{IntLit, StructField, TypeDescriptor};
use moonproof_ir::{AdtOpInvocation, Expression, PathElement, RuntimeValue, VmInstr};

pub(crate) fn unit_descriptor() -> TypeDescriptor {
  TypeDescriptor::Tuple { types: Vec::new() }
}

pub(crate) fn u64_descriptor() -> TypeDescriptor {
  TypeDescriptor::Uint {
    maxval: IntLit::from_u128(u128::from(u64::MAX)),
    alignment_bytes: Some(8),
  }
}

pub(crate) fn maybe_descriptor(of: TypeDescriptor) -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "Maybe".to_owned(),
    elements: vec![
      StructField {
        name: "is_some".to_owned(),
        field_type: TypeDescriptor::Boolean,
      },
      StructField {
        name: "value".to_owned(),
        field_type: of,
      },
    ],
  }
}

pub(crate) fn either_descriptor(left: TypeDescriptor, right: TypeDescriptor) -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "Either".to_owned(),
    elements: vec![
      StructField {
        name: "is_left".to_owned(),
        field_type: TypeDescriptor::Boolean,
      },
      StructField {
        name: "left".to_owned(),
        field_type: left,
      },
      StructField {
        name: "right".to_owned(),
        field_type: right,
      },
    ],
  }
}

pub(crate) fn user_address_descriptor() -> TypeDescriptor {
  TypeDescriptor::Struct {
    name: "UserAddress".to_owned(),
    elements: vec![StructField {
      name: "bytes".to_owned(),
      field_type: TypeDescriptor::Bytes { length: 32 },
    }],
  }
}

fn rv_obj(entries: impl IntoIterator<Item = (&'static str, RuntimeValue)>) -> RuntimeValue {
  let mut map = BTreeMap::new();
  for (k, v) in entries {
    map.insert(k.to_owned(), v);
  }
  RuntimeValue::Object(map)
}

fn instr(entries: impl IntoIterator<Item = (&'static str, RuntimeValue)>) -> VmInstr {
  let mut map = BTreeMap::new();
  for (k, v) in entries {
    map.insert(k.to_owned(), v);
  }
  VmInstr(map)
}

fn int_lit_to_rv(lit: &IntLit) -> RuntimeValue {
  if let Some(v) = lit.as_i128()
    && i64::try_from(v).is_ok()
  {
    RuntimeValue::Int(v)
  } else {
    RuntimeValue::String(lit.to_string())
  }
}

fn simple_type_name(td: &TypeDescriptor) -> Option<&'static str> {
  match td {
    TypeDescriptor::Boolean => Some("Boolean"),
    TypeDescriptor::Field => Some("Field"),
    TypeDescriptor::JubjubScalar => Some("JubjubScalar"),
    TypeDescriptor::Secp256k1Base => Some("Secp256k1Base"),
    TypeDescriptor::Secp256k1Scalar => Some("Secp256k1Scalar"),
    TypeDescriptor::Secp256r1Base => Some("Secp256r1Base"),
    TypeDescriptor::Secp256r1Scalar => Some("Secp256r1Scalar"),
    TypeDescriptor::Curve25519Base => Some("Curve25519Base"),
    TypeDescriptor::Curve25519Scalar => Some("Curve25519Scalar"),
    TypeDescriptor::JubjubPoint => Some("JubjubPoint"),
    TypeDescriptor::Secp256k1Point => Some("Secp256k1Point"),
    TypeDescriptor::Secp256r1Point => Some("Secp256r1Point"),
    TypeDescriptor::Curve25519Point => Some("Curve25519Point"),
    TypeDescriptor::Counter => Some("Counter"),
    TypeDescriptor::Unknown => Some("Unknown"),
    _ => None,
  }
}

/// Encodes a [`TypeDescriptor`] into the exact [`RuntimeValue`] wire shape
/// expected inside `{"vm": "ref", "type": ...}` and `{"vm": "null", "type": ...}`.
pub(crate) fn descriptor_to_rv(td: &TypeDescriptor) -> RuntimeValue {
  if let Some(name) = simple_type_name(td) {
    return rv_obj([("type-name", RuntimeValue::String(name.to_owned()))]);
  }
  if let Some(ledger) = ledger_descriptor_to_rv(td) {
    return ledger;
  }
  match td {
    TypeDescriptor::Uint {
      maxval,
      alignment_bytes,
    } => {
      let mut m = BTreeMap::new();
      m.insert("type-name".to_owned(), RuntimeValue::String("Uint".to_owned()));
      m.insert("maxval".to_owned(), int_lit_to_rv(maxval));
      if let Some(ab) = alignment_bytes {
        m.insert("alignment-bytes".to_owned(), RuntimeValue::Int(i128::from(*ab)));
      }
      RuntimeValue::Object(m)
    },
    TypeDescriptor::Bytes { length } => rv_obj([
      ("type-name", RuntimeValue::String("Bytes".to_owned())),
      ("length", RuntimeValue::Int(i128::from(*length))),
    ]),
    TypeDescriptor::Opaque { ts_type } => rv_obj([
      ("type-name", RuntimeValue::String("Opaque".to_owned())),
      ("tsType", RuntimeValue::String(ts_type.clone())),
    ]),
    TypeDescriptor::Vector { length, elt_type } => rv_obj([
      ("type-name", RuntimeValue::String("Vector".to_owned())),
      ("length", RuntimeValue::Int(i128::from(*length))),
      ("type", descriptor_to_rv(elt_type)),
    ]),
    TypeDescriptor::Tuple { types } => rv_obj([
      ("type-name", RuntimeValue::String("Tuple".to_owned())),
      (
        "types",
        RuntimeValue::Array(types.iter().map(descriptor_to_rv).collect()),
      ),
    ]),
    TypeDescriptor::Struct { name, elements } => rv_obj([
      ("type-name", RuntimeValue::String("Struct".to_owned())),
      ("name", RuntimeValue::String(name.clone())),
      (
        "elements",
        RuntimeValue::Array(
          elements
            .iter()
            .map(|f| {
              rv_obj([
                ("name", RuntimeValue::String(f.name.clone())),
                ("type", descriptor_to_rv(&f.field_type)),
              ])
            })
            .collect(),
        ),
      ),
    ]),
    TypeDescriptor::Enum { name, elements } => rv_obj([
      ("type-name", RuntimeValue::String("Enum".to_owned())),
      ("name", RuntimeValue::String(name.clone())),
      (
        "elements",
        RuntimeValue::Array(elements.iter().cloned().map(RuntimeValue::String).collect()),
      ),
    ]),
    TypeDescriptor::Alias { name, of } => rv_obj([
      ("type-name", RuntimeValue::String("Alias".to_owned())),
      ("name", RuntimeValue::String(name.clone())),
      ("type", descriptor_to_rv(of)),
    ]),
    TypeDescriptor::Contract { name, circuits } => rv_obj([
      ("type-name", RuntimeValue::String("Contract".to_owned())),
      ("name", RuntimeValue::String(name.clone())),
      (
        "circuits",
        RuntimeValue::Array(
          circuits
            .iter()
            .map(|c| {
              rv_obj([
                ("name", RuntimeValue::String(c.name.clone())),
                (
                  "argument-types",
                  RuntimeValue::Array(c.argument_types.iter().map(descriptor_to_rv).collect()),
                ),
                ("result-type", descriptor_to_rv(&c.result_type)),
              ])
            })
            .collect(),
        ),
      ),
    ]),
    _ => rv_obj([("type-name", RuntimeValue::String("Unknown".to_owned()))]),
  }
}

/// A ledger ADT's descriptor (`Cell`, `Map`, `Set`, `List` and the Merkle
/// trees), or `None` for any other type.
fn ledger_descriptor_to_rv(td: &TypeDescriptor) -> Option<RuntimeValue> {
  match td {
    TypeDescriptor::Cell { of } => Some(rv_obj([
      ("type-name", RuntimeValue::String("Cell".to_owned())),
      ("type", descriptor_to_rv(of)),
    ])),
    TypeDescriptor::Map { key, value } => Some(rv_obj([
      ("type-name", RuntimeValue::String("Map".to_owned())),
      ("key", descriptor_to_rv(key)),
      ("value", descriptor_to_rv(value)),
    ])),
    TypeDescriptor::Set { of } => Some(rv_obj([
      ("type-name", RuntimeValue::String("Set".to_owned())),
      ("type", descriptor_to_rv(of)),
    ])),
    TypeDescriptor::List { of } => Some(rv_obj([
      ("type-name", RuntimeValue::String("List".to_owned())),
      ("type", descriptor_to_rv(of)),
    ])),
    TypeDescriptor::MerkleTree { depth, of } => Some(rv_obj([
      ("type-name", RuntimeValue::String("MerkleTree".to_owned())),
      ("depth", int_lit_to_rv(depth)),
      ("type", descriptor_to_rv(of)),
    ])),
    TypeDescriptor::HistoricMerkleTree { depth, of } => Some(rv_obj([
      ("type-name", RuntimeValue::String("HistoricMerkleTree".to_owned())),
      ("depth", int_lit_to_rv(depth)),
      ("type", descriptor_to_rv(of)),
    ])),
    _ => None,
  }
}

/// Encodes a pure [`Expression`] (`Var`, `Literal`, `Default`) into the exact
/// `{"expr": ...}` wire shape expected inside `{"vm": "ref", "value": ...}`.
pub(crate) fn ref_expr_to_rv(expr: &Expression) -> RuntimeValue {
  match expr {
    Expression::Var { name } => rv_obj([
      ("expr", RuntimeValue::String("var".to_owned())),
      ("name", RuntimeValue::String(name.clone())),
    ]),
    Expression::Literal { value } => rv_obj([
      ("expr", RuntimeValue::String("literal".to_owned())),
      ("value", value.clone()),
    ]),
    Expression::Default { of_type } => rv_obj([
      ("expr", RuntimeValue::String("default".to_owned())),
      ("type", descriptor_to_rv(of_type)),
    ]),
    Expression::EnumRef { of_type, variant } => rv_obj([
      ("expr", RuntimeValue::String("enum-ref".to_owned())),
      ("type", descriptor_to_rv(of_type)),
      ("variant", RuntimeValue::String(variant.clone())),
    ]),
    Expression::EltRef { value, field, index } => rv_obj([
      ("expr", RuntimeValue::String("elt-ref".to_owned())),
      ("value", ref_expr_to_rv(value)),
      ("field", RuntimeValue::String(field.clone())),
      ("index", int_lit_to_rv(index)),
    ]),
    Expression::New { of_type, arguments } => rv_obj([
      ("expr", RuntimeValue::String("new".to_owned())),
      ("type", descriptor_to_rv(of_type)),
      (
        "arguments",
        RuntimeValue::Array(arguments.iter().map(ref_expr_to_rv).collect()),
      ),
    ]),
    _ => rv_obj([
      ("expr", RuntimeValue::String("literal".to_owned())),
      ("value", RuntimeValue::Null),
    ]),
  }
}

// ---------------------------------------------------------------------------
// Aligned-value & StateValue VM wrappers
// ---------------------------------------------------------------------------

pub(crate) fn vm_align(value: u128, bytes: u32) -> RuntimeValue {
  let v = i128::try_from(value).map_or_else(|_| RuntimeValue::String(value.to_string()), RuntimeValue::Int);
  rv_obj([
    ("vm", RuntimeValue::String("align".to_owned())),
    ("value", v),
    ("bytes", RuntimeValue::Int(i128::from(bytes))),
  ])
}

pub(crate) fn vm_ref(ty: &TypeDescriptor, expr: &Expression) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("ref".to_owned())),
    ("type", descriptor_to_rv(ty)),
    ("value", ref_expr_to_rv(expr)),
  ])
}

pub(crate) fn vm_null_aligned(ty: &TypeDescriptor) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("null".to_owned())),
    ("type", descriptor_to_rv(ty)),
  ])
}

pub(crate) fn vm_leaf_hash(inner: RuntimeValue) -> RuntimeValue {
  rv_obj([("vm", RuntimeValue::String("leaf-hash".to_owned())), ("value", inner)])
}

pub(crate) fn vm_value_to_int(inner: RuntimeValue) -> RuntimeValue {
  rv_obj([("vm", RuntimeValue::String("value->int".to_owned())), ("value", inner)])
}

pub(crate) fn vm_add(left: RuntimeValue, right: RuntimeValue) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("add".to_owned())),
    ("left", left),
    ("right", right),
  ])
}

pub(crate) fn vm_max_sizeof(ty: &TypeDescriptor) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("max-sizeof".to_owned())),
    ("type", descriptor_to_rv(ty)),
  ])
}

pub(crate) fn vm_aligned_concat(values: Vec<RuntimeValue>) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("aligned-concat".to_owned())),
    ("values", RuntimeValue::Array(values)),
  ])
}

pub(crate) fn sv_null() -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("state-value".to_owned())),
    ("kind", RuntimeValue::String("null".to_owned())),
  ])
}

pub(crate) fn sv_cell(inner: RuntimeValue) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("state-value".to_owned())),
    ("kind", RuntimeValue::String("cell".to_owned())),
    ("value", inner),
  ])
}

pub(crate) fn sv_map_empty() -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("state-value".to_owned())),
    ("kind", RuntimeValue::String("map".to_owned())),
    ("entries", RuntimeValue::Array(Vec::new())),
  ])
}

pub(crate) fn sv_merkle_tree_empty(depth: u8) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("state-value".to_owned())),
    ("kind", RuntimeValue::String("merkle-tree".to_owned())),
    ("depth", RuntimeValue::Int(i128::from(depth))),
    ("entries", RuntimeValue::Array(Vec::new())),
  ])
}

pub(crate) fn sv_array(values: Vec<RuntimeValue>) -> RuntimeValue {
  rv_obj([
    ("vm", RuntimeValue::String("state-value".to_owned())),
    ("kind", RuntimeValue::String("array".to_owned())),
    ("values", RuntimeValue::Array(values)),
  ])
}

// ---------------------------------------------------------------------------
// Raw VM instructions
// ---------------------------------------------------------------------------

pub(crate) fn op_simple(name: &str) -> VmInstr {
  instr([("op", RuntimeValue::String(name.to_owned()))])
}

pub(crate) fn op_dup(n: u32) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("dup".to_owned())),
    ("n", RuntimeValue::Int(i128::from(n))),
  ])
}

pub(crate) fn op_swap(n: u32) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("swap".to_owned())),
    ("n", RuntimeValue::Int(i128::from(n))),
  ])
}

pub(crate) fn op_branch(skip: u32) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("branch".to_owned())),
    ("skip", RuntimeValue::Int(i128::from(skip))),
  ])
}

pub(crate) fn op_jmp(skip: u32) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("jmp".to_owned())),
    ("skip", RuntimeValue::Int(i128::from(skip))),
  ])
}

pub(crate) fn op_concat(cached: bool, n: RuntimeValue) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("concat".to_owned())),
    ("cached", RuntimeValue::Bool(cached)),
    ("n", n),
  ])
}

pub(crate) fn op_idx(cached: bool, push_path: bool, path: Vec<RuntimeValue>) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("idx".to_owned())),
    ("cached", RuntimeValue::Bool(cached)),
    ("pushPath", RuntimeValue::Bool(push_path)),
    ("path", RuntimeValue::Array(path)),
  ])
}

pub(crate) fn op_push(storage: bool, state_value: RuntimeValue) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("push".to_owned())),
    ("storage", RuntimeValue::Bool(storage)),
    ("value", state_value),
  ])
}

pub(crate) fn op_popeq(cached: bool) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("popeq".to_owned())),
    ("cached", RuntimeValue::Bool(cached)),
    ("result", RuntimeValue::Null),
  ])
}

pub(crate) fn op_ins(cached: bool, n: u32) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("ins".to_owned())),
    ("cached", RuntimeValue::Bool(cached)),
    ("n", RuntimeValue::Int(i128::from(n))),
  ])
}

pub(crate) fn op_rem(cached: bool) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("rem".to_owned())),
    ("cached", RuntimeValue::Bool(cached)),
  ])
}

pub(crate) fn op_addi_lit(immediate: u64) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("addi".to_owned())),
    ("immediate", RuntimeValue::Int(i128::from(immediate))),
  ])
}

pub(crate) fn op_addi_ref(ty: &TypeDescriptor, expr: &Expression) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("addi".to_owned())),
    ("immediate", vm_value_to_int(vm_ref(ty, expr))),
  ])
}

pub(crate) fn op_subi_lit(immediate: u64) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("subi".to_owned())),
    ("immediate", RuntimeValue::Int(i128::from(immediate))),
  ])
}

pub(crate) fn op_subi_ref(ty: &TypeDescriptor, expr: &Expression) -> VmInstr {
  instr([
    ("op", RuntimeValue::String("subi".to_owned())),
    ("immediate", vm_value_to_int(vm_ref(ty, expr))),
  ])
}

pub(crate) fn op_ckpt() -> VmInstr {
  op_simple("ckpt")
}

pub(crate) fn op_log() -> VmInstr {
  op_simple("log")
}

// ---------------------------------------------------------------------------
// Constructor `init_ops` (`resetToDefault`) builders
// ---------------------------------------------------------------------------

pub(crate) fn init_cell_op(field: &str, slot: u32, of: &TypeDescriptor) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Cell".to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(true, sv_cell(vm_null_aligned(of))),
      op_ins(false, 1),
    ],
  })
}

pub(crate) fn init_counter_op(field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Counter".to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(true, sv_cell(vm_align(0, 8))),
      op_ins(false, 1),
    ],
  })
}

pub(crate) fn init_map_or_set_op(adt: &str, field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: adt.to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(true, sv_map_empty()),
      op_ins(false, 1),
    ],
  })
}

/// Initializes a 3-slot `List` (`[Null, Null, Cell(0u64)]` for head, tail, length),
/// matching Compact's `List.resetToDefault`.
pub(crate) fn init_list_op(field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "List".to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(true, sv_array(vec![sv_null(), sv_null(), sv_cell(vm_align(0, 8))])),
      op_ins(false, 1),
    ],
  })
}

/// Initializes a 2-slot `MerkleTree` (`[BoundedMerkleTree(depth), Cell(0u64)]`),
/// matching Compact's `MerkleTree.resetToDefault`.
pub(crate) fn init_merkle_tree_op(field: &str, slot: u32, depth: u8) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "MerkleTree".to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(
        true,
        sv_array(vec![sv_merkle_tree_empty(depth), sv_cell(vm_align(0, 8))]),
      ),
      op_ins(false, 1),
    ],
  })
}

/// Initializes a 3-slot `HistoricMerkleTree` (`[BoundedMerkleTree(depth), Cell(0u64), Map({blank_root -> Null})]`),
/// recording the initial blank tree root into sub-slot 2 (historic root set).
pub(crate) fn init_historic_merkle_tree_op(field: &str, slot: u32, depth: u8) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "HistoricMerkleTree".to_owned(),
    operation: "resetToDefault".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(
        true,
        sv_array(vec![
          sv_merkle_tree_empty(depth),
          sv_cell(vm_align(0, 8)),
          sv_map_empty(),
        ]),
      ),
      op_idx(false, true, vec![vm_align(2, 1)]),
      op_dup(2),
      op_idx(false, false, vec![vm_align(0, 1)]),
      op_simple("root"),
      op_push(true, sv_null()),
      op_ins(true, 2),
      op_ins(false, 1),
    ],
  })
}

// ---------------------------------------------------------------------------
// Circuit-body ADT-Op builders
// ---------------------------------------------------------------------------

pub(crate) fn map_lookup_op(
  field: &str,
  slot: u32,
  key_ty: &TypeDescriptor,
  key_ref: &Expression,
  row_ty: TypeDescriptor,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Map".to_owned(),
    operation: "lookup".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![
      PathElement::Literal { index: slot },
      PathElement::Expr {
        of_type: key_ty.clone(),
        value: Box::new(key_ref.clone()),
      },
    ],
    arguments: vec![key_ref.clone()],
    result_type: row_ty,
    vm_ops: vec![
      op_dup(0),
      op_idx(
        false,
        false,
        vec![vm_align(u128::from(slot), 1), vm_ref(key_ty, key_ref)],
      ),
      op_popeq(false),
    ],
  })
}

pub(crate) fn map_or_set_member_op(
  adt: &str,
  field: &str,
  slot: u32,
  key_ty: &TypeDescriptor,
  key_ref: &Expression,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: adt.to_owned(),
    operation: "member".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![key_ref.clone()],
    result_type: TypeDescriptor::Boolean,
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_push(false, sv_cell(vm_ref(key_ty, key_ref))),
      op_simple("member"),
      op_popeq(true),
    ],
  })
}

pub(crate) fn map_insert_op(
  field: &str,
  slot: u32,
  key_ty: &TypeDescriptor,
  key_ref: &Expression,
  val_ty: &TypeDescriptor,
  val_ref: &Expression,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Map".to_owned(),
    operation: "insert".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![key_ref.clone(), val_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_push(false, sv_cell(vm_ref(key_ty, key_ref))),
      op_push(true, sv_cell(vm_ref(val_ty, val_ref))),
      op_ins(false, 1),
      op_ins(true, 1),
    ],
  })
}

pub(crate) fn set_insert_op(field: &str, slot: u32, elem_ty: &TypeDescriptor, elem_ref: &Expression) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Set".to_owned(),
    operation: "insert".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![elem_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_push(false, sv_cell(vm_ref(elem_ty, elem_ref))),
      op_push(true, sv_null()),
      op_ins(false, 1),
      op_ins(true, 1),
    ],
  })
}

/// Canonical 4-op `Map.remove` / `Set.remove` Impact VM sequence:
/// `idx(false, true, [slot]); push(false, cell(key)); rem(false); ins(true, 1)`.
pub(crate) fn map_or_set_remove_op(
  adt: &str,
  field: &str,
  slot: u32,
  key_ty: &TypeDescriptor,
  key_ref: &Expression,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: adt.to_owned(),
    operation: "remove".to_owned(),
    op_class: "remove".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![key_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_push(false, sv_cell(vm_ref(key_ty, key_ref))),
      op_rem(false),
      op_ins(true, 1),
    ],
  })
}

pub(crate) fn cell_read_op(field: &str, slot: u32, result_type: TypeDescriptor) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Cell".to_owned(),
    operation: "read".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type,
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_popeq(false),
    ],
  })
}

pub(crate) fn cell_write_op(field: &str, slot: u32, cell_ty: &TypeDescriptor, val_ref: &Expression) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Cell".to_owned(),
    operation: "write".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![val_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_push(false, sv_cell(vm_align(u128::from(slot), 1))),
      op_push(true, sv_cell(vm_ref(cell_ty, val_ref))),
      op_ins(false, 1),
    ],
  })
}

pub(crate) fn counter_read_op(field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Counter".to_owned(),
    operation: "read".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: u64_descriptor(),
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_popeq(true),
    ],
  })
}

pub(crate) fn counter_increment_op(
  field: &str,
  slot: u32,
  delta_ty: &TypeDescriptor,
  delta_ref: &Expression,
  const_delta: Option<u64>,
) -> Expression {
  let addi = match const_delta {
    Some(imm) => op_addi_lit(imm),
    None => op_addi_ref(delta_ty, delta_ref),
  };
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Counter".to_owned(),
    operation: "increment".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![delta_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      addi,
      op_ins(true, 1),
    ],
  })
}

pub(crate) fn counter_decrement_op(
  field: &str,
  slot: u32,
  delta_ty: &TypeDescriptor,
  delta_ref: &Expression,
  const_delta: Option<u64>,
) -> Expression {
  let subi = match const_delta {
    Some(imm) => op_subi_lit(imm),
    None => op_subi_ref(delta_ty, delta_ref),
  };
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Counter".to_owned(),
    operation: "decrement".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![delta_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      subi,
      op_ins(true, 1),
    ],
  })
}

/// Canonical 17-op `HistoricMerkleTree.insert` matching Compact's 3-slot tree
/// (`[BoundedMerkleTree, Cell(u64), Map(historic_roots)]`) and `vm:leaf-hash`.
pub(crate) fn historic_merkle_insert_op(
  field: &str,
  slot: u32,
  leaf_ty: &TypeDescriptor,
  leaf_ref: &Expression,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "HistoricMerkleTree".to_owned(),
    operation: "insert".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![leaf_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, true, vec![vm_align(0, 1)]),
      op_dup(2),
      op_idx(false, false, vec![vm_align(1, 1)]),
      op_push(true, sv_cell(vm_leaf_hash(vm_ref(leaf_ty, leaf_ref)))),
      op_ins(false, 1),
      op_ins(true, 1),
      op_idx(false, true, vec![vm_align(1, 1)]),
      op_addi_lit(1),
      op_ins(true, 1),
      op_idx(false, true, vec![vm_align(2, 1)]),
      op_dup(2),
      op_idx(false, false, vec![vm_align(0, 1)]),
      op_simple("root"),
      op_push(true, sv_null()),
      op_ins(false, 1),
      op_ins(true, 2),
    ],
  })
}

pub(crate) fn historic_merkle_check_root_op(field: &str, slot: u32, root_ref: &Expression) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "HistoricMerkleTree".to_owned(),
    operation: "checkRoot".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![root_ref.clone()],
    result_type: TypeDescriptor::Boolean,
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, false, vec![vm_align(2, 1)]),
      op_push(false, sv_cell(vm_ref(&TypeDescriptor::Field, root_ref))),
      op_simple("member"),
      op_popeq(true),
    ],
  })
}

pub(crate) fn historic_merkle_root_op(field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "HistoricMerkleTree".to_owned(),
    operation: "root".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: TypeDescriptor::Field,
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, false, vec![vm_align(0, 1)]),
      op_simple("root"),
      op_popeq(true),
    ],
  })
}

/// Canonical 13-op `List.pushFront` matching Compact's 3-slot linked list
/// (`[head, tail, Cell(len: u64)]`).
pub(crate) fn list_push_front_op(
  field: &str,
  slot: u32,
  elem_ty: &TypeDescriptor,
  elem_ref: &Expression,
) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "List".to_owned(),
    operation: "pushFront".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![elem_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_dup(0),
      op_idx(false, false, vec![vm_align(2, 1)]),
      op_addi_lit(1),
      op_push(
        true,
        sv_array(vec![sv_cell(vm_ref(elem_ty, elem_ref)), sv_null(), sv_null()]),
      ),
      op_swap(0),
      op_push(false, sv_cell(vm_align(2, 1))),
      op_swap(0),
      op_ins(true, 1),
      op_swap(0),
      op_push(false, sv_cell(vm_align(1, 1))),
      op_swap(0),
      op_ins(true, 2),
    ],
  })
}

/// Canonical 15-op `List.head` returning `Maybe<T>` using `vm:max-sizeof` and
/// `vm:aligned-concat`.
pub(crate) fn list_head_op(field: &str, slot: u32, elem_ty: &TypeDescriptor) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "List".to_owned(),
    operation: "head".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: maybe_descriptor(elem_ty.clone()),
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, false, vec![vm_align(0, 1)]),
      op_dup(0),
      op_simple("type"),
      op_push(false, sv_cell(vm_align(1, 1))),
      op_simple("eq"),
      op_branch(4),
      op_push(false, sv_cell(vm_align(1, 1))),
      op_swap(0),
      op_concat(false, vm_add(RuntimeValue::Int(2), vm_max_sizeof(elem_ty))),
      op_jmp(2),
      op_simple("pop"),
      op_push(
        false,
        sv_cell(vm_aligned_concat(vec![vm_align(0, 1), vm_null_aligned(elem_ty)])),
      ),
      op_popeq(true),
    ],
  })
}

/// Canonical 10-op `MerkleTree.insert` matching Compact's 2-slot tree
/// (`[BoundedMerkleTree, Cell(u64)]`) and `vm:leaf-hash`.
pub(crate) fn merkle_insert_op(field: &str, slot: u32, leaf_ty: &TypeDescriptor, leaf_ref: &Expression) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "MerkleTree".to_owned(),
    operation: "insert".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: vec![leaf_ref.clone()],
    result_type: unit_descriptor(),
    vm_ops: vec![
      op_idx(false, true, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, true, vec![vm_align(0, 1)]),
      op_dup(2),
      op_idx(false, false, vec![vm_align(1, 1)]),
      op_push(true, sv_cell(vm_leaf_hash(vm_ref(leaf_ty, leaf_ref)))),
      op_ins(false, 1),
      op_ins(true, 1),
      op_idx(false, true, vec![vm_align(1, 1)]),
      op_addi_lit(1),
      op_ins(true, 2),
    ],
  })
}

pub(crate) fn merkle_root_op(field: &str, slot: u32) -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "MerkleTree".to_owned(),
    operation: "root".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some(field.to_owned()),
    field_path: vec![PathElement::Literal { index: slot }],
    arguments: Vec::new(),
    result_type: TypeDescriptor::Field,
    vm_ops: vec![
      op_dup(0),
      op_idx(false, false, vec![vm_align(u128::from(slot), 1)]),
      op_idx(false, false, vec![vm_align(0, 1)]),
      op_simple("root"),
      op_popeq(true),
    ],
  })
}

/// Canonical Midnight `Kernel.blockTime*` comparison against the VM call context's
/// `tblock` (slot 2 of context stack entry `dup 2`).
///
/// Supported `operation` values:
/// - `"blockTimeLessThan"` (`block_time < time`)
/// - `"blockTimeGte"` (`block_time >= time`, i.e. `!(block_time < time)`)
/// - `"blockTimeGreaterThan"` (`block_time > time`, i.e. `time < block_time`)
/// - `"blockTimeLte"` (`block_time <= time`, i.e. `!(time < block_time)`)
pub(crate) fn block_time_op(operation: &str, time_ref: &Expression) -> Expression {
  let u64_ty = u64_descriptor();
  let vm_ops = match operation {
    "blockTimeLessThan" => vec![
      op_dup(2),
      op_idx(true, false, vec![vm_align(2, 1)]),
      op_push(false, sv_cell(vm_ref(&u64_ty, time_ref))),
      op_simple("lt"),
      op_popeq(true),
    ],
    "blockTimeGte" => vec![
      op_dup(2),
      op_idx(true, false, vec![vm_align(2, 1)]),
      op_push(false, sv_cell(vm_ref(&u64_ty, time_ref))),
      op_simple("lt"),
      op_simple("neg"),
      op_popeq(true),
    ],
    "blockTimeGreaterThan" => vec![
      op_push(false, sv_cell(vm_ref(&u64_ty, time_ref))),
      op_dup(3),
      op_idx(true, false, vec![vm_align(2, 1)]),
      op_simple("lt"),
      op_popeq(true),
    ],
    // "blockTimeLte"
    _ => vec![
      op_push(false, sv_cell(vm_ref(&u64_ty, time_ref))),
      op_dup(3),
      op_idx(true, false, vec![vm_align(2, 1)]),
      op_simple("lt"),
      op_simple("neg"),
      op_popeq(true),
    ],
  };
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Kernel".to_owned(),
    operation: operation.to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some("kernel".to_owned()),
    field_path: Vec::new(),
    arguments: vec![time_ref.clone()],
    result_type: TypeDescriptor::Boolean,
    vm_ops,
  })
}

pub(crate) fn checkpoint_op() -> Expression {
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Kernel".to_owned(),
    operation: "checkpoint".to_owned(),
    op_class: "update".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: None,
    field_path: Vec::new(),
    arguments: Vec::new(),
    result_type: unit_descriptor(),
    vm_ops: vec![op_ckpt()],
  })
}

/// Canonical Midnight Ledger 9 `Kernel.caller()` VM sequence reading the
/// authenticated cross-contract caller from context slot 6 (`dup 2; idx 6`)
/// and returning `Maybe<Either<ContractAddress, UserAddress>>`.
pub(crate) fn caller_op() -> Expression {
  let public_addr = either_descriptor(TypeDescriptor::contract_address(), user_address_descriptor());
  let maybe_ty = maybe_descriptor(public_addr);
  Expression::AdtOp(AdtOpInvocation {
    span: None,
    adt: "Kernel".to_owned(),
    operation: "caller".to_owned(),
    op_class: "read".to_owned(),
    op_class_coin_index: None,
    op_class_recipient_index: None,
    field: Some("kernel".to_owned()),
    field_path: Vec::new(),
    arguments: Vec::new(),
    result_type: maybe_ty.clone(),
    vm_ops: vec![
      op_dup(2),
      op_idx(true, false, vec![vm_align(6, 1)]),
      op_dup(0),
      op_simple("type"),
      op_push(false, sv_cell(vm_align(1, 1))),
      op_simple("eq"),
      op_branch(4),
      op_push(false, sv_cell(vm_align(1, 1))),
      op_swap(0),
      op_concat(false, vm_max_sizeof(&maybe_ty)),
      op_jmp(2),
      op_simple("pop"),
      op_push(false, sv_cell(vm_null_aligned(&maybe_ty))),
      op_popeq(true),
    ],
  })
}

pub(crate) fn emit_log_vm_ops(payload_ty: &TypeDescriptor, payload_ref: &Expression) -> Vec<VmInstr> {
  vec![op_push(false, sv_cell(vm_ref(payload_ty, payload_ref))), op_log()]
}

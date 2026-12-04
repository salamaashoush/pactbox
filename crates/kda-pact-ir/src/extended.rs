//! Opt-in extended type, ledger, circuit, enum, and constructor metadata
//! recorded during lowering when [`crate::LowerOptions::extended_types`] or
//! [`crate::LowerOptions::syntax_sugars`] is enabled.
//!
//! This metadata is side-table only: it never enters module hashing or CBOR
//! serialization so standard Pact 5.4.1 artifacts remain bit-for-bit identical.

use std::collections::BTreeMap;

use kda_pact_value::{ModuleName, PrimType, Text};

use crate::term::Span;

/// Extended type recorded alongside the core Pact [`kda_pact_value::Type`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtType {
  U8,
  U16,
  U32,
  U64,
  U128,
  I64,
  I128,
  Field,
  Bytes(u32),
  PubKey,
  ContractAddr,
  JubjubPoint,
  Vec(u32, Box<ExtType>),
  Maybe(Box<ExtType>),
  Either(Box<ExtType>, Box<ExtType>),
  Enum(Text),
  Prim(PrimType),
  Object(Text),
  AnyObject,
  List(Box<ExtType>),
  ModRef(Vec<ModuleName>),
  Any,
}

impl ExtType {
  /// Returns the explicit bit width for fixed-width integer types, if any.
  #[must_use]
  pub const fn integer_bits(&self) -> Option<u16> {
    match self {
      Self::U8 => Some(8),
      Self::U16 => Some(16),
      Self::U32 => Some(32),
      Self::U64 | Self::I64 => Some(64),
      Self::U128 | Self::I128 => Some(128),
      _ => None,
    }
  }
}

/// Typed ledger declaration parsed from `(defledger name:spec ...)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerKind {
  Counter,
  Cell(ExtType),
  Map { key: ExtType, value: ExtType },
  Set(ExtType),
  Nullifier(ExtType),
  List(ExtType),
  MerkleTree { depth: u8, value: ExtType },
  HistoricMerkleTree { depth: u8, value: ExtType },
  PrivateTree { depth: u8, value: ExtType },
}

/// Public and witness parameter split recorded from `(defcircuit ...)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CircuitDecl {
  pub public_params: Vec<Text>,
  pub witness_params: Vec<Text>,
}

/// Extended parameter and return types for a module function-like definition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FnExtTypes {
  pub params: Vec<(Text, Option<ExtType>)>,
  pub ret: Option<ExtType>,
}

/// Non-hashed, non-CBOR extended metadata attached to a [`crate::Module`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleExtended {
  pub enums: BTreeMap<Text, Vec<Text>>,
  pub fn_types: BTreeMap<Text, FnExtTypes>,
  pub schema_field_types: BTreeMap<(Text, Text), ExtType>,
  pub ledger_decls: BTreeMap<Text, LedgerKind>,
  pub circuits: BTreeMap<Text, CircuitDecl>,
  pub constructor: Option<Text>,
  /// Annotations on `let`, lambda and binding parameters and on
  /// `defconst`s, which `fn_types` and `schema_field_types` do not cover.
  pub binder_types: Vec<(Text, ExtType, Span)>,
}

impl ModuleExtended {
  /// Returns `true` when no extended syntax or types were recorded.
  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.enums.is_empty()
      && self.fn_types.is_empty()
      && self.schema_field_types.is_empty()
      && self.ledger_decls.is_empty()
      && self.circuits.is_empty()
      && self.constructor.is_none()
      && self.binder_types.is_empty()
  }
}

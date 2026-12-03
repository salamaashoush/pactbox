use std::collections::BTreeSet;

use kda_pact_value::{FullyQualifiedName, Hash, KeySetName, ModuleHash, ModuleName, Schema, Text};

use crate::extended::ModuleExtended;
use crate::model::Models;
use crate::term::{Arg, Body, ConstValue, Span};

#[derive(Clone, Debug)]
pub struct Defun {
  /// Name and return type.
  pub spec: Arg,
  pub args: Vec<Arg>,
  /// A `Lam` over `args`, or `Nullary` when there are none.
  pub body: Body,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct DefConst {
  pub spec: Arg,
  pub value: ConstValue,
  pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManagedMeta {
  /// `@managed` alone.
  Auto,
  /// `@managed param manager`: the managed parameter's index and name.
  User {
    index: u32,
    param: Text,
    manager: FullyQualifiedName,
  },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapMeta {
  Event,
  Managed(ManagedMeta),
  Unmanaged,
}

#[derive(Clone, Debug)]
pub struct DefCap {
  pub spec: Arg,
  pub args: Vec<Arg>,
  /// Not wrapped in a lambda: parameters are bound directly.
  pub body: Body,
  pub meta: CapMeta,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct DefSchema {
  pub name: Text,
  pub schema: Schema,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct DefTable {
  pub name: Text,
  pub schema: Schema,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Step {
  Plain(Body),
  WithRollback(Body, Body),
  /// A Pact 4 step for a private-entity platform, decoded from Pact 4's
  /// storage: running it fails, as entities are not supported.
  LegacyEntity {
    entity: Body,
    body: Body,
  },
  LegacyEntityWithRollback {
    entity: Body,
    body: Body,
    rollback: Body,
  },
}

#[derive(Clone, Debug)]
pub struct DefPact {
  pub spec: Arg,
  pub args: Vec<Arg>,
  pub steps: Vec<Step>,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub enum Def {
  Defun(Defun),
  Const(DefConst),
  Cap(DefCap),
  Schema(DefSchema),
  Table(DefTable),
  Pact(DefPact),
}

impl Def {
  #[must_use]
  pub fn name(&self) -> &str {
    match self {
      Self::Defun(d) => &d.spec.name,
      Self::Const(d) => &d.spec.name,
      Self::Cap(d) => &d.spec.name,
      Self::Schema(d) => &d.name,
      Self::Table(d) => &d.name,
      Self::Pact(d) => &d.spec.name,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Governance {
  KeySet(KeySetName),
  Capability(FullyQualifiedName),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
  pub module: ModuleName,
  pub hash: Option<ModuleHash>,
  /// `None` imports everything.
  pub imported: Option<Vec<Text>>,
}

#[derive(Clone, Debug)]
pub struct Module {
  pub name: ModuleName,
  pub governance: Governance,
  /// In the reference's dependency (strongly-connected-component) order.
  pub defs: Vec<Def>,
  pub blessed: BTreeSet<ModuleHash>,
  pub imports: Vec<Import>,
  pub implements: Vec<ModuleName>,
  pub hash: ModuleHash,
  pub tx_hash: Hash,
  /// The source of a module deployed by Pact 4, which kept it in the
  /// module; empty for anything deployed since, whose source is stored
  /// apart from it.
  pub code: Text,
  /// The `@model` annotations, which neither the hash nor the stored form
  /// encodes.
  pub models: Models,
  /// Opt-in extended type, ledger, circuit, enum, and constructor metadata;
  /// neither the module hash nor CBOR storage encodes this field.
  pub extended: ModuleExtended,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct IfDefun {
  pub spec: Arg,
  pub args: Vec<Arg>,
  pub span: Span,
}

/// `@managed param manager` in an interface, where the manager stays the
/// name as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfManaged {
  pub index: u32,
  pub param: Text,
  pub manager: Text,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IfCapMeta {
  Event,
  /// `@managed`, with the managed parameter and manager if given.
  Managed(Option<IfManaged>),
  Unmanaged,
}

#[derive(Clone, Debug)]
pub struct IfDefCap {
  pub spec: Arg,
  pub args: Vec<Arg>,
  pub meta: IfCapMeta,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct IfDefPact {
  pub spec: Arg,
  pub args: Vec<Arg>,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub enum IfDef {
  Defun(IfDefun),
  Const(DefConst),
  Cap(IfDefCap),
  Schema(DefSchema),
  Pact(IfDefPact),
}

#[derive(Clone, Debug)]
pub struct Interface {
  pub name: ModuleName,
  pub defs: Vec<IfDef>,
  pub imports: Vec<Import>,
  pub hash: ModuleHash,
  pub tx_hash: Hash,
  /// The source of a module deployed by Pact 4, which kept it in the
  /// module; empty for anything deployed since, whose source is stored
  /// apart from it.
  pub code: Text,
  /// The `@model` annotations, which neither the hash nor the stored form
  /// encodes.
  pub models: Models,
  pub span: Span,
}

/// What a module member is, as name resolution needs to know it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefKind {
  Defun,
  Const,
  Cap,
  Pact,
  Table,
  Schema(Schema),
}

impl Def {
  #[must_use]
  pub fn kind(&self) -> DefKind {
    match self {
      Self::Defun(_) => DefKind::Defun,
      Self::Const(_) => DefKind::Const,
      Self::Cap(_) => DefKind::Cap,
      Self::Schema(d) => DefKind::Schema(d.schema.clone()),
      Self::Table(_) => DefKind::Table,
      Self::Pact(_) => DefKind::Pact,
    }
  }
}

impl IfDef {
  #[must_use]
  pub fn name(&self) -> &str {
    match self {
      Self::Defun(d) => &d.spec.name,
      Self::Const(d) => &d.spec.name,
      Self::Cap(d) => &d.spec.name,
      Self::Schema(d) => &d.name,
      Self::Pact(d) => &d.spec.name,
    }
  }

  /// Constants and schemas are the only members other modules can name.
  #[must_use]
  pub fn kind(&self) -> Option<DefKind> {
    match self {
      Self::Const(_) => Some(DefKind::Const),
      Self::Schema(d) => Some(DefKind::Schema(d.schema.clone())),
      Self::Defun(_) | Self::Cap(_) | Self::Pact(_) => None,
    }
  }
}

/// One lowered top-level form of a transaction or REPL script.
#[derive(Clone, Debug)]
#[cfg_attr(
  target_pointer_width = "64",
  expect(
    clippy::large_enum_variant,
    reason = "Module carries non-hashed ModuleExtended metadata alongside defs"
  )
)]
pub enum TopLevel {
  Module(Module),
  Interface(Interface),
  Term(Body),
  Use(Import),
  /// A REPL script's top-level `defun`, a member of the `#repl` module.
  ReplDefun(Defun),
  /// A REPL script's top-level `defconst`.
  ReplDefConst(DefConst),
}

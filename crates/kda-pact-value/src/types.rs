use std::collections::{BTreeMap, BTreeSet};

use crate::names::{Field, ModuleName, QualifiedName};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PrimType {
  Integer,
  Decimal,
  Bool,
  String,
  /// `guard`, and also `keyset`.
  Guard,
  Time,
  Unit,
}

/// A schema: a name and its fields, ordered by field name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Schema {
  pub name: QualifiedName,
  pub fields: BTreeMap<Field, Type>,
}

/// A type annotation after name resolution.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Type {
  Prim(PrimType),
  List(Box<Type>),
  AnyList,
  ModRef(BTreeSet<ModuleName>),
  Object(Schema),
  AnyObject,
  Table(Schema),
  CapToken,
  Any,
}

//! Pact values, names, guards and types.

pub mod cbor;
mod compare;
mod ident;
pub mod json;
pub mod keyset;
pub mod names;
mod pretty;
pub mod principal;
mod render;
pub mod show;
pub mod sort;
pub mod time;
mod type_name;
pub mod types;
pub mod value;

pub use names::{
  DefPactId, Field, FullyQualifiedName, Hash, KeySetName, ModuleHash, ModuleName, NamespaceName, QualifiedName,
  TableName, Text,
};
pub use time::Time;
pub use type_name::TypeName;
pub use types::{PrimType, Schema, Type};
pub use value::{
  CapToken, CapabilityGuard, DefPactGuard, Guard, KeySet, KeySetPredicate, ModRef, ModuleGuard, Object, PactValue,
  TableValue, UserGuard,
};

/// Value walks recurse once per nesting level, and values nest as deep as
/// a transaction builds them, so each level checks for this much native
/// stack and otherwise continues on a fresh segment.
const RED_ZONE: usize = 64 * 1024;
const STACK_SEGMENT: usize = 1024 * 1024;

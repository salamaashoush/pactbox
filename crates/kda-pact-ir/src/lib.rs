//! The intermediate representation between syntax and execution.

/// Lowering and hashing recurse over source nesting, which untrusted
/// transaction code controls, so they grow the native stack on demand.
const RED_ZONE: usize = 64 * 1024;
const STACK_SEGMENT: usize = 1024 * 1024;

pub mod builtin;
pub mod cbor;
pub mod def;
pub mod env;
pub mod error;
pub mod hash;
pub mod lower;
pub mod model;
pub mod term;

pub use builtin::Builtin;
pub use cbor::Locations;
pub use def::{
  CapMeta, Def, DefCap, DefConst, DefKind, DefPact, DefSchema, DefTable, Defun, Governance, IfCapMeta, IfDef, IfDefCap,
  IfDefPact, IfDefun, IfManaged, Import, Interface, ManagedMeta, Module, Step, TopLevel,
};
pub use env::{Flags, HostApply, LowerEnv, ModuleData};
pub use error::{ErrorCategory, LowerError, LowerErrorKind, abbrev, comma_separated, thsep};
pub use kda_pact_syntax::LineCol;
pub use lower::{Lowered, SourceText, lower};
pub use model::{Model, Models, Prop, PropAtom, PropKind, Punct};
pub use term::{Arg, Body, ConstValue, Expr, ExprId, Form, HostNativeId, Literal, Name, NameKind, SourceName, Span};

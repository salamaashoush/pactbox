//! The intermediate representation between syntax and execution.

pub mod bind;
pub mod builtin;
pub mod cbor;
pub mod def;
pub mod env;
pub mod error;
pub mod extended;
pub mod hash;
pub mod lower;
pub mod model;
pub mod term;

pub use bind::{Binding, Bound, Mismatch, Overlap, Rebound};
pub use builtin::Builtin;
pub use cbor::Locations;
pub use def::{
  CallComponent, CallGraph, CapMeta, Def, DefCap, DefConst, DefKind, DefPact, DefSchema, DefTable, Defun, Governance,
  IfCapMeta, IfDef, IfDefCap, IfDefPact, IfDefun, IfManaged, Import, Interface, ManagedMeta, Module, Step, TopLevel,
};
pub use env::{Flags, HostApply, LowerEnv, ModuleData};
pub use error::{ErrorCategory, LowerError, LowerErrorKind, abbrev, comma_separated, thsep};
pub use extended::{CircuitDecl, ExtType, FnExtTypes, LedgerKind, ModuleExtended};
pub use kda_pact_syntax::LineCol;
pub use lower::{LowerOptions, Lowered, SourceText, lower, lower_with, program_models, source_models};
pub use model::{Model, Models, Prop, PropAtom, PropKind, Punct, TARGET_DIRECTIVE_HEADS, is_target_directive};
pub use term::{Arg, Body, ConstValue, Expr, ExprId, Form, HostNativeId, Literal, Name, NameKind, SourceName, Span};

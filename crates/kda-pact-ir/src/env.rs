//! What lowering needs from the transaction: stored modules, the active
//! namespace and the names already loaded at top level.

use std::sync::Arc;

use kda_pact_value::{FullyQualifiedName, Hash, ModuleHash, ModuleName, NamespaceName, Text};

use crate::bind::Binding;
use crate::def::{DefKind, Interface, Module};
use crate::error::LowerError;
use crate::term::{HostNativeId, Span};

/// A stored module or interface, as the loaded-module map holds it.
#[derive(Clone, Debug)]
pub enum ModuleData {
  Module(Arc<Module>),
  Interface(Arc<Interface>),
}

impl ModuleData {
  #[must_use]
  pub fn name(&self) -> &ModuleName {
    match self {
      Self::Module(m) => &m.name,
      Self::Interface(i) => &i.name,
    }
  }

  #[must_use]
  pub fn hash(&self) -> &ModuleHash {
    match self {
      Self::Module(m) => &m.hash,
      Self::Interface(i) => &i.hash,
    }
  }
}

/// The reference's execution flags that change lowering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
  /// `FlagDisablePact51`: hides `hash-poseidon` and `hash-keccak256` and
  /// skips the check that a capability manager is a `defun`.
  pub disable_pact51: bool,
  /// `FlagDisablePact53`: `error` and `pure` stop being special forms, and
  /// a binding's field accesses carry the binding's span.
  pub disable_pact53: bool,
}

/// How lowering rewrites a host native applied to some number of
/// arguments, as the reference's `desugarAppArity` does for REPL natives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostApply {
  /// The native applied in place of the one written: itself, or the
  /// overload for this argument count.
  pub native: HostNativeId,
  /// Argument positions wrapped in a zero-argument lambda.
  pub suspend: Vec<usize>,
  /// An argument position that cancels the rewrite when the argument is
  /// already a zero-argument lambda (`(lambda () ...)` or `suspend`); the
  /// native is then applied as written. The reference inspects only this
  /// argument, and inspecting it evaluates it.
  pub unless_nullary: Option<usize>,
}

/// The transaction state lowering reads and updates. The VM implements it
/// over its loaded-module map and the database.
pub trait LowerEnv {
  /// Lowering's own failures convert into it; failures the environment
  /// raises itself (gas, database) pass through unchanged.
  type Error: From<LowerError>;

  fn flags(&self) -> Flags {
    Flags::default()
  }

  /// The namespaces the forms are lowered under instead of the ones they
  /// are written against.
  fn binding(&self) -> Option<&Binding> {
    None
  }

  /// The namespace set by `(namespace ...)`, which names are mangled into.
  fn namespace(&self) -> Option<NamespaceName>;

  /// The transaction hash a lowered module records.
  fn tx_hash(&self) -> Hash;

  /// A host native, looked up right after the core natives and as
  /// unshadowable. The chain has none.
  fn host_native(&self, _name: &str) -> Option<HostNativeId> {
    None
  }

  /// The rewrite of a host native at the head of an application with
  /// `argc` arguments; `None` applies it as written.
  fn host_apply(&self, _native: HostNativeId, _argc: usize) -> Option<HostApply> {
    None
  }

  /// `lookupModuleData`: a module or interface from the loaded map or the
  /// database, which loads it into the map and charges for it.
  ///
  /// # Errors
  ///
  /// Running out of gas, or a database failure.
  fn lookup_module_data(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>, Self::Error>;

  /// `lookupModule`, used for `ns.module` references: like
  /// [`lookup_module_data`](Self::lookup_module_data) without the charge
  /// for merging dependencies. An interface found here is returned so
  /// lowering can reject it; it must not be added to the loaded map.
  ///
  /// # Errors
  ///
  /// As for [`lookup_module_data`](Self::lookup_module_data).
  fn lookup_module(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>, Self::Error>;

  /// A name in the transaction's top-level map (deployed modules and
  /// imports so far).
  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)>;

  /// Adds or replaces a top-level name.
  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind);

  /// Called once a module is lowered, before its constants are evaluated:
  /// where the reference charges `MOpDesugarModule`.
  ///
  /// # Errors
  ///
  /// Running out of gas.
  fn module_lowered(&mut self, _module: &Module) -> Result<(), Self::Error> {
    Ok(())
  }

  /// The interface counterpart of [`module_lowered`](Self::module_lowered).
  ///
  /// # Errors
  ///
  /// Running out of gas.
  fn interface_lowered(&mut self, _interface: &Interface) -> Result<(), Self::Error> {
    Ok(())
  }
}

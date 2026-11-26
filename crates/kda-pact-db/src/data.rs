use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use kda_pact_ir::cbor::LegacyNatives;
use kda_pact_ir::{
  Def, DefCap, DefConst, DefPact, DefSchema, DefTable, Defun, IfDef, Interface, Locations, Module, ModuleData,
};
use kda_pact_value::{
  DefPactId, FullyQualifiedName, Guard, ModuleHash, ModuleName, NamespaceName, Object, PactValue, QualifiedName, Text,
};

/// A stored module or interface with the definitions it depends on from
/// other modules, pinned at the hashes it was compiled against, so static
/// calls keep running those versions after a dependency is upgraded.
#[derive(Clone, Debug)]
pub struct StoredModule {
  pub module: ModuleData,
  pub deps: BTreeMap<FullyQualifiedName, DefRef>,
}

impl StoredModule {
  #[must_use]
  pub fn name(&self) -> &ModuleName {
    self.module.name()
  }

  #[must_use]
  pub fn hash(&self) -> &ModuleHash {
    self.module.hash()
  }

  /// The module's own definitions, each with its name. An interface
  /// contributes only its constants and schemas, the members that have a
  /// value.
  #[must_use]
  pub fn own_defs(&self) -> Vec<(Text, DefRef)> {
    match &self.module {
      ModuleData::Module(module) => (0..module.defs.len())
        .map(|i| (Text::from(module.defs[i].name()), DefRef::Module(module.clone(), i)))
        .collect(),
      ModuleData::Interface(interface) => interface
        .defs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| match d {
          IfDef::Const(c) => Some((c.spec.name.clone(), DefRef::Interface(interface.clone(), i))),
          IfDef::Schema(s) => Some((s.name.clone(), DefRef::Interface(interface.clone(), i))),
          _ => None,
        })
        .collect(),
    }
  }
}

impl StoredModule {
  /// The stored row: the reference's document of the module and its
  /// dependencies, with locations as `locations`.
  #[must_use]
  pub fn encode(&self, locations: Locations) -> Vec<u8> {
    let deps: Vec<(&FullyQualifiedName, Cow<'_, Def>)> =
      self.deps.iter().filter_map(|(f, d)| Some((f, d.to_def()?))).collect();
    kda_pact_ir::cbor::encode_module_data(&self.module, deps.iter().map(|(f, d)| (*f, &**d)), locations)
  }

  /// A stored row: one Pact 4 wrote, in its JSON, or one
  /// [`encode`](Self::encode) wrote with `locations`. The reference tries
  /// them in that order.
  #[must_use]
  pub fn decode(stored: &[u8], locations: Locations) -> Option<Self> {
    Self::decode_with(stored, locations, LegacyNatives::All)
  }

  /// [`decode`](Self::decode), with the natives a module Pact 4 stored may
  /// name.
  #[must_use]
  pub fn decode_with(stored: &[u8], locations: Locations, natives: LegacyNatives) -> Option<Self> {
    let (module, deps) = kda_pact_ir::cbor::decode_legacy_module_data_with(stored, natives)
      .or_else(|| kda_pact_ir::cbor::decode_module_data(stored, locations))?;
    let deps = deps.into_iter().map(|(f, d)| (f, DefRef::Owned(Arc::new(d)))).collect();
    Some(Self { module, deps })
  }
}

/// A shared reference to one definition.
#[derive(Clone, Debug)]
pub enum DefRef {
  Module(Arc<Module>, usize),
  Interface(Arc<Interface>, usize),
  Owned(Arc<Def>),
}

/// A borrowed view of the definition a [`DefRef`] points at.
#[derive(Clone, Copy, Debug)]
pub enum DefView<'a> {
  Defun(&'a Defun),
  Const(&'a DefConst),
  Cap(&'a DefCap),
  Schema(&'a DefSchema),
  Table(&'a DefTable),
  Pact(&'a DefPact),
  /// An interface's function, capability or defpact signature.
  Signature,
}

fn of_def(d: &Def) -> DefView<'_> {
  match d {
    Def::Defun(d) => DefView::Defun(d),
    Def::Const(d) => DefView::Const(d),
    Def::Cap(d) => DefView::Cap(d),
    Def::Schema(d) => DefView::Schema(d),
    Def::Table(d) => DefView::Table(d),
    Def::Pact(d) => DefView::Pact(d),
  }
}

impl DefRef {
  /// The definition as a module member; `None` for an interface's
  /// function, capability or defpact signature, which is not one.
  #[must_use]
  pub fn to_def(&self) -> Option<Cow<'_, Def>> {
    match self {
      Self::Module(m, i) => Some(Cow::Borrowed(&m.defs[*i])),
      Self::Owned(d) => Some(Cow::Borrowed(d)),
      Self::Interface(m, i) => match &m.defs[*i] {
        IfDef::Const(d) => Some(Cow::Owned(Def::Const(d.clone()))),
        IfDef::Schema(d) => Some(Cow::Owned(Def::Schema(d.clone()))),
        IfDef::Defun(_) | IfDef::Cap(_) | IfDef::Pact(_) => None,
      },
    }
  }

  #[must_use]
  pub fn view(&self) -> DefView<'_> {
    match self {
      Self::Module(m, i) => of_def(&m.defs[*i]),
      Self::Owned(d) => of_def(d),
      Self::Interface(m, i) => match &m.defs[*i] {
        IfDef::Const(d) => DefView::Const(d),
        IfDef::Schema(d) => DefView::Schema(d),
        IfDef::Defun(_) | IfDef::Cap(_) | IfDef::Pact(_) => DefView::Signature,
      },
    }
  }
}

#[derive(Clone, Debug)]
pub struct Namespace {
  pub name: NamespaceName,
  pub user: Guard,
  pub admin: Guard,
}

/// The chain a cross-chain yield targets and the module hash that may
/// resume it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
  pub target_chain: Text,
  pub module_hash: ModuleHash,
}

#[derive(Clone, Debug)]
pub struct Yield {
  pub data: Arc<Object>,
  pub provenance: Option<Provenance>,
  pub source_chain: Option<Text>,
}

/// The defpact a continuation resumes and the arguments it started with.
#[derive(Clone, Debug)]
pub struct DefPactContinuation {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
}

/// The state of a running defpact, stored between steps.
#[derive(Clone, Debug)]
pub struct DefPactExec {
  pub step_count: u32,
  pub yield_: Option<Yield>,
  pub step: u32,
  pub id: DefPactId,
  pub continuation: DefPactContinuation,
  pub step_has_rollback: bool,
  pub nested: BTreeMap<DefPactId, NestedDefPactExec>,
}

/// A nested defpact's state, kept inside its parent's record.
#[derive(Clone, Debug)]
pub struct NestedDefPactExec {
  pub step_count: u32,
  pub yield_: Option<Yield>,
  pub step: u32,
  pub id: DefPactId,
  pub continuation: DefPactContinuation,
  pub nested: BTreeMap<DefPactId, NestedDefPactExec>,
}

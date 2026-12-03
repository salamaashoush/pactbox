//! The mutable state of one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kda_pact_db::{DefPactExec, DefRef, Namespace, StoredModule, Yield};
use kda_pact_ir::Span;
use kda_pact_ir::def::DefKind;
use kda_pact_value::{DefPactId, FullyQualifiedName, ModuleHash, ModuleName, PactValue, QualifiedName, Text};

/// A capability token named without its module hash, the form signatures
/// scope to and the granted set holds.
#[derive(Clone, Debug)]
pub struct QualCap {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
}

impl PartialEq for QualCap {
  fn eq(&self, other: &Self) -> bool {
    self.name == other.name && crate::compare::values_eq(&self.args, &other.args)
  }
}

#[derive(Clone, Debug)]
pub struct CapSlot {
  pub cap: QualCap,
  /// Capabilities composed into this one, which live as long as it does.
  pub composed: Vec<QualCap>,
}

#[derive(Clone, Debug)]
pub enum Managed {
  /// `@managed` alone: a one-shot capability.
  Auto { used: bool },
  /// `@managed param manager`.
  Param {
    manager: FullyQualifiedName,
    value: PactValue,
    index: usize,
  },
}

#[derive(Clone, Debug)]
pub struct ManagedCap {
  /// The token without its managed argument; installed caps are unique by
  /// it.
  pub cap: QualCap,
  /// The token as installed.
  pub original: QualCap,
  pub managed: Managed,
}

#[derive(Clone, Debug, Default)]
pub struct CapState {
  /// Innermost last.
  pub slots: Vec<CapSlot>,
  pub managed: Vec<ManagedCap>,
  pub module_admin: BTreeSet<ModuleName>,
  /// Caps installed by `install-capability` rather than by a signature.
  pub autonomous: Vec<QualCap>,
  /// Caps whose defcap body is running.
  pub being_evaluated: Vec<QualCap>,
  /// User-managed capabilities (`(filtered_cap, managed_arg_index)`) whose
  /// defcap body or manager function is currently executing.
  pub in_flight_managed: Vec<(QualCap, usize)>,
}

impl CapState {
  /// Every granted capability: each slot's cap and its composed caps.
  pub fn granted(&self) -> impl Iterator<Item = &QualCap> {
    self
      .slots
      .iter()
      .flat_map(|s| std::iter::once(&s.cap).chain(s.composed.iter()))
  }

  #[must_use]
  pub fn is_granted(&self, cap: &QualCap) -> bool {
    self.granted().any(|c| c == cap)
  }

  /// Whether `cap` refers to a user-managed capability currently in flight
  /// (whose defcap body or manager is executing).
  #[must_use]
  pub fn is_managed_in_flight(&self, cap: &QualCap) -> bool {
    self.in_flight_managed.iter().any(|(filtered, index)| {
      if filtered.name != cap.name || cap.args.len() != filtered.args.len() + 1 || *index >= cap.args.len() {
        return false;
      }
      cap
        .args
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != *index)
        .map(|(_, v)| v)
        .zip(&filtered.args)
        .all(|(x, y)| x.pact_eq(y))
    })
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameKind {
  Defun,
  Defcap,
  DefPact,
}

#[derive(Clone, Debug)]
pub struct StackFrame {
  pub name: FullyQualifiedName,
  pub args: Vec<PactValue>,
  pub kind: FrameKind,
  pub span: Span,
}

#[derive(Clone, Debug)]
pub struct PactEvent {
  pub name: Text,
  pub args: Vec<PactValue>,
  pub module: ModuleName,
  pub module_hash: ModuleHash,
}

/// The step a continuation, or a running defpact, is at.
#[derive(Clone, Debug)]
pub struct DefPactStep {
  pub step: i64,
  pub rollback: bool,
  pub id: DefPactId,
  pub resume: Option<Yield>,
}

/// Definitions in scope by fully qualified name, shared copy-on-write.
///
/// A transaction merges the same modules in the same order as the last
/// one that ran the same code, so the machine keeps each map that merges
/// alone produced, and a merge it has seen before from the same map
/// reuses the result instead of inserting every definition again.
#[derive(Clone, Debug)]
pub struct Defs {
  map: Arc<BTreeMap<FullyQualifiedName, DefRef>>,
  /// The machine's key for this map while it is the result of merges
  /// alone, starting from empty.
  pub(crate) merged: Option<u64>,
}

/// The key of the empty map.
pub(crate) const NO_MERGES: u64 = 0;

impl Default for Defs {
  fn default() -> Self {
    Self {
      map: Arc::default(),
      merged: Some(NO_MERGES),
    }
  }
}

impl Defs {
  #[must_use]
  pub fn get(&self, fqn: &FullyQualifiedName) -> Option<&DefRef> {
    self.map.get(fqn)
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.map.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.map.is_empty()
  }

  pub fn iter(&self) -> impl Iterator<Item = (&FullyQualifiedName, &DefRef)> {
    self.map.iter()
  }

  pub(crate) fn shared(&self) -> &Arc<BTreeMap<FullyQualifiedName, DefRef>> {
    &self.map
  }

  pub fn insert(&mut self, fqn: FullyQualifiedName, def: DefRef) {
    Arc::make_mut(&mut self.map).insert(fqn, def);
    self.merged = None;
  }

  /// Inserts `defs` in order, as a merge.
  pub(crate) fn merge(&mut self, defs: impl IntoIterator<Item = (FullyQualifiedName, DefRef)>) {
    Arc::make_mut(&mut self.map).extend(defs);
  }
}

impl IntoIterator for Defs {
  type Item = (FullyQualifiedName, DefRef);
  type IntoIter = std::collections::btree_map::IntoIter<FullyQualifiedName, DefRef>;

  fn into_iter(self) -> Self::IntoIter {
    Arc::unwrap_or_clone(self.map).into_iter()
  }
}

impl FromIterator<(FullyQualifiedName, DefRef)> for Defs {
  fn from_iter<I: IntoIterator<Item = (FullyQualifiedName, DefRef)>>(iter: I) -> Self {
    let map: BTreeMap<_, _> = iter.into_iter().collect();
    Self {
      merged: map.is_empty().then_some(NO_MERGES),
      map: Arc::new(map),
    }
  }
}

/// The maps merges produced, by the map merged into and the stored module
/// merged, kept across transactions. Each entry keeps its module alive, so
/// that its address names that module alone.
#[derive(Debug, Default)]
pub(crate) struct MergeMemo {
  results: BTreeMap<(u64, usize), Merged>,
  last: u64,
}

#[derive(Debug)]
struct Merged {
  module: Arc<StoredModule>,
  map: Arc<BTreeMap<FullyQualifiedName, DefRef>>,
  key: u64,
}

impl MergeMemo {
  const LIMIT: usize = 256;

  /// Merges a stored module's dependencies, then its own definitions,
  /// into `defs`.
  pub(crate) fn merge(&mut self, defs: &mut Defs, stored: &Arc<StoredModule>) {
    let addr = Arc::as_ptr(stored).addr();
    if let Some(m) = defs.merged.and_then(|from| self.results.get(&(from, addr))) {
      defs.map = m.map.clone();
      defs.merged = Some(m.key);
      return;
    }
    let (name, hash) = (stored.name(), stored.hash());
    let own = stored.own_defs().into_iter().map(|(n, d)| {
      let fqn = FullyQualifiedName {
        module: name.clone(),
        name: n,
        hash: hash.clone(),
      };
      (fqn, d)
    });
    defs.merge(stored.deps.iter().map(|(f, d)| (f.clone(), d.clone())).chain(own));
    let Some(from) = defs.merged else { return };
    if self.results.len() >= Self::LIMIT {
      self.results.retain(|_, m| Arc::strong_count(&m.module) > 1);
      if self.results.len() >= Self::LIMIT {
        self.results.clear();
      }
    }
    self.last += 1;
    self.results.insert(
      (from, addr),
      Merged {
        module: stored.clone(),
        map: defs.map.clone(),
        key: self.last,
      },
    );
    defs.merged = Some(self.last);
  }
}

/// Definitions and modules loaded so far in the transaction.
#[derive(Clone, Debug, Default)]
pub struct Loaded {
  pub defs: Defs,
  pub modules: BTreeMap<ModuleName, Arc<StoredModule>>,
  /// Bare names in scope at top level: deployed modules' members and
  /// imports.
  pub top_level: BTreeMap<Text, (FullyQualifiedName, DefKind)>,
  pub namespace: Option<Namespace>,
}

/// What `try` and `enforce-one` restore when they handle an error.
#[derive(Clone, Debug)]
pub struct Saved {
  pub caps: CapState,
  pub stack_len: usize,
}

#[derive(Clone, Debug, Default)]
pub struct State {
  pub caps: CapState,
  /// Innermost last.
  pub stack: Vec<StackFrame>,
  /// In emission order.
  pub events: Vec<PactEvent>,
  pub loaded: Loaded,
  pub defpact: Option<DefPactExec>,
  pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug)]
pub struct Warning {
  pub span: Span,
  pub text: Text,
}

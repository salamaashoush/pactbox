//! Namespace binding: lowering a package's sources under namespaces the
//! deployer chooses, without editing their text.
//!
//! A [`Binding`] maps each home namespace (the one the sources are written
//! against) to a target namespace, with the names declared in it: the
//! keysets and modules a string literal may name as `"<home>.<name>"`.
//! Lowering applies it where it reads a namespace and records every site it
//! changed as a byte range and the token text that replaces it
//! ([`Rebound`]). The REPL, the type checker and a local network use the
//! bound lowering directly; a chain stores source, so a deploy sends
//! [`rewrite`]'s text, and [`check`] proves that text lowers, with no
//! binding, to modules with the hashes the binding produced.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use kda_pact_value::{FullyQualifiedName, Hash, ModuleHash, ModuleName, NamespaceName, Text};

use crate::def::{DefKind, Interface, Module, TopLevel};
use crate::env::{Flags, HostApply, LowerEnv, ModuleData};
use crate::hash::{interface_hash, module_hash};
use crate::term::{HostNativeId, Span};

/// Home namespaces and the namespaces they are deployed under.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Binding {
  namespaces: BTreeMap<NamespaceName, Target>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
  namespace: NamespaceName,
  names: BTreeSet<Text>,
}

/// What a string literal becomes under a binding.
pub(crate) enum LiteralBinding {
  Unchanged,
  Rebound(Text),
  /// `"<home>.<rest>"` where `rest` is not declared: lowering cannot tell
  /// what the literal names.
  Undeclared(NamespaceName),
}

impl Binding {
  #[must_use]
  pub fn new() -> Self {
    Self::default()
  }

  /// Deploys `home` under `target`; `names` are the keysets and modules of
  /// `home` that string literals may name as `"<home>.<name>"`.
  pub fn bind(&mut self, home: NamespaceName, target: NamespaceName, names: impl IntoIterator<Item = Text>) {
    self.namespaces.insert(
      home,
      Target {
        namespace: target,
        names: names.into_iter().collect(),
      },
    );
  }

  /// The namespace `home` is deployed under, when it differs from `home`.
  #[must_use]
  pub fn target(&self, home: &NamespaceName) -> Option<&NamespaceName> {
    self
      .namespaces
      .get(home)
      .map(|t| &t.namespace)
      .filter(|target| *target != home)
  }

  /// A literal equal to a bound home namespace, or to `"<home>.<name>"`
  /// for a declared name, names something the binding moves.
  pub(crate) fn literal(&self, value: &str) -> LiteralBinding {
    let (home, rest) = match value.split_once('.') {
      Some((home, rest)) => (home, Some(rest)),
      None => (value, None),
    };
    let home = NamespaceName(Text::from(home));
    let Some(target) = self.namespaces.get(&home).filter(|t| t.namespace != home) else {
      return LiteralBinding::Unchanged;
    };
    match rest {
      None => LiteralBinding::Rebound(target.namespace.0.clone()),
      Some(rest) if target.names.contains(rest) => {
        LiteralBinding::Rebound(Text::from(format!("{}.{rest}", target.namespace.0)))
      },
      Some(_) => LiteralBinding::Undeclared(home),
    }
  }
}

/// A site the binding changed: the bytes `start..end` of the source, to be
/// replaced by `text`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rebound {
  pub start: u32,
  pub end: u32,
  pub text: Text,
}

impl Rebound {
  /// A string literal token replaced by a string with value `value`.
  pub(crate) fn string(start: u32, end: u32, value: &str) -> Self {
    let mut text = String::with_capacity(value.len() + 2);
    text.push('"');
    for c in value.chars() {
      if matches!(c, '"' | '\\') {
        text.push('\\');
      }
      text.push(c);
    }
    text.push('"');
    Self {
      start,
      end,
      text: Text::from(text),
    }
  }
}

/// Two recorded sites cover the same bytes with different replacements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlap {
  pub first: Rebound,
  pub second: Rebound,
}

impl fmt::Display for Overlap {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "rebound sites overlap: bytes {}..{} as {} and {}..{} as {}",
      self.first.start, self.first.end, self.first.text, self.second.start, self.second.end, self.second.text
    )
  }
}

impl std::error::Error for Overlap {}

/// `text` with exactly the recorded sites replaced and every other byte
/// kept. A site recorded twice with the same replacement counts once.
///
/// # Errors
///
/// Two sites overlap, or a site lies outside `text` or off a character
/// boundary.
pub fn rewrite(text: &str, sites: &[Rebound]) -> Result<String, Overlap> {
  let mut sites: Vec<&Rebound> = sites.iter().collect();
  sites.sort();
  sites.dedup();
  let mut out = String::with_capacity(text.len());
  let mut at = 0usize;
  let mut previous: Option<&Rebound> = None;
  for site in sites {
    let (start, end) = (site.start as usize, site.end as usize);
    let overlap = || Overlap {
      first: previous.map_or_else(|| site.clone(), Rebound::clone),
      second: site.clone(),
    };
    if start < at || end < start {
      return Err(overlap());
    }
    let (Some(kept), Some(_)) = (text.get(at..start), text.get(start..end)) else {
      return Err(overlap());
    };
    out.push_str(kept);
    out.push_str(&site.text);
    at = end;
    previous = Some(site);
  }
  out.push_str(text.get(at..).unwrap_or_default());
  Ok(out)
}

/// The rewritten source lowered to a different module or interface than
/// the binding did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
  /// The module or interface as the binding lowered it.
  pub bound: (ModuleName, ModuleHash),
  /// What the rewritten source lowered to in its place, if anything.
  pub emitted: Option<(ModuleName, ModuleHash)>,
}

impl fmt::Display for Mismatch {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    let hash = |h: &ModuleHash| kda_pact_crypto::encode_base64url(&h.0.0);
    let (name, h) = &self.bound;
    write!(f, "the rewritten source of {name} (bound hash {}) ", hash(h))?;
    match &self.emitted {
      Some((n, e)) => write!(f, "lowers to {n} with hash {}", hash(e)),
      None => write!(f, "lowers to no module or interface"),
    }
  }
}

impl std::error::Error for Mismatch {}

/// The name and pre-evaluation hash of a lowered module or interface.
/// Spans and source never enter the hash, and equal lowered modules
/// evaluate to equal constants, so equal hashes here mean equal hashes on
/// chain.
fn identity(t: &TopLevel) -> Option<(ModuleName, ModuleHash)> {
  match t {
    TopLevel::Module(m) => Some(module_identity(m)),
    TopLevel::Interface(i) => Some(interface_identity(i)),
    TopLevel::Term(_) | TopLevel::Use(_) | TopLevel::ReplDefun(_) | TopLevel::ReplDefConst(_) => None,
  }
}

fn module_identity(m: &Module) -> (ModuleName, ModuleHash) {
  (m.name.clone(), module_hash(m))
}

fn interface_identity(i: &Interface) -> (ModuleName, ModuleHash) {
  (i.name.clone(), interface_hash(i))
}

/// Checks that `emitted`, the rewritten form lowered with no binding in the
/// same environment, is the module or interface `bound` is. Other forms
/// carry no hash and pass.
///
/// # Errors
///
/// The name or the hash differs.
pub fn check(bound: &TopLevel, emitted: &TopLevel) -> Result<(), Mismatch> {
  let Some(expected) = identity(bound) else {
    return Ok(());
  };
  let found = identity(emitted);
  if found.as_ref() == Some(&expected) {
    Ok(())
  } else {
    Err(Mismatch {
      bound: expected,
      emitted: found,
    })
  }
}

/// An environment lowering under `binding`, everything else delegated to
/// `env`: how a caller lowers a package's form against the VM or a checker
/// without either holding a binding of its own.
pub struct Bound<'a, E> {
  pub env: &'a mut E,
  pub binding: &'a Binding,
}

impl<E: LowerEnv> LowerEnv for Bound<'_, E> {
  type Error = E::Error;

  fn flags(&self) -> Flags {
    self.env.flags()
  }

  fn binding(&self) -> Option<&Binding> {
    Some(self.binding)
  }

  fn namespace(&self) -> Option<NamespaceName> {
    self.env.namespace()
  }

  fn tx_hash(&self) -> Hash {
    self.env.tx_hash()
  }

  fn host_native(&self, name: &str) -> Option<HostNativeId> {
    self.env.host_native(name)
  }

  fn host_apply(&self, native: HostNativeId, argc: usize) -> Option<HostApply> {
    self.env.host_apply(native, argc)
  }

  fn lookup_module_data(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>, Self::Error> {
    self.env.lookup_module_data(name, span)
  }

  fn lookup_module(&mut self, name: &ModuleName, span: &Span) -> Result<Option<ModuleData>, Self::Error> {
    self.env.lookup_module(name, span)
  }

  fn top_level(&self, name: &str) -> Option<(FullyQualifiedName, DefKind)> {
    self.env.top_level(name)
  }

  fn bind_top_level(&mut self, name: Text, fqn: FullyQualifiedName, kind: DefKind) {
    self.env.bind_top_level(name, fqn, kind);
  }

  fn module_lowered(&mut self, module: &Module) -> Result<(), Self::Error> {
    self.env.module_lowered(module)
  }

  fn interface_lowered(&mut self, interface: &Interface) -> Result<(), Self::Error> {
    self.env.interface_lowered(interface)
  }
}

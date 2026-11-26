//! Names shared by values, the IR and storage.
//!
//! Text is `Arc<str>`: compiled modules and their constant values are
//! shared across transactions and threads, and cloning a name must be cheap.
//! Ordering is by text, which is what the reference's maps and sets use.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

pub type Text = Arc<str>;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NamespaceName(pub Text);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleName {
  pub name: Text,
  pub namespace: Option<NamespaceName>,
}

impl ModuleName {
  #[must_use]
  pub fn new(name: impl Into<Text>, namespace: Option<NamespaceName>) -> Self {
    Self {
      name: name.into(),
      namespace,
    }
  }
}

/// Ordered by module, then name, as the reference's `Ord` instance does.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct QualifiedName {
  pub name: Text,
  pub module: ModuleName,
}

impl Ord for QualifiedName {
  fn cmp(&self, other: &Self) -> Ordering {
    self.module.cmp(&other.module).then_with(|| self.name.cmp(&other.name))
  }
}

impl PartialOrd for QualifiedName {
  fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
    Some(self.cmp(other))
  }
}

/// A hash as the reference stores it: usually 32 bytes of Blake2b-256, but
/// the in-module placeholder (`#placeholder`) is shorter, so the length is
/// not fixed.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hash(pub Arc<[u8]>);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleHash(pub Hash);

/// A module member pinned to the module version it was resolved against.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FullyQualifiedName {
  pub module: ModuleName,
  pub name: Text,
  pub hash: ModuleHash,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Field(pub Text);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefPactId(pub Text);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeySetName {
  pub name: Text,
  pub namespace: Option<NamespaceName>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableName {
  pub name: Text,
  pub module: ModuleName,
}

impl fmt::Display for ModuleName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.namespace {
      Some(ns) => write!(f, "{}.{}", ns.0, self.name),
      None => f.write_str(&self.name),
    }
  }
}

impl fmt::Display for QualifiedName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}.{}", self.module, self.name)
  }
}

impl fmt::Display for FullyQualifiedName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}.{}", self.module, self.name)
  }
}

impl fmt::Display for KeySetName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match &self.namespace {
      Some(ns) => write!(f, "{}.{}", ns.0, self.name),
      None => f.write_str(&self.name),
    }
  }
}

macro_rules! debug_as_display {
  ($($t:ty),*) => {$(
    impl fmt::Debug for $t {
      fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
      }
    }
  )*};
}

debug_as_display!(ModuleName, QualifiedName, FullyQualifiedName, KeySetName);

impl fmt::Debug for NamespaceName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl fmt::Debug for Field {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{:?}", &*self.0)
  }
}

impl fmt::Debug for DefPactId {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

impl fmt::Debug for TableName {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{}_{}", self.module, self.name)
  }
}

/// The text form: unpadded base64url.
impl fmt::Display for Hash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&kda_pact_crypto::encode_base64url(&self.0))
  }
}

impl fmt::Debug for Hash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(self, f)
  }
}

impl fmt::Display for ModuleHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    self.0.fmt(f)
  }
}

impl fmt::Debug for ModuleHash {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    fmt::Display::fmt(&self.0, f)
  }
}

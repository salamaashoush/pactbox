use std::collections::BTreeSet;
use std::sync::Arc;

use kda_pact_num::{Decimal, Integer};

use crate::names::{
  DefPactId, Field, FullyQualifiedName, KeySetName, ModuleHash, ModuleName, QualifiedName, TableName, Text,
};
use crate::time::Time;
use crate::types::Schema;

/// A Pact value: what can be stored, returned from a transaction, or passed
/// between modules. Closures and other runtime-only values live in the VM.
///
/// Every variant is cheap to clone: compound values are behind `Arc`.
#[derive(Clone, Debug)]
pub enum PactValue {
  String(Text),
  Integer(Integer),
  Decimal(Decimal),
  Bool(bool),
  Unit,
  Time(Time),
  List(Arc<[PactValue]>),
  Object(Arc<Object>),
  Guard(Arc<Guard>),
  ModRef(Arc<ModRef>),
  CapToken(Arc<CapToken>),
  Table(Arc<TableValue>),
}

/// An object's fields, sorted by field name with no duplicates, which is
/// the order the reference iterates, prints and encodes them in.
#[derive(Clone, Debug, Default)]
pub struct Object {
  fields: Vec<(Field, PactValue)>,
}

impl Object {
  /// Builds an object; a later duplicate field replaces an earlier one.
  #[must_use]
  pub fn from_fields(fields: impl IntoIterator<Item = (Field, PactValue)>) -> Self {
    let mut fields: Vec<(Field, PactValue)> = fields.into_iter().collect();
    // Stable sort keeps source order among duplicates, so the last wins.
    fields.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out: Vec<(Field, PactValue)> = Vec::with_capacity(fields.len());
    for (k, v) in fields {
      match out.last_mut() {
        Some(last) if last.0 == k => last.1 = v,
        _ => out.push((k, v)),
      }
    }
    Self { fields: out }
  }

  /// Builds an object from fields already sorted strictly ascending by key
  /// with no duplicate keys.
  #[must_use]
  pub fn from_sorted_unique(fields: Vec<(Field, PactValue)>) -> Self {
    debug_assert!(fields.windows(2).all(|w| w[0].0 < w[1].0));
    Self { fields }
  }

  /// Left-biased union of two sorted objects in linear time without sorting.
  #[must_use]
  pub fn merge_left_biased(&self, right: &Self) -> Self {
    let mut out = Vec::with_capacity(self.fields.len() + right.fields.len());
    let (mut i, mut j) = (0, 0);
    while i < self.fields.len() && j < right.fields.len() {
      match self.fields[i].0.cmp(&right.fields[j].0) {
        std::cmp::Ordering::Less => {
          out.push(self.fields[i].clone());
          i += 1;
        },
        std::cmp::Ordering::Greater => {
          out.push(right.fields[j].clone());
          j += 1;
        },
        std::cmp::Ordering::Equal => {
          out.push(self.fields[i].clone());
          i += 1;
          j += 1;
        },
      }
    }
    out.extend_from_slice(&self.fields[i..]);
    out.extend_from_slice(&right.fields[j..]);
    Self { fields: out }
  }

  #[must_use]
  pub fn get(&self, field: &str) -> Option<&PactValue> {
    self
      .fields
      .binary_search_by(|(k, _)| (*k.0).cmp(field))
      .ok()
      .map(|i| &self.fields[i].1)
  }

  pub fn iter(&self) -> impl ExactSizeIterator<Item = (&Field, &PactValue)> {
    self.fields.iter().map(|(k, v)| (k, v))
  }

  #[must_use]
  pub fn len(&self) -> usize {
    self.fields.len()
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.fields.is_empty()
  }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeySetPredicate {
  KeysAll,
  Keys2,
  KeysAny,
  /// A user predicate function, as written (bare or qualified).
  Custom(QualifiedName),
  CustomBare(Text),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeySet {
  pub keys: BTreeSet<Text>,
  pub predicate: KeySetPredicate,
}

#[derive(Clone, Debug)]
pub struct UserGuard {
  pub function: QualifiedName,
  pub args: Vec<PactValue>,
}

#[derive(Clone, Debug)]
pub struct CapabilityGuard {
  pub name: QualifiedName,
  pub args: Vec<PactValue>,
  pub pact_id: Option<DefPactId>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleGuard {
  pub module: ModuleName,
  pub name: Text,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefPactGuard {
  pub pact_id: DefPactId,
  pub name: Text,
}

#[derive(Clone, Debug)]
pub enum Guard {
  KeySet(KeySet),
  KeySetRef(KeySetName),
  User(UserGuard),
  Capability(CapabilityGuard),
  Module(ModuleGuard),
  DefPact(DefPactGuard),
}

/// A module reference: the module and every interface it implements.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModRef {
  pub module: ModuleName,
  pub implements: BTreeSet<ModuleName>,
}

#[derive(Clone, Debug)]
pub struct CapToken {
  pub name: FullyQualifiedName,
  pub args: Vec<PactValue>,
}

#[derive(Clone, Debug)]
pub struct TableValue {
  pub name: TableName,
  pub hash: ModuleHash,
  pub schema: Schema,
}

/// Values nest as deeply as a program builds them (a fold can nest a list a
/// million levels for little gas), so dropping one must not recurse: the
/// children of every value this drop owns outright are moved to a worklist
/// and freed one level at a time. Shared children are left to their other
/// owners.
impl Drop for PactValue {
  fn drop(&mut self) {
    if !self.is_compound() {
      return;
    }
    let mut pending = Vec::new();
    take_owned_children(self, &mut pending);
    while let Some(mut v) = pending.pop() {
      take_owned_children(&mut v, &mut pending);
    }
  }
}

fn take_owned_children(v: &mut PactValue, out: &mut Vec<PactValue>) {
  let mut take = |x: &mut PactValue| {
    if x.is_compound() {
      out.push(std::mem::replace(x, PactValue::Unit));
    }
  };
  match v {
    PactValue::List(items) => {
      if let Some(items) = Arc::get_mut(items) {
        items.iter_mut().for_each(take);
      }
    },
    PactValue::Object(obj) => {
      if let Some(obj) = Arc::get_mut(obj) {
        obj.fields.iter_mut().for_each(|(_, x)| take(x));
      }
    },
    PactValue::Guard(g) => {
      if let Some(g) = Arc::get_mut(g) {
        match g {
          Guard::User(u) => u.args.iter_mut().for_each(take),
          Guard::Capability(c) => c.args.iter_mut().for_each(take),
          Guard::KeySet(_) | Guard::KeySetRef(_) | Guard::Module(_) | Guard::DefPact(_) => {},
        }
      }
    },
    PactValue::CapToken(t) => {
      if let Some(t) = Arc::get_mut(t) {
        t.args.iter_mut().for_each(take);
      }
    },
    _ => {},
  }
}

/// Owning accessors. `PactValue` has a `Drop` impl, so a match cannot move a
/// field out; these take the field and leave an empty one behind.
impl PactValue {
  #[must_use]
  pub fn into_object(mut self) -> Option<Arc<Object>> {
    match &mut self {
      Self::Object(o) => Some(std::mem::take(o)),
      _ => None,
    }
  }

  #[must_use]
  pub fn into_list(mut self) -> Option<Arc<[PactValue]>> {
    match &mut self {
      Self::List(l) => Some(std::mem::take(l)),
      _ => None,
    }
  }

  #[must_use]
  pub fn into_string(mut self) -> Option<Text> {
    match &mut self {
      Self::String(s) => Some(std::mem::take(s)),
      _ => None,
    }
  }

  fn is_compound(&self) -> bool {
    matches!(
      self,
      Self::List(_) | Self::Object(_) | Self::Guard(_) | Self::CapToken(_)
    )
  }
}

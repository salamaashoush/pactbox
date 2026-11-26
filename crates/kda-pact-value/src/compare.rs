//! Value equality (`=`, `contains`, `distinct`) and ordering (`<` and
//! friends, `sort`, and the total order of capability sets), each with the
//! reference's rules.

use std::cmp::Ordering;

use crate::value::{Guard, PactValue};
use crate::{RED_ZONE, STACK_SEGMENT};

impl PactValue {
  /// `=`: deep value equality. Values of different types are unequal, so
  /// `(= 1 1.0)` is false; decimals compare by value (`1.0` equals `1.00`);
  /// module references compare by module name only; tables are never equal,
  /// not even to themselves.
  #[must_use]
  pub fn pact_eq(&self, other: &PactValue) -> bool {
    stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || pact_eq_inner(self, other))
  }

  /// The ordering of `<`, `<=`, `>` and `>=`: two values of the same
  /// literal type (string, integer, decimal, bool, unit) or two times.
  /// `None` for anything else, where the reference raises an argument type
  /// error; integers and decimals do not compare with each other.
  #[must_use]
  pub fn pact_cmp(&self, other: &PactValue) -> Option<Ordering> {
    match (self, other) {
      (PactValue::String(a), PactValue::String(b)) => Some(a.cmp(b)),
      (PactValue::Integer(a), PactValue::Integer(b)) => Some(a.cmp(b)),
      (PactValue::Decimal(a), PactValue::Decimal(b)) => Some(a.cmp(b)),
      (PactValue::Bool(a), PactValue::Bool(b)) => Some(a.cmp(b)),
      (PactValue::Unit, PactValue::Unit) => Some(Ordering::Equal),
      (PactValue::Time(a), PactValue::Time(b)) => Some(a.cmp(b)),
      _ => None,
    }
  }

  /// The comparison `sort` uses on list elements. Literals order first by
  /// kind (string, integer, decimal, unit, bool) and then by value; every
  /// literal precedes every time; anything else compares equal to
  /// everything. The result is not a total order, so the element order
  /// `sort` produces depends on its algorithm: see [`crate::sort`].
  #[must_use]
  pub fn sort_cmp(&self, other: &PactValue) -> Ordering {
    match (literal_rank(self), literal_rank(other)) {
      (Some(a), Some(b)) if a != b => a.cmp(&b),
      (Some(_), Some(_)) => self.pact_cmp(other).unwrap_or(Ordering::Equal),
      (Some(_), None) if matches!(other, PactValue::Time(_)) => Ordering::Less,
      (None, Some(_)) if matches!(self, PactValue::Time(_)) => Ordering::Greater,
      (None, None) => match (self, other) {
        (PactValue::Time(a), PactValue::Time(b)) => a.cmp(b),
        _ => Ordering::Equal,
      },
      _ => Ordering::Equal,
    }
  }

  /// How `sort` with field names compares two field values: literals as in
  /// [`PactValue::sort_cmp`], anything else (times included) equal.
  #[must_use]
  pub fn field_sort_cmp(&self, other: &PactValue) -> Ordering {
    match (literal_rank(self), literal_rank(other)) {
      (Some(_), Some(_)) => self.sort_cmp(other),
      _ => Ordering::Equal,
    }
  }
}

impl PactValue {
  /// The reference's derived `Ord` on `PactValue`, which orders the
  /// capabilities a signature grants and so decides which of several
  /// signatures installs a managed capability.
  ///
  /// Values order first by kind (string, integer, decimal, unit, bool,
  /// list, guard, object, module reference, capability token, table, time)
  /// and then structurally. Decimals compare by value (`1.0` equals
  /// `1.00`), module references by module name alone, and qualified names
  /// by module before name.
  #[must_use]
  pub fn total_cmp(&self, other: &PactValue) -> Ordering {
    stacker::maybe_grow(RED_ZONE, STACK_SEGMENT, || total_cmp_inner(self, other))
  }

  /// [`PactValue::total_cmp`] extended lexicographically to lists, the
  /// order of capability arguments.
  #[must_use]
  pub fn total_cmp_list(a: &[PactValue], b: &[PactValue]) -> Ordering {
    lexicographic(a.iter().zip(b), a.len().cmp(&b.len()), |(x, y)| x.total_cmp(y))
  }
}

fn total_cmp_inner(a: &PactValue, b: &PactValue) -> Ordering {
  match (a, b) {
    (PactValue::String(x), PactValue::String(y)) => x.cmp(y),
    (PactValue::Integer(x), PactValue::Integer(y)) => x.cmp(y),
    (PactValue::Decimal(x), PactValue::Decimal(y)) => x.cmp(y),
    (PactValue::Bool(x), PactValue::Bool(y)) => x.cmp(y),
    (PactValue::Unit, PactValue::Unit) => Ordering::Equal,
    (PactValue::Time(x), PactValue::Time(y)) => x.cmp(y),
    (PactValue::List(x), PactValue::List(y)) => PactValue::total_cmp_list(x, y),
    (PactValue::Object(x), PactValue::Object(y)) => {
      lexicographic(x.iter().zip(y.iter()), x.len().cmp(&y.len()), |((kx, vx), (ky, vy))| {
        kx.cmp(ky).then_with(|| vx.total_cmp(vy))
      })
    },
    (PactValue::Guard(x), PactValue::Guard(y)) => guard_cmp(x, y),
    (PactValue::ModRef(x), PactValue::ModRef(y)) => x.module.cmp(&y.module),
    (PactValue::CapToken(x), PactValue::CapToken(y)) => x
      .name
      .cmp(&y.name)
      .then_with(|| PactValue::total_cmp_list(&x.args, &y.args)),
    (PactValue::Table(x), PactValue::Table(y)) => x
      .name
      .cmp(&y.name)
      .then_with(|| x.hash.cmp(&y.hash))
      .then_with(|| x.schema.cmp(&y.schema)),
    _ => constructor_rank(a).cmp(&constructor_rank(b)),
  }
}

/// The first unequal pair decides; if every pair is equal, `tail` does.
fn lexicographic<T>(pairs: impl Iterator<Item = T>, tail: Ordering, cmp: impl Fn(T) -> Ordering) -> Ordering {
  pairs.map(cmp).find(|o| o.is_ne()).unwrap_or(tail)
}

fn guard_cmp(a: &Guard, b: &Guard) -> Ordering {
  match (a, b) {
    (Guard::KeySet(x), Guard::KeySet(y)) => x.cmp(y),
    (Guard::KeySetRef(x), Guard::KeySetRef(y)) => x.cmp(y),
    (Guard::User(x), Guard::User(y)) => x
      .function
      .cmp(&y.function)
      .then_with(|| PactValue::total_cmp_list(&x.args, &y.args)),
    (Guard::Capability(x), Guard::Capability(y)) => x
      .name
      .cmp(&y.name)
      .then_with(|| PactValue::total_cmp_list(&x.args, &y.args))
      .then_with(|| x.pact_id.cmp(&y.pact_id)),
    (Guard::Module(x), Guard::Module(y)) => x.cmp(y),
    (Guard::DefPact(x), Guard::DefPact(y)) => x.cmp(y),
    _ => guard_rank(a).cmp(&guard_rank(b)),
  }
}

/// The reference's constructor order: `PLiteral` (by [`literal_rank`]),
/// `PList`, `PGuard`, `PObject`, `PModRef`, `PCapToken`, `PTable`, `PTime`.
fn constructor_rank(v: &PactValue) -> u8 {
  literal_rank(v).unwrap_or(match v {
    PactValue::List(_) => 5,
    PactValue::Guard(_) => 6,
    PactValue::Object(_) => 7,
    PactValue::ModRef(_) => 8,
    PactValue::CapToken(_) => 9,
    PactValue::Table(_) => 10,
    _ => 11,
  })
}

fn guard_rank(g: &Guard) -> u8 {
  match g {
    Guard::KeySet(_) => 0,
    Guard::KeySetRef(_) => 1,
    Guard::User(_) => 2,
    Guard::Capability(_) => 3,
    Guard::Module(_) => 4,
    Guard::DefPact(_) => 5,
  }
}

/// The constructor order of the reference's `Literal`.
fn literal_rank(v: &PactValue) -> Option<u8> {
  match v {
    PactValue::String(_) => Some(0),
    PactValue::Integer(_) => Some(1),
    PactValue::Decimal(_) => Some(2),
    PactValue::Unit => Some(3),
    PactValue::Bool(_) => Some(4),
    _ => None,
  }
}

fn pact_eq_inner(a: &PactValue, b: &PactValue) -> bool {
  match (a, b) {
    (PactValue::String(a), PactValue::String(b)) => a == b,
    (PactValue::Integer(a), PactValue::Integer(b)) => a == b,
    (PactValue::Decimal(a), PactValue::Decimal(b)) => a == b,
    (PactValue::Bool(a), PactValue::Bool(b)) => a == b,
    (PactValue::Unit, PactValue::Unit) => true,
    (PactValue::Time(a), PactValue::Time(b)) => a == b,
    (PactValue::List(a), PactValue::List(b)) => list_eq(a, b),
    (PactValue::Object(a), PactValue::Object(b)) => {
      a.len() == b.len()
        && a
          .iter()
          .zip(b.iter())
          .all(|((ka, va), (kb, vb))| ka == kb && va.pact_eq(vb))
    },
    (PactValue::Guard(a), PactValue::Guard(b)) => guard_eq(a, b),
    (PactValue::ModRef(a), PactValue::ModRef(b)) => a.module == b.module,
    (PactValue::CapToken(a), PactValue::CapToken(b)) => a.name == b.name && list_eq(&a.args, &b.args),
    _ => false,
  }
}

fn list_eq(a: &[PactValue], b: &[PactValue]) -> bool {
  a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.pact_eq(y))
}

fn guard_eq(a: &Guard, b: &Guard) -> bool {
  match (a, b) {
    (Guard::KeySet(a), Guard::KeySet(b)) => a == b,
    (Guard::KeySetRef(a), Guard::KeySetRef(b)) => a == b,
    (Guard::User(a), Guard::User(b)) => a.function == b.function && list_eq(&a.args, &b.args),
    (Guard::Capability(a), Guard::Capability(b)) => {
      a.name == b.name && a.pact_id == b.pact_id && list_eq(&a.args, &b.args)
    },
    (Guard::Module(a), Guard::Module(b)) => a == b,
    (Guard::DefPact(a), Guard::DefPact(b)) => a == b,
    _ => false,
  }
}

#[cfg(test)]
mod tests {
  use std::cmp::Ordering;

  use std::collections::BTreeSet;
  use std::sync::Arc;

  use crate::names::{ModuleName, QualifiedName};
  use crate::render::tests::{K1, dec, int, keyset, list, obj, qn, string, user_guard};
  use crate::value::{Guard, KeySetPredicate, ModRef, PactValue};

  fn time(s: &str) -> PactValue {
    PactValue::Time(crate::Time::parse(crate::time::ISO_FORMAT, s).unwrap())
  }

  // Checked against pact 5.4.1 (`=` and `<`).
  #[test]
  fn equality() {
    assert!(!int(1).pact_eq(&dec("1.0")));
    assert!(dec("1.0").pact_eq(&dec("1.00")));
    assert!(!obj(vec![("a", dec("1.0"))]).pact_eq(&obj(vec![("a", int(1))])));
    assert!(obj(vec![("a", int(1))]).pact_eq(&obj(vec![("a", int(1))])));
    assert!(list(vec![int(1), int(2)]).pact_eq(&list(vec![int(1), int(2)])));
    assert!(!list(vec![]).pact_eq(&obj(vec![])));
    assert!(time("2020-01-01T00:00:00Z").pact_eq(&time("2020-01-01T00:00:00Z")));
    assert!(user_guard("m.ug", vec![dec("1.0")]).pact_eq(&user_guard("m.ug", vec![dec("1.00")])));
  }

  #[test]
  fn ordering() {
    assert_eq!(int(1).pact_cmp(&dec("1.0")), None);
    assert_eq!(list(vec![int(1)]).pact_cmp(&list(vec![int(2)])), None);
    assert_eq!(dec("1.0").pact_cmp(&dec("1.00")), Some(Ordering::Equal));
    assert_eq!(string("a").pact_cmp(&string("B")), Some(Ordering::Greater));
    assert_eq!(string("\u{ffff}").pact_cmp(&string("\u{1f600}")), Some(Ordering::Less));
    assert_eq!(
      PactValue::Bool(true).pact_cmp(&PactValue::Bool(false)),
      Some(Ordering::Greater)
    );
    assert_eq!(PactValue::Unit.pact_cmp(&PactValue::Unit), Some(Ordering::Equal));
    let (a, b) = (time("2020-01-01T00:00:00Z"), time("2020-01-01T00:00:01Z"));
    assert_eq!(a.pact_cmp(&b), Some(Ordering::Less));
  }

  /// The reference derives `Ord` on `PactValue`, `Literal` and `Guard`, so
  /// these follow constructor order, then fields in declaration order.
  #[test]
  fn total_order() {
    let modref = |m: &str| {
      PactValue::ModRef(Arc::new(ModRef {
        module: ModuleName::new(m, None),
        implements: BTreeSet::new(),
      }))
    };
    let ascending = [
      string("b"),
      int(-5),
      int(3),
      dec("-1.5"),
      dec("0.5"),
      PactValue::Unit,
      PactValue::Bool(false),
      PactValue::Bool(true),
      list(vec![]),
      list(vec![int(1)]),
      list(vec![int(1), int(2)]),
      list(vec![int(2)]),
      keyset(&[K1], KeySetPredicate::KeysAll),
      keyset(&[K1], KeySetPredicate::KeysAny),
      PactValue::Guard(Arc::new(Guard::KeySetRef(crate::KeySetName {
        name: "ks".into(),
        namespace: None,
      }))),
      user_guard("a.z", vec![int(1)]),
      user_guard("b.a", vec![]),
      user_guard("b.a", vec![int(1)]),
      obj(vec![]),
      obj(vec![("a", int(1))]),
      obj(vec![("a", int(1)), ("b", int(0))]),
      obj(vec![("b", int(0))]),
      modref("a"),
      modref("b"),
      PactValue::Time(crate::Time::from_micros(0)),
    ];
    for (i, a) in ascending.iter().enumerate() {
      for (j, b) in ascending.iter().enumerate() {
        assert_eq!(a.total_cmp(b), i.cmp(&j), "{a:?} against {b:?}");
      }
    }
    assert_eq!(dec("1.0").total_cmp(&dec("1.00")), Ordering::Equal);
    assert_eq!(int(1).total_cmp(&dec("0.5")), Ordering::Less);
    let implementing = PactValue::ModRef(Arc::new(ModRef {
      module: ModuleName::new("a", None),
      implements: [ModuleName::new("i", None)].into_iter().collect(),
    }));
    assert_eq!(implementing.total_cmp(&modref("a")), Ordering::Equal);
  }

  /// Module names order by name before namespace, so `ns.a` sorts between
  /// `a` and `b`.
  #[test]
  fn qualified_names_order_by_module_first() {
    let mut names: Vec<QualifiedName> = ["b.a", "a.z", "ns.a.b", "a.b"].into_iter().map(qn).collect();
    names.sort();
    let rendered: Vec<String> = names.iter().map(ToString::to_string).collect();
    assert_eq!(rendered, ["a.b", "a.z", "ns.a.b", "b.a"]);
  }
}

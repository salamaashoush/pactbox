//! The variable table and unification.
//!
//! Variables are slots that are free, bound to a type, row or module
//! reference, or generic (quantified in a scheme, never bound). A trial
//! records every binding it makes so a failed trial can be undone, which is
//! how a list literal or an `if` whose parts disagree falls back to `*`.

use std::collections::BTreeMap;

use kda_pact_value::{Field, ModuleName};

use crate::ty::{Kind, ModRef, Row, Tail, Tv, Ty};

#[derive(Clone, Debug)]
pub(crate) enum Slot {
  Free(Kind),
  Generic,
  Ty(Ty),
  Row(Row),
  ModRef(ModRef),
}

/// Why two types do not unify.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Clash {
  Mismatch,
  /// Fields the expected object has and the found one cannot.
  Missing(Vec<Field>),
  /// Fields the found object has and the expected one cannot.
  Extra(Vec<Field>),
  Infinite,
  /// A module named in the code lacks interfaces the reference requires.
  Lacks(ModuleName, Vec<ModuleName>),
}

#[derive(Default)]
pub(crate) struct Vars {
  slots: Vec<Slot>,
  trail: Option<Vec<(Tv, Slot)>>,
}

impl Vars {
  pub(crate) fn fresh_var(&mut self, kind: Kind) -> Tv {
    let v = Tv(u32::try_from(self.slots.len()).unwrap_or(u32::MAX));
    self.slots.push(Slot::Free(kind));
    v
  }

  pub(crate) fn fresh(&mut self) -> Ty {
    Ty::Var(self.fresh_var(Kind::Type))
  }

  pub(crate) fn open_row(&mut self) -> Row {
    Row::open(BTreeMap::new(), self.fresh_var(Kind::Row))
  }

  pub(crate) fn slot(&self, v: Tv) -> &Slot {
    &self.slots[v.0 as usize]
  }

  fn set(&mut self, v: Tv, slot: Slot) {
    let old = std::mem::replace(&mut self.slots[v.0 as usize], slot);
    if let Some(trail) = &mut self.trail {
      trail.push((v, old));
    }
  }

  pub(crate) fn generalize(&mut self, v: Tv) -> Option<Kind> {
    match self.slot(v) {
      Slot::Free(k) => {
        let k = *k;
        self.set(v, Slot::Generic);
        Some(k)
      },
      _ => None,
    }
  }

  /// Runs `f`, undoing every binding it made if it fails.
  pub(crate) fn trial(&mut self, f: impl FnOnce(&mut Self) -> Result<(), Clash>) -> bool {
    let outer = self.trail.replace(Vec::new());
    let ok = f(self).is_ok();
    let log = std::mem::replace(&mut self.trail, outer).unwrap_or_default();
    if ok {
      if let Some(trail) = &mut self.trail {
        trail.extend(log);
      }
    } else {
      for (v, slot) in log.into_iter().rev() {
        self.slots[v.0 as usize] = slot;
      }
    }
    ok
  }

  /// The type with its outermost bound variables followed.
  pub(crate) fn shallow(&self, t: &Ty) -> Ty {
    let mut t = t.clone();
    loop {
      match &t {
        Ty::Var(v) => match self.slot(*v) {
          Slot::Ty(next) => t = next.clone(),
          _ => return t,
        },
        Ty::ModRef(ModRef::Var(v)) => match self.slot(*v) {
          Slot::ModRef(next) => t = Ty::ModRef(next.clone()),
          _ => return t,
        },
        _ => return t,
      }
    }
  }

  /// The row with the fields of every bound tail merged in.
  pub(crate) fn row(&self, r: &Row) -> Row {
    let mut out = r.clone();
    while let Tail::Open(v) = out.tail {
      let Slot::Row(next) = self.slot(v) else { break };
      for (k, t) in &next.fields {
        out.fields.entry(k.clone()).or_insert_with(|| t.clone());
      }
      out.tail = next.tail;
    }
    out
  }

  /// The type with every bound variable replaced by what it is bound to.
  pub(crate) fn zonk(&self, t: &Ty) -> Ty {
    match self.shallow(t) {
      Ty::Fun(a, b) => Ty::Fun(Box::new(self.zonk(&a)), Box::new(self.zonk(&b))),
      Ty::Nullary(r) => Ty::Nullary(Box::new(self.zonk(&r))),
      Ty::List(e) => Ty::List(Box::new(self.zonk(&e))),
      Ty::Object(r) => Ty::Object(self.zonk_row(&r)),
      Ty::Table(r) => Ty::Table(self.zonk_row(&r)),
      t => t,
    }
  }

  pub(crate) fn zonk_row(&self, r: &Row) -> Row {
    let r = self.row(r);
    Row {
      fields: r.fields.iter().map(|(k, t)| (k.clone(), self.zonk(t))).collect(),
      tail: r.tail,
    }
  }

  fn occurs(&self, v: Tv, t: &Ty) -> bool {
    let mut vars = Vec::new();
    self.zonk(t).vars(&mut vars);
    vars.contains(&v)
  }

  fn bind_ty(&mut self, v: Tv, t: Ty) -> Result<(), Clash> {
    if t == Ty::Var(v) {
      return Ok(());
    }
    if self.occurs(v, &t) {
      return Err(Clash::Infinite);
    }
    self.set(v, Slot::Ty(t));
    Ok(())
  }

  fn bind_row(&mut self, v: Tv, r: Row) -> Result<(), Clash> {
    let mut vars = Vec::new();
    self.zonk_row(&r).vars(&mut vars);
    if vars.contains(&v) {
      return Err(Clash::Infinite);
    }
    self.set(v, Slot::Row(r));
    Ok(())
  }

  /// Unifies the type a context expects with the type found there.
  pub(crate) fn unify(&mut self, expected: &Ty, found: &Ty) -> Result<(), Clash> {
    match (self.shallow(expected), self.shallow(found)) {
      (Ty::Var(x), Ty::Var(y)) if x == y => Ok(()),
      (Ty::Var(var), other) | (other, Ty::Var(var)) => {
        if matches!(self.slot(var), Slot::Generic) {
          Err(Clash::Mismatch)
        } else {
          self.bind_ty(var, other)
        }
      },
      (Ty::Prim(p), Ty::Prim(q)) if p == q => Ok(()),
      (Ty::Dyn, _) | (_, Ty::Dyn) | (Ty::Cap, Ty::Cap) => Ok(()),
      (Ty::Fun(param, ret), Ty::Fun(param2, ret2)) => {
        self.unify(&param, &param2)?;
        self.unify(&ret, &ret2)
      },
      (Ty::Nullary(inner), Ty::Nullary(inner2)) | (Ty::List(inner), Ty::List(inner2)) => self.unify(&inner, &inner2),
      (Ty::Object(row), Ty::Object(row2)) | (Ty::Table(row), Ty::Table(row2)) => self.unify_row(&row, &row2),
      (Ty::ModRef(m), Ty::ModRef(n)) => self.unify_modref(m, n),
      _ => Err(Clash::Mismatch),
    }
  }

  /// A type both `a` and `b` have, as the branches of an `if` or the
  /// elements of a list must. References to different modules have what
  /// both implement; otherwise the two must unify.
  pub(crate) fn meet(&mut self, left: &Ty, right: &Ty) -> Result<Ty, Clash> {
    match (self.shallow(left), self.shallow(right)) {
      (
        Ty::ModRef(ModRef::Known {
          interfaces: ours,
          module: one,
        }),
        Ty::ModRef(ModRef::Known {
          interfaces: theirs,
          module: other,
        }),
      ) => Ok(Ty::ModRef(ModRef::Known {
        interfaces: ours.intersection(&theirs).cloned().collect(),
        module: if one == other { one } else { None },
      })),
      (Ty::List(el), Ty::List(el2)) => Ok(Ty::list(self.meet(&el, &el2)?)),
      (Ty::Object(row), Ty::Object(row2)) => {
        let (row, row2) = (self.row(&row), self.row(&row2));
        if row.tail != Tail::Closed || row2.tail != Tail::Closed || !row.fields.keys().eq(row2.fields.keys()) {
          self.unify(left, right)?;
          return Ok(left.clone());
        }
        let mut fields = BTreeMap::new();
        for ((field, t1), t2) in row.fields.iter().zip(row2.fields.values()) {
          fields.insert(field.clone(), self.meet(t1, t2)?);
        }
        Ok(Ty::Object(Row::closed(fields)))
      },
      _ => {
        self.unify(left, right)?;
        Ok(left.clone())
      },
    }
  }

  pub(crate) fn unify_row(&mut self, expected: &Row, found: &Row) -> Result<(), Clash> {
    let e = self.row(expected);
    let f = self.row(found);
    for (k, te) in &e.fields {
      if let Some(tf) = f.fields.get(k) {
        self.unify(te, tf)?;
      }
    }
    let only = |a: &Row, b: &Row| -> BTreeMap<Field, Ty> {
      a.fields
        .iter()
        .filter(|(k, _)| !b.fields.contains_key(*k))
        .map(|(k, t)| (k.clone(), t.clone()))
        .collect()
    };
    let only_e = only(&e, &f);
    let only_f = only(&f, &e);
    let missing = |m: &BTreeMap<Field, Ty>| Clash::Missing(m.keys().cloned().collect());
    let extra = |m: &BTreeMap<Field, Ty>| Clash::Extra(m.keys().cloned().collect());
    match (e.tail, f.tail) {
      (Tail::Open(x), Tail::Open(y)) if x == y => {
        if !only_e.is_empty() {
          Err(missing(&only_e))
        } else if !only_f.is_empty() {
          Err(extra(&only_f))
        } else {
          Ok(())
        }
      },
      (Tail::Open(x), Tail::Open(y)) => {
        let rest = self.fresh_var(Kind::Row);
        self.bind_row(x, Row::open(only_f, rest))?;
        self.bind_row(y, Row::open(only_e, rest))
      },
      (Tail::Open(x), Tail::Closed) if only_e.is_empty() => self.bind_row(x, Row::closed(only_f)),
      (Tail::Closed, Tail::Open(y)) if only_f.is_empty() => self.bind_row(y, Row::closed(only_e)),
      (Tail::Open(x), Tail::Dyn) => self.bind_row(x, Row::dynamic(only_f)),
      (Tail::Dyn, Tail::Open(y)) => self.bind_row(y, Row::dynamic(only_e)),
      (Tail::Closed | Tail::Dyn | Tail::Open(_), Tail::Closed) if !only_e.is_empty() => Err(missing(&only_e)),
      (Tail::Closed, Tail::Closed | Tail::Dyn | Tail::Open(_)) if !only_f.is_empty() => Err(extra(&only_f)),
      _ => Ok(()),
    }
  }

  fn unify_modref(&mut self, expected: ModRef, found: ModRef) -> Result<(), Clash> {
    match (expected, found) {
      (ModRef::Var(x), ModRef::Var(y)) if x == y => Ok(()),
      (ModRef::Var(x), m) | (m, ModRef::Var(x)) => {
        if matches!(self.slot(x), Slot::Generic) {
          return Err(Clash::Mismatch);
        }
        self.set(x, Slot::ModRef(m));
        Ok(())
      },
      (
        ModRef::Known {
          interfaces: want,
          module: None,
        },
        ModRef::Known {
          interfaces: have,
          module: Some(m),
        },
      )
      | (
        ModRef::Known {
          interfaces: have,
          module: Some(m),
        },
        ModRef::Known {
          interfaces: want,
          module: None,
        },
      ) => {
        let lacking: Vec<ModuleName> = want.difference(&have).cloned().collect();
        if lacking.is_empty() {
          Ok(())
        } else {
          Err(Clash::Lacks(m, lacking))
        }
      },
      // A reference whose interfaces are only partly known may implement
      // more of them; the runtime checks it where it is passed.
      _ => Ok(()),
    }
  }
}

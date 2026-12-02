//! Reporting unification failures, solving deferred constraints, and
//! generalising a definition's type into a scheme.

use std::collections::BTreeMap;

use kda_pact_ir::{ModuleData, Span};
use kda_pact_value::{ModuleName, PrimType};

use crate::ty::{Class, Constraint, Kind, Printer, Row, Scheme, Tail, Tv, Ty, field_list};
use crate::unify::Clash;
use crate::{Checker, Pending, Related};

enum Outcome {
  Done,
  Wait,
}

/// How an operand of an arithmetic native stands.
enum Operand {
  Int,
  Dec,
  Unknown,
  Dyn,
  Other,
}

impl Checker<'_> {
  /// Unifies what a context expects with what it found, reporting a clash
  /// at `span`. Returns whether they unified.
  pub(crate) fn unify_at(&mut self, expected: &Ty, found: &Ty, span: &Span) -> bool {
    match self.vars.unify(expected, found) {
      Ok(()) => true,
      Err(clash) => {
        let message = self.clash_message(expected, found, &clash);
        let related = self.clash_related(&clash);
        self.report_related(span.clone(), message, related);
        false
      },
    }
  }

  /// Where a module that lacks an interface is declared, with what it does
  /// implement.
  fn clash_related(&self, clash: &Clash) -> Vec<Related> {
    let Clash::Lacks(m, _) = clash else {
      return Vec::new();
    };
    let Some(ModuleData::Module(module)) = self.module_data(m) else {
      return Vec::new();
    };
    let message = if module.implements.is_empty() {
      format!("module {m} is declared here, implementing no interface")
    } else {
      let names: Vec<String> = module.implements.iter().map(ModuleName::to_string).collect();
      format!("module {m} is declared here, implementing {}", names.join(", "))
    };
    vec![Related {
      span: module.span.clone(),
      message,
    }]
  }

  fn clash_message(&self, expected: &Ty, found: &Ty, clash: &Clash) -> String {
    let mut p = Printer::default();
    let e = p.ty(&self.vars.zonk(expected));
    let f = p.ty(&self.vars.zonk(found));
    let base = format!("expected {e}, found {f}");
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    match clash {
      Clash::Mismatch => base,
      Clash::Missing(fs) => format!("{base}: missing field{} {}", plural(fs.len()), field_list(fs)),
      Clash::Extra(fs) => format!("{base}: unexpected field{} {}", plural(fs.len()), field_list(fs)),
      Clash::Infinite => format!("{base}: the type would contain itself"),
      Clash::Lacks(m, ifs) => {
        let names: Vec<String> = ifs.iter().map(ModuleName::to_string).collect();
        format!(
          "module {m} does not implement interface{} {}",
          plural(ifs.len()),
          names.join(", ")
        )
      },
    }
  }

  fn render(&self, t: &Ty) -> String {
    Printer::default().ty(&self.vars.zonk(t))
  }

  pub(crate) fn require(&mut self, native: &'static str, constraint: Constraint, span: &Span) {
    self.pending.push(Pending {
      native,
      constraint,
      span: span.clone(),
    });
  }

  /// Solves pending constraints until none makes progress.
  pub(crate) fn solve_pending(&mut self) {
    loop {
      let batch = std::mem::take(&mut self.pending);
      let mut waiting = Vec::new();
      let mut progress = false;
      for p in batch {
        match self.solve(&p) {
          Outcome::Done => progress = true,
          Outcome::Wait => waiting.push(p),
        }
      }
      self.pending.extend(waiting);
      if !progress {
        return;
      }
    }
  }

  fn solve(&mut self, p: &Pending) -> Outcome {
    let (native, span) = (p.native, &p.span);
    match &p.constraint {
      Constraint::Class(c, t) => self.solve_class(native, *c, t, span),
      Constraint::Arith(a, b, c) => self.solve_arith(native, a, b, c, span),
      Constraint::Plus(a, b, c) => self.solve_plus(native, a, b, c, span),
      Constraint::SubRow(small, big) => {
        let s = self.vars.row(small);
        match s.tail {
          Tail::Open(_) => Outcome::Wait,
          Tail::Dyn => Outcome::Done,
          Tail::Closed => {
            let open = Row::open(s.fields.clone(), self.vars.fresh_var(Kind::Row));
            if let Err(clash) = self.vars.unify_row(&open, big) {
              let detail = match clash {
                Clash::Missing(fs) => format!(": {} not in the schema", field_list(&fs)),
                _ => String::new(),
              };
              let message = format!(
                "`{native}` expects some fields of object{{{}}}, found object{{{}}}{detail}",
                Printer::default().row(&self.vars.zonk_row(big)),
                Printer::default().row(&self.vars.zonk_row(small)),
              );
              self.report(span.clone(), message);
            }
            Outcome::Done
          },
        }
      },
      Constraint::Contains(a, b) => match self.vars.shallow(b) {
        Ty::Prim(PrimType::String) | Ty::Object(_) => {
          self.unify_at(&Ty::STRING, a, span);
          Outcome::Done
        },
        Ty::List(e) => {
          self.unify_at(&e, a, span);
          Outcome::Done
        },
        Ty::Dyn => Outcome::Done,
        Ty::Var(_) => Outcome::Wait,
        t => {
          let message = format!(
            "`{native}` searches a string, object or list, found {}",
            self.render(&t)
          );
          self.report(span.clone(), message);
          Outcome::Done
        },
      },
      Constraint::Same(a, b) => {
        if !self.vars.trial(|v| v.unify(a, b)) {
          let mut p = Printer::default();
          let message = format!(
            "`{native}` compares {} with {}, which are never equal",
            p.ty(&self.vars.zonk(a)),
            p.ty(&self.vars.zonk(b))
          );
          self.report(span.clone(), message);
        }
        Outcome::Done
      },
      Constraint::Widen(from, to) => {
        match (self.vars.shallow(from), self.vars.shallow(to)) {
          (Ty::Var(_), _) | (Ty::Prim(PrimType::Integer), Ty::Var(_)) => return Outcome::Wait,
          (Ty::Prim(PrimType::Integer), Ty::Prim(PrimType::Decimal)) => {},
          _ => {
            self.unify_at(to, from, span);
          },
        }
        Outcome::Done
      },
      Constraint::At(k, c, r) => self.solve_at(native, k, c, r, span),
      Constraint::Take(k, c, r) => self.solve_take(native, k, c, r, span),
    }
  }

  fn solve_class(&mut self, native: &'static str, class: Class, t: &Ty, span: &Span) -> Outcome {
    let s = self.vars.shallow(t);
    if matches!(s, Ty::Var(_)) {
      return Outcome::Wait;
    }
    if s == Ty::Dyn {
      return Outcome::Done;
    }
    let ok = match class {
      Class::Num => matches!(s, Ty::Prim(PrimType::Integer | PrimType::Decimal)),
      Class::Ord => matches!(
        s,
        Ty::Prim(
          PrimType::Integer | PrimType::Decimal | PrimType::String | PrimType::Time | PrimType::Bool | PrimType::Unit
        )
      ),
      Class::Value => match &s {
        Ty::Fun(..) | Ty::Nullary(_) => false,
        Ty::List(e) => {
          self.require(native, Constraint::Class(Class::Value, (**e).clone()), span);
          true
        },
        _ => true,
      },
      Class::ListLike => matches!(s, Ty::Prim(PrimType::String) | Ty::List(_)),
      Class::Sized => matches!(s, Ty::Prim(PrimType::String) | Ty::List(_) | Ty::Object(_)),
      Class::EnforceRead => matches!(s, Ty::Prim(PrimType::String | PrimType::Guard)),
    };
    if !ok {
      let t = self.render(&s);
      let message = match class {
        Class::Num => format!("`{native}` expects integer or decimal, found {t}"),
        Class::Ord => format!("`{native}` cannot order values of type {t}"),
        Class::Value => format!("`{native}` expects a value, found a function of type {t}"),
        Class::ListLike => format!("`{native}` expects a string or list, found {t}"),
        Class::Sized => format!("`{native}` expects a string, list or object, found {t}"),
        Class::EnforceRead => format!("`{native}` expects a guard or keyset name, found {t}"),
      };
      self.report(span.clone(), message);
    }
    Outcome::Done
  }

  fn operand(&self, t: &Ty) -> Operand {
    match self.vars.shallow(t) {
      Ty::Prim(PrimType::Integer) => Operand::Int,
      Ty::Prim(PrimType::Decimal) => Operand::Dec,
      Ty::Var(_) => Operand::Unknown,
      Ty::Dyn => Operand::Dyn,
      _ => Operand::Other,
    }
  }

  fn solve_arith(&mut self, native: &'static str, a: &Ty, b: &Ty, c: &Ty, span: &Span) -> Outcome {
    let (oa, ob) = (self.operand(a), self.operand(b));
    for (o, t) in [(&oa, a), (&ob, b)] {
      if matches!(o, Operand::Other) {
        let message = format!(
          "`{native}` expects integer or decimal operands, found {}",
          self.render(t)
        );
        self.report(span.clone(), message);
        return Outcome::Done;
      }
    }
    match (oa, ob) {
      (Operand::Dyn, _) | (_, Operand::Dyn) => {
        self.unify_at(c, &Ty::Dyn, span);
      },
      (Operand::Int, Operand::Int) => {
        self.unify_at(c, &Ty::INTEGER, span);
      },
      (Operand::Dec, Operand::Unknown) => {
        self.require(native, Constraint::Class(Class::Num, b.clone()), span);
        self.unify_at(c, &Ty::DECIMAL, span);
      },
      (Operand::Unknown, Operand::Dec) => {
        self.require(native, Constraint::Class(Class::Num, a.clone()), span);
        self.unify_at(c, &Ty::DECIMAL, span);
      },
      (Operand::Dec, _) | (_, Operand::Dec) => {
        self.unify_at(c, &Ty::DECIMAL, span);
      },
      _ => {
        if self.vars.shallow(c) != Ty::INTEGER {
          return Outcome::Wait;
        }
        self.unify_at(&Ty::INTEGER, a, span);
        self.unify_at(&Ty::INTEGER, b, span);
      },
    }
    Outcome::Done
  }

  /// Unifies both operands of `native` with what they must be, reporting
  /// the pair when they cannot be.
  fn operands(&mut self, native: &'static str, (ea, a): (&Ty, &Ty), (eb, b): (&Ty, &Ty), span: &Span) -> bool {
    if self.vars.trial(|v| v.unify(ea, a).and_then(|()| v.unify(eb, b))) {
      return true;
    }
    let mut p = Printer::default();
    let message = format!(
      "`{native}` cannot combine {} and {}",
      p.ty(&self.vars.zonk(a)),
      p.ty(&self.vars.zonk(b))
    );
    self.report(span.clone(), message);
    false
  }

  fn solve_plus(&mut self, native: &'static str, a: &Ty, b: &Ty, c: &Ty, span: &Span) -> Outcome {
    let (sa, sb) = (self.vars.shallow(a), self.vars.shallow(b));
    let either = |f: &dyn Fn(&Ty) -> bool| f(&sa) || f(&sb);
    if either(&|t| *t == Ty::Dyn) {
      self.unify_at(c, &Ty::Dyn, span);
      return Outcome::Done;
    }
    if either(&|t| matches!(t, Ty::Object(_))) {
      let (ra, rb) = (self.vars.open_row(), self.vars.open_row());
      if !self.operands(native, (&Ty::Object(ra.clone()), a), (&Ty::Object(rb.clone()), b), span) {
        return Outcome::Done;
      }
      let (ra, rb) = (self.vars.row(&ra), self.vars.row(&rb));
      let tail = match (ra.tail, rb.tail) {
        (Tail::Closed, Tail::Closed) => Tail::Closed,
        (Tail::Open(_), _) | (_, Tail::Open(_)) => return Outcome::Wait,
        _ => Tail::Dyn,
      };
      let mut fields: BTreeMap<_, _> = rb.fields;
      fields.extend(ra.fields);
      self.unify_at(c, &Ty::Object(Row { fields, tail }), span);
      return Outcome::Done;
    }
    if either(&|t| *t == Ty::STRING) {
      if self.operands(native, (&Ty::STRING, a), (&Ty::STRING, b), span) {
        self.unify_at(c, &Ty::STRING, span);
      }
      return Outcome::Done;
    }
    if either(&|t| matches!(t, Ty::List(_))) {
      let (ea, eb) = (self.vars.fresh(), self.vars.fresh());
      if !self.operands(native, (&Ty::list(ea.clone()), a), (&Ty::list(eb.clone()), b), span) {
        return Outcome::Done;
      }
      let joined = if self.vars.trial(|v| v.unify(&ea, &eb)) {
        ea
      } else {
        Ty::Dyn
      };
      self.unify_at(c, &Ty::list(joined), span);
      return Outcome::Done;
    }
    if either(&|t| matches!(t, Ty::Prim(PrimType::Integer | PrimType::Decimal))) {
      return self.solve_arith(native, a, b, c, span);
    }
    for t in [&sa, &sb] {
      if !matches!(t, Ty::Var(_)) {
        let message = format!("`{native}` cannot add values of type {}", self.render(t));
        self.report(span.clone(), message);
        return Outcome::Done;
      }
    }
    Outcome::Wait
  }

  fn solve_at(&mut self, native: &'static str, k: &Ty, c: &Ty, r: &Ty, span: &Span) -> Outcome {
    let index = match self.vars.shallow(k) {
      Ty::Prim(PrimType::Integer) => true,
      Ty::Prim(PrimType::String) => false,
      Ty::Dyn => {
        self.unify_at(r, &Ty::Dyn, span);
        return Outcome::Done;
      },
      Ty::Var(_) => match self.vars.shallow(c) {
        Ty::List(_) => true,
        Ty::Object(_) => false,
        Ty::Dyn => {
          self.unify_at(r, &Ty::Dyn, span);
          return Outcome::Done;
        },
        Ty::Var(_) => return Outcome::Wait,
        t => {
          let message = format!("`{native}` expects a list or object, found {}", self.render(&t));
          self.report(span.clone(), message);
          return Outcome::Done;
        },
      },
      t => {
        let message = format!(
          "`{native}` expects an integer index or a field name, found {}",
          self.render(&t)
        );
        self.report(span.clone(), message);
        return Outcome::Done;
      },
    };
    if index {
      self.unify_at(&Ty::INTEGER, k, span);
      self.unify_at(&Ty::list(r.clone()), c, span);
    } else {
      self.unify_at(&Ty::STRING, k, span);
      self.unify_at(&Ty::Object(Row::dynamic(BTreeMap::new())), c, span);
      self.unify_at(r, &Ty::Dyn, span);
    }
    Outcome::Done
  }

  fn solve_take(&mut self, native: &'static str, k: &Ty, c: &Ty, r: &Ty, span: &Span) -> Outcome {
    let count = match self.vars.shallow(k) {
      Ty::Prim(PrimType::Integer) => true,
      Ty::List(_) => false,
      Ty::Dyn => {
        self.unify_at(r, &Ty::Dyn, span);
        return Outcome::Done;
      },
      Ty::Var(_) => match self.vars.shallow(c) {
        Ty::Prim(PrimType::String) | Ty::List(_) => true,
        Ty::Object(_) => false,
        Ty::Dyn => {
          self.unify_at(r, &Ty::Dyn, span);
          return Outcome::Done;
        },
        Ty::Var(_) => return Outcome::Wait,
        t => {
          let message = format!("`{native}` expects a string, list or object, found {}", self.render(&t));
          self.report(span.clone(), message);
          return Outcome::Done;
        },
      },
      t => {
        let message = format!(
          "`{native}` expects a count or a list of field names, found {}",
          self.render(&t)
        );
        self.report(span.clone(), message);
        return Outcome::Done;
      },
    };
    if count {
      self.unify_at(&Ty::INTEGER, k, span);
      self.require(native, Constraint::Class(Class::ListLike, c.clone()), span);
      self.unify_at(r, c, span);
    } else {
      self.unify_at(&Ty::list(Ty::STRING), k, span);
      let row = self.vars.open_row();
      self.unify_at(&Ty::Object(row), c, span);
      self.unify_at(r, &Ty::Object(Row::dynamic(BTreeMap::new())), span);
    }
    Outcome::Done
  }

  fn zonk_constraint(&self, c: &Constraint) -> Constraint {
    let z = |t: &Ty| self.vars.zonk(t);
    match c {
      Constraint::Class(k, t) => Constraint::Class(*k, z(t)),
      Constraint::Arith(a, b, c) => Constraint::Arith(z(a), z(b), z(c)),
      Constraint::Plus(a, b, c) => Constraint::Plus(z(a), z(b), z(c)),
      Constraint::At(a, b, c) => Constraint::At(z(a), z(b), z(c)),
      Constraint::Take(a, b, c) => Constraint::Take(z(a), z(b), z(c)),
      Constraint::SubRow(a, b) => Constraint::SubRow(self.vars.zonk_row(a), self.vars.zonk_row(b)),
      Constraint::Contains(a, b) => Constraint::Contains(z(a), z(b)),
      Constraint::Same(a, b) => Constraint::Same(z(a), z(b)),
      Constraint::Widen(a, b) => Constraint::Widen(z(a), z(b)),
    }
  }

  /// Solves what can be solved and quantifies `ty` over its free
  /// variables. Constraints on those variables become the scheme's.
  pub(crate) fn generalize(&mut self, ty: &Ty) -> Scheme {
    self.generalize_steps(ty, &[])
  }

  /// [`generalize`](Self::generalize) for a defpact, quantifying its
  /// per-step types together with its type.
  pub(crate) fn generalize_steps(&mut self, ty: &Ty, steps: &[Ty]) -> Scheme {
    self.solve_pending();
    // A widening still undecided is an accumulator of its initial value's
    // type: nothing made it a decimal.
    let mut defaulted = false;
    for p in &self.pending {
      if let Constraint::Widen(from, to) = &p.constraint {
        defaulted |= self.vars.trial(|v| v.unify(to, from));
      }
    }
    if defaulted {
      self.solve_pending();
    }
    let ty = self.vars.zonk(ty);
    let steps: Vec<Ty> = steps.iter().map(|t| self.vars.zonk(t)).collect();
    let mut vars = Vec::new();
    ty.vars(&mut vars);
    for t in &steps {
      t.vars(&mut vars);
    }
    // A constraint is the scheme's if it shares a variable with the type,
    // or with another constraint that is.
    let mut rest: Vec<(Pending, Vec<Tv>)> = std::mem::take(&mut self.pending)
      .into_iter()
      .map(|p| {
        let mut cv = Vec::new();
        self.zonk_constraint(&p.constraint).vars(&mut cv);
        (p, cv)
      })
      .collect();
    let mut constraints = Vec::new();
    loop {
      let (kept, others): (Vec<_>, Vec<_>) = rest
        .into_iter()
        .partition(|(_, cv)| cv.iter().any(|v| vars.contains(v)));
      rest = others;
      if kept.is_empty() {
        break;
      }
      for (p, cv) in kept {
        for v in cv {
          if !vars.contains(&v) {
            vars.push(v);
          }
        }
        constraints.push((p.native, self.zonk_constraint(&p.constraint)));
      }
    }
    let ambiguous = rest.into_iter().map(|(p, _)| p).collect();
    self.settle_ambiguous(ambiguous);
    let vars = vars
      .into_iter()
      .filter_map(|v| self.vars.generalize(v).map(|k| (v, k)))
      .collect();
    Scheme {
      vars,
      constraints,
      ty,
      steps,
    }
  }

  /// Solves pending constraints jointly for a strongly connected group of
  /// recursive definitions and quantifies each member over its free variables.
  ///
  /// Every member's free `(Tv, Kind)` is collected before generalising any
  /// variable so that generalising an earlier member does not turn a shared
  /// variable into `Slot::Generic` before a later member inspects it.
  pub(crate) fn generalize_group(&mut self, tys: &[Ty]) -> Vec<Scheme> {
    self.solve_pending();
    let mut defaulted = false;
    for p in &self.pending {
      if let Constraint::Widen(from, to) = &p.constraint {
        defaulted |= self.vars.trial(|v| v.unify(to, from));
      }
    }
    if defaulted {
      self.solve_pending();
    }
    let zonked: Vec<Ty> = tys.iter().map(|t| self.vars.zonk(t)).collect();
    let all_pending: Vec<(Pending, Constraint, Vec<Tv>)> = std::mem::take(&mut self.pending)
      .into_iter()
      .map(|p| {
        let zc = self.zonk_constraint(&p.constraint);
        let mut cv = Vec::new();
        zc.vars(&mut cv);
        (p, zc, cv)
      })
      .collect();
    let mut claimed = vec![false; all_pending.len()];
    let mut member_vars: Vec<Vec<Tv>> = Vec::with_capacity(zonked.len());
    let mut member_constraints: Vec<Vec<(&'static str, Constraint)>> = Vec::with_capacity(zonked.len());

    for ty in &zonked {
      let mut vars = Vec::new();
      ty.vars(&mut vars);
      let mut used = vec![false; all_pending.len()];
      let mut constraints = Vec::new();
      loop {
        let mut added = false;
        for (idx, (p, zc, cv)) in all_pending.iter().enumerate() {
          if used[idx] {
            continue;
          }
          if cv.iter().any(|v| vars.contains(v)) {
            used[idx] = true;
            claimed[idx] = true;
            added = true;
            for &v in cv {
              if !vars.contains(&v) {
                vars.push(v);
              }
            }
            constraints.push((p.native, zc.clone()));
          }
        }
        if !added {
          break;
        }
      }
      member_vars.push(vars);
      member_constraints.push(constraints);
    }

    let ambiguous: Vec<Pending> = all_pending
      .into_iter()
      .zip(claimed)
      .filter_map(|((p, _, _), is_claimed)| (!is_claimed).then_some(p))
      .collect();
    self.settle_ambiguous(ambiguous);

    let member_free: Vec<Vec<(Tv, Kind)>> = member_vars
      .iter()
      .map(|vars| {
        vars
          .iter()
          .filter_map(|&v| match self.vars.slot(v) {
            crate::unify::Slot::Free(k) => Some((v, *k)),
            _ => None,
          })
          .collect()
      })
      .collect();
    for vars in &member_free {
      for &(v, _) in vars {
        let _ = self.vars.generalize(v);
      }
    }

    zonked
      .into_iter()
      .zip(member_free)
      .zip(member_constraints)
      .map(|((ty, vars), constraints)| Scheme {
        vars,
        constraints,
        ty,
        steps: Vec::new(),
      })
      .collect()
  }

  /// Constraints the definition's type does not mention, on values whose
  /// type is left to the run time (a `read-msg` result, say). Each alone
  /// is met by some type, so only a variable that two classes no type
  /// belongs to constrain is an error; the rest are settled as `*`.
  fn settle_ambiguous(&mut self, ambiguous: Vec<Pending>) {
    let mut classes: Vec<(Tv, Vec<ClassUse>)> = Vec::new();
    for p in &ambiguous {
      if let Constraint::Class(class, t) = &p.constraint
        && let Ty::Var(v) = self.vars.shallow(t)
      {
        match classes.iter_mut().find(|(var, _)| *var == v) {
          Some((_, cs)) => cs.push((*class, p.native, p.span.clone())),
          None => classes.push((v, vec![(*class, p.native, p.span.clone())])),
        }
      }
    }
    for (v, cs) in &classes {
      if CANDIDATES.iter().any(|t| cs.iter().all(|(c, _, _)| class_holds(*c, t))) {
        continue;
      }
      let needs: Vec<String> = cs
        .iter()
        .filter(|(c, _, _)| *c != Class::Value)
        .map(|(c, n, _)| format!("`{n}` needs {}", class_name(*c)))
        .collect();
      let message = format!("{}: no value is both", needs.join(" and "));
      let span = cs.last().map(|(_, _, s)| s.clone()).unwrap_or_default();
      self.report(span, message);
      let _ = self.vars.unify(&Ty::Var(*v), &Ty::Dyn);
    }
    let mut vars = Vec::new();
    for p in &ambiguous {
      self.zonk_constraint(&p.constraint).vars(&mut vars);
    }
    for v in vars {
      let free = match self.vars.slot(v) {
        crate::unify::Slot::Free(k) => Some(*k),
        _ => None,
      };
      match free {
        Some(Kind::Type) => {
          let _ = self.vars.unify(&Ty::Var(v), &Ty::Dyn);
        },
        Some(Kind::Row) => {
          let _ = self
            .vars
            .unify_row(&Row::open(BTreeMap::new(), v), &Row::dynamic(BTreeMap::new()));
        },
        Some(Kind::ModRef) | None => {},
      }
    }
    self.pending = ambiguous;
    self.solve_pending();
    self.pending.clear();
  }

  /// A fresh instance of `scheme`, its constraints charged to `span`; the
  /// type it has when called from step `step` of a defpact, if it has
  /// per-step types.
  pub(crate) fn instantiate_at(&mut self, scheme: &Scheme, span: &Span, step: Option<usize>) -> Option<Ty> {
    let ty = match step {
      Some(i) if !scheme.steps.is_empty() => scheme.steps.get(i)?,
      _ => &scheme.ty,
    };
    if scheme.vars.is_empty() {
      return Some(ty.clone());
    }
    let fresh: Vec<(Tv, Tv)> = scheme.vars.iter().map(|&(v, k)| (v, self.vars.fresh_var(k))).collect();
    let map = |v: Tv| fresh.iter().find(|(old, _)| *old == v).map(|(_, new)| *new);
    for (native, c) in &scheme.constraints {
      self.require(native, c.map_vars(&map), span);
    }
    Some(ty.map_vars(&map))
  }
}

/// A class a variable must belong to, the native requiring it and where.
type ClassUse = (Class, &'static str, Span);

/// A type of each kind the classes distinguish.
const CANDIDATES: [Ty; 7] = [
  Ty::INTEGER,
  Ty::DECIMAL,
  Ty::STRING,
  Ty::GUARD,
  Ty::BOOL,
  Ty::TIME,
  Ty::UNIT,
];

/// Whether `class` holds of `t`, for the candidates; lists and objects
/// stand for themselves in the classes that admit them.
fn class_holds(class: Class, t: &Ty) -> bool {
  match class {
    Class::Value => true,
    Class::Num => matches!(t, Ty::Prim(PrimType::Integer | PrimType::Decimal)),
    Class::Ord => !matches!(t, Ty::Prim(PrimType::Guard)),
    Class::ListLike | Class::Sized => matches!(t, Ty::Prim(PrimType::String)),
    Class::EnforceRead => matches!(t, Ty::Prim(PrimType::String | PrimType::Guard)),
  }
}

fn class_name(class: Class) -> &'static str {
  match class {
    Class::Num => "integer or decimal",
    Class::Ord => "an ordered value",
    Class::Value => "a value rather than a function",
    Class::ListLike => "a string or list",
    Class::Sized => "a string, list or object",
    Class::EnforceRead => "a guard or keyset name",
  }
}

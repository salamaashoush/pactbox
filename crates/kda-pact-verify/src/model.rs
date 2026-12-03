//! A falsifying model: the solver's values for the terms a trace and a
//! replay need, read back as Pact values.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::Arc;

use kda_pact_value::{Field, Guard, KeySet, KeySetPredicate, Object, PactValue, Text, Time};

use crate::smt::term::Node;
use crate::smt::{Session, Sexp, TermId, Terms};
use crate::sym::value::{GuardKind, Val, dec_unscaled};
use crate::sym::{Event, EventKind};

pub(crate) struct Model {
  values: HashMap<TermId, Sexp>,
  /// Guard elements of the model, numbered in order of appearance.
  guards: BTreeMap<String, usize>,
  /// The keyset key standing for a guard element, where the model's texts
  /// of the guard (its principal, its rendering) fix one.
  keys: BTreeMap<usize, String>,
}

/// The terms a value is made of.
pub(crate) fn val_terms(v: &Val, out: &mut Vec<TermId>) {
  match v {
    Val::Obj(fields) => fields.values().for_each(|f| val_terms(f, out)),
    Val::Tuple(items) => items.iter().for_each(|f| val_terms(f, out)),
    Val::Guard(g) => {
      out.push(g.term);
      if let GuardKind::User { args, .. } = &g.kind {
        for a in args {
          val_terms(a, out);
        }
      }
    },
    Val::Cap(c) => c.args.iter().for_each(|a| val_terms(a, out)),
    Val::Msg { key } => out.push(*key),
    _ => out.extend(v.term()),
  }
}

pub(crate) fn event_terms(e: &Event, out: &mut Vec<TermId>) {
  out.push(e.guard);
  match &e.kind {
    EventKind::Enter { args, .. } => args.iter().for_each(|(_, v)| val_terms(v, out)),
    EventKind::Return(v) | EventKind::Yield(v) => val_terms(v, out),
    EventKind::Assert { holds, .. } => out.push(*holds),
    EventKind::Guard { passes, .. } => out.push(*passes),
    EventKind::Read { key, found, row, .. } => {
      out.push(*key);
      out.push(*found);
      for v in row.values() {
        val_terms(v, out);
      }
    },
    EventKind::Write { key, ok, row, .. } => {
      out.push(*key);
      out.push(*ok);
      for v in row.values() {
        val_terms(v, out);
      }
    },
    EventKind::RequireCap { granted, .. } => out.push(*granted),
    EventKind::Resume | EventKind::StepBoundary(_) | EventKind::Rollback(_) => {},
  }
}

impl Model {
  /// Asks the solver for every term in `terms` that is not a literal.
  pub(crate) fn query(session: &mut Session, t: &Terms, terms: &[TermId]) -> Result<Self, String> {
    let mut wanted: Vec<TermId> = Vec::new();
    let mut seen = BTreeSet::new();
    for &x in terms {
      if is_literal(t, x) || t.is_open(x) || !seen.insert(x) {
        continue;
      }
      wanted.push(x);
    }
    let mut values = HashMap::new();
    for chunk in wanted.chunks(256) {
      let vals = session.values(t, chunk)?;
      for (k, v) in chunk.iter().zip(vals) {
        values.insert(*k, v);
      }
    }
    let mut guards = BTreeMap::new();
    let mut order: Vec<&TermId> = values.keys().collect();
    order.sort();
    for k in order {
      if *t.sort(*k) == crate::smt::Sort::Guard
        && let Some(v) = values.get(k)
      {
        let n = guards.len();
        guards.entry(v.text()).or_insert(n);
      }
    }
    Ok(Self {
      values,
      guards,
      keys: BTreeMap::new(),
    })
  }

  /// Reads more terms of the same model from the solver.
  pub(crate) fn extend(&mut self, session: &mut Session, t: &Terms, terms: &[TermId]) -> Result<(), String> {
    let wanted: Vec<TermId> = terms
      .iter()
      .copied()
      .filter(|x| !is_literal(t, *x) && !t.is_open(*x) && !self.values.contains_key(x))
      .collect();
    for chunk in wanted.chunks(256) {
      let vals = session.values(t, chunk)?;
      for (k, v) in chunk.iter().zip(vals) {
        if *t.sort(*k) == crate::smt::Sort::Guard {
          let n = self.guards.len();
          self.guards.entry(v.text()).or_insert(n);
        }
        self.values.insert(*k, v);
      }
    }
    Ok(())
  }

  /// The guard terms the model gives values, in term order: their
  /// equalities fix how guard elements are numbered.
  pub(crate) fn guard_terms(&self, t: &Terms) -> Vec<TermId> {
    let mut out: Vec<TermId> = self
      .values
      .keys()
      .copied()
      .filter(|k| *t.sort(*k) == crate::smt::Sort::Guard)
      .collect();
    out.sort();
    out
  }

  fn sexp(&self, t: &Terms, x: TermId) -> Option<Sexp> {
    match t.node(x) {
      Node::Bool(b) => Some(Sexp::Atom(b.to_string())),
      Node::Int(i) => Some(if i.signum() < 0 {
        Sexp::List(vec![Sexp::Atom("-".to_owned()), Sexp::Atom(i.abs().to_string())])
      } else {
        Sexp::Atom(i.to_string())
      }),
      Node::Ff { value, modulus } => Some(Sexp::Atom(format!("#f{value}m{modulus}"))),
      Node::Str(s) => Some(Sexp::Str(s.to_string())),
      _ => self.values.get(&x).cloned(),
    }
  }

  pub(crate) fn bool(&self, t: &Terms, x: TermId) -> Option<bool> {
    self.sexp(t, x)?.as_bool()
  }

  pub(crate) fn int(&self, t: &Terms, x: TermId) -> Option<kda_pact_num::Integer> {
    self.sexp(t, x)?.as_int()
  }

  /// Reads a finite-field value `(value_mod_p, p)` from the model.
  #[cfg(test)]
  pub(crate) fn ff(&self, t: &Terms, x: TermId) -> Option<(kda_pact_num::Integer, kda_pact_num::Integer)> {
    self.sexp(t, x)?.as_ff()
  }

  pub(crate) fn string(&self, t: &Terms, x: TermId) -> Option<String> {
    self.sexp(t, x)?.as_str().map(str::to_owned)
  }

  /// The model's number for a guard element.
  pub(crate) fn guard(&self, t: &Terms, x: TermId) -> Option<usize> {
    let s = self.sexp(t, x)?;
    self.guards.get(&s.text()).copied()
  }

  /// Takes each guard's key from the texts the code derived from it: a
  /// principal `k:<key>`, or the rendering of a one-key keyset.
  pub(crate) fn bind_keys(&mut self, t: &Terms, texts: &[(TermId, TermId)]) {
    for (g, text) in texts {
      let (Some(id), Some(s)) = (self.guard(t, *g), self.string(t, *text)) else {
        continue;
      };
      let key = s
        .strip_prefix("k:")
        .filter(|k| k.len() == 64 && k.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        .or_else(|| {
          s.strip_prefix("KeySet {keys: [")
            .and_then(|r| r.strip_suffix("],pred: keys-all}"))
        })
        .map(str::to_owned);
      if let Some(key) = key
        && !self.keys.values().any(|k| *k == key)
      {
        self.keys.entry(id).or_insert(key);
      }
    }
  }

  /// The single key of the keyset standing for a guard element.
  pub(crate) fn guard_key(&self, id: usize) -> String {
    self
      .keys
      .get(&id)
      .cloned()
      .unwrap_or_else(|| format!("verify-key-{}", id + 1))
  }

  pub(crate) fn keyset(&self, id: usize) -> PactValue {
    PactValue::Guard(Arc::new(Guard::KeySet(KeySet {
      keys: std::iter::once(Text::from(self.guard_key(id))).collect(),
      predicate: KeySetPredicate::KeysAll,
    })))
  }

  pub(crate) fn value(&self, t: &Terms, v: &Val) -> Option<PactValue> {
    Some(match v {
      Val::Unit => PactValue::Unit,
      Val::Bool(x) => PactValue::Bool(self.bool(t, *x)?),
      Val::Int(x) => PactValue::Integer(self.int(t, *x)?),
      Val::Dec(x) => PactValue::Decimal(dec_unscaled(&self.int(t, *x)?)),
      Val::Str(x) => PactValue::String(Text::from(self.string(t, *x)?)),
      Val::Time(x) => PactValue::Time(Time::from_micros(self.int(t, *x)?.to_i64()?)),
      Val::Guard(g) => match &g.kind {
        GuardKind::User { module, name, args } => PactValue::Guard(Arc::new(Guard::User(kda_pact_value::UserGuard {
          function: kda_pact_value::QualifiedName {
            name: name.clone(),
            module: module.clone(),
          },
          args: args.iter().map(|a| self.value(t, a)).collect::<Option<_>>()?,
        }))),
        _ => self.keyset(self.guard(t, g.term)?),
      },
      Val::List(e, x) => {
        let items = self.sexp(t, *x)?.seq_items()?;
        let mut out = Vec::new();
        for i in items {
          out.push(sexp_value(e, &i)?);
        }
        PactValue::List(out.into())
      },
      Val::Tuple(items) => PactValue::List(
        items
          .iter()
          .map(|i| self.value(t, i))
          .collect::<Option<Vec<_>>>()?
          .into(),
      ),
      Val::Obj(fields) => PactValue::Object(Arc::new(Object::from_fields(
        fields
          .iter()
          .map(|(k, v)| Some((Field(k.clone()), self.value(t, v)?)))
          .collect::<Option<Vec<_>>>()?,
      ))),
      Val::Rec(fields, x) => sexp_value(&crate::prop::Ty::Obj(fields.clone()), &self.sexp(t, *x)?)?,
      Val::ModName(ifaces, x) => sexp_value(&crate::prop::Ty::ModRef(ifaces.clone()), &self.sexp(t, *x)?)?,
      Val::ModRef(_) | Val::Closure(_) | Val::Cap(_) | Val::Table(_) | Val::Msg { .. } => return None,
    })
  }

  /// A value as a trace shows it.
  pub(crate) fn show(&self, t: &Terms, v: &Val) -> String {
    self
      .value(t, v)
      .map_or_else(|| "<unknown>".to_owned(), |p| p.to_string())
  }

  /// The program trace of the path the model takes, Pact 4's
  /// counterexample format.
  pub(crate) fn trace(&self, t: &Terms, events: &[Event], aborted: bool) -> String {
    let mut out = String::from("  Program trace:\n");
    for e in events {
      if self.bool(t, e.guard) != Some(true) {
        continue;
      }
      let pad = "  ".repeat(e.depth + 2);
      match &e.kind {
        EventKind::Enter { what, name, args } => {
          let plural = if args.len() == 1 { "" } else { "s" };
          let _ = writeln!(out, "{pad}entering {what} {name} with argument{plural}");
          for (n, v) in args {
            let _ = writeln!(out, "{pad}  {n} = {}", self.show(t, v));
          }
          out.push('\n');
        },
        EventKind::Return(v) => {
          let _ = writeln!(out, "{pad}  returning with {}\n", self.show(t, v));
        },
        EventKind::Assert { text, holds } => {
          let verb = if self.bool(t, *holds) == Some(true) {
            "satisfied"
          } else {
            "failed to satisfy"
          };
          let _ = writeln!(out, "{pad}{verb} assertion: {text}\n");
        },
        EventKind::Guard { what, passes } => {
          let verb = if self.bool(t, *passes) == Some(true) {
            "satisfied"
          } else {
            "failed to satisfy"
          };
          let _ = writeln!(out, "{pad}{verb} {what}\n");
        },
        EventKind::Read { table, key, found, row } => {
          let key = self.string(t, *key).unwrap_or_default();
          if self.bool(t, *found) == Some(true) {
            let _ = writeln!(
              out,
              "{pad}read {} from {table} at key {key:?} succeeds\n",
              self.show_row(t, row)
            );
          } else {
            let _ = writeln!(
              out,
              "{pad}read from {table} at key {key:?} fails because the row was not present\n"
            );
          }
        },
        EventKind::Write {
          table,
          kind,
          key,
          ok,
          row,
        } => {
          let key = self.string(t, *key).unwrap_or_default();
          let outcome = if self.bool(t, *ok) == Some(true) {
            "succeeds".to_owned()
          } else if *kind == "insert" {
            "fails because the row was already present".to_owned()
          } else {
            "fails because the row was not present".to_owned()
          };
          let _ = writeln!(
            out,
            "{pad}{kind} {table} at key {key:?} with {} {outcome}\n",
            self.show_row(t, row)
          );
        },
        EventKind::RequireCap { name, granted } => {
          let verb = if self.bool(t, *granted) == Some(true) {
            "satisfied"
          } else {
            "failed to satisfy"
          };
          let _ = writeln!(out, "{pad}{verb} requirement of capability {name}\n");
        },
        EventKind::Yield(v) => {
          let _ = writeln!(out, "{pad}yield {}\n", self.show(t, v));
        },
        EventKind::Resume => {
          let _ = writeln!(out, "{pad}resume\n");
        },
        EventKind::StepBoundary(n) => {
          let _ = writeln!(
            out,
            "{pad}time passes between steps (arbitrary db updates can occur here)\n\n{pad}entering step {n}\n"
          );
        },
        EventKind::Rollback(n) => {
          let _ = writeln!(out, "{pad}pact cancelled\n\n{pad}entering rollback of step {n}\n");
        },
      }
    }
    if aborted {
      out.push_str("    Transaction aborted.\n");
    }
    out
  }

  fn show_row(&self, t: &Terms, row: &BTreeMap<Text, Val>) -> String {
    let fields: Vec<String> = row.iter().map(|(k, v)| format!("{k}: {}", self.show(t, v))).collect();
    format!("{{ {} }}", fields.join(", "))
  }
}

fn is_literal(t: &Terms, x: TermId) -> bool {
  matches!(t.node(x), Node::Bool(_) | Node::Int(_) | Node::Ff { .. } | Node::Str(_))
}

/// Parses a finite-field literal (`#f<val>m<p>`, `#f-<val>m<p>`, or legacy
/// `(as ff<val> (_ FiniteField <p>))`), returning `(value mod p, p)`.
pub(crate) fn parse_ff_literal(text: &str) -> Option<(kda_pact_num::Integer, kda_pact_num::Integer)> {
  crate::smt::sexp::parse_sexp(text)?.as_ff()
}

fn sexp_value(ty: &crate::prop::Ty, s: &Sexp) -> Option<PactValue> {
  use crate::prop::Ty;
  Some(match ty {
    Ty::Int => PactValue::Integer(s.as_int()?),
    Ty::Dec => PactValue::Decimal(dec_unscaled(&s.as_int()?)),
    Ty::Str => PactValue::String(Text::from(s.as_str()?)),
    Ty::Bool => PactValue::Bool(s.as_bool()?),
    Ty::Time => PactValue::Time(Time::from_micros(s.as_int()?.to_i64()?)),
    Ty::List(e) => PactValue::List(
      s.seq_items()?
        .iter()
        .map(|i| sexp_value(e, i))
        .collect::<Option<Vec<_>>>()?
        .into(),
    ),
    Ty::Obj(fields) => {
      let args: Vec<Sexp> = match s {
        Sexp::List(items) => items.get(1..)?.to_vec(),
        Sexp::Atom(_) => Vec::new(),
        Sexp::Str(_) => return None,
      };
      if args.len() != fields.len() {
        return None;
      }
      PactValue::Object(Arc::new(Object::from_fields(
        fields
          .iter()
          .zip(&args)
          .map(|((k, t), a)| Some((Field(k.clone()), sexp_value(t, a)?)))
          .collect::<Option<Vec<_>>>()?,
      )))
    },
    Ty::ModRef(ifaces) => PactValue::ModRef(Arc::new(kda_pact_value::ModRef {
      module: kda_pact_value::ModuleName::parse(s.as_str()?)?,
      implements: ifaces.clone(),
    })),
    Ty::Guard => return None,
  })
}

#[cfg(test)]
mod tests {
  use kda_pact_num::Integer;

  use super::*;
  use crate::smt::sexp::parse_sexp;

  #[test]
  fn parses_positive_and_overflow_ff_literals() {
    assert_eq!(parse_ff_literal("#f42m17"), Some((Integer::from(8), Integer::from(17))));
    assert_eq!(parse_ff_literal("#f0m17"), Some((Integer::ZERO, Integer::from(17))));
    assert_eq!(parse_ff_literal("#f17m17"), Some((Integer::ZERO, Integer::from(17))));
  }

  #[test]
  fn parses_negative_ff_literals_normalized_mod_p() {
    assert_eq!(
      parse_ff_literal("#f-1m17"),
      Some((Integer::from(16), Integer::from(17)))
    );
    assert_eq!(
      parse_ff_literal("#f-18m17"),
      Some((Integer::from(16), Integer::from(17)))
    );
    assert_eq!(parse_ff_literal("#f-17m17"), Some((Integer::ZERO, Integer::from(17))));
  }

  #[test]
  fn parses_legacy_and_bn254_ff_literals() {
    let bn254 = "21888242871839275222246405745257275088548364400416034343698204186575808495617";
    let Some(p) = Integer::parse(bn254) else {
      panic!("valid BN254 prime");
    };
    let expected = &p - &Integer::ONE;
    assert_eq!(parse_ff_literal(&format!("#f-1m{bn254}")), Some((expected, p.clone())));
    assert_eq!(
      parse_ff_literal("(as ff5 (_ FiniteField 17))"),
      Some((Integer::from(5), Integer::from(17)))
    );
    let Some(sexp) = parse_sexp("#f-1m17") else {
      panic!("valid sexp");
    };
    assert_eq!(sexp.as_field_elem(&Integer::from(17)), Some(Integer::from(16)));
    assert_eq!(sexp.as_field_elem(&Integer::from(19)), None);
    let Some(int_sexp) = parse_sexp("(- 1)") else {
      panic!("valid int sexp");
    };
    assert_eq!(int_sexp.as_field_elem(&Integer::from(17)), Some(Integer::from(16)));
    assert_eq!(parse_ff_literal("#f1m0"), None);
    assert_eq!(parse_ff_literal("#f1m-5"), None);
    assert_eq!(parse_ff_literal("not-a-field"), None);
    let mut terms = Terms::default();
    let lit = terms.ff(Integer::from(-1), p.clone());
    let empty_model = Model {
      values: HashMap::new(),
      guards: BTreeMap::new(),
      keys: BTreeMap::new(),
    };
    assert_eq!(empty_model.ff(&terms, lit), Some((&p - &Integer::ONE, p)));
  }
}

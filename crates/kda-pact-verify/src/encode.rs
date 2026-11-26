//! Typed properties to terms: over a row's columns for an invariant, over
//! a function's arguments, result and effects for a property.

use std::collections::BTreeMap;

use kda_pact_value::Text;

use crate::arith;
use crate::prop::{Arith, Cmp, Lit, Op, Prop, Ty};
use crate::smt::{Sort, TermId, Terms};
use crate::sym::value::{LEAF, Val, assemble, dec_scaled, sort_of};
use crate::sym::{EnforceRecord, ReadRecord, TableState, WriteRecord};

/// A row's columns, for an invariant.
pub(crate) struct Columns<'a>(pub(crate) &'a BTreeMap<Text, Val>);

/// What a function did, for its properties.
pub(crate) struct Facts {
  /// `module.` prefix of the module's own tables.
  pub(crate) module_prefix: String,
  pub(crate) args: Vec<Val>,
  pub(crate) result: Option<Val>,
  pub(crate) success: TermId,
  pub(crate) governance: TermId,
  pub(crate) reads: Vec<ReadRecord>,
  pub(crate) writes: Vec<WriteRecord>,
  pub(crate) enforced: Vec<EnforceRecord>,
  pub(crate) initial: BTreeMap<Text, TableState>,
  pub(crate) last: BTreeMap<Text, TableState>,
  pub(crate) table_types: BTreeMap<Text, BTreeMap<Text, Ty>>,
}

struct Enc<'a> {
  t: &'a mut Terms,
  columns: Option<&'a BTreeMap<Text, Val>>,
  facts: Option<&'a Facts>,
  vars: BTreeMap<u32, Val>,
  /// Conditions under which the property itself is undefined (a division
  /// by zero, an index out of range).
  partial: Vec<TermId>,
  /// `(name, guard)` of every `authorized-by`, for counterexamples.
  keysets: Vec<(TermId, TermId)>,
}

/// An invariant over a row.
pub(crate) fn invariant(t: &mut Terms, p: &Prop, cols: &Columns<'_>) -> Result<TermId, String> {
  let mut e = Enc {
    t,
    columns: Some(cols.0),
    facts: None,
    vars: BTreeMap::new(),
    partial: Vec::new(),
    keysets: Vec::new(),
  };
  let v = e.enc(p)?;
  Enc::boolean(&v)
}

/// An encoded property: its truth, when it is undefined, and the keysets
/// its `authorized-by`s name.
pub(crate) struct Encoded {
  pub(crate) holds: TermId,
  pub(crate) undefined: TermId,
  pub(crate) keysets: Vec<(TermId, TermId)>,
}

pub(crate) fn property(t: &mut Terms, p: &Prop, facts: &Facts) -> Result<Encoded, String> {
  let mut e = Enc {
    t,
    columns: None,
    facts: Some(facts),
    vars: BTreeMap::new(),
    partial: Vec::new(),
    keysets: Vec::new(),
  };
  let v = e.enc(p)?;
  let holds = Enc::boolean(&v)?;
  let partial = std::mem::take(&mut e.partial);
  let undefined = e.t.or_all(&partial);
  Ok(Encoded {
    holds,
    undefined,
    keysets: e.keysets,
  })
}

/// Whether a stored leaf belongs to a column: is it, or is one of its
/// fields.
fn is_leaf_of(leaf: &str, column: &str) -> bool {
  leaf == column || leaf.strip_prefix(column).is_some_and(|rest| rest.starts_with(LEAF))
}

/// Equality of encoded values.
pub(crate) fn val_eq(t: &mut Terms, lhs: &Val, rhs: &Val) -> Option<TermId> {
  if let (Val::Obj(x), Val::Obj(y)) = (lhs, rhs) {
    if !x.keys().eq(y.keys()) {
      return Some(t.fls());
    }
    let mut parts = Vec::new();
    for ((_, a), (_, b)) in x.iter().zip(y) {
      parts.push(val_eq(t, a, b)?);
    }
    return Some(t.and_all(&parts));
  }
  let (x, y) = (lhs.term()?, rhs.term()?);
  Some(t.eq(x, y))
}

impl Enc<'_> {
  fn boolean(v: &Val) -> Result<TermId, String> {
    if let Val::Bool(t) = v {
      return Ok(*t);
    }
    Err("expected a boolean".to_owned())
  }

  fn int(v: &Val) -> Result<TermId, String> {
    match v {
      Val::Int(t) | Val::Dec(t) | Val::Time(t) => Ok(*t),
      _ => Err("expected a number".to_owned()),
    }
  }

  fn facts(&self) -> Result<&Facts, String> {
    self
      .facts
      .ok_or_else(|| "a property-only form in an invariant".to_owned())
  }

  fn table_key(&self, name: &str) -> Result<Text, String> {
    Ok(Text::from(format!("{}{name}", self.facts()?.module_prefix)))
  }

  fn sum(&mut self, items: Vec<(TermId, TermId)>) -> TermId {
    let mut acc = self.t.small(0);
    let zero = self.t.small(0);
    for (c, v) in items {
      let term = self.t.ite(c, v, zero);
      acc = self.t.add(acc, term);
    }
    acc
  }

  fn writes(&self, table: &str, column: Option<&str>) -> Result<Vec<WriteRecord>, String> {
    Ok(
      self
        .facts()?
        .writes
        .iter()
        .filter(|w| *w.table == *table && column.is_none_or(|c| w.cells.iter().any(|(k, ..)| is_leaf_of(k, c))))
        .cloned()
        .collect(),
    )
  }

  fn enc(&mut self, node: &Prop) -> Result<Val, String> {
    match &node.op {
      Op::Lit(..)
      | Op::Arg(..)
      | Op::Result
      | Op::Var(..)
      | Op::Column(..)
      | Op::Success
      | Op::Abort
      | Op::GovPasses
      | Op::List
      | Op::Object(..)
      | Op::Field(..) => self.enc_value(node),
      Op::Arith(..) | Op::Neg | Op::Abs | Op::ToDec | Op::Round(..) | Op::RoundTo(..) | Op::Cmp(..) => {
        self.enc_number(node)
      },
      Op::And | Op::Or | Op::Implies | Op::Not | Op::Quant { .. } => self.enc_logic(node),
      Op::ListAt
      | Op::StrLength
      | Op::ListLength
      | Op::StrContains
      | Op::ListContains
      | Op::StrConcat
      | Op::ListConcat
      | Op::ObjMerge
      | Op::StrTake
      | Op::StrDrop
      | Op::ListTake
      | Op::ListDrop => self.enc_sequence(node),
      Op::ListReverse
      | Op::ListSort
      | Op::ListDistinct
      | Op::StrToInt
      | Op::AddTime
      | Op::DiffTime
      | Op::AuthorizedBy => self.enc_misc(node),
      Op::TableWritten(..)
      | Op::TableRead(..)
      | Op::ColumnWritten(..)
      | Op::ColumnRead(..)
      | Op::RowRead(..)
      | Op::RowReadCount(..)
      | Op::RowWritten(..)
      | Op::RowWriteCount(..) => self.enc_table(node),
      Op::RowExists(..) | Op::ReadRow(..) | Op::CellDelta(..) | Op::ColumnDelta(..) | Op::RowEnforced(..) => {
        self.enc_rows(node)
      },
    }
  }

  fn enc_value(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::Lit(l) => match l {
        Lit::Int(i) => Val::Int(self.t.int(i.clone())),
        Lit::Dec(d) => Val::Dec(self.t.int(dec_scaled(d))),
        Lit::Str(s) => Val::Str(self.t.str(s)),
        Lit::Bool(b) => Val::Bool(self.t.bool(*b)),
        Lit::Time(m) => Val::Time(self.t.small(*m)),
      },
      Op::Arg(i) => self
        .facts()?
        .args
        .get(*i as usize)
        .cloned()
        .ok_or("argument out of range")?,
      Op::Result => self.facts()?.result.clone().ok_or("no result")?,
      Op::Var(id) => self.vars.get(id).cloned().ok_or("unbound variable")?,
      Op::Column(c) => self
        .columns
        .and_then(|cols| cols.get(c))
        .cloned()
        .ok_or_else(|| format!("no column {c}"))?,
      Op::Success => Val::Bool(self.facts()?.success),
      Op::Abort => {
        let s = self.facts()?.success;
        Val::Bool(self.t.not(s))
      },
      Op::GovPasses => Val::Bool(self.facts()?.governance),
      Op::List => {
        let vals = args(self)?;
        let Ty::List(this) = &node.ty else {
          return Err("list type".to_owned());
        };
        let sort = sort_of(this).ok_or("a list of objects")?;
        let ts: Vec<TermId> = vals
          .iter()
          .map(Val::term)
          .collect::<Option<_>>()
          .ok_or("list element")?;
        Val::List((**this).clone(), self.t.seq_of(sort, &ts))
      },
      Op::Object(names) => {
        let vals = args(self)?;
        Val::Obj(names.iter().cloned().zip(vals).collect())
      },
      Op::Field(f) => {
        let v = args(self)?;
        match &v[0] {
          Val::Obj(fields) => fields.get(f).cloned().ok_or_else(|| format!("no field {f}"))?,
          _ => return Err("field of a non-object".to_owned()),
        }
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_number(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::Arith(op) => {
        let v = args(self)?;
        let (a, b) = (Self::int(&v[0])?, Self::int(&v[1])?);
        let zero = self.t.small(0);
        if node.ty == Ty::Int {
          Val::Int(match op {
            Arith::Add => self.t.add(a, b),
            Arith::Sub => self.t.sub(a, b),
            Arith::Mul => self.t.mul(a, b),
            Arith::Div | Arith::Mod => {
              let z = self.t.eq(b, zero);
              self.partial.push(z);
              if *op == Arith::Div {
                self.t.floor_div(a, b)
              } else {
                self.t.floor_mod(a, b)
              }
            },
          })
        } else {
          Val::Dec(match op {
            Arith::Add => self.t.add(a, b),
            Arith::Sub => self.t.sub(a, b),
            Arith::Mul => arith::dec_mul(self.t, a, b),
            Arith::Div => {
              let z = self.t.eq(b, zero);
              self.partial.push(z);
              arith::dec_div(self.t, a, b)
            },
            Arith::Mod => return Err("decimal mod".to_owned()),
          })
        }
      },
      Op::Neg => {
        let v = args(self)?;
        let x = Self::int(&v[0])?;
        let n = self.t.neg(x);
        Val::of(&node.ty, n)
      },
      Op::Abs => {
        let v = args(self)?;
        let x = Self::int(&v[0])?;
        let n = self.t.abs(x);
        Val::of(&node.ty, n)
      },
      Op::ToDec => {
        let v = args(self)?;
        let x = Self::int(&v[0])?;
        Val::Dec(arith::int_to_dec(self.t, x))
      },
      Op::Round(mode) => {
        let v = args(self)?;
        let x = Self::int(&v[0])?;
        Val::Int(arith::dec_to_int(self.t, x, *mode))
      },
      Op::RoundTo(mode) => {
        let v = args(self)?;
        let (x, places) = (Self::int(&v[0])?, Self::int(&v[1])?);
        Val::Dec(
          arith::dec_round_to(self.t, x, places, *mode)
            .ok_or("rounding to a precision that is not a non-negative literal")?,
        )
      },
      Op::Cmp(c) => {
        let v = args(self)?;
        let r = match c {
          Cmp::Eq | Cmp::Neq => {
            let eq = val_eq(self.t, &v[0], &v[1]).ok_or("comparing values without a sort")?;
            if *c == Cmp::Eq { eq } else { self.t.not(eq) }
          },
          _ => {
            let (a, b) = (v[0].term().ok_or("comparison")?, v[1].term().ok_or("comparison")?);
            if node.args[0].ty == Ty::Str {
              match c {
                Cmp::Lt => self.t.str_lt(a, b),
                Cmp::Le => self.t.str_le(a, b),
                Cmp::Gt => self.t.str_lt(b, a),
                _ => self.t.str_le(b, a),
              }
            } else {
              match c {
                Cmp::Lt => self.t.lt(a, b),
                Cmp::Le => self.t.le(a, b),
                Cmp::Gt => self.t.gt(a, b),
                _ => self.t.ge(a, b),
              }
            }
          },
        };
        Val::Bool(r)
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_logic(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::And | Op::Or | Op::Implies => {
        // Each operand only matters when those before it do not decide, so
        // it is undefined only then.
        let mut reached = self.t.tru();
        let mut vals = Vec::with_capacity(node.args.len());
        for a in &node.args {
          let mark = self.partial.len();
          let v = self.enc(a)?;
          let v = Self::boolean(&v)?;
          for c in &mut self.partial[mark..] {
            *c = self.t.and(reached, *c);
          }
          let continues = if node.op == Op::Or { self.t.not(v) } else { v };
          reached = self.t.and(reached, continues);
          vals.push(v);
        }
        Val::Bool(match node.op {
          Op::And => self.t.and_all(&vals),
          Op::Or => self.t.or_all(&vals),
          _ => self.t.implies(vals[0], vals[1]),
        })
      },
      Op::Not => {
        let v = args(self)?;
        let x = Self::boolean(&v[0])?;
        Val::Bool(self.t.not(x))
      },
      Op::Quant { forall, vars } => {
        let mut bounds = Vec::new();
        for (id, ty) in vars {
          let sort = sort_of(ty).ok_or("quantifying over objects")?;
          let b = self.t.bound(sort);
          bounds.push(b);
          self.vars.insert(*id, Val::of(ty, b));
        }
        let mark = self.partial.len();
        let v = args(self)?;
        let body = Self::boolean(&v[0])?;
        let inner: Vec<TermId> = self.partial.drain(mark..).collect();
        if !inner.is_empty() {
          let any = self.t.or_all(&inner);
          let somewhere = self.t.quant(false, &bounds, any);
          self.partial.push(somewhere);
        }
        Val::Bool(self.t.quant(*forall, &bounds, body))
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_sequence(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::ListAt => {
        let v = args(self)?;
        let (Val::List(_, s), i) = (&v[0], Self::int(&v[1])?) else {
          return Err("at on a non-list".to_owned());
        };
        let len = self.t.seq_len(*s);
        let zero = self.t.small(0);
        let neg = self.t.lt(i, zero);
        let past = self.t.ge(i, len);
        let out = self.t.or(neg, past);
        self.partial.push(out);
        let x = self.t.seq_nth(*s, i);
        Val::of(&node.ty, x)
      },
      Op::StrLength => {
        let v = args(self)?;
        let s = v[0].term().ok_or("length")?;
        Val::Int(self.t.str_len(s))
      },
      Op::ListLength => {
        let v = args(self)?;
        let s = v[0].term().ok_or("length")?;
        Val::Int(self.t.seq_len(s))
      },
      Op::StrContains => {
        let v = args(self)?;
        let (c, x) = (v[0].term().ok_or("contains")?, v[1].term().ok_or("contains")?);
        Val::Bool(self.t.str_contains(c, x))
      },
      Op::ListContains => {
        let v = args(self)?;
        let (c, x) = (v[0].term().ok_or("contains")?, v[1].term().ok_or("contains")?);
        Val::Bool(self.t.seq_contains(c, x))
      },
      Op::StrConcat => {
        let v = args(self)?;
        let (a, b) = (v[0].term().ok_or("concat")?, v[1].term().ok_or("concat")?);
        Val::Str(self.t.str_concat(a, b))
      },
      Op::ListConcat => {
        let v = args(self)?;
        let (Val::List(this, a), Some(b)) = (&v[0], v[1].term()) else {
          return Err("concat".to_owned());
        };
        Val::List(this.clone(), self.t.seq_concat(*a, b))
      },
      Op::ObjMerge => {
        let v = args(self)?;
        let (Val::Obj(a), Val::Obj(b)) = (&v[0], &v[1]) else {
          return Err("merge".to_owned());
        };
        let mut out = b.clone();
        for (k, x) in a {
          out.insert(k.clone(), x.clone());
        }
        Val::Obj(out)
      },
      Op::StrTake | Op::StrDrop | Op::ListTake | Op::ListDrop => {
        let v = args(self)?;
        let (n, s) = (Self::int(&v[0])?, v[1].term().ok_or("take")?);
        let r = match node.op {
          Op::StrTake => arith::str_take(self.t, n, s),
          Op::StrDrop => arith::str_drop(self.t, n, s),
          Op::ListTake => arith::seq_take(self.t, n, s),
          _ => arith::seq_drop(self.t, n, s),
        };
        Val::of(&node.ty, r)
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_misc(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::ListReverse => {
        let v = args(self)?;
        let Val::List(this, s) = &v[0] else {
          return Err("reverse".to_owned());
        };
        let mut items = self.t.seq_elems(*s).ok_or("reverse of a list of unknown length")?;
        items.reverse();
        let sort = sort_of(this).ok_or("reverse")?;
        Val::List(this.clone(), self.t.seq_of(sort, &items))
      },
      Op::ListSort | Op::ListDistinct => {
        let v = args(self)?;
        let Val::List(this, s) = &v[0] else {
          return Err("sort".to_owned());
        };
        let items = self
          .t
          .seq_elems(*s)
          .ok_or("sort or distinct of a list of unknown length")?;
        let sort = sort_of(this).ok_or("sort")?;
        let r = if node.op == Op::ListDistinct {
          arith::distinct_seq(self.t, sort, &items)
        } else {
          let sorted = arith::sort_terms(self.t, items, *this == Ty::Str);
          self.t.seq_of(sort, &sorted)
        };
        Val::List(this.clone(), r)
      },
      Op::StrToInt => {
        let v = args(self)?;
        let s = v[0].term().ok_or("str-to-int")?;
        let n = self.t.str_to_int(s);
        let zero = self.t.small(0);
        let bad = self.t.lt(n, zero);
        self.partial.push(bad);
        Val::Int(n)
      },
      Op::AddTime => {
        let v = args(self)?;
        let (time, secs) = (Self::int(&v[0])?, Self::int(&v[1])?);
        let million = self.t.small(1_000_000);
        let micros = if node.args[1].ty == Ty::Int {
          self.t.mul(secs, million)
        } else {
          let scaled = self.t.mul(secs, million);
          let s = arith::scale(self.t);
          let exact = self.t.rem(scaled, s);
          let zero = self.t.small(0);
          let inexact = self.t.eq(exact, zero);
          let inexact = self.t.not(inexact);
          self.partial.push(inexact);
          self.t.div(scaled, s)
        };
        Val::Time(self.t.add(time, micros))
      },
      Op::DiffTime => {
        let v = args(self)?;
        let (later, earlier) = (Self::int(&v[0])?, Self::int(&v[1])?);
        let d = self.t.sub(later, earlier);
        let f = self
          .t
          .int(kda_pact_num::Integer::ten_pow(crate::sym::value::DEC_PLACES - 6));
        Val::Dec(self.t.mul(d, f))
      },
      Op::AuthorizedBy => {
        let v = args(self)?;
        let name = v[0].term().ok_or("keyset name")?;
        let f = self.t.declare("keyset", vec![Sort::Str], Sort::Guard);
        let g = self.t.app(f, vec![name]);
        let pf = self.t.declare("passes", vec![Sort::Guard], Sort::Bool);
        self.keysets.push((name, g));
        Val::Bool(self.t.app(pf, vec![g]))
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_table(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::TableWritten(tn) | Op::TableRead(tn) => {
        let key = self.table_key(tn)?;
        let guards: Vec<TermId> = if matches!(node.op, Op::TableWritten(_)) {
          self.writes(&key, None)?.iter().map(|w| w.guard).collect()
        } else {
          self
            .facts()?
            .reads
            .iter()
            .filter(|r| r.table == key)
            .map(|r| r.guard)
            .collect()
        };
        Val::Bool(self.t.or_all(&guards))
      },
      Op::ColumnWritten(tn, c) => {
        let key = self.table_key(tn)?;
        let guards: Vec<TermId> = self.writes(&key, Some(c))?.iter().map(|w| w.guard).collect();
        Val::Bool(self.t.or_all(&guards))
      },
      Op::ColumnRead(tn, c) => {
        let key = self.table_key(tn)?;
        let guards: Vec<TermId> = self
          .facts()?
          .reads
          .iter()
          .filter(|r| r.table == key && r.columns.as_ref().is_none_or(|cs| cs.contains(c)))
          .map(|r| r.guard)
          .collect();
        Val::Bool(self.t.or_all(&guards))
      },
      Op::RowRead(tn) | Op::RowReadCount(tn) | Op::RowWritten(tn) | Op::RowWriteCount(tn) => {
        let v = args(self)?;
        let k = v[0].term().ok_or("row key")?;
        let key = self.table_key(tn)?;
        let events: Vec<(TermId, TermId)> = match node.op {
          Op::RowRead(_) | Op::RowReadCount(_) => self
            .facts()?
            .reads
            .iter()
            .filter(|r| r.table == key)
            .map(|r| (r.guard, r.key))
            .collect(),
          _ => self.writes(&key, None)?.iter().map(|w| (w.guard, w.key)).collect(),
        };
        let mut conds = Vec::new();
        for (g, rk) in events {
          let same = self.t.eq(rk, k);
          conds.push(self.t.and(g, same));
        }
        if matches!(node.op, Op::RowRead(_) | Op::RowWritten(_)) {
          Val::Bool(self.t.or_all(&conds))
        } else {
          let one = self.t.small(1);
          let items = conds.into_iter().map(|c| (c, one)).collect();
          Val::Int(self.sum(items))
        }
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }

  fn enc_rows(&mut self, node: &Prop) -> Result<Val, String> {
    let args = |this: &mut Self| -> Result<Vec<Val>, String> { node.args.iter().map(|a| this.enc(a)).collect() };
    Ok(match &node.op {
      Op::RowExists(tn, after) | Op::ReadRow(tn, after) => {
        let v = args(self)?;
        let k = v[0].term().ok_or("row key")?;
        let key = self.table_key(tn)?;
        let facts = self.facts()?;
        let state = if *after {
          facts.last.get(&key)
        } else {
          facts.initial.get(&key)
        };
        let state = state.cloned().ok_or_else(|| format!("table {tn} has no state"))?;
        if matches!(node.op, Op::RowExists(..)) {
          Val::Bool(self.t.select(state.exists, k))
        } else {
          let types = facts.table_types.get(&key).cloned().unwrap_or_default();
          let mut row = BTreeMap::new();
          for (c, ty) in types {
            let v = assemble(&c, &ty, &mut |leaf| self.t.select(state.cols[leaf], k));
            row.insert(c, v);
          }
          Val::Obj(row)
        }
      },
      Op::CellDelta(tn, c) | Op::ColumnDelta(tn, c) => {
        let v = args(self)?;
        let key = self.table_key(tn)?;
        let mut items = Vec::new();
        for w in self.writes(&key, Some(c))? {
          let Some((_, new, prev)) = w.cells.iter().find(|(k, ..)| **k == **c) else {
            continue;
          };
          let delta = self.t.sub(*new, *prev);
          let cond = match v.first().and_then(Val::term) {
            Some(k) => {
              let same = self.t.eq(w.key, k);
              self.t.and(w.guard, same)
            },
            None => w.guard,
          };
          items.push((cond, delta));
        }
        Val::of(&node.ty, self.sum(items))
      },
      Op::RowEnforced(tn, c) => {
        let v = args(self)?;
        let k = v[0].term().ok_or("row key")?;
        let key = self.table_key(tn)?;
        let records = self.facts()?.enforced.clone();
        let mut parts = Vec::new();
        for this in records {
          for pv in &this.prov {
            if pv.table == key && pv.column == *c {
              let same = self.t.eq(pv.key, k);
              parts.push(self.t.and_all(&[this.guard, pv.cond, pv.clean, same]));
            }
          }
        }
        Val::Bool(self.t.or_all(&parts))
      },
      _ => return Err(format!("{:?} is not encoded here", node.op)),
    })
  }
}

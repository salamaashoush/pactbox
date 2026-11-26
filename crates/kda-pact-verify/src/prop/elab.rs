//! Elaboration: names resolved, `defproperty` inlined, table and column
//! quantifiers expanded, every node typed. Messages follow Pact 4's
//! (`in <expr>, <message>`), which users of existing models know.

use std::collections::BTreeMap;

use kda_pact_num::Integer;
use kda_pact_value::{PactValue, Text, Time};

use super::{Arith, Binder, Cmp, DefProperty, Lit, Op, Pre, PreKind, Prop, QTy, Rounding, Ty};

/// Why a property could not be elaborated.
#[derive(Clone, Debug)]
pub(crate) struct ElabError {
  pub(crate) message: String,
  /// The property is well formed but uses something this verifier does
  /// not encode.
  pub(crate) unsupported: bool,
}

type Result<T> = std::result::Result<T, ElabError>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
  Err(ElabError {
    message: message.into(),
    unsupported: false,
  })
}

fn fail_in<T>(p: &Pre, message: impl std::fmt::Display) -> Result<T> {
  fail(format!("in {p}, {message}"))
}

fn unsupported<T>(p: &Pre, what: &str) -> Result<T> {
  Err(ElabError {
    message: format!("in {p}, {what} is not supported by this verifier"),
    unsupported: true,
  })
}

/// A table's columns with the types properties see.
#[derive(Clone, Debug, Default)]
pub(crate) struct TableColumns {
  pub(crate) columns: BTreeMap<Text, Ty>,
}

/// What names in a property can refer to.
pub(crate) struct Env<'a> {
  /// The function's parameters, in order.
  pub(crate) args: &'a [(Text, Option<Ty>)],
  /// The result type, when `result` is allowed.
  pub(crate) result: Option<Ty>,
  pub(crate) consts: &'a BTreeMap<Text, PactValue>,
  pub(crate) props: &'a BTreeMap<Text, DefProperty>,
  pub(crate) tables: &'a BTreeMap<Text, TableColumns>,
  /// In an invariant: the row's columns.
  pub(crate) columns: Option<&'a BTreeMap<Text, Ty>>,
}

#[derive(Clone)]
enum Bound {
  Var(u32, Ty),
  Table(Text),
  Column(Text),
  /// An inlined `defproperty` argument.
  Prop(Box<Prop>),
}

struct Elab<'a> {
  env: &'a Env<'a>,
  scopes: Vec<(Text, Bound)>,
  next_var: u32,
  inlining: Vec<Text>,
}

/// Elaborates a property that must be a boolean.
pub(crate) fn elaborate(env: &Env<'_>, pre: &Pre) -> Result<Prop> {
  let mut e = Elab {
    env,
    scopes: Vec::new(),
    next_var: 0,
    inlining: Vec::new(),
  };
  let p = e.infer(pre)?;
  Elab::expect(pre, p, &Ty::Bool)
}

/// The property type of a value type, where properties can express it.
pub(crate) fn ty_of(t: &kda_pact_value::Type) -> Option<Ty> {
  use kda_pact_value::{PrimType, Type};
  Some(match t {
    Type::Prim(PrimType::Integer) => Ty::Int,
    Type::Prim(PrimType::Decimal) => Ty::Dec,
    Type::Prim(PrimType::String) => Ty::Str,
    Type::Prim(PrimType::Bool) => Ty::Bool,
    Type::Prim(PrimType::Time) => Ty::Time,
    Type::Prim(PrimType::Guard) => Ty::Guard,
    Type::List(e) => Ty::List(Box::new(ty_of(e)?)),
    Type::Object(s) => Ty::Obj(
      s.fields
        .iter()
        .map(|(k, t)| Some((k.0.clone(), ty_of(t)?)))
        .collect::<Option<_>>()?,
    ),
    Type::ModRef(ifaces) => Ty::ModRef(ifaces.iter().cloned().collect()),
    Type::Prim(PrimType::Unit) | Type::AnyList | Type::AnyObject | Type::Table(_) | Type::CapToken | Type::Any => {
      return None;
    },
  })
}

fn lit_value(v: &PactValue) -> Option<(Op, Ty, Vec<Prop>)> {
  Some(match v {
    PactValue::Integer(i) => (Op::Lit(Lit::Int(i.clone())), Ty::Int, Vec::new()),
    PactValue::Decimal(d) => (Op::Lit(Lit::Dec(d.clone())), Ty::Dec, Vec::new()),
    PactValue::String(s) => (Op::Lit(Lit::Str(s.clone())), Ty::Str, Vec::new()),
    PactValue::Bool(b) => (Op::Lit(Lit::Bool(*b)), Ty::Bool, Vec::new()),
    PactValue::Time(t) => (Op::Lit(Lit::Time(t.micros())), Ty::Time, Vec::new()),
    PactValue::List(items) => {
      let mut props = Vec::new();
      let mut elem = None;
      for i in items.iter() {
        let (op, ty, args) = lit_value(i)?;
        if elem.as_ref().is_some_and(|e| *e != ty) {
          return None;
        }
        elem = Some(ty.clone());
        props.push(Prop {
          op,
          args,
          ty,
          span: kda_pact_ir::Span::default(),
        });
      }
      (Op::List, Ty::List(Box::new(elem?)), props)
    },
    _ => return None,
  })
}

impl Elab<'_> {
  fn node(pre: &Pre, op: Op, args: Vec<Prop>, ty: Ty) -> Prop {
    Prop {
      op,
      args,
      ty,
      span: pre.span.clone(),
    }
  }

  fn expect(pre: &Pre, p: Prop, ty: &Ty) -> Result<Prop> {
    if &p.ty == ty {
      Ok(p)
    } else {
      fail_in(pre, format!("type error: {ty} vs {}", p.ty))
    }
  }

  fn check(&mut self, pre: &Pre, ty: &Ty) -> Result<Prop> {
    let p = self.infer(pre)?;
    Self::expect(pre, p, ty)
  }

  fn lookup(&self, name: &str) -> Option<&Bound> {
    self.scopes.iter().rev().find(|(n, _)| &**n == name).map(|(_, b)| b)
  }

  fn infer(&mut self, pre: &Pre) -> Result<Prop> {
    match &pre.kind {
      PreKind::Int(i) => Ok(Self::node(pre, Op::Lit(Lit::Int(i.clone())), Vec::new(), Ty::Int)),
      PreKind::Dec(d) => Ok(Self::node(pre, Op::Lit(Lit::Dec(d.clone())), Vec::new(), Ty::Dec)),
      PreKind::Str(s) => Ok(Self::node(pre, Op::Lit(Lit::Str(s.clone())), Vec::new(), Ty::Str)),
      PreKind::Bool(b) => Ok(Self::node(pre, Op::Lit(Lit::Bool(*b)), Vec::new(), Ty::Bool)),
      PreKind::List(items) => {
        let props = items.iter().map(|i| self.infer(i)).collect::<Result<Vec<_>>>()?;
        let Some(first) = props.first() else {
          return unsupported(pre, "an empty list literal");
        };
        let elem = first.ty.clone();
        if props.iter().any(|p| p.ty != elem) {
          return fail(format!("unable to make list of a single type from {pre}"));
        }
        Ok(Self::node(pre, Op::List, props, Ty::List(Box::new(elem))))
      },
      PreKind::Object(fields) => {
        let mut sorted: BTreeMap<Text, Prop> = BTreeMap::new();
        for (k, v) in fields {
          let p = self.infer(v)?;
          sorted.insert(k.clone(), p);
        }
        let ty = Ty::Obj(sorted.iter().map(|(k, p)| (k.clone(), p.ty.clone())).collect());
        let names = sorted.keys().cloned().collect();
        Ok(Self::node(pre, Op::Object(names), sorted.into_values().collect(), ty))
      },
      PreKind::Name(n) => self.name(pre, n),
      PreKind::Quant { forall, binders, body } => self.quant(pre, *forall, binders, body),
      PreKind::App(head, args) => self.app(pre, head, args),
    }
  }

  fn name(&mut self, pre: &Pre, n: &str) -> Result<Prop> {
    match n {
      "result" => {
        return match &self.env.result {
          Some(t) => Ok(Self::node(pre, Op::Result, Vec::new(), t.clone())),
          None if self.env.columns.is_some() => Self::not_invariant(pre),
          None => fail("couldn't find property variable result"),
        };
      },
      "abort" | "success" | "governance-passes" => {
        if self.env.columns.is_some() {
          return Self::not_invariant(pre);
        }
        let op = match n {
          "abort" => Op::Abort,
          "success" => Op::Success,
          _ => Op::GovPasses,
        };
        return Ok(Self::node(pre, op, Vec::new(), Ty::Bool));
      },
      _ => {},
    }
    if let Some(b) = self.lookup(n).cloned() {
      return match b {
        Bound::Var(id, t) => Ok(Self::node(pre, Op::Var(id), Vec::new(), t)),
        Bound::Prop(p) => Ok(*p),
        Bound::Table(_) | Bound::Column(_) => fail_in(pre, "a table or column is not a value"),
      };
    }
    if let Some(cols) = self.env.columns
      && let Some(t) = cols.get(n)
    {
      return Ok(Self::node(pre, Op::Column(Text::from(n)), Vec::new(), t.clone()));
    }
    if let Some(i) = self.env.args.iter().rposition(|(a, _)| &**a == n) {
      let Some(t) = self.env.args[i].1.clone() else {
        return Err(ElabError {
          message: format!("couldn't translate argument type of {n}"),
          unsupported: true,
        });
      };
      return Ok(Self::node(
        pre,
        Op::Arg(u32::try_from(i).unwrap_or(u32::MAX)),
        Vec::new(),
        t,
      ));
    }
    if let Some(v) = self.env.consts.get(n)
      && let Some((op, ty, args)) = lit_value(v)
    {
      return Ok(Self::node(pre, op, args, ty));
    }
    if !self.inlining.iter().any(|i| &**i == n)
      && let Some(d) = self.env.props.get(n)
    {
      if !d.params.is_empty() {
        return fail(format!("{n} expects arguments but wasn't provided any"));
      }
      return self.inline(n, d, Vec::new());
    }
    fail(format!("couldn't find property variable {n}"))
  }

  fn not_invariant<T>(pre: &Pre) -> Result<T> {
    fail(format!(
      "encountered a term that's only valid in properties, and not invariants: {pre}"
    ))
  }

  fn inline(&mut self, name: &str, d: &DefProperty, args: Vec<Bound>) -> Result<Prop> {
    let depth = self.scopes.len();
    for (b, a) in d.params.iter().zip(args) {
      self.scopes.push((b.name.clone(), a));
    }
    self.inlining.push(Text::from(name));
    let r = self.infer(&d.body);
    self.inlining.pop();
    self.scopes.truncate(depth);
    r
  }

  fn quant(&mut self, pre: &Pre, forall: bool, binders: &[Binder], body: &Pre) -> Result<Prop> {
    if self.env.columns.is_some() {
      return Self::not_invariant(pre);
    }
    let Some((first, rest)) = binders.split_first() else {
      return self.check(body, &Ty::Bool);
    };
    let inner = |e: &mut Self, bound: Bound| -> Result<Prop> {
      e.scopes.push((first.name.clone(), bound));
      let r = if rest.is_empty() {
        e.check(body, &Ty::Bool)
      } else {
        e.quant(pre, forall, rest, body)
      };
      e.scopes.pop();
      r
    };
    match &first.ty {
      QTy::Ty(t) => {
        let id = self.next_var;
        self.next_var += 1;
        let b = inner(self, Bound::Var(id, t.clone()))?;
        Ok(Self::node(
          pre,
          Op::Quant {
            forall,
            vars: vec![(id, t.clone())],
          },
          vec![b],
          Ty::Bool,
        ))
      },
      QTy::Table => {
        let tables: Vec<Text> = self.env.tables.keys().cloned().collect();
        let mut parts = Vec::new();
        for t in tables {
          parts.push(inner(self, Bound::Table(t))?);
        }
        Ok(Self::node(pre, if forall { Op::And } else { Op::Or }, parts, Ty::Bool))
      },
      QTy::ColumnOf(table) => {
        let table = self.table_name(pre, table)?;
        let columns: Vec<Text> = self.env.tables[&table].columns.keys().cloned().collect();
        let mut parts = Vec::new();
        for c in columns {
          parts.push(inner(self, Bound::Column(c))?);
        }
        Ok(Self::node(pre, if forall { Op::And } else { Op::Or }, parts, Ty::Bool))
      },
    }
  }

  /// A table named by a bare name or a `table` binder.
  fn table_name(&self, pre: &Pre, name: &str) -> Result<Text> {
    if let Some(Bound::Table(t)) = self.lookup(name) {
      return Ok(t.clone());
    }
    if self.env.tables.contains_key(name) {
      return Ok(Text::from(name));
    }
    let _ = pre;
    fail(format!("expected table {name} but it isn't in scope"))
  }

  fn table(&self, pre: &Pre) -> Result<Text> {
    match &pre.kind {
      PreKind::Name(n) | PreKind::Str(n) => self.table_name(pre, n),
      _ => fail(format!("invalid table name: {pre}")),
    }
  }

  fn column(&self, pre: &Pre, table: &str) -> Result<(Text, Ty)> {
    let name = match &pre.kind {
      PreKind::Str(s) => s.clone(),
      PreKind::Name(n) => match self.lookup(n) {
        Some(Bound::Column(c)) => c.clone(),
        _ => return fail(format!("invalid column name: {pre}")),
      },
      _ => return fail(format!("invalid column name: {pre}")),
    };
    match self.env.tables.get(table).and_then(|t| t.columns.get(&name)) {
      Some(t) => Ok((name, t.clone())),
      None => fail(format!("didn't find expected column {name} in table {table}")),
    }
  }

  fn numeric_column(&self, pre: &Pre, col: &Pre, table: &str) -> Result<(Text, Ty)> {
    let (c, t) = self.column(col, table)?;
    if matches!(t, Ty::Int | Ty::Dec) {
      Ok((c, t))
    } else {
      fail_in(pre, "couldn't find column of appropriate (integer / decimal) type")
    }
  }

  fn before_after(pre: &Pre) -> Result<bool> {
    match &pre.kind {
      PreKind::Str(s) if &**s == "before" => Ok(false),
      PreKind::Str(s) if &**s == "after" => Ok(true),
      _ => fail_in(pre, "expected 'before / 'after"),
    }
  }

  fn db(&self, pre: &Pre) -> Result<()> {
    if self.env.columns.is_some() {
      return Self::not_invariant(pre);
    }
    Ok(())
  }

  fn app(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    if let Some(cmp) = Cmp::from_name(head) {
      return self.compare(pre, cmp, args);
    }
    self.app_numeric(pre, head, args)
  }

  fn app_numeric(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    match (head, args) {
      ("+" | "-" | "*" | "/", [a, b]) => self.arith(pre, head, a, b),
      ("-", [a]) => {
        let p = self.infer(a)?;
        if !matches!(p.ty, Ty::Int | Ty::Dec) {
          return fail_in(pre, format!("expected integer or decimal, found {}", p.ty));
        }
        let ty = p.ty.clone();
        Ok(Self::node(pre, Op::Neg, vec![p], ty))
      },
      ("abs", [a]) => {
        let p = self.infer(a)?;
        if !matches!(p.ty, Ty::Int | Ty::Dec) {
          return fail_in(pre, format!("expected integer or decimal, found {}", p.ty));
        }
        let ty = p.ty.clone();
        Ok(Self::node(pre, Op::Abs, vec![p], ty))
      },
      ("mod", [a, b]) => {
        let a = self.check(a, &Ty::Int)?;
        let b = self.check(b, &Ty::Int)?;
        Ok(Self::node(pre, Op::Arith(Arith::Mod), vec![a, b], Ty::Int))
      },
      ("round" | "ceiling" | "floor", [a]) => {
        let a = self.check(a, &Ty::Dec)?;
        Ok(Self::node(pre, Op::Round(rounding(head)), vec![a], Ty::Int))
      },
      ("round" | "ceiling" | "floor", [a, b]) => {
        let a = self.check(a, &Ty::Dec)?;
        let b = self.check(b, &Ty::Int)?;
        Ok(Self::node(pre, Op::RoundTo(rounding(head)), vec![a, b], Ty::Dec))
      },
      ("dec", [a]) => {
        let a = self.check(a, &Ty::Int)?;
        Ok(Self::node(pre, Op::ToDec, vec![a], Ty::Dec))
      },
      ("and" | "or", [a, b]) => {
        let a = self.check(a, &Ty::Bool)?;
        let b = self.check(b, &Ty::Bool)?;
        let op = if head == "and" { Op::And } else { Op::Or };
        Ok(Self::node(pre, op, vec![a, b], Ty::Bool))
      },
      ("not", [a]) => {
        let a = self.check(a, &Ty::Bool)?;
        Ok(Self::node(pre, Op::Not, vec![a], Ty::Bool))
      },
      ("and" | "or" | "not", _) => fail_in(pre, format!("{head} applied to wrong number of arguments")),
      ("when", [a, b]) => {
        let a = self.check(a, &Ty::Bool)?;
        let b = self.check(b, &Ty::Bool)?;
        Ok(Self::node(pre, Op::Implies, vec![a, b], Ty::Bool))
      },
      ("and?" | "or?", [f, g, x]) => {
        let (PreKind::App(fh, fa), PreKind::App(gh, ga)) = (&f.kind, &g.kind) else {
          return unsupported(pre, head);
        };
        let call = |h: &Text, a: &Vec<Pre>, span| Pre {
          kind: PreKind::App(h.clone(), a.iter().cloned().chain(std::iter::once(x.clone())).collect()),
          span,
        };
        let joined = Pre {
          kind: PreKind::App(
            Text::from(if head == "and?" { "and" } else { "or" }),
            vec![call(fh, fa, f.span.clone()), call(gh, ga, g.span.clone())],
          ),
          span: pre.span.clone(),
        };
        self.infer(&joined)
      },
      _ => self.app_collection(pre, head, args),
    }
  }

  fn app_collection(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    match (head, args) {
      ("at", [k, c]) => self.at(pre, k, c),
      ("length", [a]) => {
        let p = self.infer(a)?;
        match &p.ty {
          Ty::Str => Ok(Self::node(pre, Op::StrLength, vec![p], Ty::Int)),
          Ty::List(_) => Ok(Self::node(pre, Op::ListLength, vec![p], Ty::Int)),
          Ty::Obj(fields) => {
            let n = Integer::from(i64::try_from(fields.len()).unwrap_or(i64::MAX));
            Ok(Self::node(pre, Op::Lit(Lit::Int(n)), Vec::new(), Ty::Int))
          },
          _ => fail_in(pre, "expected string or list argument to length"),
        }
      },
      ("contains", [x, c]) => {
        let cp = self.infer(c)?;
        match &cp.ty {
          Ty::Str => {
            let xp = self.check(x, &Ty::Str)?;
            Ok(Self::node(pre, Op::StrContains, vec![cp, xp], Ty::Bool))
          },
          Ty::List(e) => {
            let e = (**e).clone();
            let xp = self.check(x, &e)?;
            Ok(Self::node(pre, Op::ListContains, vec![cp, xp], Ty::Bool))
          },
          Ty::Obj(fields) => match &x.kind {
            PreKind::Str(k) => {
              let has = fields.contains_key(k);
              Ok(Self::node(pre, Op::Lit(Lit::Bool(has)), Vec::new(), Ty::Bool))
            },
            _ => fail_in(pre, "expected string literal"),
          },
          _ => fail_in(pre, "expected string or list argument to contains"),
        }
      },
      ("take" | "drop", [n, c]) => self.take_drop(pre, head, n, c),
      ("reverse", [a]) => {
        let p = self.infer(a)?;
        if !matches!(p.ty, Ty::List(_)) {
          return fail_in(pre, "expected list argument");
        }
        let ty = p.ty.clone();
        Ok(Self::node(pre, Op::ListReverse, vec![p], ty))
      },
      ("sort" | "distinct", [a]) => {
        let p = self.infer(a)?;
        let Ty::List(e) = &p.ty else {
          return fail_in(pre, "expected list argument");
        };
        if head == "sort" && !matches!(**e, Ty::Int | Ty::Dec | Ty::Time | Ty::Str) {
          return unsupported(pre, "`sort` of a list of this type");
        }
        let ty = p.ty.clone();
        let op = if head == "sort" { Op::ListSort } else { Op::ListDistinct };
        Ok(Self::node(pre, op, vec![p], ty))
      },
      ("str-to-int", [a]) => {
        let a = self.check(a, &Ty::Str)?;
        Ok(Self::node(pre, Op::StrToInt, vec![a], Ty::Int))
      },
      ("add-time", [t, s]) => {
        let tp = self.check(t, &Ty::Time)?;
        let sp = self.infer(s)?;
        if !matches!(sp.ty, Ty::Int | Ty::Dec) {
          return fail_in(s, format!("expected integer or decimal, found {}", sp.ty));
        }
        Ok(Self::node(pre, Op::AddTime, vec![tp, sp], Ty::Time))
      },
      ("diff-time", [a, b]) => {
        if self.env.columns.is_some() {
          return Self::not_invariant(pre);
        }
        let a = self.check(a, &Ty::Time)?;
        let b = self.check(b, &Ty::Time)?;
        Ok(Self::node(pre, Op::DiffTime, vec![a, b], Ty::Dec))
      },
      ("time", [s]) => match &s.kind {
        PreKind::Str(text) => match Time::parse(kda_pact_value::time::ISO_FORMAT, text) {
          Some(t) => Ok(Self::node(pre, Op::Lit(Lit::Time(t.micros())), Vec::new(), Ty::Time)),
          None => fail_in(pre, "invalid time literal"),
        },
        _ => unsupported(pre, "a non-literal `time`"),
      },
      _ => self.app_table(pre, head, args),
    }
  }

  fn app_table(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    match (head, args) {
      ("table-written" | "table-read", [t]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let op = if head == "table-written" {
          Op::TableWritten(t)
        } else {
          Op::TableRead(t)
        };
        Ok(Self::node(pre, op, Vec::new(), Ty::Bool))
      },
      ("column-written" | "column-read", [t, c]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let (c, _) = self.column(c, &t)?;
        let op = if head == "column-written" {
          Op::ColumnWritten(t, c)
        } else {
          Op::ColumnRead(t, c)
        };
        Ok(Self::node(pre, op, Vec::new(), Ty::Bool))
      },
      ("row-read" | "row-written" | "row-read-count" | "row-write-count", [t, k]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let k = self.check(k, &Ty::Str)?;
        let (op, ty) = match head {
          "row-read" => (Op::RowRead(t), Ty::Bool),
          "row-written" => (Op::RowWritten(t), Ty::Bool),
          "row-read-count" => (Op::RowReadCount(t), Ty::Int),
          _ => (Op::RowWriteCount(t), Ty::Int),
        };
        Ok(Self::node(pre, op, vec![k], ty))
      },
      ("row-exists", [t, k, ba]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let k = self.check(k, &Ty::Str)?;
        let after = Self::before_after(ba)?;
        Ok(Self::node(pre, Op::RowExists(t, after), vec![k], Ty::Bool))
      },
      ("read", [t, k, ba]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let k = self.check(k, &Ty::Str)?;
        let after = Self::before_after(ba)?;
        let ty = Ty::Obj(self.env.tables[&t].columns.clone());
        Ok(Self::node(pre, Op::ReadRow(t, after), vec![k], ty))
      },
      ("cell-delta", [t, c, k]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let (c, ty) = self.numeric_column(pre, c, &t)?;
        let k = self.check(k, &Ty::Str)?;
        Ok(Self::node(pre, Op::CellDelta(t, c), vec![k], ty))
      },
      ("column-delta", [t, c]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let (c, ty) = self.numeric_column(pre, c, &t)?;
        Ok(Self::node(pre, Op::ColumnDelta(t, c), Vec::new(), ty))
      },
      ("authorized-by", [k]) => {
        self.db(pre)?;
        let k = self.check(k, &Ty::Str)?;
        Ok(Self::node(pre, Op::AuthorizedBy, vec![k], Ty::Bool))
      },
      ("row-enforced", [t, c, k]) => {
        self.db(pre)?;
        let t = self.table(t)?;
        let (c, ty) = self.column(c, &t)?;
        if ty != Ty::Guard {
          return fail_in(
            pre,
            format!("expected column {c} in table {t} to have type guard, instead found {ty}"),
          );
        }
        let k = self.check(k, &Ty::Str)?;
        Ok(Self::node(pre, Op::RowEnforced(t, c), vec![k], Ty::Bool))
      },
      (
        "^" | "log" | "ln" | "exp" | "sqrt" | "&" | "|" | "xor" | "shift" | "~" | "hash" | "hash-keccak256" | "map"
        | "filter" | "fold" | "enumerate" | "make-list" | "is-principal" | "typeof-principal" | "typeof" | "where"
        | "constantly" | "compose" | "identity" | "str-to-int",
        _,
      ) => self.fold_native(pre, head, args),
      _ => self.app_other(pre, head, args),
    }
  }

  /// `take` and `drop` of a string, a list, or an object's fields.
  fn take_drop(&mut self, pre: &Pre, head: &str, n: &Pre, c: &Pre) -> Result<Prop> {
    let cp = self.infer(c)?;
    match &cp.ty {
      Ty::Str | Ty::List(_) => {
        let np = self.check(n, &Ty::Int)?;
        let op = match (head, &cp.ty) {
          ("take", Ty::Str) => Op::StrTake,
          ("drop", Ty::Str) => Op::StrDrop,
          ("take", _) => Op::ListTake,
          _ => Op::ListDrop,
        };
        let ty = cp.ty.clone();
        Ok(Self::node(pre, op, vec![np, cp], ty))
      },
      Ty::Obj(fields) => {
        let PreKind::List(keys) = &n.kind else {
          return fail_in(
            pre,
            format!("In properties, `{head}` on objects requires a list of literal keys"),
          );
        };
        let mut names = Vec::new();
        for k in keys {
          let PreKind::Str(s) = &k.kind else {
            return fail_in(
              pre,
              format!("In properties, `{head}` on objects requires a list of literal keys"),
            );
          };
          names.push(s.clone());
        }
        let fields = fields.clone();
        let kept: Vec<Text> = fields
          .keys()
          .filter(|f| names.contains(f) == (head == "take"))
          .cloned()
          .collect();
        let mut parts = Vec::new();
        let mut tys = BTreeMap::new();
        for f in &kept {
          let t = fields[f].clone();
          tys.insert(f.clone(), t.clone());
          parts.push(Self::node(pre, Op::Field(f.clone()), vec![cp.clone()], t));
        }
        Ok(Self::node(pre, Op::Object(kept), parts, Ty::Obj(tys)))
      },
      _ => fail_in(pre, format!("`{head}` works on only lists and objects")),
    }
  }

  fn app_other(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    if !self.inlining.iter().any(|i| &**i == head)
      && let Some(d) = self.env.props.get(head)
    {
      return self.apply_prop(pre, head, d, args);
    }
    fail_in(pre, format!("couldn't find property named {head}"))
  }

  /// A native in a property, computed by the VM when every argument is a
  /// literal.
  fn fold_native(&mut self, pre: &Pre, head: &str, args: &[Pre]) -> Result<Prop> {
    let Some(b) = kda_pact_ir::Builtin::from_name(head) else {
      return unsupported(pre, &format!("`{head}`"));
    };
    let mut values = Vec::new();
    for a in args {
      let p = self.infer(a)?;
      match literal_of(&p) {
        Some(v) => values.push(v),
        None => return unsupported(pre, &format!("`{head}` of arguments that are not literals")),
      }
    }
    let b = b.for_arity(values.len());
    match crate::sym::concrete::run(b, &values) {
      crate::sym::concrete::Ran::Value(v) => match lit_value(&v) {
        Some((op, ty, args)) => Ok(Self::node(pre, op, args, ty)),
        None => unsupported(pre, &format!("the value of `{head}` here")),
      },
      crate::sym::concrete::Ran::Failed(_) => fail_in(pre, format!("`{head}` fails on these arguments")),
    }
  }

  fn apply_prop(&mut self, pre: &Pre, head: &str, d: &DefProperty, args: &[Pre]) -> Result<Prop> {
    if d.params.len() != args.len() || args.is_empty() {
      return fail_in(pre, "wrong number of arguments");
    }
    let mut bound = Vec::new();
    for (b, a) in d.params.iter().zip(args) {
      bound.push(match &b.ty {
        QTy::Ty(t) => Bound::Prop(Box::new(self.check(a, t)?)),
        QTy::Table => Bound::Table(self.table(a)?),
        QTy::ColumnOf(_) => match &a.kind {
          PreKind::Str(c) => Bound::Column(c.clone()),
          _ => return fail(format!("invalid column name: {a}")),
        },
      });
    }
    self.inline(head, d, bound)
  }

  fn compare(&mut self, pre: &Pre, cmp: Cmp, args: &[Pre]) -> Result<Prop> {
    let [a, b] = args else {
      return fail_in(pre, "comparison applied to wrong number of arguments");
    };
    let empty = |p: &Pre| matches!(&p.kind, PreKind::List(items) if items.is_empty());
    let (a, b) = if empty(a) && !empty(b) {
      let b = self.infer(b)?;
      (Self::node(a, Op::List, Vec::new(), b.ty.clone()), b)
    } else if empty(b) && !empty(a) {
      let a = self.infer(a)?;
      let ty = a.ty.clone();
      (a, Self::node(b, Op::List, Vec::new(), ty))
    } else {
      (self.infer(a)?, self.infer(b)?)
    };
    if matches!(a.op, Op::List) && a.args.is_empty() && !matches!(a.ty, Ty::List(_)) {
      return fail_in(pre, format!("type error: [] vs {}", a.ty));
    }
    let eq_only = |nouns: &str| -> Result<Prop> {
      fail_in(
        pre,
        format!("{nouns} only support equality (=) / inequality (!=) checks"),
      )
    };
    if a.ty != b.ty {
      return fail_in(pre, format!("type error: {} vs {}", a.ty, b.ty));
    }
    let ordered = matches!(cmp, Cmp::Lt | Cmp::Le | Cmp::Gt | Cmp::Ge);
    match &a.ty {
      Ty::Guard if ordered => eq_only("guards"),
      Ty::List(_) if ordered => eq_only("lists"),
      Ty::Obj(_) if ordered => eq_only("objects"),
      Ty::Bool if ordered => fail_in(pre, "type error: booleans cannot be ordered"),
      _ => Ok(Self::node(pre, Op::Cmp(cmp), vec![a, b], Ty::Bool)),
    }
  }

  fn arith(&mut self, pre: &Pre, head: &str, a: &Pre, b: &Pre) -> Result<Prop> {
    let a = self.infer(a)?;
    let b = self.infer(b)?;
    let op = match head {
      "+" => Arith::Add,
      "-" => Arith::Sub,
      "*" => Arith::Mul,
      _ => Arith::Div,
    };
    let widen = |p: Prop| -> Prop {
      if p.ty == Ty::Int {
        let span = p.span.clone();
        Prop {
          op: Op::ToDec,
          args: vec![p],
          ty: Ty::Dec,
          span,
        }
      } else {
        p
      }
    };
    match (&a.ty, &b.ty) {
      (Ty::Int, Ty::Int) => Ok(Self::node(pre, Op::Arith(op), vec![a, b], Ty::Int)),
      (Ty::Dec | Ty::Int, Ty::Dec | Ty::Int) => Ok(Self::node(pre, Op::Arith(op), vec![widen(a), widen(b)], Ty::Dec)),
      (Ty::Str, Ty::Str) if op == Arith::Add => Ok(Self::node(pre, Op::StrConcat, vec![a, b], Ty::Str)),
      (Ty::List(x), Ty::List(y)) if op == Arith::Add => {
        if x != y {
          return fail_in(pre, "can only concat lists of the same type");
        }
        let ty = a.ty.clone();
        Ok(Self::node(pre, Op::ListConcat, vec![a, b], ty))
      },
      (Ty::Obj(x), Ty::Obj(y)) if op == Arith::Add => {
        let mut fields = y.clone();
        for (k, t) in x {
          fields.insert(k.clone(), t.clone());
        }
        Ok(Self::node(pre, Op::ObjMerge, vec![a, b], Ty::Obj(fields)))
      },
      _ => fail_in(
        pre,
        format!("unexpected argument types for ({head}): {} and {}", a.ty, b.ty),
      ),
    }
  }

  fn at(&mut self, pre: &Pre, k: &Pre, c: &Pre) -> Result<Prop> {
    let cp = self.infer(c)?;
    match (&cp.ty, &k.kind) {
      (Ty::Obj(fields), PreKind::Str(key)) => match fields.get(key) {
        Some(t) => {
          let t = t.clone();
          Ok(Self::node(pre, Op::Field(key.clone()), vec![cp], t))
        },
        None => fail_in(pre, format!("could not find expected key {key:?}")),
      },
      (Ty::List(e), _) => {
        let e = (**e).clone();
        let kp = self.check(k, &Ty::Int)?;
        Ok(Self::node(pre, Op::ListAt, vec![cp, kp], e))
      },
      (t, _) => fail_in(
        pre,
        format!("expected object or list (with key {k}) but found type {t}"),
      ),
    }
  }
}

/// A literal property as a value.
fn literal_of(p: &Prop) -> Option<PactValue> {
  Some(match &p.op {
    Op::Lit(Lit::Int(i)) => PactValue::Integer(i.clone()),
    Op::Lit(Lit::Dec(d)) => PactValue::Decimal(d.clone()),
    Op::Lit(Lit::Str(s)) => PactValue::String(s.clone()),
    Op::Lit(Lit::Bool(b)) => PactValue::Bool(*b),
    Op::Lit(Lit::Time(t)) => PactValue::Time(Time::from_micros(*t)),
    Op::List => PactValue::List(p.args.iter().map(literal_of).collect::<Option<Vec<_>>>()?.into()),
    _ => return None,
  })
}

fn rounding(name: &str) -> Rounding {
  match name {
    "round" => Rounding::Round,
    "ceiling" => Rounding::Ceiling,
    _ => Rounding::Floor,
  }
}

//! Natives over symbolic values, with the VM's failure conditions. A
//! native the encoding cannot express exactly stops the analysis rather
//! than standing in a constant.

use std::collections::BTreeMap;
use std::rc::Rc;

use kda_pact_ir::{Builtin, Span};
use kda_pact_num::Integer;
use kda_pact_value::Text;

use super::db::WriteKind;
use super::value::{Closure, Val, dec_unscaled, sort_of};
use super::{EventKind, R, Sym, concrete, stop};
use crate::arith;
use crate::prop::{Rounding, Ty};
use crate::smt::{Sort, TermId};

impl Sym<'_> {
  fn int_term(&mut self, span: &Span, v: Val) -> R<TermId> {
    match self.coerce(span, v, &Ty::Int)? {
      Val::Int(t) => Ok(t),
      _ => stop(span, "expected an integer"),
    }
  }

  fn str_term(&mut self, span: &Span, v: Val) -> R<TermId> {
    match self.coerce(span, v, &Ty::Str)? {
      Val::Str(t) => Ok(t),
      _ => stop(span, "expected a string"),
    }
  }

  fn dec_term(&mut self, span: &Span, v: Val) -> R<TermId> {
    match self.coerce(span, v, &Ty::Dec)? {
      Val::Dec(t) => Ok(t),
      _ => stop(span, "expected a decimal"),
    }
  }

  /// The elements of a list whose length is known.
  pub(crate) fn elems(&self, v: &Val) -> Option<Vec<Val>> {
    match v {
      Val::Tuple(items) => Some(items.clone()),
      Val::List(e, s) => Some(self.t.seq_elems(*s)?.into_iter().map(|t| Val::of(e, t)).collect()),
      _ => None,
    }
  }

  /// Two numbers made the same kind, as the VM's arithmetic does: an
  /// integer meeting a decimal is widened.
  fn numbers(&mut self, span: &Span, a: Val, b: Val) -> R<Option<(bool, TermId, TermId)>> {
    let (a, b) = match (&a, &b) {
      (Val::Msg { .. }, Val::Msg { .. }) => return stop(span, "arithmetic on message values of unknown type"),
      (Val::Msg { .. }, other) => {
        let t = other.ty().unwrap_or(Ty::Int);
        (self.coerce(span, a, &t)?, b)
      },
      (other, Val::Msg { .. }) => {
        let t = other.ty().unwrap_or(Ty::Int);
        let b = self.coerce(span, b.clone(), &t)?;
        (a, b)
      },
      _ => (a, b),
    };
    Ok(match (a, b) {
      (Val::Int(x), Val::Int(y)) => Some((false, x, y)),
      (Val::Dec(x), Val::Dec(y)) => Some((true, x, y)),
      (Val::Int(x), Val::Dec(y)) => Some((true, arith::int_to_dec(&mut self.t, x), y)),
      (Val::Dec(x), Val::Int(y)) => {
        let y = arith::int_to_dec(&mut self.t, y);
        Some((true, x, y))
      },
      _ => None,
    })
  }

  fn type_error(&mut self) -> Val {
    self.fail(true);
    Val::Unit
  }

  pub(crate) fn native(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let native = native.for_arity(args.len());
    if args.len() < native.arity() && !matches!(native, Builtin::ReadMsgDefault) {
      return Ok(Val::Closure(Rc::new(Closure::Native { builtin: native, args })));
    }
    let saved = args.clone();
    match self.dispatch(span, native, args) {
      Err(stop) => match self.run_known(native, &saved) {
        Some(v) => Ok(v),
        None => self.abstracted(span, native, &saved).unwrap_or(Err(stop)),
      },
      ok => ok,
    }
  }

  /// `str-to-int` in a base not known statically, of a known string: one
  /// case per base the VM accepts, each computed by the VM.
  fn str_to_int_base(&mut self, span: &Span, args: &[Val]) -> R<Val> {
    let [base, s] = args else {
      return stop(span, "`str-to-int` applied to the wrong number of arguments");
    };
    let Some(text) = self.known(s) else {
      return stop(span, "`str-to-int` in a base of a string not known statically");
    };
    let Val::Int(base) = base.clone() else {
      return Ok(self.type_error());
    };
    let mut value = self.t.small(0);
    let mut valid = Vec::new();
    for b in (2..=16).chain(std::iter::once(64)) {
      let n = kda_pact_num::Integer::from(b);
      let is = {
        let lit = self.t.int(n.clone());
        self.t.eq(base, lit)
      };
      if let concrete::Ran::Value(kda_pact_value::PactValue::Integer(r)) = &concrete::run(
        Builtin::StrToIntBase,
        &[kda_pact_value::PactValue::Integer(n), text.clone()],
      ) {
        let r = self.t.int(r.clone());
        value = self.t.ite(is, r, value);
        valid.push(is);
      }
    }
    let ok = self.t.or_all(&valid);
    let bad = self.t.not(ok);
    self.fail_if(bad, true);
    Ok(Val::Int(value))
  }

  /// `sort` and `distinct` of a list whose length is known.
  fn reorder(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let Some(Val::List(e, s)) = args.into_iter().next() else {
      return stop(span, format!("`{}` of this value", native.name()));
    };
    let Some(items) = self.t.seq_elems(s) else {
      return stop(span, format!("`{}` of a list of unknown length", native.name()));
    };
    let sort = sort_of(&e).unwrap_or(Sort::Bool);
    if native == Builtin::Distinct {
      return Ok(Val::List(e, arith::distinct_seq(&mut self.t, sort, &items)));
    }
    if !matches!(e, Ty::Int | Ty::Dec | Ty::Time | Ty::Str) {
      return stop(span, "`sort` of a list of this type");
    }
    let sorted = arith::sort_terms(&mut self.t, items, e == Ty::Str);
    Ok(Val::List(e, self.t.seq_of(sort, &sorted)))
  }

  /// A deterministic native on arguments the encoding cannot compute it
  /// on, as an uninterpreted function of them: sound, as the native's
  /// result depends on its arguments alone.
  fn abstracted(&mut self, span: &Span, native: Builtin, args: &[Val]) -> Option<R<Val>> {
    let [a] = args else { return None };
    let (Some(ty), Some(x)) = (a.ty(), a.term()) else {
      return None;
    };
    let sort = sort_of(&ty)?;
    let (name, result) = match native {
      Builtin::Hash => ("hash", Ty::Str),
      Builtin::IsPrincipal => {
        if let crate::smt::term::Node::App(f, _) = self.t.node(x)
          && self.t.fun(*f).name == "principal"
        {
          return Some(Ok(Val::Bool(self.t.tru())));
        }
        ("is_principal", Ty::Bool)
      },
      Builtin::TypeOfPrincipal => ("typeof_principal", Ty::Str),
      _ => return None,
    };
    let rs = sort_of(&result)?;
    let uf = crate::smt::term::sanitize(&format!("{name}__{}", crate::smt::print_sort(&sort)));
    let f = self.t.declare(&uf, vec![sort], rs);
    let _ = span;
    Some(Ok(Val::of(&result, self.t.app(f, vec![x]))))
  }

  fn dispatch(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    match native {
      Builtin::Add
      | Builtin::Sub
      | Builtin::Multiply
      | Builtin::Divide
      | Builtin::Mod
      | Builtin::Negate
      | Builtin::Abs
      | Builtin::Not => self.arithmetic(span, native, args),
      Builtin::Eq
      | Builtin::Neq
      | Builtin::Gt
      | Builtin::Geq
      | Builtin::Lt
      | Builtin::Leq
      | Builtin::Round
      | Builtin::Ceiling
      | Builtin::Floor
      | Builtin::RoundPrec
      | Builtin::CeilingPrec
      | Builtin::FloorPrec
      | Builtin::Dec => self.comparison(span, native, args),
      Builtin::Length | Builtin::Take | Builtin::Drop | Builtin::Concat | Builtin::Reverse => {
        self.projection(span, native, args)
      },
      Builtin::Contains | Builtin::At | Builtin::Remove => self.lookup(span, native, args),
      Builtin::Map
      | Builtin::Filter
      | Builtin::Fold
      | Builtin::Enumerate
      | Builtin::EnumerateStepN
      | Builtin::MakeList => self.iteration(span, native, args),
      Builtin::Sort | Builtin::Distinct => self.reorder(span, native, args),
      Builtin::IntToStr | Builtin::StrToInt | Builtin::Format => self.text(span, native, args),
      Builtin::StrToIntBase => self.str_to_int_base(span, &args),
      Builtin::ReadMsg
      | Builtin::ReadInteger
      | Builtin::ReadDecimal
      | Builtin::ReadString
      | Builtin::ReadKeyset
      | Builtin::EnforceGuard
      | Builtin::EnforceKeyset
      | Builtin::KeysetRefGuard
      | Builtin::CreatePrincipal
      | Builtin::ValidatePrincipal
      | Builtin::IsPrincipal
      | Builtin::TypeOfPrincipal
      | Builtin::CreateCapabilityGuard
      | Builtin::CreateCapabilityPactGuard
      | Builtin::CreateDefPactGuard
      | Builtin::CreateModuleGuard
      | Builtin::RequireCapability
      | Builtin::ComposeCapability
      | Builtin::InstallCapability
      | Builtin::EmitEvent => self.authority(span, native, args),
      Builtin::Read
      | Builtin::ReadWithFields
      | Builtin::WithRead
      | Builtin::WithDefaultRead
      | Builtin::Insert
      | Builtin::Update
      | Builtin::Write
      | Builtin::Bind => self.tables(span, native, args),
      Builtin::Yield
      | Builtin::YieldToChain
      | Builtin::Resume
      | Builtin::PactId
      | Builtin::ChainData
      | Builtin::TxHash => self.pact(span, native, args),
      Builtin::AddTime
      | Builtin::DiffTime
      | Builtin::Hours
      | Builtin::Minutes
      | Builtin::Days
      | Builtin::Time
      | Builtin::ParseTime => self.time(span, native, args),
      Builtin::IsCharset
      | Builtin::TypeOf
      | Builtin::Identity
      | Builtin::Compose
      | Builtin::AndQ
      | Builtin::OrQ
      | Builtin::NotQ
      | Builtin::Where => self.misc(span, native, args),
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn arithmetic(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Add => {
        let (a, c) = (arg(), arg());
        if let Some((dec, x, y)) = self.numbers(span, a.clone(), c.clone())? {
          let r = self.t.add(x, y);
          return Ok(if dec { Val::Dec(r) } else { Val::Int(r) });
        }
        Ok(match (a, c) {
          (Val::Str(x), Val::Str(y)) => Val::Str(self.t.str_concat(x, y)),
          (Val::List(e1, x), Val::List(e2, y)) if e1 == e2 => Val::List(e1, self.t.seq_concat(x, y)),
          (Val::Obj(x), Val::Obj(y)) => {
            let mut out = y;
            out.extend(x);
            Val::Obj(out)
          },
          (x, y) => match (self.elems(&x), self.elems(&y)) {
            (Some(mut a), Some(native)) => {
              a.extend(native);
              self.list(a)
            },
            _ => self.type_error(),
          },
        })
      },
      Builtin::Sub | Builtin::Multiply | Builtin::Divide | Builtin::Mod => {
        let (lhs, rhs) = (arg(), arg());
        let Some((dec, left, right)) = self.numbers(span, lhs, rhs)? else {
          return Ok(self.type_error());
        };
        let zero = self.t.small(0);
        let out = match native {
          Builtin::Sub => self.t.sub(left, right),
          Builtin::Multiply if dec => arith::dec_mul(&mut self.t, left, right),
          Builtin::Multiply => self.t.mul(left, right),
          Builtin::Divide => {
            let z = self.t.eq(right, zero);
            self.fail_if(z, true);
            if dec {
              arith::dec_div(&mut self.t, left, right)
            } else {
              self.t.floor_div(left, right)
            }
          },
          _ => {
            if dec {
              return Ok(self.type_error());
            }
            let z = self.t.eq(right, zero);
            self.fail_if(z, true);
            self.t.floor_mod(left, right)
          },
        };
        Ok(if dec { Val::Dec(out) } else { Val::Int(out) })
      },
      Builtin::Negate | Builtin::Abs => match arg() {
        Val::Int(x) => Ok(Val::Int(if native == Builtin::Abs {
          self.t.abs(x)
        } else {
          self.t.neg(x)
        })),
        Val::Dec(x) => Ok(Val::Dec(if native == Builtin::Abs {
          self.t.abs(x)
        } else {
          self.t.neg(x)
        })),
        _ => Ok(self.type_error()),
      },
      Builtin::Not => {
        let x = arg();
        let x = self.bool_of(span, x)?;
        Ok(Val::Bool(self.t.not(x)))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn comparison(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Eq | Builtin::Neq => {
        let (lhs, rhs) = (arg(), arg());
        let eq = match (&lhs, &rhs) {
          (Val::Tuple(items), Val::List(..)) | (Val::List(..), Val::Tuple(items)) if items.is_empty() => {
            let list = if matches!(lhs, Val::List(..)) { &lhs } else { &rhs };
            let Val::List(_, seq) = list else {
              unreachable!("matched a list")
            };
            let len = self.t.seq_len(*seq);
            let zero = self.t.small(0);
            self.t.eq(len, zero)
          },
          (Val::Int(_), Val::Dec(_)) | (Val::Dec(_), Val::Int(_)) => self.t.fls(),
          _ => self.val_eq(span, &lhs, &rhs)?,
        };
        Ok(Val::Bool(if native == Builtin::Eq { eq } else { self.t.not(eq) }))
      },
      Builtin::Gt | Builtin::Geq | Builtin::Lt | Builtin::Leq => {
        let (lhs, rhs) = (arg(), arg());
        let (lhs, rhs) = match (&lhs, &rhs) {
          (Val::Msg { .. }, other) | (other, Val::Msg { .. }) => {
            let ty = other.ty().ok_or_else(|| super::Stop {
              span: span.clone(),
              message: "comparing message values of unknown type".to_owned(),
            })?;
            (
              self.coerce(span, lhs.clone(), &ty)?,
              self.coerce(span, rhs.clone(), &ty)?,
            )
          },
          _ => (lhs, rhs),
        };
        let (left, right, strings) = match (lhs, rhs) {
          (Val::Int(left), Val::Int(right))
          | (Val::Dec(left), Val::Dec(right))
          | (Val::Time(left), Val::Time(right)) => (left, right, false),
          (Val::Str(left), Val::Str(right)) => (left, right, true),
          (Val::Bool(left), Val::Bool(right)) => {
            let zero = self.t.small(0);
            let one = self.t.small(1);
            (self.t.ite(left, one, zero), self.t.ite(right, one, zero), false)
          },
          _ => return Ok(self.type_error()),
        };
        let out = match (native, strings) {
          (Builtin::Gt, false) => self.t.gt(left, right),
          (Builtin::Geq, false) => self.t.ge(left, right),
          (Builtin::Lt, false) => self.t.lt(left, right),
          (_, false) => self.t.le(left, right),
          (Builtin::Gt, true) => self.t.str_lt(right, left),
          (Builtin::Geq, true) => self.t.str_le(right, left),
          (Builtin::Lt, true) => self.t.str_lt(left, right),
          (_, true) => self.t.str_le(left, right),
        };
        Ok(Val::Bool(out))
      },
      Builtin::Round | Builtin::Ceiling | Builtin::Floor => {
        let x = arg();
        let x = self.dec_term(span, x)?;
        Ok(Val::Int(arith::dec_to_int(&mut self.t, x, rounding(native))))
      },
      Builtin::RoundPrec | Builtin::CeilingPrec | Builtin::FloorPrec => {
        let (x, p) = (arg(), arg());
        let x = self.dec_term(span, x)?;
        let p = self.int_term(span, p)?;
        let Some(places) = self.t.as_int(p).and_then(|p| p.mod_floor(&Integer::from(256))) else {
          return stop(span, "rounding to a precision that is not known");
        };
        let places = self.t.int(places);
        match arith::dec_round_to(&mut self.t, x, places, rounding(native)) {
          Some(r) => Ok(Val::Dec(r)),
          None => stop(span, "rounding to a precision that is not known"),
        }
      },
      Builtin::Dec => {
        let x = arg();
        let x = self.int_term(span, x)?;
        Ok(Val::Dec(arith::int_to_dec(&mut self.t, x)))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn projection(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Length => {
        let x = arg();
        Ok(match x {
          Val::Str(s) => Val::Int(self.t.str_len(s)),
          Val::List(_, s) => Val::Int(self.t.seq_len(s)),
          Val::Tuple(items) => Val::Int(self.t.small(i64::try_from(items.len()).unwrap_or(i64::MAX))),
          Val::Obj(fields) => Val::Int(self.t.small(i64::try_from(fields.len()).unwrap_or(i64::MAX))),
          Val::Msg { .. } => return stop(span, "length of a message value of unknown type"),
          _ => self.type_error(),
        })
      },
      Builtin::Take | Builtin::Drop => {
        let (n, c) = (arg(), arg());
        let take = native == Builtin::Take;
        match c {
          Val::Obj(fields) => {
            let Some(keys) = self.elems(&n) else {
              return stop(span, "take or drop of object fields not known statically");
            };
            let mut names = Vec::new();
            for k in keys {
              match k.term().and_then(|t| self.t.as_str(t).map(Text::from)) {
                Some(s) => names.push(s),
                None => return stop(span, "take or drop of object fields not known statically"),
              }
            }
            Ok(Val::Obj(
              fields.into_iter().filter(|(k, _)| names.contains(k) == take).collect(),
            ))
          },
          Val::Str(s) => {
            let n = self.int_term(span, n)?;
            Ok(Val::Str(if take {
              arith::str_take(&mut self.t, n, s)
            } else {
              arith::str_drop(&mut self.t, n, s)
            }))
          },
          Val::List(e, s) => {
            let n = self.int_term(span, n)?;
            Ok(Val::List(
              e,
              if take {
                arith::seq_take(&mut self.t, n, s)
              } else {
                arith::seq_drop(&mut self.t, n, s)
              },
            ))
          },
          _ => stop(span, "take or drop of this value"),
        }
      },
      Builtin::Concat => {
        let l = arg();
        let Some(items) = self.elems(&l) else {
          return stop(span, "concat of a list of unknown length");
        };
        let mut acc = self.t.str("");
        for i in items {
          let s = self.str_term(span, i)?;
          acc = self.t.str_concat(acc, s);
        }
        Ok(Val::Str(acc))
      },
      Builtin::Reverse => {
        let l = arg();
        match (self.elems(&l), &l) {
          (Some(mut items), _) => {
            items.reverse();
            Ok(self.list(items))
          },
          _ => stop(span, "reverse of a list of unknown length"),
        }
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn lookup(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Contains => {
        let (x, c) = (arg(), arg());
        Ok(match c {
          Val::Str(s) => {
            let x = self.str_term(span, x)?;
            Val::Bool(self.t.str_contains(s, x))
          },
          Val::List(e, s) => {
            let x = self.coerce(span, x, &e)?;
            match x.term() {
              Some(x) => Val::Bool(self.t.seq_contains(s, x)),
              _ => Val::Bool(self.t.fls()),
            }
          },
          Val::Tuple(items) => {
            let mut parts = Vec::new();
            for i in items {
              if i.ty() == x.ty() {
                parts.push(self.val_eq(span, &i, &x)?);
              }
            }
            Val::Bool(self.t.or_all(&parts))
          },
          Val::Obj(fields) => {
            let x = self.str_term(span, x)?;
            let Some(k) = self.t.as_str(x) else {
              return stop(span, "contains of an object field not known statically");
            };
            let has = fields.contains_key(k);
            Val::Bool(self.t.bool(has))
          },
          _ => self.type_error(),
        })
      },
      Builtin::At => {
        let (key, container) = (arg(), arg());
        match container {
          Val::Obj(fields) => {
            let key = self.str_term(span, key)?;
            let Some(name) = self.t.as_str(key) else {
              return stop(span, "at of an object field not known statically");
            };
            match fields.get(name) {
              Some(value) => Ok(value.clone()),
              None => Ok(self.type_error()),
            }
          },
          Val::List(elem, seq) => {
            let index = self.int_term(span, key)?;
            let len = self.t.seq_len(seq);
            let zero = self.t.small(0);
            let neg = self.t.lt(index, zero);
            let past = self.t.ge(index, len);
            let out = self.t.or(neg, past);
            self.fail_if(out, true);
            let item = self.t.seq_nth(seq, index);
            Ok(Val::of(&elem, item))
          },
          Val::Tuple(items) => {
            let index = self.int_term(span, key)?;
            match self
              .t
              .as_int(index)
              .and_then(Integer::to_i64)
              .and_then(|index| usize::try_from(index).ok())
            {
              Some(index) if index < items.len() => Ok(items[index].clone()),
              Some(_) => Ok(self.type_error()),
              None => stop(span, "at of a list of mixed types with an unknown index"),
            }
          },
          Val::Msg { .. } => stop(span, "at of a message value of unknown type"),
          _ => Ok(self.type_error()),
        }
      },
      Builtin::Remove => {
        let (k, o) = (arg(), arg());
        let Val::Obj(mut fields) = o else {
          return Ok(self.type_error());
        };
        let k = self.str_term(span, k)?;
        let Some(name) = self.t.as_str(k) else {
          return stop(span, "remove of an object field not known statically");
        };
        fields.remove(name);
        Ok(Val::Obj(fields))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn iteration(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Map | Builtin::Filter => {
        let (f, l) = (arg(), arg());
        let Some(items) = self.elems(&l) else {
          return stop(span, format!("{} over a list of unknown length", native.name()));
        };
        let mut out = Vec::new();
        for i in items {
          let r = self.apply(span, &f, vec![i.clone()])?;
          if native == Builtin::Map {
            out.push(r);
          } else {
            let keep = self.bool_of(span, r)?;
            match self.t.as_bool(keep) {
              Some(true) => out.push(i),
              Some(false) => {},
              None => return stop(span, "filter whose predicate is not known statically"),
            }
          }
        }
        if out.is_empty()
          && native == Builtin::Filter
          && let Val::List(e, _) = &l
        {
          let sort = sort_of(e).unwrap_or(Sort::Bool);
          return Ok(Val::List(e.clone(), self.t.empty_seq(sort)));
        }
        Ok(self.list(out))
      },
      Builtin::Fold => {
        let (f, init, l) = (arg(), arg(), arg());
        let Some(items) = self.elems(&l) else {
          return stop(span, "fold over a list of unknown length");
        };
        let mut acc = init;
        for i in items {
          acc = self.apply(span, &f, vec![acc, i])?;
        }
        Ok(acc)
      },
      Builtin::Enumerate | Builtin::EnumerateStepN => stop(span, "enumerate with bounds not known statically"),
      Builtin::MakeList => {
        let (n, x) = (arg(), arg());
        let n = self.int_term(span, n)?;
        let Some(n) = self
          .t
          .as_int(n)
          .and_then(Integer::to_i64)
          .filter(|n| (0..=10_000).contains(n))
        else {
          return stop(span, "make-list of a length not known statically");
        };
        Ok(self.list(vec![x; usize::try_from(n).unwrap_or(0)]))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn text(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::IntToStr => {
        let (base, n) = (arg(), arg());
        let base = self.int_term(span, base)?;
        let n = self.int_term(span, n)?;
        if self.t.as_int(base).and_then(Integer::to_i64) != Some(10) {
          return stop(span, "int-to-str in a base other than 10");
        }
        Ok(Val::Str(arith::int_to_string(&mut self.t, n)))
      },
      Builtin::StrToInt => {
        let s = arg();
        let s = self.str_term(span, s)?;
        let n = self.t.str_to_int(s);
        let zero = self.t.small(0);
        let bad = self.t.lt(n, zero);
        let len = self.t.str_len(s);
        let max = self.t.small(512);
        let long = self.t.gt(len, max);
        let invalid = self.t.or(bad, long);
        self.fail_if(invalid, true);
        Ok(Val::Int(n))
      },
      Builtin::Format => {
        let (template, items) = (arg(), arg());
        let template = self.str_term(span, template)?;
        let Some(template) = self.t.as_str(template).map(str::to_owned) else {
          return stop(span, "format with a template not known statically");
        };
        let Some(items) = self.elems(&items) else {
          return stop(span, "format of a list of unknown length");
        };
        let parts: Vec<&str> = template.split("{}").collect();
        if parts.len() > items.len() + 1 {
          self.fail(true);
          return Ok(Val::Str(self.t.str("")));
        }
        let mut acc = self.t.str(parts[0]);
        for (p, item) in parts[1..].iter().zip(items) {
          let rendered = match item {
            Val::Str(s) => s,
            Val::Int(i) => arith::int_to_string(&mut self.t, i),
            Val::Bool(x) => {
              let (yes, no) = (self.t.str("true"), self.t.str("false"));
              self.t.ite(x, yes, no)
            },
            Val::Dec(d) if self.t.as_int(d).is_some() => {
              let text = self
                .t
                .as_int(d)
                .map(|i| dec_unscaled(i).to_pact_string())
                .unwrap_or_default();
              self.t.str(&text)
            },
            other => match self.shown(&other) {
              Some(text) => text,
              None => return stop(span, "format of a value of this type"),
            },
          };
          acc = self.t.str_concat(acc, rendered);
          let lit = self.t.str(p);
          acc = self.t.str_concat(acc, lit);
        }
        Ok(Val::Str(acc))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn authority(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::ReadMsg => {
        let k = arg();
        let k = self.str_term(span, k)?;
        Ok(Val::Msg { key: k })
      },
      Builtin::ReadInteger | Builtin::ReadDecimal | Builtin::ReadString => {
        let k = arg();
        let k = self.str_term(span, k)?;
        let ty = match native {
          Builtin::ReadInteger => Ty::Int,
          Builtin::ReadDecimal => Ty::Dec,
          _ => Ty::Str,
        };
        self.msg_value(span, k, &ty)
      },
      Builtin::ReadKeyset => {
        let k = arg();
        let k = self.str_term(span, k)?;
        self.read_keyset(span, k)
      },
      Builtin::EnforceGuard | Builtin::EnforceKeyset => match arg() {
        Val::Guard(g) => self.enforce_guard(span, &g),
        Val::Str(name) => Ok(self.enforce_keyset_name(name)),
        Val::Msg { key } => {
          let g = self.msg_value(span, key, &Ty::Guard)?;
          let Val::Guard(g) = g else {
            unreachable!("a guard message value")
          };
          self.enforce_guard(span, &g)
        },
        _ => Ok(self.type_error()),
      },
      Builtin::KeysetRefGuard => {
        let n = arg();
        let n = self.str_term(span, n)?;
        Ok(self.keyset_ref_guard(n))
      },
      Builtin::CreatePrincipal => match arg() {
        Val::Guard(g) => Ok(Val::Str(self.principal(&g))),
        _ => Ok(self.type_error()),
      },
      Builtin::ValidatePrincipal => {
        let (g, s) = (arg(), arg());
        let Val::Guard(g) = g else {
          return Ok(self.type_error());
        };
        let s = self.str_term(span, s)?;
        let p = self.principal(&g);
        Ok(Val::Bool(self.t.eq(p, s)))
      },
      Builtin::CreateCapabilityGuard | Builtin::CreateCapabilityPactGuard => match arg() {
        Val::Cap(c) => self.capability_guard(span, c, native == Builtin::CreateCapabilityPactGuard),
        _ => Ok(self.type_error()),
      },
      Builtin::CreateModuleGuard => {
        let n = arg();
        let n = self.str_term(span, n)?;
        let module = self.current_module();
        let m = self.t.str(&module.to_string());
        let f = self.t.declare("module_guard", vec![Sort::Str, Sort::Str], Sort::Guard);
        let term = self.t.app(f, vec![m, n]);
        Ok(Val::Guard(super::value::GuardVal {
          term,
          kind: super::value::GuardKind::Module(module),
          prov: Vec::new(),
        }))
      },
      Builtin::CreateDefPactGuard => {
        let n = arg();
        let n = self.str_term(span, n)?;
        let Some(id) = self.st.pact.as_ref().map(|p| p.id) else {
          self.fail(true);
          return Ok(Val::Unit);
        };
        let f = self.t.declare("pact_guard", vec![Sort::Str, Sort::Str], Sort::Guard);
        let term = self.t.app(f, vec![id, n]);
        Ok(Val::of(&Ty::Guard, term))
      },
      Builtin::RequireCapability | Builtin::ComposeCapability | Builtin::InstallCapability | Builtin::EmitEvent => {
        let Val::Cap(c) = arg() else {
          return Ok(self.type_error());
        };
        match native {
          Builtin::RequireCapability => self.require_capability(span, &c),
          Builtin::ComposeCapability => self.compose_capability(span, c),
          Builtin::InstallCapability => self.install_capability(span, &c),
          _ => Ok(self.emit_event(&c)),
        }
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn tables(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Read | Builtin::ReadWithFields => {
        let (table, key) = (arg(), arg());
        let fields = if native == Builtin::ReadWithFields {
          let listed = arg();
          let Some(items) = self.elems(&listed) else {
            return stop(span, "read of fields not known statically");
          };
          let mut names = Vec::new();
          for item in items {
            let text = self.str_term(span, item)?;
            match self.t.as_str(text) {
              Some(name) => names.push(Text::from(name)),
              None => return stop(span, "read of fields not known statically"),
            }
          }
          (!names.is_empty()).then_some(names)
        } else {
          None
        };
        let Val::Table(table) = table else {
          return Ok(self.type_error());
        };
        let key = self.str_term(span, key)?;
        self.read_row(span, &table, key, fields, None, None)
      },
      Builtin::WithRead | Builtin::WithDefaultRead => {
        let t = arg();
        let k = arg();
        let default = if native == Builtin::WithDefaultRead {
          Some(arg())
        } else {
          None
        };
        let f = arg();
        let Val::Table(t) = t else {
          return Ok(self.type_error());
        };
        let k = self.str_term(span, k)?;
        let default = match default {
          Some(Val::Obj(d)) => Some(d),
          Some(_) => return Ok(self.type_error()),
          None => None,
        };
        let used = bound_fields(&f);
        let row = self.read_row(span, &t, k, None, default, used)?;
        self.apply(span, &f, vec![row])
      },
      Builtin::Insert | Builtin::Update | Builtin::Write => {
        let (t, k, o) = (arg(), arg(), arg());
        let Val::Table(t) = t else {
          return Ok(self.type_error());
        };
        let k = self.str_term(span, k)?;
        let Val::Obj(o) = o else {
          return Ok(self.type_error());
        };
        let kind = match native {
          Builtin::Insert => WriteKind::Insert,
          Builtin::Update => WriteKind::Update,
          _ => WriteKind::Write,
        };
        self.write_row(span, kind, &t, k, o)
      },
      Builtin::Bind => {
        let (o, f) = (arg(), arg());
        self.apply(span, &f, vec![o])
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn pact(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::Yield | Builtin::YieldToChain => {
        let o = arg();
        let target = if native == Builtin::YieldToChain {
          let c = arg();
          let c = self.str_term(span, c)?;
          if self.st.pact.as_ref().is_some_and(|p| p.has_rollback) {
            self.fail(true);
          }
          c
        } else {
          self.t.str("")
        };
        if !matches!(o, Val::Obj(_)) {
          return Ok(self.type_error());
        }
        let g = self.guard();
        match self.st.pact.as_mut() {
          Some(p) => {
            let prior = p.yielded.take();
            let v = match prior {
              Some((c, old, old_target)) => {
                let either = self.t.or(c, g);
                let merged = self.merge(span, g, o.clone(), old)?;
                let target = self.t.ite(g, target, old_target);
                (either, merged, target)
              },
              None => (g, o.clone(), target),
            };
            if let Some(p) = self.st.pact.as_mut() {
              p.yielded = Some(v);
            }
          },
          None => self.fail(true),
        }
        self.event(EventKind::Yield(o.clone()));
        Ok(o)
      },
      Builtin::Resume => {
        let f = arg();
        let Some((when, v, target)) = self.st.pact.as_ref().and_then(|p| p.resumable.clone()) else {
          self.fail(true);
          return Ok(Val::Unit);
        };
        let missing = self.t.not(when);
        self.fail_if(missing, true);
        // A cross-chain yield resumes only on its target chain.
        if self.t.as_str(target) != Some("") {
          let chain = self.chain_data().get("chain-id").and_then(Val::term);
          if let Some(chain) = chain {
            let local = self.t.str("");
            let here = self.t.eq(chain, target);
            let is_local = self.t.eq(target, local);
            let elsewhere = self.t.or(here, is_local);
            let wrong = self.t.not(elsewhere);
            self.fail_if(wrong, true);
          }
        }
        self.event(EventKind::Resume);
        self.apply(span, &f, vec![v])
      },
      Builtin::PactId => {
        if let Some(id) = self.st.pact.as_ref().map(|p| p.id) {
          return Ok(Val::Str(id));
        }
        self.fail(true);
        Ok(Val::Unit)
      },
      Builtin::ChainData => Ok(Val::Obj(self.chain_data())),
      Builtin::TxHash => {
        let f = self.t.declare(&self.tx_name("tx_hash"), Vec::new(), Sort::Str);
        Ok(Val::Str(self.t.app(f, Vec::new())))
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn time(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::AddTime => {
        let (t, s) = (arg(), arg());
        let Val::Time(t) = t else {
          return Ok(self.type_error());
        };
        let million = self.t.small(1_000_000);
        let micros = match s {
          Val::Int(i) => self.t.mul(i, million),
          Val::Dec(d) => match self.t.as_int(d) {
            Some(i) => {
              let secs = dec_unscaled(i);
              let micros = kda_pact_value::Time::from_micros(0).add_seconds(&secs).micros();
              self.t.small(micros)
            },
            None => return stop(span, "add-time of decimal seconds not known statically"),
          },
          _ => return Ok(self.type_error()),
        };
        Ok(Val::Time(self.t.add(t, micros)))
      },
      Builtin::DiffTime => {
        let (a, c) = (arg(), arg());
        let (Val::Time(a), Val::Time(c)) = (a, c) else {
          return Ok(self.type_error());
        };
        let d = self.t.sub(a, c);
        let f = self.t.int(Integer::ten_pow(super::value::DEC_PLACES - 6));
        Ok(Val::Dec(self.t.mul(d, f)))
      },
      Builtin::Hours | Builtin::Minutes | Builtin::Days => {
        let n = arg();
        let factor = match native {
          Builtin::Hours => 3600,
          Builtin::Minutes => 60,
          _ => 86_400,
        };
        let f = self.t.small(factor);
        let d = match n {
          Val::Int(i) => arith::int_to_dec(&mut self.t, i),
          Val::Dec(d) => d,
          _ => return Ok(self.type_error()),
        };
        Ok(Val::Dec(self.t.mul(d, f)))
      },
      Builtin::Time | Builtin::ParseTime => {
        let (fmt, s) = if native == Builtin::Time {
          (None, arg())
        } else {
          let f = arg();
          (Some(f), arg())
        };
        let s = self.str_term(span, s)?;
        let fmt = match fmt {
          Some(f) => {
            let f = self.str_term(span, f)?;
            self.t.as_str(f).map(str::to_owned)
          },
          None => Some(kda_pact_value::time::ISO_FORMAT.to_owned()),
        };
        match (fmt, self.t.as_str(s)) {
          (Some(f), Some(text)) => {
            if let Some(t) = kda_pact_value::Time::parse(&f, text) {
              return Ok(Val::Time(self.t.small(t.micros())));
            }
            self.fail(true);
            Ok(Val::Unit)
          },
          _ => stop(span, "a time parsed from a string not known statically"),
        }
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn misc(&mut self, span: &Span, native: Builtin, args: Vec<Val>) -> R<Val> {
    let mut it = args.into_iter();
    let mut arg = || it.next().unwrap_or(Val::Unit);
    match native {
      Builtin::IsCharset => {
        let (c, s) = (arg(), arg());
        let c = self.int_term(span, c)?;
        let s = self.str_term(span, s)?;
        let max = match self.t.as_int(c).and_then(Integer::to_i64) {
          Some(0) => 0x7f,
          Some(1) => 0xff,
          Some(_) => {
            self.fail(true);
            return Ok(Val::Bool(self.t.fls()));
          },
          None => return stop(span, "is-charset of a character set not known statically"),
        };
        Ok(Val::Bool(self.t.str_max_char(s, max)))
      },
      Builtin::TypeOf => {
        let v = arg();
        let name = match v.ty() {
          Some(Ty::Int) => "integer",
          Some(Ty::Dec) => "decimal",
          Some(Ty::Str) => "string",
          Some(Ty::Bool) => "bool",
          Some(Ty::Time) => "time",
          Some(Ty::Guard) => "guard",
          Some(Ty::List(_)) => "list",
          Some(Ty::Obj(_)) => "object",
          None => return stop(span, "typeof of this value"),
        };
        Ok(Val::Str(self.t.str(name)))
      },
      Builtin::Identity => Ok(arg()),
      Builtin::Compose => {
        let (f, g, x) = (arg(), arg(), arg());
        let y = self.apply(span, &f, vec![x])?;
        self.apply(span, &g, vec![y])
      },
      Builtin::AndQ | Builtin::OrQ => {
        let (first, second, value) = (arg(), arg(), arg());
        let left = self.apply(span, &first, vec![value.clone()])?;
        let left = self.bool_of(span, left)?;
        let right = self.apply(span, &second, vec![value])?;
        let right = self.bool_of(span, right)?;
        Ok(Val::Bool(if native == Builtin::AndQ {
          self.t.and(left, right)
        } else {
          self.t.or(left, right)
        }))
      },
      Builtin::NotQ => {
        let (f, x) = (arg(), arg());
        let a = self.apply(span, &f, vec![x])?;
        let a = self.bool_of(span, a)?;
        Ok(Val::Bool(self.t.not(a)))
      },
      Builtin::Where => {
        let (field, f, o) = (arg(), arg(), arg());
        let field = self.str_term(span, field)?;
        let Val::Obj(fields) = o else {
          return Ok(self.type_error());
        };
        let Some(v) = self.t.as_str(field).and_then(|n| fields.get(n)).cloned() else {
          return stop(span, "where on a field not known statically");
        };
        self.apply(span, &f, vec![v])
      },
      _ => stop(span, format!("`{}`", native.name())),
    }
  }

  fn chain_data(&mut self) -> BTreeMap<Text, Val> {
    let fields: [(&str, Ty); 7] = [
      ("block-height", Ty::Int),
      ("block-time", Ty::Time),
      ("chain-id", Ty::Str),
      ("gas-limit", Ty::Int),
      ("gas-price", Ty::Dec),
      ("prev-block-hash", Ty::Str),
      ("sender", Ty::Str),
    ];
    let mut out = BTreeMap::new();
    for (name, ty) in fields {
      let sort = sort_of(&ty).unwrap_or(Sort::Int);
      let f = self.t.declare(
        &self.tx_name(&format!("chain_{}", name.replace('-', "_"))),
        Vec::new(),
        sort,
      );
      let term = self.t.app(f, Vec::new());
      let v = Val::of(&ty, term);
      if !self
        .inputs
        .chain
        .iter()
        .any(|(tx, n, _)| *tx == self.tx && &**n == name)
      {
        self.inputs.chain.push((self.tx, Text::from(name), v.clone()));
        if matches!(ty, Ty::Int | Ty::Dec) {
          let zero = self.t.small(0);
          let nonneg = self.t.ge(term, zero);
          self.assumptions.push(nonneg);
        }
      }
      out.insert(Text::from(name), v);
    }
    out
  }
}

/// The fields a binding (`{ "f" := x }`) takes from its object: the
/// accesses of the lambda lowering makes of it.
fn bound_fields(func: &Val) -> Option<Vec<Text>> {
  use kda_pact_ir::{Expr, Literal, NameKind};
  let Val::Closure(closure) = func else { return None };
  let Closure::Lambda {
    code, params: 1, body, ..
  } = &**closure
  else {
    return None;
  };
  let code_body = code.body();
  let mut expr = *body;
  let mut out = Vec::new();
  while let Expr::Let { value, body, .. } = code_body.expr(expr) {
    let Expr::App { func, args } = code_body.expr(*value) else {
      break;
    };
    let (Expr::Builtin(Builtin::At), [key, object]) = (code_body.expr(*func), args.as_slice()) else {
      break;
    };
    let (Expr::Const(Literal::String(field)), Expr::Var(name)) = (code_body.expr(*key), code_body.expr(*object)) else {
      break;
    };
    if !matches!(name.kind, NameKind::Bound(_)) {
      break;
    }
    out.push(field.clone());
    expr = *body;
  }
  (!out.is_empty()).then_some(out)
}

fn rounding(b: Builtin) -> Rounding {
  match b {
    Builtin::Round | Builtin::RoundPrec => Rounding::Round,
    Builtin::Ceiling | Builtin::CeilingPrec => Rounding::Ceiling,
    _ => Rounding::Floor,
  }
}
